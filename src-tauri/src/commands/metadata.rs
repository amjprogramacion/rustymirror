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

#[derive(Default)]
pub struct MetadataSaveState {
    page: std::sync::atomic::AtomicU64,
    session: std::sync::Mutex<SaveSession>,
}

#[derive(Default)]
struct SaveSession {
    page: u64,
    job: Option<crate::metadata::MetadataSave>,
}

impl MetadataSaveState {
    // A reloaded webview can no longer send finish_metadata_save. Wait for
    // the current file, close its daemon, and leave all recovery files intact.
    fn current(&self, evict: impl FnOnce(&[String])) -> std::sync::MutexGuard<'_, SaveSession> {
        let mut session = self.session.lock().unwrap();
        let page = self.page.load(Ordering::Acquire);
        if session.page != page {
            if let Some(job) = session.job.take() {
                evict(&job.paths());
            }
            session.page = page;
        }
        session
    }
}

pub fn metadata_page_started(app: &tauri::AppHandle) {
    let app = app.clone();
    app.state::<MetadataSaveState>().page.fetch_add(1, Ordering::AcqRel);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<MetadataSaveState>();
        drop(state.current(|paths| evict_cache_for(&app, paths)));
    });
}

#[test]
#[ignore = "requires ExifTool"]
fn reload_releases_interrupted_save_without_losing_backups() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("photo.jpg");
    image::RgbImage::new(8, 8).save(&path).unwrap();
    let original = std::fs::read(&path).unwrap();
    let path = path.to_str().unwrap();
    let new_job = |artist: &str| {
        let update = serde_json::from_value(serde_json::json!({"artist": artist})).unwrap();
        crate::metadata::MetadataSave::new(update, std::path::Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap()
    };
    let state = MetadataSaveState::default();
    let mut job = new_job("First");
    job.write(path).unwrap();
    state.current(|_| panic!()).job = Some(job);
    assert!(state.current(|_| panic!()).job.is_some());
    state.page.fetch_add(1, Ordering::AcqRel);
    let mut evicted = Vec::new();
    let mut session = state.current(|paths| evicted.extend_from_slice(paths));
    assert_eq!(evicted, [path]);
    assert!(session.job.is_none());
    session.job = Some(new_job("Second"));
    drop(session);
    let mut job = state.current(|_| panic!()).job.take().unwrap();
    job.write(path).unwrap();
    assert!(job.finish(false).is_empty());
    assert_eq!(std::fs::read(format!("{path}_original")).unwrap(), original);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[tauri::command]
pub async fn start_metadata_save(
    update: crate::types::MetadataUpdate,
    app: tauri::AppHandle,
) -> Result<String, AppError> {
    let resources = app.path().resource_dir()?;
    let page = app.state::<MetadataSaveState>().page.load(Ordering::Acquire);
    tokio::task::spawn_blocking(move || {
        let state = app.state::<MetadataSaveState>();
        let mut session = state.current(|paths| evict_cache_for(&app, paths));
        if session.page != page { return Err(AppError::Cancelled); }
        if session.job.is_some() {
            return Err(AppError::Internal { message: "Another save is in progress".into() });
        }
        let job = crate::metadata::MetadataSave::new(update, &resources)
            .map_err(|e| AppError::Metadata { path: String::new(), message: e.to_string() })?;
        let id = job.id.clone();
        session.job = Some(job);
        Ok(id)
    }).await?
}

#[tauri::command]
pub async fn write_metadata(
    id: String,
    path: String,
    app: tauri::AppHandle,
) -> Result<(), AppError> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<MetadataSaveState>();
        let mut session = state.current(|paths| evict_cache_for(&app, paths));
        let job = session.job.as_mut().filter(|j| j.id == id).ok_or(AppError::Cancelled)?;
        job.write(&path).map_err(|e| AppError::Metadata { path, message: e.to_string() })
    }).await?
}

#[tauri::command]
pub async fn finish_metadata_save(
    id: String,
    revert: bool,
    app: tauri::AppHandle,
) -> Result<Vec<String>, AppError> {
    tokio::task::spawn_blocking(move || {
        let state = app.state::<MetadataSaveState>();
        let mut session = state.current(|paths| evict_cache_for(&app, paths));
        if session.job.as_ref().map(|j| &j.id) != Some(&id) { return Err(AppError::Cancelled); }
        let job = session.job.take().unwrap();
        let paths = job.paths();
        let errors = job.finish(revert);
        evict_cache_for(&app, &paths);
        Ok(errors)
    }).await?
}
