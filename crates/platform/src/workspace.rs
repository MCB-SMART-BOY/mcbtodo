//! Device-local workspace discovery without opening a store or acquiring its lock.
//! A reserved marker still excludes the Markdown reader if it is damaged.
#[cfg(any(unix, windows))]
pub mod location;
#[cfg(any(unix, windows))]
pub mod manifest;

use anyhow::{Context, Result};
use std::{ffi::OsStr, fs, io, path::Path};

pub const WORKSPACE_DIR: &str = ".mcb";
pub const WORKSPACE_INIT: &str = ".mcb-init";
pub const BACKUP_MANIFEST: &str = "mcbtodo-workspace.json";

/// Local setup failures that the desktop can act on. The core reports these
/// only on setup commands. Neither status signals an attached service race.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum SetupFailure {
    SourceUnavailable = 66, // EX_NOINPUT
    OwnerBusy = 69,         // EX_UNAVAILABLE
}

impl SetupFailure {
    pub fn from_status(status: std::process::ExitStatus) -> Option<Self> {
        let code = status.code()?;
        [Self::SourceUnavailable, Self::OwnerBusy]
            .into_iter()
            .find(|failure| *failure as i32 == code)
    }
}

impl std::fmt::Display for SetupFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SourceUnavailable => "upgrade needs the original SQLite database and its WAL",
            Self::OwnerBusy => "another workspace owner is active",
        })
    }
}

/// Entry names a Markdown scanner must reject before inspecting or copying it.
pub fn workspace_marker(name: &OsStr) -> bool {
    name == WORKSPACE_INIT || name == WORKSPACE_DIR || name == BACKUP_MANIFEST
}

/// A pending or damaged root belongs to the single-root reader as well.
/// Probing never opens the store or validates its contents.
pub fn is_workspace(root: &Path) -> Result<bool> {
    Ok(reserved_entry(root)?.is_some())
}

pub fn reserved_entry(root: &Path) -> Result<Option<&'static str>> {
    // Check the staging name first so a concurrent rename to the final name
    // cannot move a pre-existing marker past both probes.
    for name in [WORKSPACE_INIT, WORKSPACE_DIR, BACKUP_MANIFEST] {
        let path = root.join(name);
        match fs::symlink_metadata(&path) {
            Ok(_) => return Ok(Some(name)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("checking {}", path.display()));
            }
        }
    }
    Ok(None)
}
