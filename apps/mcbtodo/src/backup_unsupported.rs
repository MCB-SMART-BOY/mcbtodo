use std::path::Path;

use anyhow::{Result, bail};
use mcbtodo_platform::WorkspacePaths;

pub(super) fn create(
    _paths: &WorkspacePaths,
    _selected: Option<&Path>,
    _destination: &Path,
) -> Result<()> {
    bail!("workspace backup is unavailable on this platform")
}

pub(super) fn restore_or_verify(source: &Path, destination: Option<&Path>) -> Result<()> {
    restore_with_manager(source, destination, None)
}
pub(super) fn restore_with_manager(
    _source: &Path,
    destination: Option<&Path>,
    _manager: Option<uuid::Uuid>,
) -> Result<()> {
    if destination.is_some() {
        bail!("workspace restore is unavailable on this platform")
    }
    bail!("workspace backup is unavailable on this platform")
}

pub(super) fn upgrade(
    _source: &Path,
    _destination: &Path,
    _manager: Option<uuid::Uuid>,
) -> Result<()> {
    bail!("workspace upgrade is unavailable on this platform")
}

pub(crate) fn resume_automation(_paths: &WorkspacePaths) -> Result<()> {
    bail!("workspace restore is unavailable on this platform")
}
