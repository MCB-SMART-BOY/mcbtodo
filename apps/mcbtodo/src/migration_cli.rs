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
    use mcbtodo_application::VaultCommands;
    use mcbtodo_client::proposal::lock_for_snapshot;
    use mcbtodo_domain::WorkItem;

    let _daemon = crate::backup::lock_daemon_state(&paths.state_dir())?;
    let proposals = lock_for_snapshot(paths)?;
    let configured = paths.vault_root();
    let default = match configured.canonicalize() {
        Ok(path) => Some(path),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error).context("resolving configured Vault"),
    };
    let verify = |root: &Path, items: &[WorkItem]| {
        let is_default = default.as_deref() == Some(root);
        proposals.check_work_item_migration(
            root,
            is_default,
            &items.iter().map(|item| item.id).collect(),
        )?;
        verify_workspace(paths, is_default, items)
    };
    let commands = VaultCommands::new(root, timezone);
    let report = match command {
        WorkItemCommand::Apply { plan, id } => {
            let selected: BTreeSet<_> = id.iter().copied().collect();
            ensure!(selected.len() == id.len(), "duplicate migration UUID");
            let reviewed = serde_json::from_reader(BufReader::new(
                File::open(&plan)
                    .with_context(|| format!("opening reviewed plan {}", plan.display()))?,
            ))
            .context("reading reviewed WorkItem migration plan")?;
            commands.apply_work_item_migration(reviewed, &selected, verify)?
        }
        WorkItemCommand::Recover {
            transaction,
            rollback,
        } => commands.recover_work_item_migration(transaction, rollback, verify)?,
        WorkItemCommand::MigrationPreview { .. }
        | WorkItemCommand::MigrationRehearsal { .. }
        | WorkItemCommand::Preview { .. }
        | WorkItemCommand::BatchPreview { .. }
        | WorkItemCommand::BatchConfirm { .. } => unreachable!("handled by vault_cli"),
    };
    println!("{}", serde_json::to_string(&report)?);
    Ok(())
}

#[cfg(unix)]
fn verify_workspace(
    paths: &WorkspacePaths,
    is_default: bool,
    items: &[mcbtodo_domain::WorkItem],
) -> Result<()> {
    use anyhow::{Context, ensure};
    use mcbtodo_storage_sqlite::workspace_snapshot::{
        check_work_item_migration_focus, check_work_item_migration_workflow,
    };
    use mcbtodo_workflow::RevisionStore;

    let bindings = items
        .iter()
        .filter_map(|item| item.workflow_revision.as_ref());
    let needs_evidence = items.iter().any(|item| !item.evidence.is_empty());
    if !is_default {
        ensure!(
            !needs_evidence && bindings.count() == 0,
            "cannot verify Workflow Binding or Evidence for an external Vault; use its owning workspace"
        );
        return Ok(());
    }
    let staging = tempfile::tempdir().context("staging workspace history for verification")?;
    let focus = staging.path().join("focus.sqlite3");
    let workflow = staging.path().join("workflow.sqlite3");
    crate::backup::snapshot_database(&paths.focus_database_path(), &focus)?;
    crate::backup::snapshot_database(&paths.workflow_database_path(), &workflow)?;
    if focus.is_file() {
        check_work_item_migration_focus(&focus, items)?;
    }
    let store = RevisionStore::new(paths.state_dir());
    let verify_revision = |hash: &str| {
        store
            .load(hash)
            .with_context(|| format!("verifying published Workflow revision {hash}"))?;
        Ok::<_, anyhow::Error>(())
    };
    for binding in bindings {
        verify_revision(binding.as_str())?;
    }
    if workflow.is_file() {
        for revision in check_work_item_migration_workflow(&workflow, items)? {
            verify_revision(&revision)?;
        }
    } else {
        ensure!(
            !needs_evidence,
            "cannot verify WorkItem Evidence without the workspace Workflow database"
        );
    }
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
