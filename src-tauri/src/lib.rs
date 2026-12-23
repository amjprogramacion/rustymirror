mod cache;
mod commands;
mod exiftool;
mod hasher;
mod heic;
mod metadata;
mod organizer;
mod scanner;
mod types;

use commands::{FileListCache, MetaScanState, OrganizerState, ScanState};
use std::sync::{Arc, Mutex};
use std::sync::atomic::AtomicBool;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(debug_assertions)]
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("rustymirror=debug"))
        )
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::CLOSE)
        .with_target(false)
        .init();

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_store::Builder::default().build())
        .manage(ScanState(Mutex::new(Arc::new(AtomicBool::new(false)))))
        .manage(MetaScanState(Mutex::new(Arc::new(AtomicBool::new(false)))))
        .manage(OrganizerState(Mutex::new(Arc::new(AtomicBool::new(false)))))
        .manage(commands::MetadataSaveState::default())
        .on_page_load(|webview, payload| {
            use tauri::Manager;
            if webview.label() == "main" && matches!(payload.event(), tauri::webview::PageLoadEvent::Started) {
                commands::metadata_page_started(webview.app_handle());
            }
        })
        .manage(FileListCache(Mutex::new(None)))
        .invoke_handler(tauri::generate_handler![
            commands::scan_directories,
            commands::apply_retention_rule_cmd,
            commands::stop_scan,
            commands::delete_files,
            commands::log_message,
            commands::get_thumbnail,
            commands::open_file,
            commands::open_folder,
            commands::get_full_image,
            commands::directory_fingerprint,
            commands::get_cache_size,
            commands::clear_cache,
            commands::flush_cache,
            commands::get_thumb_cache_size,
            commands::clear_thumb_cache,
            commands::is_network_path,
            commands::is_debug_build,
            commands::read_metadata,
            commands::write_metadata,
            commands::start_metadata_save,
            commands::finish_metadata_save,
            commands::scan_for_metadata,
            commands::stop_meta_scan,
            commands::preview_organize,
            commands::preview_rewrite_date,
            commands::execute_organize,
            commands::execute_metadata_rewrite,
            commands::stop_organize,
            commands::count_media_files,
            commands::check_paths_exist,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
