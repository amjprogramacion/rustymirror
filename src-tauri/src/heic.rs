//! HEIC support: metadata extraction and JPEG conversion via magick.

mod cache;
pub(crate) use cache::{clear, evict, JpegSize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use anyhow::{Context, Result};

// ── Cached magick path ────────────────────────────────────────────────────────
static MAGICK_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn magick_path(resource_dir: Option<&Path>) -> Option<&'static PathBuf> {
    MAGICK_PATH.get_or_init(|| find_magick(resource_dir)).as_ref()
}

fn find_magick(_resource_dir: Option<&Path>) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(res) = _resource_dir {
            // Dev mode: resource_dir == src-tauri/, magick.exe is in resources/ subdir
            candidates.push(res.join("resources").join("magick.exe"));
            // Direct fallback
            candidates.push(res.join("magick.exe"));
            // Walk up two levels (target/debug/ → src-tauri/resources/)
            if let Some(src_tauri) = res.parent().and_then(|p| p.parent()) {
                candidates.push(src_tauri.join("resources").join("magick.exe"));
            }
        }
        // Relative CWD fallback (project root as CWD)
        candidates.push(PathBuf::from("src-tauri").join("resources").join("magick.exe"));
        // Fallback: look next to the current executable (works in dev and release)
        if let Ok(exe) = std::env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                candidates.push(exe_dir.join("resources").join("magick.exe"));
                candidates.push(exe_dir.join("magick.exe"));
            }
        }

        for candidate in &candidates {
            tracing::debug!("checking magick at: {}", candidate.display());
            if candidate.exists() {
                tracing::debug!("magick found: {}", candidate.display());
                return Some(candidate.clone());
            }
        }
        if which_exists("magick") {
            tracing::debug!("magick found in PATH");
            return Some(PathBuf::from("magick"));
        }
        tracing::warn!(checked = ?candidates, "magick NOT found");
        None
    }
    #[cfg(target_os = "macos")]
    { Some(PathBuf::from("sips")) }
    #[cfg(target_os = "linux")]
    {
        if which_exists("convert") { return Some(PathBuf::from("convert")); }
        if which_exists("magick")  { return Some(PathBuf::from("magick"));  }
        None
    }
}

#[cfg(not(target_os = "macos"))]
fn which_exists(cmd: &str) -> bool {
    std::process::Command::new(cmd).arg("--version").output().is_ok()
}

fn stop_requested(stop: Option<&AtomicBool>) -> bool {
    stop.map(|s| s.load(Ordering::Relaxed)).unwrap_or(false)
}

/// Waits for `child` to exit, killing it if it exceeds `timeout` or if `stop`
/// is set. Returns an error on timeout or stop so callers treat it as a failure.
fn wait_timeout(
    mut child: std::process::Child,
    timeout: std::time::Duration,
    stop: Option<&AtomicBool>,
) -> Result<std::process::ExitStatus> {
    let start = std::time::Instant::now();
    loop {
        match child.try_wait()? {
            Some(status) => return Ok(status),
            None if stop_requested(stop) => {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("HEIC conversion aborted");
            }
            None if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("HEIC converter timed out after {:?}", timeout);
            }
            None => std::thread::sleep(std::time::Duration::from_millis(100)),
        }
    }
}

const IDENTIFY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Runs a command capturing stdout, killing it if it exceeds `timeout` or if
/// `stop` is set. A background thread drains stdout so a full pipe buffer can
/// never deadlock the polling loop. Returns the captured stdout on a clean exit.
fn output_with_timeout(
    mut cmd: std::process::Command,
    timeout: std::time::Duration,
    stop: Option<&AtomicBool>,
) -> Option<String> {
    use std::process::Stdio;
    use std::io::Read;

    cmd.stdout(Stdio::piped()).stderr(Stdio::null()).stdin(Stdio::null());
    let mut child = cmd.spawn().ok()?;

    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        let _ = stdout.read_to_string(&mut buf);
        buf
    });

    let start = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if stop_requested(stop) || start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return None;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(_) => {
                let _ = reader.join();
                return None;
            }
        }
    };

    let out = reader.join().ok()?;
    if status.success() { Some(out) } else { None }
}

/// Read the primary image dimensions without exporting a JPEG.
pub fn heic_header(path: &Path, resource_dir: Option<&Path>, stop: Option<&AtomicBool>) -> (u32, u32, Option<String>) {
    let Some(cmd) = magick_path(resource_dir) else { return (0, 0, None) };
    #[cfg(target_os = "macos")]
    {
        let mut c = std::process::Command::new(cmd);
        c.args(["-g", "pixelWidth", "-g", "pixelHeight"]).arg(path);
        let out = output_with_timeout(c, IDENTIFY_TIMEOUT, stop).unwrap_or_default();
        let value = |field: &str| out.lines().filter_map(|line| line.trim().strip_prefix(field))
            .find_map(|v| v.trim().parse().ok()).unwrap_or(0);
        (value("pixelWidth:"), value("pixelHeight:"), None)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut c = if cmd == Path::new("convert") {
            std::process::Command::new("identify")
        } else {
            let mut c = std::process::Command::new(cmd);
            c.arg("identify");
            c
        };
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x08000000);
        }
        c.args(["-ping", "-format", "%wx%h|%[EXIF:DateTimeOriginal]"]).arg(primary_image(path));
        let out = output_with_timeout(c, IDENTIFY_TIMEOUT, stop).unwrap_or_default();
        let (size, date) = out.trim().split_once('|').unwrap_or_default();
        let (w, h) = size.split_once('x').and_then(|(w,h)| Some((w.parse().ok()?, h.parse().ok()?)))
            .unwrap_or_default();
        let date = (!date.is_empty()).then(|| crate::metadata::exif_date_to_iso(date.to_owned()));
        (w, h, date)
    }
}

#[cfg(not(target_os = "macos"))]
fn primary_image(path: &Path) -> std::ffi::OsString {
    let mut name = path.as_os_str().to_owned();
    name.push("[0]");
    name
}

const CONVERT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

pub(crate) fn jpeg_bytes(
    path: &Path, resource_dir: Option<&Path>, cache_dir: Option<&Path>,
    size: JpegSize, stop: Option<&AtomicBool>,
) -> Result<Vec<u8>> {
    cache::load_or_convert(path, cache_dir, size, |preview, full| {
        anyhow::ensure!(!stop_requested(stop), "HEIC conversion aborted");
        let cmd = magick_path(resource_dir).context("no HEIC converter")?;
        convert_jpegs(cmd, path, preview, full, stop)?;
        if let Some(full) = full {
            // Preserve the viewer's 8-bit RGB output and orientation. Do the
            // normalization once before publication, including for HDR sources.
            let rgb = image::open(full)?.into_rgb8();
            rgb.save(full)?;
        }
        Ok(())
    })
}

fn convert_jpegs(cmd: &Path, input: &Path, preview: Option<&Path>, full: Option<&Path>, stop: Option<&AtomicBool>) -> Result<()> {
    let run = |mut command: std::process::Command| -> Result<()> {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let status = wait_timeout(command.spawn().context("could not start HEIC converter")?, CONVERT_TIMEOUT, stop)?;
        anyhow::ensure!(status.success(), "HEIC converter exited with {status}");
        Ok(())
    };
    #[cfg(not(target_os = "macos"))]
    {
        let mut c = std::process::Command::new(cmd);
        c.arg(primary_image(input));
        if let Some(full) = full {
            if preview.is_some() { c.arg("-write"); }
            c.arg(full);
        }
        if let Some(preview) = preview { c.args(["-resize", "512x512>"]).arg(preview); }
        run(c)
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(full) = full {
            let mut c = std::process::Command::new(cmd);
            c.args(["-s", "format", "jpeg"]).arg(input).arg("--out").arg(full);
            run(c)?;
        }
        if let Some(preview) = preview {
            let mut c = std::process::Command::new(cmd);
            c.args(["-s", "format", "jpeg", "--resampleHeightWidthMax", "512"])
                .arg(full.unwrap_or(input)).arg("--out").arg(preview);
            run(c)?;
        }
        Ok(())
    }
}

