//! Exclusive ownership of a private local workspace directory.

use crate::workspace::SetupFailure;
use anyhow::{Context, Result, ensure};
use std::{
    fs::{File, TryLockError},
    path::Path,
};

/// Keep this guard alive until the last writable handle has been closed.
pub struct OwnerLock(File);

impl OwnerLock {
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

impl Drop for OwnerLock {
    fn drop(&mut self) {
        // A concurrent fork can retain this open file description until exec.
        // Explicitly release the lock even while another descriptor exists.
        let _ = self.0.unlock();
    }
}

impl std::os::fd::AsFd for OwnerLock {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.0.as_fd()
    }
}
