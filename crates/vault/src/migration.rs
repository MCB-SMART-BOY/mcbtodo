//! Explicit v1 -> v2 conversion. A durable receipt gates snapshot loads until
//! every path change has been synced and the projected Vault has been validated.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use mcbtodo_domain::{Id, WorkItem, WorkItemStatus};
use mcbtodo_storage_sqlite::completion_journal::CompletionJournal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::{
    Kind, Vault, VaultStore, document, entries,
    persistence::{
        WriterLock, open_directory, rename_directory_noclobber, sync_directory, try_lock,
    },
    reviewed_migration_preview::{Issue, Relation},
};

pub(super) const LEDGER: &str = ".mcbtodo-work-item-migrations";
pub const MIGRATION_STAGE_PREFIX: &str = ".mcbtodo-work-item-stage-";

/// The full JSON document supplied by the reviewer. Only a fresh locked
/// preview can turn this untrusted input into an executable selection.
#[derive(Deserialize)]
#[serde(transparent)]
pub struct ReviewedWorkItemMigration(Value);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationState {
    Applying,
    Committed,
    RollingBack,
    RolledBack,
}

impl MigrationState {
    fn unsettled(self) -> bool {
        matches!(self, Self::Applying | Self::RollingBack)
    }
}

#[derive(Debug, Serialize)]
pub struct MigrationResult {
    pub transaction: Id,
    pub state: MigrationState,
    pub items: Vec<Id>,
    pub already_settled: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    reviewed_plan: String,
    completion_history: String,
    timezone: chrono_tz::Tz,
    work_items_existed: bool,
    items: Vec<Conversion>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Conversion {
    id: Id,
    source: String,
    source_revision: String,
    target_revision: String,
}

struct Payload {
    original: String,
    native: String,
    kind: Kind,
    fields: WorkItem,
}

impl Conversion {
    fn target(&self, root: &Path) -> PathBuf {
        root.join("work-items").join(format!("{}.md", self.id))
    }

    fn inspect_source_path(&self, root: &Path) -> Result<PathBuf> {
        let mut parts = Path::new(&self.source).components();
        ensure!(
            parts.next() == Some(Component::Normal("projects".as_ref())),
            "invalid archived source path"
        );
        let (
            Some(Component::Normal(project)),
            Some(Component::Normal(directory)),
            Some(Component::Normal(file)),
            None,
        ) = (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            bail!("invalid archived source path {}", self.source);
        };
        ensure!(
            matches!(directory.to_str(), Some("tasks" | "units"))
                && Path::new(file).extension().is_some_and(|ext| ext == "md"),
            "invalid archived source path {}",
            self.source
        );
        let projects = root.join("projects");
        let project = projects.join(project);
        let directory = project.join(directory);
        for dir in [&projects, &project, &directory] {
            open_directory(dir)?;
        }
        Ok(directory.join(file))
    }
}

fn generation(root: &Path) -> Result<BTreeMap<Id, MigrationState>> {
    entries(&root.join(LEDGER))?
        .into_iter()
        .map(|entry| {
            open_directory(&entry)?;
            let id: Id = entry
                .file_name()
                .and_then(|name| name.to_str())
                .context("invalid WorkItem migration directory")?
                .parse()
                .context("invalid WorkItem migration transaction ID")?;
            ensure!(entry.ends_with(id.to_string()), "noncanonical migration ID");
            let state = serde_json::from_str(&required_file(&entry.join("state.json"))?)
                .with_context(|| format!("reading state of WorkItem migration {id}"))?;
            Ok((id, state))
        })
        .collect()
}

pub(super) fn read_generation(root: &Path) -> Result<BTreeMap<Id, MigrationState>> {
    let states = generation(root)?;
    check_settled(&states)?;
    Ok(states)
}

fn check_settled(states: &BTreeMap<Id, MigrationState>) -> Result<()> {
    if let Some((id, state)) = states.iter().find(|(_, state)| state.unsettled()) {
        bail!(
            "WorkItem migration {id} is {state:?}; run vault work-item migration-recover --transaction {id}"
        );
    }
    Ok(())
}

fn required_file(path: &Path) -> Result<String> {
    read_file(path)?.with_context(|| format!("missing file {}", path.display()))
}

fn read_file(path: &Path) -> Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => ensure!(
            meta.is_file(),
            "expected regular file at {}",
            path.display()
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("checking {}", path.display())),
    }
    fs::read_to_string(path)
        .map(Some)
        .with_context(|| format!("reading {}", path.display()))
}

fn sync(path: &Path) -> Result<()> {
    sync_directory(open_directory(path)?).with_context(|| format!("syncing {}", path.display()))
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    Ok(())
}

fn write_state(dir: &Path, state: MigrationState) -> Result<()> {
    let mut temp = NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut temp, &state)?;
    temp.as_file().sync_all()?;
    temp.persist(dir.join("state.json"))?;
    sync(dir)
}

fn ensure_directory(path: &Path) -> Result<()> {
    match fs::create_dir(path) {
        Ok(()) => sync(path.parent().context("missing parent directory")?),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            open_directory(path)?;
            Ok(())
        }
        Err(error) => Err(error).with_context(|| format!("creating {}", path.display())),
    }
}

fn digest(source: &str) -> String {
    hex::encode(Sha256::digest(source))
}

fn receipt(dir: &Path) -> Result<Receipt> {
    let receipt: Receipt = serde_json::from_str(&required_file(&dir.join("receipt.json"))?)?;
    ensure!(
        receipt.version == 1
            && !receipt.items.is_empty()
            && receipt.items.windows(2).all(|rows| rows[0].id < rows[1].id),
        "invalid WorkItem migration receipt at {}",
        dir.display()
    );
    Ok(receipt)
}

fn payload_paths(dir: &Path, id: Id) -> (PathBuf, PathBuf) {
    (
        dir.join(format!("{id}.v1.md")),
        dir.join(format!("{id}.v2.md")),
    )
}

fn payload(dir: &Path, row: &Conversion) -> Result<Payload> {
    let (original, native) = payload_paths(dir, row.id);
    let original = required_file(&original)?;
    let native = required_file(&native)?;
    ensure!(
        digest(&original) == row.source_revision && digest(&native) == row.target_revision,
        "archive digest mismatch for WorkItem {}",
        row.id
    );
    let (_, legacy) = document::parse(&original)?;
    let kind = match legacy {
        document::Metadata::Task(task) if task.id == row.id => Kind::Task,
        document::Metadata::Unit(unit) if unit.id == row.id => Kind::Unit,
        _ => bail!("invalid archived legacy WorkItem {}", row.id),
    };
    let (_, document::Metadata::WorkItem(fields)) = document::parse(&native)? else {
        bail!("invalid archived native WorkItem {}", row.id);
    };
    ensure!(fields.id == row.id, "invalid archived WorkItem UUID");
    Ok(Payload {
        original,
        native,
        kind,
        fields,
    })
}

pub(super) fn validate_archives(root: &Path) -> Result<()> {
    for id in read_generation(root)?.keys() {
        let dir = root.join(LEDGER).join(id.to_string());
        for row in receipt(&dir)?.items {
            payload(&dir, &row)?;
        }
    }
    Ok(())
}

/// Check completed work and active focus references against private device
/// snapshots. The caller holds the device, proposal and Vault locks, and
/// must check every returned revision against its publication store.
#[cfg(unix)]
pub fn migration_revisions(
    paths: &mcbtodo_platform::WorkspacePaths,
    is_default: bool,
    items: &[WorkItem],
) -> Result<BTreeSet<String>> {
    use mcbtodo_storage_sqlite::workspace_snapshot::{
        capture_private, check_work_item_migration_focus, check_work_item_migration_workflow,
    };

    let mut revisions: BTreeSet<_> = items
        .iter()
        .filter_map(|item| {
            item.workflow_revision
                .as_ref()
                .map(|hash| hash.as_str().to_owned())
        })
        .collect();
    let needs_evidence = items.iter().any(|item| !item.evidence.is_empty());
    if !is_default {
        ensure!(
            !needs_evidence && revisions.is_empty(),
            "cannot verify Workflow Binding or Evidence for an external Vault; use its owning workspace"
        );
        return Ok(revisions);
    }
    let staging = tempfile::tempdir().context("staging workspace history for verification")?;
    let focus = staging.path().join("focus.sqlite3");
    let workflow = staging.path().join("workflow.sqlite3");
    capture_private(&paths.focus_database_path(), &focus)?;
    capture_private(&paths.workflow_database_path(), &workflow)?;
    if focus.is_file() {
        check_work_item_migration_focus(&focus, items)?;
    }
    if workflow.is_file() {
        revisions.extend(check_work_item_migration_workflow(&workflow, items)?);
    } else {
        ensure!(
            !needs_evidence,
            "cannot verify WorkItem Evidence without the workspace Workflow database"
        );
    }
    Ok(revisions)
}

impl VaultStore {
    /// Apply an explicit selection from the complete reviewed preview. The
    /// callback verifies workspace state while the Vault lock is still held.
    pub fn apply_work_item_migration(
        &self,
        reviewed: ReviewedWorkItemMigration,
        selected: &BTreeSet<Id>,
        verify_workspace: impl FnOnce(&Path, &[WorkItem]) -> Result<()>,
    ) -> Result<MigrationResult> {
        self.apply_migration_with(reviewed, selected, verify_workspace, |_| Ok(()))
    }

    fn apply_migration_with(
        &self,
        ReviewedWorkItemMigration(reviewed): ReviewedWorkItemMigration,
        selected: &BTreeSet<Id>,
        verify_workspace: impl FnOnce(&Path, &[WorkItem]) -> Result<()>,
        after_removal: impl FnMut(&Path) -> Result<()>,
    ) -> Result<MigrationResult> {
        ensure!(!selected.is_empty(), "select at least one legacy WorkItem");
        let (root, _lock) = self.lock_migration()?;
        let states = read_generation(&root)?;
        let ledger = root.join(LEDGER);
        let plan_digest = digest(&serde_json::to_string(&(
            self.timezone,
            &reviewed,
            selected,
        ))?);
        for (id, state) in states {
            if state == MigrationState::Committed {
                let dir = ledger.join(id.to_string());
                let receipt = receipt(&dir)?;
                if receipt.reviewed_plan == plan_digest {
                    // Native edits are allowed after commit. This replay reports
                    // the receipt and never republishes the original native bytes.
                    for row in &receipt.items {
                        payload(&dir, row)?;
                    }
                    sync(&dir)?;
                    return Ok(result(id, state, &receipt, true));
                }
            }
        }
        let (vault, _, targets) = Vault::load_with_work_item_paths(&root, self.timezone)?;
        let preview = vault.reviewed_migration_preview(&root, &targets)?;
        if serde_json::to_value(&preview)? != reviewed {
            for item in preview
                .items
                .iter()
                .filter(|item| selected.contains(&item.id))
            {
                if let Some(path) = item.issues.iter().find_map(|issue| match issue {
                    Issue::TargetPathOccupied { path, .. } => Some(path),
                    _ => None,
                }) {
                    bail!("WorkItem migration target conflict at {path}; review a new preview");
                }
                let observed = reviewed["items"]
                    .as_array()
                    .and_then(|items| {
                        items
                            .iter()
                            .find(|row| row["id"].as_str() == Some(&item.id.to_string()))
                    })
                    .and_then(|row| row.pointer("/source/revision"))
                    .and_then(Value::as_str);
                if observed.is_some_and(|value| value != item.source.revision) {
                    bail!(
                        "stale source revision for WorkItem {} at {}; review a new preview",
                        item.id,
                        item.source.path
                    );
                }
            }
            bail!(
                "reviewed WorkItem migration plan is stale or changed; generate and review a new preview"
            );
        }
        let mut batch = Vec::new();
        let mut blockers = Vec::new();
        for id in selected {
            let item = preview
                .items
                .iter()
                .find(|item| item.id == *id)
                .with_context(|| format!("{id} is not a legacy WorkItem in the reviewed plan"))?;
            for issue in &item.issues {
                let handled = match issue {
                    Issue::LegacyReferenceRequiresReview {
                        relation: Relation::Child | Relation::Dependent,
                        id,
                    } => selected.contains(id),
                    Issue::LegacyWorkflowBinding
                    | Issue::EvidenceRequiresWorkspaceReview { .. } => {
                        item.proposed.fields.status == WorkItemStatus::Completed
                    }
                    Issue::CompletionHistory { pending: false, .. } => true,
                    _ => false,
                };
                if !handled {
                    blockers.push(format!("{id}: {}", serde_json::to_string(issue)?));
                }
            }
            let original = vault
                .revision(*id)
                .expect("previewed source")
                .source_bytes();
            for entry in &preview.completion_journal {
                let event = &entry.record.event;
                if !entry.pending
                    && event.work_unit_id == *id
                    && entry.resulting_revision == item.source.revision
                {
                    ensure!(
                        item.source.schema == "mcbtodo.work-unit/v1"
                            && item.proposed.fields.status == WorkItemStatus::Completed
                            && item.proposed.fields.parent_id == Some(event.parent_task_id)
                            && item.proposed.fields.project_id == Some(event.project_id)
                            && item.proposed.fields.evidence == event.evidence,
                        "completion event {} does not match the recorded WorkUnit revision for {id}",
                        event.event_id
                    );
                }
            }
            let native = document::render_with_body(
                item.proposed.schema,
                &item.proposed.fields,
                &item.proposed.markdown,
            )?;
            let (_, document::Metadata::WorkItem(round_trip)) = document::parse(&native)? else {
                bail!("migration cannot render native WorkItem {id}");
            };
            ensure!(
                round_trip == item.proposed.fields,
                "migration cannot preserve fields for {id}"
            );
            batch.push((
                Conversion {
                    id: *id,
                    source: item.source.path.clone(),
                    source_revision: item.source.revision.clone(),
                    target_revision: digest(&native),
                },
                original,
                native,
                round_trip,
            ));
        }
        ensure!(
            blockers.is_empty(),
            "WorkItem migration blocked:\n{}",
            blockers.join("\n")
        );
        verify_workspace(
            &root,
            &batch.iter().map(|row| row.3.clone()).collect::<Vec<_>>(),
        )?;

        let work_items_existed = root.join("work-items").try_exists()?;
        let id = Id::new_v4();
        // An interrupted staging process can leave an inert temp directory.
        // Keep it on the same filesystem, outside the ledger and loader scans.
        let staging = tempfile::Builder::new()
            .prefix(MIGRATION_STAGE_PREFIX)
            .tempdir_in(&root)?;
        for (row, original, native, _) in &batch {
            let (before, after) = payload_paths(staging.path(), row.id);
            write_new(&before, original.as_bytes())?;
            write_new(&after, native.as_bytes())?;
        }
        let receipt = Receipt {
            version: 1,
            reviewed_plan: plan_digest,
            completion_history: digest(&serde_json::to_string(&preview.completion_journal)?),
            timezone: self.timezone,
            work_items_existed,
            items: batch.into_iter().map(|(row, _, _, _)| row).collect(),
        };
        write_new(
            &staging.path().join("receipt.json"),
            &serde_json::to_vec(&receipt)?,
        )?;
        write_state(staging.path(), MigrationState::Applying)?;
        let loaded = load_payloads(staging.path(), &receipt)?;
        let paths = preflight(&root, &receipt, &loaded, Direction::Apply, true)?;
        ensure_directory(&ledger)?;
        let dir = ledger.join(id.to_string());
        rename_directory_noclobber(staging.path(), &dir).context("publishing migration receipt")?;
        let outcome = (|| {
            sync(&ledger)?;
            sync(&root)?;
            finish(
                &root,
                &dir,
                &receipt,
                &loaded,
                &paths,
                Direction::Apply,
                after_removal,
            )
        })();
        report_interruption(id, outcome)?;
        Ok(result(id, MigrationState::Committed, &receipt, false))
    }

    /// Resume the recorded direction, or request rollback of an interrupted
    /// or committed batch. A rollback compares all bytes before changing paths.
    pub fn recover_work_item_migration(
        &self,
        transaction: Id,
        rollback: bool,
        verify_workspace: impl FnOnce(&Path, &[WorkItem]) -> Result<()>,
    ) -> Result<MigrationResult> {
        self.recover_migration_with(transaction, rollback, verify_workspace, |_| Ok(()))
    }

    fn recover_migration_with(
        &self,
        transaction: Id,
        rollback: bool,
        verify_workspace: impl FnOnce(&Path, &[WorkItem]) -> Result<()>,
        after_removal: impl FnMut(&Path) -> Result<()>,
    ) -> Result<MigrationResult> {
        let (root, _lock) = self.lock_migration()?;
        let states = generation(&root)?;
        let state = *states
            .get(&transaction)
            .context("unknown WorkItem migration transaction")?;
        ensure!(
            !states
                .iter()
                .any(|(&id, state)| id != transaction && state.unsettled()),
            "another WorkItem migration needs recovery"
        );
        let dir = root.join(LEDGER).join(transaction.to_string());
        let receipt = receipt(&dir)?;
        ensure!(
            self.timezone == receipt.timezone,
            "use the reviewed timezone {}",
            receipt.timezone
        );
        let loaded = load_payloads(&dir, &receipt)?;
        let direction = match (state, rollback) {
            (MigrationState::Applying, false) => Direction::Apply,
            (MigrationState::Applying | MigrationState::Committed, true)
            | (MigrationState::RollingBack, _) => Direction::Rollback,
            _ => {
                sync(&dir)?;
                return Ok(result(transaction, state, &receipt, true));
            }
        };
        if direction == Direction::Apply || state == MigrationState::Committed {
            verify_workspace(
                &root,
                &loaded
                    .iter()
                    .map(|row| row.fields.clone())
                    .collect::<Vec<_>>(),
            )?;
        }
        let mut completion = Vec::new();
        CompletionJournal::inspect_snapshot(&root, |entry| {
            ensure!(
                !entry.pending,
                "a pending completion blocks WorkItem migration recovery"
            );
            completion.push(entry);
            Ok(())
        })?;
        if state.unsettled() {
            ensure!(
                receipt.completion_history == digest(&serde_json::to_string(&completion)?),
                "completion history changed during WorkItem migration {transaction}"
            );
        }
        let paths = preflight(
            &root,
            &receipt,
            &loaded,
            direction,
            state == MigrationState::Committed,
        )?;
        report_interruption(
            transaction,
            (|| {
                // The intent itself may have survived a failed directory sync.
                sync(&root.join(LEDGER))?;
                sync(&root)?;
                if direction == Direction::Rollback && state != MigrationState::RollingBack {
                    write_state(&dir, MigrationState::RollingBack)?;
                }
                finish(
                    &root,
                    &dir,
                    &receipt,
                    &loaded,
                    &paths,
                    direction,
                    after_removal,
                )
            })(),
        )?;
        Ok(result(transaction, direction.finished(), &receipt, false))
    }

    fn lock_migration(&self) -> Result<(PathBuf, WriterLock)> {
        let root = self.root.canonicalize()?;
        let lock =
            try_lock(&root).context("taking the Vault writer lock for WorkItem migration")?;
        crate::persistence::require_settled(&root)?;
        Ok((root, lock))
    }
}

fn result(
    id: Id,
    state: MigrationState,
    receipt: &Receipt,
    already_settled: bool,
) -> MigrationResult {
    MigrationResult {
        transaction: id,
        state,
        already_settled,
        items: receipt.items.iter().map(|row| row.id).collect(),
    }
}

fn report_interruption(id: Id, outcome: Result<()>) -> Result<()> {
    outcome.with_context(|| format!(
        "WorkItem migration {id} was interrupted or its final sync failed; run vault work-item migration-recover --transaction {id}"
    ))
}

fn load_payloads(dir: &Path, receipt: &Receipt) -> Result<Vec<Payload>> {
    receipt.items.iter().map(|row| payload(dir, row)).collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Direction {
    Apply,
    Rollback,
}

impl Direction {
    fn finished(self) -> MigrationState {
        match self {
            Self::Apply => MigrationState::Committed,
            Self::Rollback => MigrationState::RolledBack,
        }
    }
}

struct Paths {
    source: PathBuf,
    target: PathBuf,
}

fn preflight(
    root: &Path,
    receipt: &Receipt,
    payloads: &[Payload],
    direction: Direction,
    starting: bool,
) -> Result<Vec<Paths>> {
    let mut overlay = BTreeMap::new();
    let mut paths = Vec::new();
    let targets = entries(&root.join("work-items"))?;
    for (row, data) in receipt.items.iter().zip(payloads) {
        let source = row.inspect_source_path(root)?;
        let target = row.target(root);
        let name = target
            .file_name()
            .and_then(|n| n.to_str())
            .expect("UUID file");
        for path in &targets {
            ensure!(
                path == &target
                    || !path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|other| name.eq_ignore_ascii_case(other)),
                "WorkItem migration target conflicts with {}",
                path.display()
            );
        }
        let source_bytes = read_file(&source)?;
        let target_bytes = read_file(&target)?;
        for (path, actual, expected) in [
            (&source, &source_bytes, &data.original),
            (&target, &target_bytes, &data.native),
        ] {
            ensure!(
                actual.as_ref().is_none_or(|actual| actual == expected),
                "WorkItem migration conflict at {}: revision differs from its receipt",
                path.display()
            );
        }
        if starting {
            let applying = direction == Direction::Apply;
            ensure!(
                source_bytes.is_some() == applying && target_bytes.is_some() != applying,
                "WorkItem migration source or target changed at {}",
                row.id
            );
        }
        let rollback = direction == Direction::Rollback;
        ensure!(
            overlay
                .insert(
                    source.clone(),
                    (data.kind, rollback.then(|| data.original.clone()))
                )
                .is_none(),
            "duplicate source path in migration receipt"
        );
        overlay.insert(
            target.clone(),
            (Kind::WorkItem, (!rollback).then(|| data.native.clone())),
        );
        paths.push(Paths { source, target });
    }
    Vault::load_documents(root, &overlay)?
        .0
        .build(receipt.timezone, None)
        .context("validating projected WorkItem migration snapshot")?;
    Ok(paths)
}

fn finish(
    root: &Path,
    dir: &Path,
    receipt: &Receipt,
    payloads: &[Payload],
    paths: &[Paths],
    direction: Direction,
    mut after_removal: impl FnMut(&Path) -> Result<()>,
) -> Result<()> {
    let work_items = root.join("work-items");
    if direction == Direction::Apply {
        ensure_directory(&work_items)?;
    }
    for (path, data) in paths.iter().zip(payloads) {
        let (remove, removed_bytes, add, added_bytes) = match direction {
            Direction::Apply => (&path.source, &data.original, &path.target, &data.native),
            Direction::Rollback => (&path.target, &data.native, &path.source, &data.original),
        };
        if let Some(actual) = read_file(remove)? {
            ensure!(
                &actual == removed_bytes,
                "migration conflict at {}",
                remove.display()
            );
            fs::remove_file(remove).with_context(|| format!("removing {}", remove.display()))?;
        }
        let removed_parent = remove.parent().expect("document parent");
        if removed_parent.try_exists()? {
            sync(removed_parent)?;
        }
        after_removal(remove)?;
        let parent = add.parent().expect("document parent");
        match read_file(add)? {
            Some(actual) => ensure!(
                &actual == added_bytes,
                "migration conflict at {}",
                add.display()
            ),
            None => {
                let mut temp = NamedTempFile::new_in(dir)?;
                temp.write_all(added_bytes.as_bytes())?;
                temp.as_file().sync_all()?;
                rename_directory_noclobber(temp.path(), add)
                    .with_context(|| format!("publishing {}", add.display()))?;
            }
        }
        sync(parent)?;
    }
    if direction == Direction::Rollback
        && !receipt.work_items_existed
        && entries(&work_items)?.is_empty()
    {
        match fs::remove_dir(&work_items) {
            Ok(()) => sync(root)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("removing empty migration target directory"),
        }
    }
    Vault::load_documents(root, &BTreeMap::new())?
        .0
        .build(receipt.timezone, None)
        .context("validating published WorkItem migration snapshot")?;
    write_state(dir, direction.finished())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    const TASK: Id = Id::from_u128(2);
    const UNIT: Id = Id::from_u128(3);
    const TASK_PATH: &str = "projects/project/tasks/task.md";
    const UNIT_PATH: &str = "projects/project/units/unit.md";

    fn fixture(root: &Path) -> Result<()> {
        fs::create_dir_all(root.join("projects/project/tasks"))?;
        fs::create_dir_all(root.join("projects/project/units"))?;
        let project = Id::from_u128(1);
        fs::write(
            root.join("projects/project/project.md"),
            format!("---\nschema: mcbtodo.project/v1\nid: {project}\n---\n# Project\n"),
        )?;
        fs::write(
            root.join(TASK_PATH),
            format!(
                "---\nschema: mcbtodo.task/v1\nid: {TASK}\nproject_id: {project}\n---\r\n\r\n# Task\r\n\r\nOriginal notes\r\n"
            ),
        )?;
        fs::write(
            root.join(UNIT_PATH),
            format!(
                "---\nschema: mcbtodo.work-unit/v1\nid: {UNIT}\nproject_id: {project}\nparent_task_id: {TASK}\nestimated_minutes: 30\n---\n# Unit\n"
            ),
        )?;
        Ok(())
    }

    fn plan(root: &Path) -> Result<ReviewedWorkItemMigration> {
        Ok(ReviewedWorkItemMigration(serde_json::to_value(
            Vault::preview_reviewed_work_item_migration(root, chrono_tz::UTC)?,
        )?))
    }

    #[test]
    fn migration_reports_io_failure_and_rolls_back_the_partial_batch() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path();
        fixture(root)?;
        let store = VaultStore::new(root, chrono_tz::UTC);
        let original = fs::read(root.join(TASK_PATH))?;
        let error = store
            .apply_migration_with(
                plan(root)?,
                &BTreeSet::from([TASK, UNIT]),
                |root, _| {
                    let blocked = try_lock(root).unwrap_err();
                    assert_eq!(
                        blocked.downcast_ref::<io::Error>().unwrap().kind(),
                        io::ErrorKind::WouldBlock
                    );
                    Ok(())
                },
                |_| {
                    Err(io::Error::other("injected write failure after removing the source").into())
                },
            )
            .unwrap_err();
        let [(id, state)] = generation(root)?
            .into_iter()
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(state, MigrationState::Applying);
        assert!(format!("{error:#}").contains(&id.to_string()));
        assert!(format!("{error:#}").contains("injected write failure"));
        eprintln!("Injected apply failure: {error:#}");
        assert!(!root.join(TASK_PATH).exists());
        assert!(root.join(UNIT_PATH).exists());
        assert!(
            Vault::load(root, chrono_tz::UTC)
                .unwrap_err()
                .to_string()
                .contains(&id.to_string())
        );
        assert!(store.validate_staged_snapshot().is_err());
        let error = store
            .recover_migration_with(
                id,
                true,
                |_, _| Ok(()),
                |_| Err(io::Error::other("injected rollback write failure").into()),
            )
            .unwrap_err();
        assert!(format!("{error:#}").contains(&id.to_string()), "{error:#}");
        assert!(format!("{error:#}").contains("injected rollback write failure"));
        eprintln!("Injected rollback failure: {error:#}");
        assert_eq!(generation(root)?[&id], MigrationState::RollingBack);
        let failure = store
            .work_unit_completion_watermark()
            .expect_err("completion access cannot reopen an interrupted rollback");
        assert!(
            format!("{failure:#}").contains(&id.to_string()),
            "expected interrupted migration {id}, got {failure:#}"
        );
        let rolled_back = store.recover_work_item_migration(id, false, |_, _| Ok(()))?;
        assert_eq!(rolled_back.state, MigrationState::RolledBack);
        assert!(
            store
                .recover_work_item_migration(id, true, |_, _| Ok(()))?
                .already_settled
        );
        assert_eq!(fs::read(root.join(TASK_PATH))?, original);
        assert!(!root.join("work-items").exists());
        assert!(Vault::load(root, chrono_tz::UTC)?.work_item(TASK).is_none());
        store.validate_staged_snapshot()?;
        Ok(())
    }

    #[test]
    fn migration_child_exits_at_durable_boundary() -> Result<()> {
        let Some(root) = std::env::var_os("MCBTODO_TEST_MIGRATION_CHILD_ROOT") else {
            return Ok(());
        };
        let root = Path::new(&root);
        let store = VaultStore::new(root, chrono_tz::UTC);
        let mut removals = 0;
        store.apply_migration_with(
            plan(root)?,
            &BTreeSet::from([TASK, UNIT]),
            |_, _| Ok(()),
            |_| {
                removals += 1;
                if removals == 2 {
                    // No unwinding or drop. The first v2 file is published
                    // and the second v1 file is gone.
                    std::process::exit(73);
                }
                Ok(())
            },
        )?;
        bail!("the fault injector did not exit")
    }

    #[test]
    fn migration_recovers_cross_process_interruption_and_detects_conflicting_edits() -> Result<()> {
        let sandbox = tempfile::tempdir()?;
        let root = sandbox.path();
        fixture(root)?;
        let observed = plan(root)?;
        let store = VaultStore::new(root, chrono_tz::UTC);
        let exit = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "migration::tests::migration_child_exits_at_durable_boundary",
            ])
            .env("MCBTODO_TEST_MIGRATION_CHILD_ROOT", root)
            .status()?;
        assert_eq!(exit.code(), Some(73));
        eprintln!("Fixture process exited during apply: {exit}");
        let [(id, state)] = generation(root)?
            .into_iter()
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(state, MigrationState::Applying);
        assert!(!root.join(TASK_PATH).exists() && !root.join(UNIT_PATH).exists());
        let native_task = root.join("work-items").join(format!("{TASK}.md"));
        let native_unit = root.join("work-items").join(format!("{UNIT}.md"));
        assert!(!native_unit.exists());
        assert!(Vault::load(root, chrono_tz::UTC).is_err());

        fs::write(&native_unit, "conflicting file")?;
        let failure = store
            .recover_work_item_migration(id, false, |_, _| Ok(()))
            .unwrap_err();
        assert!(failure.to_string().contains("conflict"), "{failure:#}");
        assert_eq!(fs::read_to_string(&native_unit)?, "conflicting file");
        fs::remove_file(&native_unit)?;
        let done = store.recover_work_item_migration(id, false, |_, _| Ok(()))?;
        assert_eq!(done.state, MigrationState::Committed);
        let vault = Vault::load(root, chrono_tz::UTC)?;
        assert_eq!(vault.work_item(UNIT).unwrap().data.parent_id, Some(TASK));
        assert!(vault.task(TASK).is_none() && vault.work_unit(UNIT).is_none());
        let bytes = fs::read_to_string(&native_task)?;
        assert!(bytes.ends_with("\r\n# Task\r\n\r\nOriginal notes\r\n"));
        fs::write(&native_task, format!("{bytes}Later native edit\n"))?;
        assert!(
            store
                .apply_work_item_migration(observed, &BTreeSet::from([TASK, UNIT]), |_, _| {
                    bail!("an already-committed plan must only read its receipt")
                })?
                .already_settled
        );
        assert!(
            store
                .recover_work_item_migration(id, true, |_, _| Ok(()))
                .is_err()
        );
        assert!(fs::read_to_string(&native_task)?.ends_with("Later native edit\n"));
        assert!(Vault::load(root, chrono_tz::UTC)?.work_item(TASK).is_some());
        Ok(())
    }
}
