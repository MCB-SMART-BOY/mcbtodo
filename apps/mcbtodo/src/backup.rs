//! Owner-only SQLite transfer on each native platform. The separate Markdown
//! archive format relies on Unix file descriptors and Unix permissions.
use anyhow::{Context, Result, ensure};
use mcbtodo_platform::{WorkspacePaths, private_file::metadata_if_present};
use mcbtodo_vault::workspace::{BACKUP_MANIFEST, Workspace};
use std::path::Path;

use crate::workspace_cli::emit;

#[cfg(unix)]
#[path = "backup_markdown.rs"]
mod markdown;
#[cfg(unix)]
pub(crate) use markdown::resume_automation;

#[cfg(windows)]
pub(crate) fn resume_automation(_paths: &WorkspacePaths) -> Result<()> {
    anyhow::bail!("Markdown automation is unavailable on this platform")
}

const MANIFEST: &str = "mcbtodo-backup-v2.json";

pub(super) fn create(
    paths: &WorkspacePaths,
    selected: Option<&Path>,
    destination: &Path,
) -> Result<()> {
    let resolved = mcbtodo_vault::location::resolve(paths, selected)?;
    let root = resolved.as_path();
    if mcbtodo_vault::is_workspace(root)? {
        // Capture each revision during the owner's opening verification.
        // No root lock is held while writing the response to a pipe.
        let info = Workspace::backup_root(root, destination)
            .context("creating SQLite workspace backup, stop its daemon first")?;
        eprintln!(
            "Private, unencrypted SQLite backup. Keep device settings and credentials separate."
        );
        emit(info).with_context(|| format!("backup published at {}", destination.display()))
    } else {
        ensure!(
            selected.is_none(),
            "--vault backup requires a SQLite workspace"
        );
        #[cfg(windows)]
        anyhow::bail!("Markdown backup is unavailable on this platform");
        #[cfg(unix)]
        {
            markdown::backup(paths, destination)?;
            println!(
                "Backed up default Markdown workspace to {}",
                destination.display()
            );
            eprintln!("Private, unencrypted backup. Keep external Vaults separately.");
            Ok(())
        }
    }
}

pub(super) fn upgrade(
    source: &Path,
    destination: &Path,
    manager: Option<uuid::Uuid>,
) -> Result<()> {
    let report = Workspace::upgrade_as(source, destination, manager)?;
    eprintln!(
        "Converted to {}. Keep the source offline. Previous sessions and ordinary grants are inactive in the new epoch. Review root management grants.",
        destination.display()
    );
    emit(report).with_context(|| format!("workspace installed at {}", destination.display()))
}

/// Select the archive by its own manifest, independently of the current HOME.
/// A broken workspace archive must never trigger a Markdown restore attempt.
pub(super) fn restore_or_verify(source: &Path, destination: Option<&Path>) -> Result<()> {
    restore_with_manager(source, destination, None)
}
pub(super) fn restore_with_manager(
    source: &Path,
    destination: Option<&Path>,
    manager: Option<uuid::Uuid>,
) -> Result<()> {
    let sqlite = metadata_if_present(&source.join(BACKUP_MANIFEST))?.is_some();
    let markdown = metadata_if_present(&source.join(MANIFEST))?.is_some();
    ensure!(
        sqlite != markdown,
        "expected exactly one supported backup manifest"
    );
    ensure!(
        sqlite || manager.is_none(),
        "--manager requires a SQLite backup"
    );
    match (sqlite, destination) {
        (true, None) => emit(Workspace::verify_backup(source)?),
        (true, Some(root)) => {
            let installed = match manager {
                Some(id) => Workspace::restore_as(source, root, id)?,
                None => Workspace::restore(source, root)?,
            };
            eprintln!(
                "Restored a new SQLite epoch at {}. Retire the old writer before switching. All previous sessions and ordinary grants are inactive. Root management grants remain in effect. Review access before issuing new ones.",
                root.display()
            );
            emit(installed).with_context(|| format!("workspace restored at {}", root.display()))
        }
        #[cfg(windows)]
        (false, _) => anyhow::bail!("Markdown backup is unavailable on this platform"),
        #[cfg(unix)]
        (false, None) => {
            markdown::verify(source)?;
            println!("Verified backup by trial restore from {}", source.display());
            Ok(())
        }
        #[cfg(unix)]
        (false, Some(home)) => {
            markdown::restore(source, home)?;
            println!("Restored Markdown workspace to {}", home.display());
            eprintln!(
                "Automation paused. Review pending work, schedules and any .mcbtodo/state/restore-review/ settings. Reauthorize scripts locally. With the restored daemon stopped, run mcbtodo resume-automation --confirm."
            );
            Ok(())
        }
    }
}
