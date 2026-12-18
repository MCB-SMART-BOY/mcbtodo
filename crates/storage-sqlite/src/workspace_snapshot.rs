//! Standalone snapshots of the workspace's focus and workflow databases.

use std::{fs::File, io::Read, path::Path};

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{EvidenceRef, Id, WorkItem, WorkItemStatus};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension,
    backup::{Backup, StepResult},
};

use crate::{focus, run_store, schema_version};

/// Identifies the business store expected in a workspace snapshot.
#[derive(Clone, Copy)]
pub enum SnapshotKind {
    Focus,
    Workflow,
}

/// Copy a live database, including committed WAL data, into a standalone file.
///
/// The backup host owns the workspace lock and filesystem checks. It must
/// pre-create an empty destination file in a private staging directory.
pub fn capture(source: &Path, destination: &Path) -> Result<()> {
    let from = open(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut to = open(destination, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    ensure!(
        Backup::new(&from, &mut to)?.step(-1)? == StepResult::Done,
        "SQLite snapshot could not acquire its locks"
    );
    to.pragma_update(None, "journal_mode", "DELETE")?;
    to.close().map_err(|(_, error)| error)?;
    File::open(destination)?.sync_all()?;
    Ok(())
}

impl SnapshotKind {
    /// Inspect a private staged file whose directory has been checked for
    /// unexpected entries, including SQLite sidecars.
    pub fn validate(self, path: &Path) -> Result<()> {
        self.open_validated(path).map(drop)
    }

    pub(crate) fn open_validated(self, path: &Path) -> Result<Connection> {
        ensure!(
            path.is_file(),
            "expected database file at {}",
            path.display()
        );
        // SQLite may create WAL and shared-memory files even on read-only open.
        // SQLite's file format puts the write and read versions at offsets
        // 18 and 19. Both must be 1 for a standalone rollback-mode snapshot.
        let mut header = [0; 20];
        File::open(path)?.read_exact(&mut header)?;
        ensure!(
            &header[..16] == b"SQLite format 3\0",
            "invalid SQLite snapshot header"
        );
        ensure!(header[18..] == [1, 1], "SQLite snapshot is not standalone");

        let db = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let result: String = db.pragma_query_value(None, "integrity_check", |row| row.get(0))?;
        ensure!(result == "ok", "SQLite integrity check failed: {result}");
        let broken_reference = db
            .pragma_query_value(None, "foreign_key_check", |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(2)?))
            })
            .optional()?;
        if let Some((child, parent)) = broken_reference {
            anyhow::bail!("SQLite foreign key check failed in {child}: missing {parent} record");
        }
        let table = match self {
            Self::Focus => "focus_sessions",
            Self::Workflow => "workflow_runs",
        };
        let matching: bool = db.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = ?1)",
            [table],
            |row| row.get(0),
        )?;
        ensure!(matching, "SQLite snapshot is missing the {table} table");
        match self {
            Self::Focus => {
                schema_version::FOCUS.check(&db, false)?;
                focus::validate_sessions(&db)?;
            }
            Self::Workflow => {
                let version = schema_version::WORKFLOW.check(&db, false)?;
                run_store::validate_history(&db)?;
                run_store::validate_schedules(&db)?;
                if version >= 2 {
                    run_store::validate_effects(&db)?;
                }
            }
        }
        Ok(db)
    }
}

fn open(path: &Path, access: OpenFlags) -> Result<Connection> {
    let db = Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NOFOLLOW)
        .with_context(|| format!("opening SQLite database {}", path.display()))?;
    db.pragma_update(None, "trusted_schema", false)?;
    Ok(db)
}

/// Focus commands and historical focus reports both resolve v1 WorkUnits.
pub fn check_work_item_migration_focus(path: &Path, items: &[WorkItem]) -> Result<()> {
    SnapshotKind::Focus.validate(path)?;
    let db = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut query = db.prepare(
        "SELECT DISTINCT work_unit_id FROM focus_sessions WHERE work_unit_id IS NOT NULL",
    )?;
    for id in query.query_map([], |row| row.get::<_, String>(0))? {
        let id = id?;
        let id: Id = id.parse()?;
        ensure!(
            !items.iter().any(|item| item.id == id),
            "WorkItem migration conflicts with a v1 focus session for {id}"
        );
    }
    Ok(())
}

/// Validate binding and step references using a standalone, checked snapshot.
/// The caller verifies publication for the returned revisions.
pub fn check_work_item_migration_workflow(path: &Path, items: &[WorkItem]) -> Result<Vec<String>> {
    SnapshotKind::Workflow.validate(path)?;
    let db = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut revisions = Vec::new();
    let has_rules: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='workflow_completion_rules')",
        [], |row| row.get(0),
    )?;
    for item in items {
        if has_rules && item.status != WorkItemStatus::Completed {
            let rule: Option<String> = db.query_row(
                "SELECT schedule_id FROM workflow_completion_rules WHERE work_unit_id=?1 LIMIT 1",
                [item.id.to_string()],
                |row| row.get(0),
            ).optional()?;
            ensure!(
                rule.is_none(),
                "WorkItem migration would disable completion rule {} for {}",
                rule.unwrap_or_default(),
                item.id
            );
        }
        for &EvidenceRef { run_id, step_index } in &item.evidence {
            use sha2::{Digest, Sha256};
            let (revision, trace, artifact): (String, String, Option<(String, Vec<u8>)>) = db
                .query_row(
                    "SELECT r.revision, s.trace, s.artifact_hash, a.data
                 FROM workflow_runs r JOIN workflow_steps s ON s.run_id=r.id
                 LEFT JOIN workflow_artifacts a ON a.sha256=s.artifact_hash
                 WHERE r.id=?1 AND s.position=?2",
                    rusqlite::params![run_id.to_string(), step_index],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get::<_, Option<String>>(2)?
                                .map(|hash| Ok::<_, rusqlite::Error>((hash, row.get(3)?)))
                                .transpose()?,
                        ))
                    },
                )
                .with_context(|| {
                    format!(
                        "missing Evidence for WorkItem {} at {run_id}:{step_index}",
                        item.id
                    )
                })?;
            let trace = run_store::decode_trace(&trace, run_id, step_index as usize)?;
            ensure!(
                trace.status == mcbtodo_workflow::NodeStatus::Succeeded
                    && item
                        .workflow_revision
                        .as_ref()
                        .is_none_or(|binding| binding.as_str() == revision),
                "unverifiable Evidence for WorkItem {} at {run_id}:{step_index}",
                item.id
            );
            if let Some((hash, data)) = artifact {
                ensure!(
                    hex::encode(Sha256::digest(data)) == hash,
                    "Evidence artifact digest mismatch for WorkItem {} at {run_id}:{step_index}",
                    item.id
                );
            }
            revisions.push(revision);
        }
    }
    Ok(revisions)
}
