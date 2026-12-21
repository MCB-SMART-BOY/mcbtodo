//! First initialization under the caller's writer lock. SQLite may create
//! sidecars even when the open or the first transaction fails. Keep all of
//! them in our own directory and never unlink anything at the destination.
use anyhow::{Result, ensure};
use std::{fs, io, path::Path};

pub(crate) fn require_absent(path: &Path) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => anyhow::bail!("expected no existing file at {}", path.display()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// The initializer must checkpoint and close SQLite before returning.
pub(crate) fn create<T>(
    parent: &Path,
    name: &str,
    initialize: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let destination = parent.join(name);
    require_absent(&destination)?;
    let mut builder = tempfile::Builder::new();
    builder.prefix(".mcbtodo-init-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let stage = builder.tempdir_in(parent)?;
    let file = tempfile::Builder::new()
        .prefix(name)
        .rand_bytes(0)
        .tempfile_in(stage.path())?
        .into_temp_path();
    let value = initialize(stage.path())?;
    let meta = fs::symlink_metadata(&file)?;
    ensure!(meta.is_file() && meta.len() > 0, "empty staged database");
    file.persist_noclobber(&destination)?;
    #[cfg(unix)]
    fs::File::open(parent)?.sync_all()?;
    Ok(value)
}

#[test]
fn publication_never_overwrites_a_file_that_appeared_during_initialization() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let destination = dir.path().join("example.sqlite3");
    let result = create(dir.path(), "example.sqlite3", |stage| {
        fs::write(stage.join("example.sqlite3"), b"new")?;
        fs::write(&destination, b"existing")?;
        Ok(())
    });
    assert!(result.is_err());
    assert_eq!(fs::read(&destination)?, b"existing");
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}
