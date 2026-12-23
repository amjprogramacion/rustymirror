use super::{build_write_tags, find_exiftool, is_video_format, MetadataUpdate};
use crate::exiftool::ExifToolDaemon;
use anyhow::{anyhow, ensure, Result};
use std::{fs, path::Path, time::SystemTime};

#[derive(PartialEq)]
struct Stamp(u64, SystemTime);

fn stamp(path: &str) -> Result<Stamp> {
    let m = fs::symlink_metadata(path)?;
    ensure!(m.is_file(), "Not a regular file: {path}");
    Ok(Stamp(m.len(), m.modified()?))
}

struct Saved {
    path: String,
    backup: String,
    original: Stamp,
    edited: Stamp,
}

pub struct MetadataSave {
    pub id: String,
    daemon: ExifToolDaemon,
    update: MetadataUpdate,
    saved: Vec<Saved>,
}

impl MetadataSave {
    pub fn new(update: MetadataUpdate, resources: &Path) -> Result<Self> {
        let exe = find_exiftool(resources).ok_or_else(|| anyhow!("ExifTool not found"))?;
        Ok(Self {
            id: format!("{:032x}", rand::random::<u128>()),
            daemon: ExifToolDaemon::start(&exe)?,
            update,
            saved: Vec::new(),
        })
    }

    pub fn write(&mut self, path: &str) -> Result<()> {
        let tags = build_write_tags(&self.update, is_video_format(Path::new(path)));
        if tags.is_empty() {
            return Ok(());
        }
        let original = stamp(path)?;
        let mut backup = format!("{path}_original");
        // ExifTool won't create a fresh backup if an older _original exists.
        // In that case preserve the current version separately for this undo.
        let separate = match fs::symlink_metadata(&backup) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
            Ok(_) => true,
        };
        if separate {
            let source = Path::new(path);
            let copy = tempfile::Builder::new()
                .prefix(".rustymirror-")
                .suffix(".bak")
                .tempfile_in(source.parent().ok_or_else(|| anyhow!("Invalid path"))?)?;
            ensure!(fs::copy(source, copy.path())? == original.0, "Incomplete backup");
            copy.as_file().set_modified(original.1)?;
            ensure!(stamp(path)? == original, "File changed during backup: {path}");
            let (_, name) = copy.keep()?;
            backup = name.to_string_lossy().into_owned();
        }
        if let Err(error) = self.daemon.write_one(path, &tags, separate) {
            if separate && stamp(path).is_ok_and(|s| s == original) {
                let _ = fs::remove_file(&backup);
            }
            return Err(error);
        }
        ensure!(
            stamp(&backup)? == original,
            "Could not verify backup: {backup}"
        );
        self.saved.push(Saved {
            path: path.into(),
            edited: stamp(path)?,
            backup,
            original,
        });
        Ok(())
    }

    pub fn paths(&self) -> Vec<String> {
        self.saved.iter().map(|s| s.path.clone()).collect()
    }

    pub fn finish(self, revert: bool) -> Vec<String> {
        let mut errors = Vec::new();
        for file in self.saved {
            let result = (|| -> Result<()> {
                ensure!(stamp(&file.backup)? == file.original, "Backup changed");
                ensure!(stamp(&file.path)? == file.edited, "Edited file changed");
                if revert {
                    fs::rename(&file.backup, &file.path)?;
                } else {
                    fs::remove_file(&file.backup)?;
                }
                Ok(())
            })();
            if let Err(e) = result {
                errors.push(format!("{}: {e}", file.backup));
            }
        }
        errors
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires ExifTool"]
    fn protect_unrelated_backups_and_external_edits() {
        let resources = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.jpg");
        let backup = dir.path().join("photo.jpg_original");
        image::RgbImage::new(8, 8).save(&path).unwrap();
        let original = fs::read(&path).unwrap();
        fs::write(&backup, b"existing").unwrap();
        let update = serde_json::from_value(serde_json::json!({"artist":"Test"})).unwrap();
        let mut job = MetadataSave::new(update, resources).unwrap();
        job.write(path.to_str().unwrap()).unwrap();
        assert_ne!(fs::read(&path).unwrap(), original);
        assert!(job.finish(true).is_empty());
        assert_eq!(fs::read(&backup).unwrap(), b"existing");
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        fs::remove_file(&backup).unwrap();
        let update = serde_json::from_value(serde_json::json!({"artist":"Test"})).unwrap();
        let mut job = MetadataSave::new(update, resources).unwrap();
        job.write(path.to_str().unwrap()).unwrap();
        fs::write(&path, b"external edit").unwrap();
        assert_eq!(job.finish(true).len(), 1);
        assert_eq!(fs::read(&path).unwrap(), b"external edit");
        assert_eq!(fs::read(&backup).unwrap(), original);
    }

    #[test]
    #[ignore = "requires ExifTool"]
    fn stop_after_two_files() {
        let resources = Path::new(env!("CARGO_MANIFEST_DIR"));
        for revert in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let paths = ["first.jpg", "second.jpg", "third.jpg"].map(|name| dir.path().join(name));
            for path in &paths {
                image::RgbImage::new(8, 8).save(path).unwrap();
            }
            let original = fs::read(&paths[0]).unwrap();
            let update = serde_json::from_value(serde_json::json!({"artist":"Test"})).unwrap();
            let mut job = MetadataSave::new(update, resources).unwrap();
            for path in &paths[..2] {
                job.write(path.to_str().unwrap()).unwrap();
                assert_ne!(fs::read(path).unwrap(), original);
            }
            assert!(job.finish(revert).is_empty());
            for (i, path) in paths.iter().enumerate() {
                assert_eq!(fs::read(path).unwrap() == original, revert || i == 2);
            }
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
        }
    }
}
