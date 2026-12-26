//! Exclusive ownership of a private local workspace directory.

use crate::workspace::SetupFailure;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, TryLockError},
    path::Path,
};

/// Keep this guard alive until the last writable handle has been closed.
#[cfg(unix)]
pub struct OwnerLock(File);

#[cfg(windows)]
pub struct OwnerLock(File, File);

#[cfg(unix)]
impl OwnerLock {
    /// Directory locking on Unix creates no files.
    pub fn acquire_existing(path: &Path) -> Result<Self> {
        Self::acquire(path)
    }

    pub fn acquire(path: &Path) -> Result<Self> {
        use rustix::fs::{Mode, OFlags, open};
        use std::os::unix::fs::MetadataExt;

        // Validate the opened directory, not a separate stat of its path.
        let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW;
        let file = File::from(open(path, flags, Mode::empty())?);
        let meta = file.metadata()?;
        ensure!(
            meta.mode() & 0o077 == 0 && meta.uid() == rustix::process::geteuid().as_raw(),
            "expected private workspace directory"
        );
        match file.try_lock() {
            Ok(()) => {}
            Err(error @ TryLockError::WouldBlock) => {
                return Err(error).context(SetupFailure::OwnerBusy);
            }
            Err(TryLockError::Error(error)) => {
                return Err(error).context("locking workspace owner");
            }
        }
        Ok(Self(file))
    }

    pub fn check(&self, path: &Path) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let actual = std::fs::symlink_metadata(path)?;
        let held = self.0.metadata()?;
        ensure!(
            actual.is_dir()
                && actual.dev() == held.dev()
                && actual.ino() == held.ino()
                && actual.mode() & 0o077 == 0
                && actual.uid() == rustix::process::geteuid().as_raw(),
            "workspace owner directory replaced"
        );
        Ok(())
    }

    pub fn sync_all(&self) -> std::io::Result<()> {
        self.0.sync_all()
    }
}

#[cfg(windows)]
impl OwnerLock {
    pub fn acquire(path: &Path) -> Result<Self> {
        Self::acquire_with(path, true)
    }

    /// An offline conversion may never add an owner file to its source.
    pub fn acquire_existing(path: &Path) -> Result<Self> {
        Self::acquire_with(path, false)
    }

    fn acquire_with(path: &Path, create: bool) -> Result<Self> {
        use crate::private_file::{open_lock_file, pin_local_directory};

        // LockFileEx requires a regular file. Keep a handle denying deletion
        // on both the parent and the lock file for the entire ownership.
        let dir = pin_local_directory(path, true)?;
        let lock = open_lock_file(&path.join("owner.lock"), create)?;
        match lock.try_lock() {
            Ok(()) => Ok(Self(lock, dir)),
            Err(error @ TryLockError::WouldBlock) => Err(error).context(SetupFailure::OwnerBusy),
            Err(TryLockError::Error(error)) => Err(error).context("locking workspace owner"),
        }
    }

    pub fn check(&self, path: &Path) -> Result<()> {
        use crate::private_file::{directory_id, file_id, handle_id, private_directory_id};

        ensure!(
            directory_id(path)? == private_directory_id(&self.1)?
                && file_id(&path.join("owner.lock"))? == handle_id(&self.0)?,
            "workspace owner directory replaced"
        );
        Ok(())
    }

    pub fn sync_all(&self) -> std::io::Result<()> {
        // The owner lock is the only writable guard. New content and the
        // initial directory are published separately with WRITE_THROUGH.
        self.0.sync_all()
    }
}

impl Drop for OwnerLock {
    fn drop(&mut self) {
        // A concurrent fork can retain this open file description until exec.
        // Explicitly release the lock even while another descriptor exists.
        let _ = self.0.unlock();
    }
}

#[cfg(unix)]
impl std::os::fd::AsFd for OwnerLock {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}
