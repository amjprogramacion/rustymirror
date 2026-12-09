use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{Emitter, Manager, State};

use super::{AppError, MetaScanResult, MetaScanState, evict_cache_for, to_pathbuf_vec, extract_tag_string, extract_tag_f64};
use crate::types::{FailedFile, MetaScanProgress};

/// Scans directories and returns all images with basic file metadata.
/// Used by the metadata editor mode.
///
/// One ExifTool daemon reads tags from the original files in batches.
#[tauri::command]
pub async fn scan_for_metadata(
    paths: Vec<String>,
    app: tauri::AppHandle,
    meta_scan_state: State<'_, MetaScanState>,
) -> Result<MetaScanResult, AppError> {
    let stop = Arc::new(AtomicBool::new(false));
    *meta_scan_state.0.lock().unwrap() = stop.clone();
    let resource_dir = app.path().resource_dir().ok();
    let app_handle = app.clone();

    tokio::task::spawn_blocking(move || {
        let directories = to_pathbuf_vec(&paths);
        let all_images = crate::scanner::collect_media(&directories);
        let total = all_images.len();
        let _ = app_handle.emit("meta_scan_progress", MetaScanProgress { total, processed: 0 });

        // GPS and dimension tags use # for raw numeric output.
        const SCAN_TAGS: &[&str] = &[
            "-EXIF:DateTimeOriginal",
            "-QuickTime:CreateDate",
            "-Keys:CreationDate",
            "-Make",
            "-Model",
            "-GPSLatitude#",
            "-GPSLongitude#",
            "-ImageWidth#",
            "-ImageHeight#",
            "-ExifImageWidth#",
            "-ExifImageHeight#",
            "-QuickTime:Rotation#",
        ];

        // Start a single long-lived ExifTool daemon for the whole scan.
        // Falls back to empty meta_maps if ExifTool is unavailable.
        let exiftool_path = resource_dir.as_deref().and_then(crate::exiftool::find_exiftool);
        let mut daemon = exiftool_path.as_deref().and_then(|et| {
            crate::exiftool::ExifToolDaemon::start(et)
                .map_err(|e| tracing::warn!("exiftool daemon start failed: {e}"))
                .ok()
        });

        const CHUNK: usize = 50;
        let mut entries: Vec<crate::types::ImageEntry> = Vec::with_capacity(total);
        let mut failed_files: Vec<FailedFile> = Vec::new();
        let mut processed: usize = 0;

        // ── Phase 1: exiftool daemon queries + per-file entry building ────────
        'outer: for chunk in all_images.chunks(CHUNK) {
            if stop.load(Ordering::Relaxed) { break; }

            // ExifTool returns SourceFile with forward slashes on Windows; normalise
            // both sides to forward slashes for the lookup.
            let meta_map: std::collections::HashMap<String, serde_json::Value> =
                match daemon.as_mut().map(|d| d.batch_query(chunk, SCAN_TAGS)) {
                    Some(Ok(results)) => results
                        .into_iter()
                        .filter_map(|obj| {
                            let src = obj
                                .get("SourceFile")
                                .and_then(|v| v.as_str())
                                .map(|s| s.replace('\\', "/"))?;
                            Some((src, obj))
                        })
                        .collect(),
                    Some(Err(e)) => {
                        tracing::warn!("exiftool daemon query failed: {e}");
                        std::collections::HashMap::new()
                    }
                    None => std::collections::HashMap::new(),
                };

            for p in chunk {
                if stop.load(Ordering::Relaxed) { break 'outer; }

                let path_str = p.to_string_lossy().to_string();
                let fs_meta = match std::fs::metadata(p) {
                    Ok(m) => m,
                    Err(e) => {
                        failed_files.push(FailedFile {
                            path: path_str,
                            kind: crate::types::FailedFileKind::from_io(&e),
                        });
                        processed += 1;
                        let _ = app_handle.emit("meta_scan_progress", MetaScanProgress { total, processed });
                        continue;
                    }
                };

                let size_bytes = fs_meta.len();
                let modified = fs_meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .and_then(|d| {
                        chrono::DateTime::<chrono::Utc>::from_timestamp(d.as_secs() as i64, 0)
                    })
                    .map(|dt| dt.to_rfc3339())
                    .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string());

                let lookup_key = path_str.replace('\\', "/");
                let obj = meta_map.get(&lookup_key);

                let (width, height, date_taken) = crate::metadata::capture_info(
                    p, obj, resource_dir.as_deref(), Some(&stop),
                );
                if crate::scanner::walk::is_heic(p) && width == 0 && date_taken.is_none() {
                    failed_files.push(FailedFile {
                        path: path_str.clone(),
                        kind: crate::types::FailedFileKind::CorruptedFile,
                    });
                }

                let make = extract_tag_string(obj, "Make");
                let model = extract_tag_string(obj, "Model");
                let device = match (make, model) {
                    (Some(mk), Some(md)) => Some(format!("{mk} {md}")),
                    (Some(mk), None) => Some(mk),
                    (None, Some(md)) => Some(md),
                    _ => None,
                };

                entries.push(crate::types::ImageEntry {
                    path: path_str,
                    size_bytes,
                    width,
                    height,
                    modified,
                    is_original: false,
                    date_taken,
                    gps_latitude: extract_tag_f64(obj, "GPSLatitude"),
                    gps_longitude: extract_tag_f64(obj, "GPSLongitude"),
                    blur_score: None,
                    device,
                });
                processed += 1;
                let _ = app_handle.emit("meta_scan_progress", MetaScanProgress { total, processed });
            }
        }

        drop(daemon); // sends -stay_open False, waits for exiftool to exit

        if stop.load(Ordering::Relaxed) {
            return Err(AppError::Scan { message: "scan stopped".into() });
        }

        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(MetaScanResult { images: entries, failed_files })
    })
    .await?
}

/// Reads all EXIF and file metadata for a single image.
#[tauri::command]
pub async fn read_metadata(
    path: String,
    app: tauri::AppHandle,
) -> Result<crate::types::ImageMetadata, AppError> {
    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|e| AppError::Metadata { path: path.clone(), message: e.to_string() })?;
    let path_clone = path.clone();
    tokio::task::spawn_blocking(move || {
        crate::metadata::read_metadata(
            std::path::Path::new(&path_clone),
            &resource_dir,
        )
        .map_err(|e| AppError::Metadata { path: path_clone.clone(), message: e.to_string() })
    })
    .await?
}

/// Writes editable EXIF fields back to an image file and invalidates the
/// SQLite cache entry so the next scan re-reads the updated metadata.
#[tauri::command]
pub async fn write_metadata(
    path: String,
    update: crate::types::MetadataUpdate,
    app: tauri::AppHandle,
) -> Result<(), AppError> {
    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|e| AppError::Metadata { path: path.clone(), message: e.to_string() })?;
    let path_clone = path.clone();
    tokio::task::spawn_blocking(move || {
        crate::metadata::write_metadata(
            std::path::Path::new(&path_clone),
            &update,
            &resource_dir,
        )
        .map_err(|e| AppError::Metadata { path: path_clone.clone(), message: e.to_string() })
    })
    .await??;

    // Invalidate the SQLite cache entry so the next scan picks up the new date
    evict_cache_for(&app, &[path]);

    Ok(())
}

/// Writes the same metadata `update` to many files in a single ExifTool
/// invocation. Returns the paths that failed to update (empty = all written).
///
/// Used by the batch/multi-edit panel. Doing all files in one process avoids the
/// concurrent-`CreateFile` storm that made writes fail intermittently on NAS
/// shares when each file spawned its own exiftool process.
#[tauri::command]
pub async fn batch_write_metadata(
    paths: Vec<String>,
    update: crate::types::MetadataUpdate,
    app: tauri::AppHandle,
) -> Result<Vec<String>, AppError> {
    let resource_dir = app
        .path()
        .resource_dir()
        .map_err(|e| AppError::Metadata { path: String::new(), message: e.to_string() })?;
    let paths_clone = paths.clone();
    let failed = tokio::task::spawn_blocking(move || {
        let pbs = to_pathbuf_vec(&paths_clone);
        crate::metadata::batch_write_metadata(&pbs, &update, &resource_dir)
            .map_err(|e| AppError::Metadata { path: String::new(), message: e.to_string() })
    })
    .await??;

    // Invalidate the SQLite cache for every written path so the next scan
    // re-reads the updated metadata.
    evict_cache_for(&app, &paths);

    Ok(failed)
}
