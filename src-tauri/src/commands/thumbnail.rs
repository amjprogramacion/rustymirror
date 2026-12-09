use tauri::Manager;
use crate::heic::{jpeg_bytes, JpegSize};
use crate::scanner::walk::is_heic;
use std::path::Path;
use super::{AppError, cache_data_dir, to_base64_data_uri};

/// Cache key for a thumbnail: hashes `{prefix}:{path_lower}:{size}:{mtime_secs}`.
/// Reading just the file metadata (stat) is cheap even on SMB/NAS, so the full
/// file is never read on a cache hit.
fn thumb_meta_key(prefix: &str, path: &str, meta: &std::fs::Metadata) -> String {
    use std::time::UNIX_EPOCH;
    let size  = meta.len();
    if prefix == "heic-v2" {
        let stamp = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
        let raw = format!("{prefix}:{path}:{size}:{stamp:?}");
        return format!("{prefix}_{}.jpg", blake3::hash(raw.as_bytes()).to_hex());
    }
    let mtime = meta.modified().ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let raw  = format!("{}:{}:{}:{}", prefix, path.to_lowercase(), size, mtime);
    let hash = blake3::hash(raw.as_bytes());
    format!("{}_{}.jpg", prefix, &hash.to_hex()[..16])
}

/// Remove cached thumbnails for the given paths.
///
/// Must run BEFORE the files are deleted: the cache key hashes the file's size
/// and mtime, which are unrecoverable once the file is gone. The thumbnail could
/// have been generated under either the "heic" or "jpg" prefix, so both are tried.
pub fn evict_thumbnails_for(app: &tauri::AppHandle, paths: &[String]) {
    let Some(dir) = cache_data_dir(app).ok().map(|d| d.join("thumb_cache")) else { return };
    for path in paths {
        let Ok(meta) = std::fs::metadata(path) else { continue };
        if is_heic(Path::new(path)) { crate::heic::evict(&dir, Path::new(path)); }
        for prefix in ["heic-v2", "heic", "jpg"] {
            let _ = std::fs::remove_file(dir.join(thumb_meta_key(prefix, path, &meta)));
        }
    }
}

#[tauri::command]
pub async fn get_thumbnail(path: String, app: tauri::AppHandle) -> Result<String, AppError> {
    let resource_dir    = app.path().resource_dir().ok();
    let thumb_cache_dir = cache_data_dir(&app).ok().map(|d| d.join("thumb_cache"));

    tokio::task::spawn_blocking(move || {
        thumbnail_for_path(Path::new(&path), resource_dir.as_deref(), thumb_cache_dir.as_deref())
    }).await?
}

pub(crate) fn thumbnail_for_path(path: &Path, resource_dir: Option<&Path>, cache_dir: Option<&Path>) -> Result<String, AppError> {
    use image::imageops::FilterType;
    use std::io::{Cursor, Write};

    let thumb_err = |message: String| AppError::Thumbnail { message };
    let heic = is_heic(path);
    let meta = std::fs::metadata(path).map_err(|e| thumb_err(e.to_string()))?;
    let prefix = if heic { "heic-v2" } else { "jpg" };
    let cached = cache_dir.map(|dir| dir.join(thumb_meta_key(prefix, &path.to_string_lossy(), &meta)));
    let read_thumb = |cp: &Path| std::fs::read(cp).ok()
        .filter(|b| b.starts_with(&[0xff, 0xd8]) && b.ends_with(&[0xff, 0xd9]));
    if let Some(bytes) = cached.as_deref().and_then(read_thumb) {
        return Ok(to_base64_data_uri(&bytes, "image/jpeg"));
    }
    // Existing HEIC thumbnails are still usable until their source changes.
    if let Some(dir) = cache_dir.filter(|_| heic) {
        let legacy = dir.join(thumb_meta_key("heic", &path.to_string_lossy(), &meta));
        let current = std::fs::metadata(&legacy).ok().and_then(|m| m.modified().ok())
            .zip(meta.modified().ok()).is_some_and(|(thumb, source)| thumb >= source);
        if current {
            if let Some(bytes) = read_thumb(&legacy) {
                return Ok(to_base64_data_uri(&bytes, "image/jpeg"));
            }
        }
    }

    let bytes = if heic {
        jpeg_bytes(path, resource_dir, cache_dir, JpegSize::Preview, None)
            .map_err(|e| thumb_err(e.to_string()))?
    } else {
        std::fs::read(path).map_err(|e| thumb_err(e.to_string()))?
    };
    let img = match image::load_from_memory(&bytes) {
        Ok(img) if heic => img,
        Ok(img) => apply_exif_orientation(&bytes, img),
        Err(e) if heic => return Err(thumb_err(e.to_string())),
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "thumb decode failed, returning raw");
            let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
            let mime = match ext.as_str() {
                "png" => "image/png", "gif" => "image/gif", "webp" => "image/webp",
                "bmp" => "image/bmp", "tiff" | "tif" => "image/tiff", _ => "image/jpeg",
            };
            return Ok(to_base64_data_uri(&bytes, mime));
        }
    };
    let thumb = image::DynamicImage::ImageRgb8(img.into_rgb8()).resize(180, 180, FilterType::Nearest);
    let mut buffer = Cursor::new(Vec::new());
    thumb.write_to(&mut buffer, image::ImageFormat::Jpeg).map_err(|e| thumb_err(e.to_string()))?;
    let bytes = buffer.into_inner();

    if let (Some(dir), Some(cp)) = (cache_dir, cached) {
        let save = || -> std::io::Result<()> {
            std::fs::create_dir_all(dir)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(&bytes)?;
            temp.persist(cp)?;
            Ok(())
        };
        if let Err(e) = save() { tracing::debug!(%e, "could not cache thumbnail"); }
    }
    Ok(to_base64_data_uri(&bytes, "image/jpeg"))
}

#[tauri::command]
pub async fn get_full_image(path: String, app: tauri::AppHandle) -> Result<String, AppError> {
    let resource_dir = app.path().resource_dir().ok();
    let cache_dir = cache_data_dir(&app).ok().map(|d| d.join("thumb_cache"));

    tokio::task::spawn_blocking(move || -> Result<String, AppError> {
        use std::io::{Cursor, Seek, SeekFrom};

        let thumb_err = |msg: String| AppError::Thumbnail { message: msg };

        if is_heic(Path::new(&path)) {
            let bytes = jpeg_bytes(Path::new(&path), resource_dir.as_deref(), cache_dir.as_deref(), JpegSize::Full, None)
                .map_err(|e| thumb_err(e.to_string()))?;
            return Ok(to_base64_data_uri(&bytes, "image/jpeg"));
        }
        let bytes = std::fs::read(&path).map_err(|e| thumb_err(e.to_string()))?;
        let img = image::load_from_memory(&bytes).map_err(|e| thumb_err(e.to_string()))?;
        let img = apply_exif_orientation(&bytes, img);
        // Normalise to 8-bit RGB — prevents JPEG encoder failures on HDR/wide-gamut
        // or CMYK output from ImageMagick (mirrors the same fix in get_thumbnail).
        let img = image::DynamicImage::ImageRgb8(img.into_rgb8());

        let mut buf = Cursor::new(Vec::<u8>::new());
        img.write_to(&mut buf, image::ImageFormat::Jpeg).map_err(|e| thumb_err(e.to_string()))?;
        buf.seek(SeekFrom::Start(0)).map_err(|e| thumb_err(e.to_string()))?;

        Ok(to_base64_data_uri(&buf.into_inner(), "image/jpeg"))
    })
    .await?
}

fn apply_exif_orientation(bytes: &[u8], img: image::DynamicImage) -> image::DynamicImage {
    let orientation = read_jpeg_orientation(bytes).unwrap_or(1);
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// Minimal inline JPEG EXIF orientation reader.
/// Avoids a subprocess call per thumbnail by parsing the JPEG APP1 segment
/// directly from the in-memory bytes already loaded for the image decode.
fn read_jpeg_orientation(bytes: &[u8]) -> Option<u32> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    while pos + 4 <= bytes.len() {
        if bytes[pos] != 0xFF {
            break;
        }
        let marker = bytes[pos + 1];
        // Stand-alone markers have no length field
        if matches!(marker, 0xD8 | 0xD9 | 0xD0..=0xD7) {
            pos += 2;
            continue;
        }
        if pos + 4 > bytes.len() {
            break;
        }
        let seg_len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        if seg_len < 2 {
            break;
        }
        let seg_end = pos + 2 + seg_len;
        // APP1 with EXIF header
        if marker == 0xE1 && seg_len >= 8 {
            let data_start = pos + 4;
            if data_start + 6 <= bytes.len()
                && &bytes[data_start..data_start + 6] == b"Exif\0\0"
            {
                let tiff = &bytes[data_start + 6..];
                return parse_tiff_orientation(tiff);
            }
        }
        // Stop at SOS — scan data follows, no more APPn segments
        if marker == 0xDA {
            break;
        }
        pos = seg_end;
    }
    None
}

fn parse_tiff_orientation(tiff: &[u8]) -> Option<u32> {
    if tiff.len() < 8 {
        return None;
    }
    let le = &tiff[0..2] == b"II";
    let read_u16 = |pos: usize| -> Option<u16> {
        let b: [u8; 2] = tiff.get(pos..pos + 2)?.try_into().ok()?;
        Some(if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) })
    };
    let read_u32 = |pos: usize| -> Option<u32> {
        let b: [u8; 4] = tiff.get(pos..pos + 4)?.try_into().ok()?;
        Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    if read_u16(2)? != 0x002A {
        return None; // not a TIFF
    }
    let ifd0 = read_u32(4)? as usize;
    let count = read_u16(ifd0)? as usize;
    for i in 0..count {
        let e = ifd0 + 2 + i * 12;
        if e + 12 > tiff.len() {
            break;
        }
        if read_u16(e)? == 0x0112 {
            // Orientation tag, type SHORT (3)
            if read_u16(e + 2)? == 3 {
                return read_u16(e + 8).map(|v| v as u32);
            }
        }
    }
    None
}
