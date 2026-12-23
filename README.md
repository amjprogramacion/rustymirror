# RustyMirror 🔍

RustyMirror is a desktop app for finding duplicate photos, editing photo and video metadata, and organizing a media library by date. It uses Rust and Tauri 2 for file operations and Vue 3, Pinia, and Vite for the interface.

**Version 1.6.1** · Windows x64 and macOS on Apple silicon. [Download RustyMirror from GitHub Releases](https://github.com/amjprogramacion/rustymirror/releases/latest).

## Using RustyMirror

Choose a tool in the sidebar, add one or more folders, and press **Scan**. Each tool keeps its own history so you can reopen recent scans. In **Settings → General**, you can change how many scans to keep and how many thumbnails to load at once.

### Duplicate finder

The finder groups images by exact file content (BLAKE3), visual similarity (64-bit perceptual hashes), or a shared `YYYYMMDD_HHMMSS` timestamp in the filename. The similarity slider runs from 75% to 100% and defaults to 90%. At 100%, only byte-identical files are grouped. Visual matches score up to 99%, even when two images share a perceptual hash. Fast mode uses embedded EXIF thumbnails when available. Cross-date similarity can also compare images from different timestamp groups.

Choose which image to keep by resolution, sharpness, age, or filename pattern. Use the arrow keys to browse a group, **Space** to toggle selection, and **Enter** to compare images in the lightbox. Mark a group as reviewed to hide it on subsequent scans. **Select copies** skips originals and reviewed groups.

Review the selection before confirming deletion. Local files go to the system trash. On Windows, RustyMirror **permanently deletes files on network shares and mapped network drives**. The confirmation dialog identifies network files in a mixed selection. The authors take no responsibility for accidental data loss.

### Metadata editor

Browse photos and videos by filename, date, location, saved location, or device. Open a file to inspect its camera and exposure details, or use **Multi-select → Edit EXIF** to change several files together. Editable fields include capture time, device, GPS coordinates, description, artist, and copyright. You can copy coordinates between files or save a named location for reuse. Place-name lookup sends coordinates to OpenStreetMap’s Nominatim service.

Drag from an empty space in the grid to select the cards the rectangle touches. Hold **Ctrl** (⌘ on macOS) to add to your selection. After a metadata edit, files that fall outside the active filters are deselected.

The cards, date sort, and date filters use the capture date when available, then the file’s modification date. **Without date** shows files for which both dates are missing or unusable. Turning it on clears and disables both date inputs. Turning it off restores the range you had selected.

### File organizer

Rename files in place or move them into an output folder using filename and folder templates. The default filename template is `{type}_{date}_{time}_{4crypto_uid}`. It adds four random alphanumeric characters, as in `IMG_20240216_142053_AB3X.jpg`. The default folder template is `{year}/{device}/{month_dir}`.

Drag the date sources into your preferred order. By default, the organizer checks embedded metadata, then a recognizable date in the filename, then the file modification time. A configurable fallback year handles files with no usable source. Preview the proposed names and paths before confirming a rename or move. **Preview rewrite date** lets you review changes to embedded date tags as a separate operation.

## Formats and caching

The duplicate finder scans JPEG, PNG, WebP, BMP, GIF, TIFF, HEIC, HEIF, and AVIF images. The metadata editor and organizer also scan MP4, MOV, AVI, MPG, MPEG, and MKV videos.

The finder stores hashes in SQLite so repeat scans can reuse work for unchanged files. A BK-tree finds candidates for perceptual-hash comparison. Thumbnails are cached as files on disk. For HEIC, HEIF, and AVIF, the scanner and thumbnail generator share JPEG previews. The lightbox can reuse full-resolution conversions from a separate 256 MiB cache. **Settings** includes controls to clear the hash and image caches.

## Development

Use Node.js 22 and npm to match the release workflow, stable Rust, and the system dependencies for your platform. [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/).

Release packages include ExifTool. For a source checkout, make `exiftool` available on your `PATH` or install it under `src-tauri/resources/`. On Windows, keep `exiftool_files/` beside `exiftool.exe`. The repository includes ImageMagick for Windows HEIC conversion. macOS uses the system `sips` utility, and Linux source builds use ImageMagick. [ExifTool downloads](https://exiftool.org/).

Run these commands from the repository root to start the desktop app.

```bash
npm ci
npm run tauri -- dev
```

| Command | Result |
| --- | --- |
| `npm run build` | Build the frontend into `dist/`. |
| `npm run tauri -- build --no-bundle` | Compile the desktop executable in release mode. |
| `npm run tauri -- build` | Build the desktop app and package it for the host platform. Native bundles go under `src-tauri/target/release/bundle/` by default. |

### Project layout

| Path | Contents |
| --- | --- |
| [src/components/](src/components/) | Tool views, sidebars, metadata panels, map, and lightbox. |
| [src/store/](src/store/) | Pinia stores for scans, histories, selection, and thumbnails. |
| [src-tauri/src/scanner/](src-tauri/src/scanner/) | Image indexing, duplicate grouping, and similarity search. |
| [src-tauri/src/commands/](src-tauri/src/commands/) | Tauri commands for scanning, file operations, previews, and caching. |
| [metadata.rs](src-tauri/src/metadata.rs) and [exiftool.rs](src-tauri/src/exiftool.rs) | Metadata tags and ExifTool integration. |
| [organizer.rs](src-tauri/src/organizer.rs) | Date extraction, naming templates, and file organization. |
| [heic.rs](src-tauri/src/heic.rs) and [heic/cache.rs](src-tauri/src/heic/cache.rs) | Image conversion and the shared JPEG cache. |

### Versions and updates

The version in `package.json` is the source of truth. Run `npm run sync-version` after changing it to synchronize the Tauri and Cargo manifests, lockfiles, and frontend version. The development and build scripts also run this step automatically. [Version sync script](scripts/sync-version.js).

Pushing a tag such as `v1.6.1` triggers the release workflow for Windows x64 and macOS on Apple silicon. It builds the installers and signs the updater artifacts. Installed builds can check for updates from **Settings → General** and display release notes for the versions between the installed and available releases. [Release workflow](.github/workflows/release.yml).

## About the project

RustyMirror started as a vibecoding project built through conversation with Claude. The author directed the features, tested the app, and shared logs to guide the implementation. [MIT license](LICENSE).
