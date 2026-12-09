//! EXIF metadata read/write via the bundled ExifTool sidecar.
//!
//! All format-specific complexity (JPEG APP1 injection, ISOBMFF HEIC in-place
//! patching, little-exif for PNG/WebP) is replaced by a single `exiftool`
//! subprocess call.  ExifTool handles every format natively and atomically
//! via its own `-overwrite_original` flag.

use std::path::Path;
use anyhow::{anyhow, Result};

use crate::exiftool::find_exiftool;
use crate::types::{ImageMetadata, MetadataUpdate};

// Tags to request for a full metadata read.
// Fields that need raw numeric values use the `#` suffix (bypasses PrintConv).
// All other fields use the human-readable PrintConv form.
const READ_TAGS: &[&str] = &[
    // Dates — returned as "YYYY:MM:DD HH:MM:SS"
    // Group-qualified so HEIC files use the embedded EXIF value (local wall-clock
    // time) instead of the QuickTime atom (UTC), which would show 2 h behind for
    // a UTC+2 user because the frontend intentionally skips timezone conversion.
    "-EXIF:DateTimeOriginal",
    "-QuickTime:CreateDate",
    "-Keys:CreationDate",
    "-ModifyDate",
    // Camera / lens
    "-Make",
    "-Model",
    "-Software",
    "-LensMake",
    "-LensModel",
    // Exposure — human-readable strings (e.g. "1/100", "f/1.8", "28.0 mm")
    "-ExposureTime",
    "-FNumber",
    "-FocalLength",
    "-Flash",
    "-WhiteBalance",
    "-ExposureMode",
    "-ExposureProgram",
    "-MeteringMode",
    // Editable text
    "-ImageDescription",
    "-Artist",
    "-Copyright",
    // GPS — # forces decimal degrees instead of DMS string
    "-GPSLatitude#",
    "-GPSLongitude#",
    "-GPSAltitude#",
    // Dimensions / file info — # forces raw integers
    "-ImageWidth#",
    "-ImageHeight#",
    "-ExifImageWidth#",
    "-ExifImageHeight#",
    "-Orientation#",
    "-QuickTime:Rotation#",
    "-ISO#",
    "-FileSize#",
    "-FileTypeExtension",
];

// ── helpers ──────────────────────────────────────────────────────────────────

fn tag_str(obj: &serde_json::Value, key: &str) -> Option<String> {
    obj.get(key).and_then(|v| match v {
        serde_json::Value::String(s) => {
            let s = s.trim();
            if s.is_empty() { None } else { Some(s.to_owned()) }
        }
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn tag_f64(obj: &serde_json::Value, key: &str) -> Option<f64> {
    obj.get(key).and_then(|v| {
        v.as_f64()
            .or_else(|| v.as_str().and_then(|s| s.split_whitespace().next()?.parse().ok()))
    })
}

fn tag_u64(obj: &serde_json::Value, key: &str) -> Option<u64> {
    obj.get(key).and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.split_whitespace().next()?.parse().ok()))
    })
}

/// "2023:06:15 14:30:00" → "2023-06-15T14:30:00"
pub(crate) fn exif_date_to_iso(s: String) -> String {
    if s.len() < 19 {
        return s;
    }
    let b = s.as_bytes();
    if b[4] == b':' && b[7] == b':' && b[10] == b' ' {
        return format!("{}-{}-{}T{}", &s[0..4], &s[5..7], &s[8..10], &s[11..]);
    }
    s
}

/// "2023-06-15T14:30:00[Z]" → "2023:06:15 14:30:00"
fn iso_to_exif_date(s: &str) -> String {
    let s = s.trim_end_matches('Z');
    if s.len() >= 19 && s.as_bytes()[4] == b'-' {
        return format!(
            "{}:{}:{} {}",
            &s[0..4],
            &s[5..7],
            &s[8..10],
            &s[11..19]
        );
    }
    s.to_string()
}

fn is_video_format(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_lowercase().as_str(), "mp4" | "mov" | "avi" | "mpg" | "mpeg" | "mkv"))
        .unwrap_or(false)
}

/// Shared by the batch scan and the detail panel. A missing capture date is
/// valid. Only consult the image header if the original dimensions are missing.
pub(crate) fn capture_info(
    path: &Path, tags: Option<&serde_json::Value>, resource_dir: Option<&Path>,
    stop: Option<&std::sync::atomic::AtomicBool>,
) -> (u32, u32, Option<String>) {
    let tags = tags.unwrap_or(&serde_json::Value::Null);
    let dimensions = |w, h| Some((
        u32::try_from(tag_u64(tags, w)?).ok()?, u32::try_from(tag_u64(tags, h)?).ok()?
    )).filter(|&(w, h)| w > 0 && h > 0);
    let dims = dimensions("ImageWidth", "ImageHeight")
        .or_else(|| dimensions("ExifImageWidth", "ExifImageHeight"));
    let heic = crate::scanner::walk::is_heic(path);
    let (w, h, header_date) = match dims {
        // HEIF irot is expressed in quarter turns. ExifTool's spatial extent
        // is the encoded raster, while the viewer displays the rotated image.
        Some((w, h)) if heic && matches!(tag_u64(tags, "Rotation"), Some(1 | 3)) => (h, w, None),
        Some((w, h)) => (w, h, None),
        None if heic => crate::heic::heic_header(path, resource_dir, stop),
        None => (0, 0, None),
    };
    let local_date = tag_str(tags, "DateTimeOriginal");
    let date = if heic { local_date } else {
        local_date.or_else(|| tag_str(tags, "CreationDate")).or_else(|| tag_str(tags, "CreateDate"))
    };
    (w, h, date.map(exif_date_to_iso).or(header_date))
}

// ── public API ────────────────────────────────────────────────────────────────

/// Read all available EXIF/file metadata from `path` using ExifTool.
pub fn read_metadata(path: &Path, resource_dir: &Path) -> Result<ImageMetadata> {
    let exiftool =
        find_exiftool(resource_dir).ok_or_else(|| anyhow!("ExifTool not found"))?;

    let obj = crate::exiftool::read_tags(&exiftool, path, READ_TAGS)?;

    // File size: exiftool returns bytes with the `#` override
    let file_size = tag_u64(&obj, "FileSize").unwrap_or_else(|| {
        std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
    });

    let (width, height, date_time_original) = capture_info(path, Some(&obj), Some(resource_dir), None);

    let format = tag_str(&obj, "FileTypeExtension")
        .map(|s| s.to_uppercase())
        .unwrap_or_else(|| {
            path.extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_uppercase())
                .unwrap_or_default()
        });

    Ok(ImageMetadata {
        file_size,
        width,
        height,
        format,
        make: tag_str(&obj, "Make"),
        model: tag_str(&obj, "Model"),
        software: tag_str(&obj, "Software"),
        date_time_original,
        date_time: tag_str(&obj, "ModifyDate").map(exif_date_to_iso),
        exposure_time: tag_str(&obj, "ExposureTime"),
        f_number: tag_str(&obj, "FNumber"),
        iso_speed: tag_u64(&obj, "ISO").map(|v| v as u32),
        focal_length: tag_str(&obj, "FocalLength"),
        flash: tag_str(&obj, "Flash"),
        white_balance: tag_str(&obj, "WhiteBalance"),
        exposure_mode: tag_str(&obj, "ExposureMode"),
        exposure_program: tag_str(&obj, "ExposureProgram"),
        metering_mode: tag_str(&obj, "MeteringMode"),
        lens_make: tag_str(&obj, "LensMake"),
        lens_model: tag_str(&obj, "LensModel"),
        gps_latitude: tag_f64(&obj, "GPSLatitude"),
        gps_longitude: tag_f64(&obj, "GPSLongitude"),
        gps_altitude: tag_f64(&obj, "GPSAltitude"),
        image_description: tag_str(&obj, "ImageDescription"),
        artist: tag_str(&obj, "Artist"),
        copyright: tag_str(&obj, "Copyright"),
        orientation: tag_u64(&obj, "Orientation").map(|v| v as u16),
    })
}

/// Write editable EXIF fields back to `path` using ExifTool.
///
/// ExifTool handles JPEG, HEIC/HEIF/AVIF, TIFF, PNG, and WebP natively.
/// `-overwrite_original` avoids leaving `_original` backup files.
pub fn write_metadata(path: &Path, update: &MetadataUpdate, resource_dir: &Path) -> Result<()> {
    let exiftool =
        find_exiftool(resource_dir).ok_or_else(|| anyhow!("ExifTool not found"))?;

    let tags = build_write_tags(update, is_video_format(path));
    crate::exiftool::write_tags(&exiftool, path, &tags)
}

/// Apply the same `update` to many files in a single ExifTool invocation.
///
/// One process writes every file sequentially (vs. one process per file fired
/// concurrently from the frontend, which on a NAS produces intermittent
/// `Error creating file: …_exiftool_tmp` failures when the SMB share is hit by
/// dozens of simultaneous `CreateFile` calls). Files are split into video and
/// non-video groups because capture-date tags differ between the two.
///
/// Returns the paths (as ExifTool reported them) that failed to update.
pub fn batch_write_metadata(
    paths: &[std::path::PathBuf],
    update: &MetadataUpdate,
    resource_dir: &Path,
) -> Result<Vec<String>> {
    let exiftool =
        find_exiftool(resource_dir).ok_or_else(|| anyhow!("ExifTool not found"))?;

    let (videos, images): (Vec<_>, Vec<_>) =
        paths.iter().cloned().partition(|p| is_video_format(p));

    let mut failed = Vec::new();
    if !images.is_empty() {
        let tags = build_write_tags(update, false);
        failed.extend(crate::exiftool::batch_write_tags(&exiftool, &images, &tags)?);
    }
    if !videos.is_empty() {
        let tags = build_write_tags(update, true);
        failed.extend(crate::exiftool::batch_write_tags(&exiftool, &videos, &tags)?);
    }
    Ok(failed)
}

/// Build the `-TAG=value` list for an `update`. `is_video` switches capture-date
/// tags between QuickTime atoms (video) and EXIF DateTimeOriginal/CreateDate.
fn build_write_tags(update: &MetadataUpdate, is_video: bool) -> Vec<(&'static str, String)> {
    let mut tags: Vec<(&'static str, String)> = Vec::new();

    if let Some(ref dt) = update.date_time_original {
        let exif_dt = iso_to_exif_date(dt);
        if is_video {
            // MOV/MP4 capture dates live in QuickTime atoms/Keys, not EXIF.
            // Keep common variants in sync so viewers agree on the capture time.
            for tag in [
                "QuickTime:CreateDate",
                "QuickTime:ModifyDate",
                "QuickTime:TrackCreateDate",
                "QuickTime:TrackModifyDate",
                "QuickTime:MediaCreateDate",
                "QuickTime:MediaModifyDate",
                "Keys:CreationDate",
            ] {
                tags.push((tag, exif_dt.clone()));
            }
        } else {
            tags.push(("DateTimeOriginal", exif_dt.clone()));
            // CreateDate is the EXIF tag used by many tools (including Apple) for
            // HEIC; keep both in sync so viewers agree on the capture time.
            tags.push(("CreateDate", exif_dt));
        }
    }

    if let Some(ref desc) = update.image_description {
        tags.push(("ImageDescription", desc.clone()));
        tags.push(("XMP:Description", desc.clone()));
    }

    if let Some(ref a) = update.artist {
        tags.push(("Artist", a.clone()));
        tags.push(("XMP:Creator", a.clone()));
    }

    if let Some(ref c) = update.copyright {
        tags.push(("Copyright", c.clone()));
        tags.push(("XMP:Rights", c.clone()));
    }

    if update.delete_device {
        // ExifTool's unqualified "-Make=" may delete only the preferred writable
        // location. Camera names can exist in multiple groups (EXIF IFD0, XMP,
        // QuickTime UserData/Keys for HEIC/MOV-like containers), and a later
        // unqualified read can still find one of the remaining copies.
        for tag in [
            "All:Make",
            "All:Model",
            "IFD0:Make",
            "IFD0:Model",
            "IFD1:Make",
            "IFD1:Model",
            "EXIF:Make",
            "EXIF:Model",
            "XMP:Make",
            "XMP:Model",
            "XMP-tiff:Make",
            "XMP-tiff:Model",
            "UserData:Make",
            "UserData:Model",
            "Keys:Make",
            "Keys:Model",
        ] {
            tags.push((tag, String::new()));
        }
    } else {
        if let Some(ref make) = update.make {
            tags.push(("Make", make.clone()));
        }
        if let Some(ref model) = update.model {
            tags.push(("Model", model.clone()));
        }
    }

    if update.delete_gps {
        // GPS coordinates can live in the EXIF GPS IFD, XMP, and (for HEIC/MOV
        // containers) QuickTime atoms. Clear every known location group so a
        // later read can't resurface a leftover copy.
        for tag in [
            "GPS:all",
            "XMP:GPSLatitude",
            "XMP:GPSLongitude",
            "XMP:GPSAltitude",
            "XMP:GPSAltitudeRef",
            "Keys:GPSCoordinates",
            "UserData:GPSCoordinates",
            "ItemList:GPSCoordinates",
            "QuickTime:GPSCoordinates",
        ] {
            tags.push((tag, String::new()));
        }
    } else {
        if let Some(lat) = update.gps_latitude {
            // ExifTool accepts signed decimal and sets Ref automatically.
            tags.push(("GPSLatitude", format!("{lat:.8}")));
            tags.push((
                "GPSLatitudeRef",
                if lat >= 0.0 { "N".into() } else { "S".into() },
            ));
        }

        if let Some(lon) = update.gps_longitude {
            tags.push(("GPSLongitude", format!("{lon:.8}")));
            tags.push((
                "GPSLongitudeRef",
                if lon >= 0.0 { "E".into() } else { "W".into() },
            ));
        }
    }

    tags
}
