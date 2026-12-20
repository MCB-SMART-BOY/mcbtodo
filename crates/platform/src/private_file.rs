use std::{
    fs::{self, File, Metadata, TryLockError},
    io,
    os::{fd::AsFd, unix::fs::MetadataExt},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use rustix::fs::{CWD, Mode, OFlags, open, openat};
use rustix::process::geteuid;

use crate::{WorkspacePaths, workspace::SetupFailure};

pub fn metadata_if_present(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("checking {}", path.display())),
    }
}

pub fn owned_private(meta: &Metadata) -> bool {
    meta.uid() == geteuid().as_raw() && meta.mode() & 0o077 == 0
}

pub fn check_private_file(meta: &Metadata, path: &Path) -> Result<()> {
    ensure!(
        meta.is_file() && owned_private(meta) && meta.nlink() == 1,
        "{} must be a private regular file owned by the current user",
        path.display()
    );
    Ok(())
}

/// Open or create a single-link, user-owned private regular file without following
/// a final symlink. The caller owns validation of the parent directory.
pub fn open_private_file(path: &Path) -> Result<File> {
    open_private_at(CWD, path)
}

/// Open an existing private file for a bounded read. Never create it.
pub fn read_private_file(path: &Path) -> Result<File> {
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let file = File::from(
        open(path, flags, Mode::empty())
            .map_err(io::Error::from)
            .with_context(|| format!("opening {}", path.display()))?,
    );
    check_private_file(&file.metadata()?, path)?;
    Ok(file)
}

fn open_private_at(directory: impl AsFd, path: &Path) -> Result<File> {
    let file = File::from(
        openat(
            directory,
            path,
            OFlags::RDWR | OFlags::CREATE | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::RUSR | Mode::WUSR,
        )
        .with_context(|| format!("opening {}", path.display()))?,
    );
    check_private_file(&file.metadata()?, path)?;
    Ok(file)
}

impl WorkspacePaths {
    /// Hold the same lock as the daemon throughout offline maintenance. Resolve
    /// the state directory and lock relative to their opened parent descriptors.
    pub fn lock_daemon_state(&self) -> Result<File> {
        let path = self.daemon_lock_path();
        let state = path
            .parent()
            .context("daemon lock has no state directory")?;
        let data = state.parent().context("state directory has no parent")?;
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY;
        let parent = open(data, flags, Mode::empty())
            .with_context(|| format!("opening directory {}", data.display()))?;
        let directory = File::from(
            openat(
                &parent,
                state.file_name().context("invalid state directory")?,
                flags,
                Mode::empty(),
            )
            .with_context(|| format!("opening directory {}", state.display()))?,
        );
        ensure!(
            owned_private(&directory.metadata()?),
            "state directory {} must be private and owned by the current user",
            state.display()
        );
        let name = Path::new(path.file_name().context("invalid daemon lock path")?);
        let lock = open_private_at(&directory, name)
            .with_context(|| format!("opening daemon state lock {}", path.display()))?;
        match lock.try_lock() {
            Ok(()) => Ok(lock),
            Err(TryLockError::WouldBlock) => Err(anyhow::Error::msg(SetupFailure::OwnerBusy))
                .context("mcbtodo serve holds the daemon state lock; stop it before continuing"),
            Err(TryLockError::Error(error)) => Err(error).context("taking the daemon state lock"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn offline_lock_rejects_aliases_and_unsafe_permissions_before_locking() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.prepare_state()?;
        let lock = paths.daemon_lock_path();
        let state = paths.state_dir();
        for path in [paths.data_dir(), state.clone()] {
            let real = home.path().join("moved");
            fs::rename(&path, &real)?;
            symlink(&real, &path)?;
            assert!(paths.lock_daemon_state().is_err());
            assert!(!lock.exists());
            fs::remove_file(&path)?;
            fs::rename(&real, &path)?;
        }
        fs::set_permissions(&state, fs::Permissions::from_mode(0o755))?;
        assert!(paths.lock_daemon_state().is_err());
        assert!(!lock.exists());
        fs::set_permissions(state, fs::Permissions::from_mode(0o700))?;

        let other = home.path().join("other");
        open_private_file(&other)?;
        symlink(&other, &lock)?;
        assert!(paths.lock_daemon_state().is_err());
        fs::remove_file(&lock)?;
        fs::hard_link(&other, &lock)?;
        assert!(paths.lock_daemon_state().is_err());
        fs::remove_file(&other)?;
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o644))?;
        assert!(paths.lock_daemon_state().is_err());
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o600))?;
        paths.lock_daemon_state()?;
        Ok(())
    }
}
