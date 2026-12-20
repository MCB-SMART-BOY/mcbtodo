use std::path::Path;

use anyhow::Result;
use chrono_tz::Tz;
use mcbtodo_platform::WorkspacePaths;

use crate::vault_cli::WorkItemCommand;

#[cfg(unix)]
pub(crate) fn run(
    command: WorkItemCommand,
    root: &Path,
    timezone: Tz,
    paths: &WorkspacePaths,
) -> Result<()> {
    use std::{collections::BTreeSet, fs::File, io::BufReader};

    use anyhow::{Context, ensure};
    use mcbtodo_client::markdown_local::LocalMarkdown;

    let commands = LocalMarkdown::new(root, timezone);
    let report = match command {
        WorkItemCommand::Apply { plan, id } => {
            let selected: BTreeSet<_> = id.iter().copied().collect();
            ensure!(selected.len() == id.len(), "duplicate migration UUID");
            let reviewed = serde_json::from_reader(BufReader::new(
                File::open(&plan)
                    .with_context(|| format!("opening reviewed plan {}", plan.display()))?,
            ))
            .context("reading reviewed WorkItem migration plan")?;
            commands.apply_work_item_migration(paths, reviewed, &selected)?
        }
        WorkItemCommand::Recover {
            transaction,
            rollback,
        } => commands.recover_work_item_migration(paths, transaction, rollback)?,
        WorkItemCommand::MigrationPreview { .. }
        | WorkItemCommand::MigrationRehearsal { .. }
        | WorkItemCommand::Preview { .. }
        | WorkItemCommand::BatchPreview { .. }
        | WorkItemCommand::BatchConfirm { .. } => unreachable!("handled by vault_cli"),
    };
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

#[cfg(not(unix))]
pub(crate) fn run(
    _command: WorkItemCommand,
    _root: &Path,
    _timezone: Tz,
    _paths: &WorkspacePaths,
) -> Result<()> {
    anyhow::bail!("WorkItem migration requires Unix workspace locking")
}
