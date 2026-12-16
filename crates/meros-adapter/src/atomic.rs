//! Reusable atomic file-write helpers for a future L2 state directory.
//!
//! These helpers are consumer-side utilities, not a Meros Core API, a CSR
//! encoding change or a write-ahead log (WAL). They provide temp-file +
//! `sync_all` + rename + directory-sync discipline plus an optional single
//! previous-file `.bak` copy. M2 does not persist the projection store; the
//! helpers are retained for later persistence work.

use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::error::{AdapterError, Result, codes};

fn map_io(context: impl Into<String>, error: std::io::Error) -> AdapterError {
    AdapterError::contract(
        codes::STATE_IO_ERROR,
        format!("{}: {error}", context.into()),
    )
}

fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// Sibling temp path used for atomic replacement (`<path>.tmp`).
pub fn temp_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".tmp");
    PathBuf::from(name)
}

/// Sibling backup path used by [`write_atomic_with_backup`] (`<path>.bak`).
pub fn backup_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".bak");
    PathBuf::from(name)
}

/// Create and write a file, flushing its contents to durable storage.
pub fn write_synced_file(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file =
        File::create(path).map_err(|e| map_io(format!("create {}", path.display()), e))?;
    file.write_all(bytes)
        .map_err(|e| map_io(format!("write {}", path.display()), e))?;
    file.sync_all()
        .map_err(|e| map_io(format!("sync {}", path.display()), e))?;
    Ok(())
}

/// Flush directory metadata after renames (best effort durability on POSIX).
pub fn sync_dir(dir: &Path) -> Result<()> {
    let file = File::open(dir).map_err(|e| map_io(format!("open dir {}", dir.display()), e))?;
    file.sync_all()
        .map_err(|e| map_io(format!("sync dir {}", dir.display()), e))?;
    Ok(())
}

/// Remove one stale temp file, ignoring `NotFound` and cleanup failures.
pub fn remove_stale_temp_file(path: &Path) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => {}
    }
}

/// Remove named stale temp files from `dir` (missing files are ignored).
pub fn remove_stale_temp_files(dir: &Path, names: &[&str]) {
    for name in names {
        remove_stale_temp_file(&dir.join(name));
    }
}

/// Reject replacing a path that is a directory.
pub fn ensure_replaceable(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_dir() => Err(AdapterError::contract(
            codes::STATE_IO_ERROR,
            format!("replace {}: target is a directory", path.display()),
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(map_io(format!("stat {}", path.display()), error)),
    }
}

/// Atomically replace `path` with `bytes`.
///
/// Missing parent directories are created. The bytes are written and synced
/// to `<path>.tmp`, the temp file is renamed over `path`, and the parent
/// directory is synced. A stale `<path>.tmp` is overwritten (or cleaned up on
/// failure).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = parent_dir(path);
    fs::create_dir_all(parent)
        .map_err(|e| map_io(format!("create dir {}", parent.display()), e))?;
    let temp = temp_path(path);
    if let Err(error) = write_synced_file(&temp, bytes) {
        remove_stale_temp_file(&temp);
        return Err(error);
    }
    let result = (|| {
        ensure_replaceable(path)?;
        fs::rename(&temp, path).map_err(|e| map_io(format!("replace {}", path.display()), e))?;
        sync_dir(parent)?;
        Ok(())
    })();
    if result.is_err() {
        remove_stale_temp_file(&temp);
    }
    result
}

/// Atomically replace `path` with `bytes`, promoting any existing current
/// file to `<path>.bak` first.
pub fn write_atomic_with_backup(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = parent_dir(path);
    fs::create_dir_all(parent)
        .map_err(|e| map_io(format!("create dir {}", parent.display()), e))?;
    let temp = temp_path(path);
    if let Err(error) = write_synced_file(&temp, bytes) {
        remove_stale_temp_file(&temp);
        return Err(error);
    }
    let backup = backup_path(path);
    let backup_temp = temp_path(&backup);
    let result = (|| {
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_dir() => {
                return Err(AdapterError::contract(
                    codes::STATE_IO_ERROR,
                    format!("replace {}: target is a directory", path.display()),
                ));
            }
            Ok(_) => {
                let previous =
                    fs::read(path).map_err(|e| map_io(format!("read {}", path.display()), e))?;
                ensure_replaceable(&backup)?;
                write_synced_file(&backup_temp, &previous)?;
                fs::rename(&backup_temp, &backup)
                    .map_err(|e| map_io(format!("replace {}", backup.display()), e))?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(map_io(format!("stat {}", path.display()), error)),
        }
        ensure_replaceable(path)?;
        fs::rename(&temp, path).map_err(|e| map_io(format!("replace {}", path.display()), e))?;
        sync_dir(parent)?;
        Ok(())
    })();
    if result.is_err() {
        remove_stale_temp_file(&temp);
        remove_stale_temp_file(&backup_temp);
    }
    result
}
