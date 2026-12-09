use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, RwLock};
use std::time::UNIX_EPOCH;

use anyhow::{ensure, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum JpegSize {
    Preview,
    Full,
}

const FULL_CACHE_LIMIT: u64 = 256 * 1024 * 1024;
// Both sizes for a source take the same lock. Fixed stripes bound lock memory
// even when a scan visits hundreds of thousands of distinct files.
static LOCKS: [Mutex<()>; 256] = [const { Mutex::new(()) }; 256];
static FULL_CACHE_WRITE: Mutex<()> = Mutex::new(());
static CACHE_ACCESS: RwLock<()> = RwLock::new(());

pub(crate) fn clear(dir: &Path) -> io::Result<()> {
    let _guard = CACHE_ACCESS.write().unwrap();
    match fs::remove_dir_all(dir) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn source_key(path: &Path) -> io::Result<blake3::Hash> {
    let meta = fs::metadata(path)?;
    let modified = match meta.modified()?.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_nanos() as i128,
        Err(before_epoch) => -(before_epoch.duration().as_nanos() as i128),
    };
    let mut hash = blake3::Hasher::new();
    for component in path.components() {
        hash.update(component.as_os_str().as_encoded_bytes());
        hash.update(&[0]);
    }
    hash.update(&meta.len().to_le_bytes());
    hash.update(&modified.to_le_bytes());
    Ok(hash.finalize())
}

fn cache_file(dir: &Path, key: &blake3::Hash, size: JpegSize) -> PathBuf {
    let name = format!("heic-v1-{}.jpg", key.to_hex());
    match size {
        JpegSize::Preview => dir.join(name),
        JpegSize::Full => dir.join("full").join(name),
    }
}

pub(crate) fn evict(dir: &Path, path: &Path) {
    if let Ok(key) = source_key(path) {
        let _guard = LOCKS[key.as_bytes()[0] as usize].lock().unwrap();
        for size in [JpegSize::Preview, JpegSize::Full] {
            let _ = fs::remove_file(cache_file(dir, &key, size));
        }
    }
}

fn read_jpeg(path: &Path) -> Result<Vec<u8>> {
    let bytes = fs::read(path)?;
    ensure!(
        bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]),
        "Incomplete JPEG at {}",
        path.display()
    );
    Ok(bytes)
}

// Only completed full-size files live in this directory. Remove the oldest
// writes first. Previews survive eviction so browsing never needs full-size I/O.
fn trim_full_cache(dir: &Path, limit: u64) -> io::Result<()> {
    let mut files = Vec::new();
    let mut total = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !meta.is_file() {
            continue;
        }
        total += meta.len();
        files.push((meta.modified()?, meta.len(), entry.path()));
    }
    files.sort_unstable();
    for (_, bytes, path) in files {
        if total <= limit {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total -= bytes;
        }
    }
    Ok(())
}

pub(super) fn load_or_convert(
    source: &Path,
    cache_dir: Option<&Path>,
    size: JpegSize,
    convert: impl FnOnce(Option<&Path>, Option<&Path>) -> Result<()>,
) -> Result<Vec<u8>> {
    let _access = CACHE_ACCESS.read().unwrap();
    let key = source_key(source)?;
    let _guard = LOCKS[key.as_bytes()[0] as usize].lock().unwrap();
    let cached = cache_dir.map(|dir| cache_file(dir, &key, size));
    if let Some(bytes) = cached.as_deref().and_then(|path| read_jpeg(path).ok()) {
        return Ok(bytes);
    }

    // Stage on the cache volume for atomic renames. A read-only/unavailable
    // cache still permits viewing and scanning using an isolated system tempdir.
    let stage = match cache_dir {
        Some(dir) => fs::create_dir_all(dir)
            .and_then(|_| tempfile::tempdir_in(dir))
            .or_else(|_| tempfile::tempdir())?,
        None => tempfile::tempdir()?,
    };
    let preview = stage.path().join("preview.jpg");
    let full = stage.path().join("full.jpg");
    let cached_preview = cache_dir.map(|dir| cache_file(dir, &key, JpegSize::Preview));
    let need_preview =
        size == JpegSize::Preview || cached_preview.as_ref().is_some_and(|p| !p.is_file());
    tracing::debug!(path = %source.display(), ?size, "converting HEIC");
    convert(
        need_preview.then_some(preview.as_path()),
        (size == JpegSize::Full).then_some(full.as_path()),
    )?;
    let result = read_jpeg(if size == JpegSize::Full {
        &full
    } else {
        &preview
    })?;
    ensure!(
        source_key(source)? == key,
        "Image changed during conversion"
    );

    if let Some(dir) = cache_dir {
        if need_preview {
            if let Err(e) = fs::rename(&preview, cache_file(dir, &key, JpegSize::Preview)) {
                tracing::debug!(%e, "could not cache preview");
            }
        }
        if size == JpegSize::Full && result.len() as u64 <= FULL_CACHE_LIMIT {
            let _writer = FULL_CACHE_WRITE.lock().unwrap();
            let full_dir = dir.join("full");
            let save = || -> io::Result<()> {
                fs::create_dir_all(&full_dir)?;
                fs::rename(&full, cache_file(dir, &key, JpegSize::Full))?;
                trim_full_cache(&full_dir, FULL_CACHE_LIMIT)
            };
            if let Err(e) = save() {
                tracing::debug!(%e, "could not cache full image");
            }
        }
    }
    Ok(result)
}
