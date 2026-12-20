//! Standalone snapshots of the workspace's focus and workflow databases.

use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{EvidenceRef, Id, WorkItem, WorkItemStatus};
use mcbtodo_platform::private_file::{check_private_file, metadata_if_present};
use mcbtodo_workflow::schedule::{ScheduleSummary, Trigger};
use rusqlite::{
    Connection, OpenFlags, OptionalExtension,
    backup::{Backup, StepResult},
    config::DbConfig,
};

use crate::{focus, run_store, schema_version};

/// Identifies the business store expected in a workspace snapshot.
#[derive(Clone, Copy)]
pub enum SnapshotKind {
    Focus,
    Workflow,
}

/// Capture an optional database while the caller holds the daemon state lock.
/// Reject unsafe files and orphaned sidecars before creating the destination.
pub fn capture_private(source: &Path, destination: &Path) -> Result<()> {
    let metadata = metadata_if_present(source)?;
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = source.as_os_str().to_os_string();
        sidecar.push(suffix);
        let sidecar = Path::new(&sidecar);
        if let Some(meta) = metadata_if_present(sidecar)? {
            check_private_file(&meta, sidecar)?;
            ensure!(
                metadata.is_some(),
                "orphaned SQLite sidecar {}",
                sidecar.display()
            );
        }
    }
    let Some(meta) = metadata else { return Ok(()) };
    check_private_file(&meta, source)?;
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(destination)
        .with_context(|| format!("creating {}", destination.display()))?;
    capture(source, destination)
}

/// Copy a live database, including committed WAL data, into a standalone file.
///
/// The caller has validated the source and exclusively created the destination.
fn capture(source: &Path, destination: &Path) -> Result<()> {
    let from = open(source, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    capture_from(&from, destination)
}

pub(crate) fn capture_from(from: &Connection, destination: &Path) -> Result<()> {
    let mut to = open(destination, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    ensure!(
        Backup::new(from, &mut to)?.step(-1)? == StepResult::Done,
        "SQLite snapshot could not acquire its locks"
    );
    to.pragma_update(None, "journal_mode", "DELETE")?;
    to.close().map_err(|(_, error)| error)?;
    File::open(destination)?.sync_all()?;
    Ok(())
}

/// Remove device grants from an existing, validated private workflow snapshot.
/// Never open the live RunStore here. Its startup recovery changes run history.
pub fn clear_script_authorizations(path: &Path) -> Result<usize> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o077 == 0,
        "expected a private workflow database copy"
    );
    check_standalone(path)?;
    let mut db = open(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    // A backup may contain extra schema objects. Don't let grant removal
    // invoke database-supplied code or cascade into unrelated business data.
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_TRIGGER, false)?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_ENABLE_FKEY, false)?;
    db.pragma_update(None, "synchronous", "FULL")?;
    let tx = db.transaction()?;
    schema_version::WORKFLOW.check(&tx, false)?;
    let ordinary: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_list
            WHERE schema='main' AND name='script_authorizations' AND type='table')
         AND NOT EXISTS(SELECT 1 FROM sqlite_schema
            WHERE type='trigger' AND instr(lower(sql), 'script_authorizations') > 0)",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        ordinary,
        "unexpected script_authorizations schema or trigger"
    );
    // Even an empty DELETE can advance SQLite's header change counter.
    let any: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM main.script_authorizations)",
        [],
        |row| row.get(0),
    )?;
    let removed = if any {
        tx.execute("DELETE FROM main.script_authorizations", [])?
    } else {
        0
    };
    tx.commit()?;
    db.close().map_err(|(_, error)| error)?;
    check_standalone(path)?;
    File::open(path)?.sync_all()?;
    Ok(removed)
}

pub(crate) fn check_standalone(path: &Path) -> Result<()> {
    ensure!(
        path.is_file(),
        "expected database file at {}",
        path.display()
    );
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = path.as_os_str().to_owned();
        sidecar.push(suffix);
        match std::fs::symlink_metadata(&sidecar) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
            Ok(_) => anyhow::bail!("unexpected SQLite sidecar {sidecar:?}"),
        }
    }
    // SQLite may create WAL and shared-memory files even on read-only open.
    // Its write and read versions at offsets 18 and 19 must both be 1.
    let mut header = [0; 20];
    File::open(path)?.read_exact(&mut header)?;
    ensure!(
        &header[..16] == b"SQLite format 3\0",
        "invalid SQLite snapshot header"
    );
    ensure!(header[18..] == [1, 1], "SQLite snapshot is not standalone");
    Ok(())
}

impl SnapshotKind {
    /// Inspect a private staged file whose directory has been checked for
    /// unexpected entries, including SQLite sidecars.
    pub fn validate(self, path: &Path) -> Result<()> {
        self.open_validated(path).map(drop)
    }

    pub(crate) fn open_validated(self, path: &Path) -> Result<Connection> {
        check_standalone(path)?;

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

/// Validate the standalone store against the revisions verified by the backup host.
/// Terminal runs and disabled schedules are history and need no executable code.
pub fn validate_workflow_snapshot(path: &Path, published: &BTreeSet<String>) -> Result<()> {
    use sha2::{Digest, Sha256};

    let db = SnapshotKind::Workflow.open_validated(path)?;
    // Several steps can share one artifact. Hash its bytes once, directly
    // from SQLite's row, even for completed workflows kept only as evidence.
    let mut artifacts = db.prepare("SELECT sha256, data FROM workflow_artifacts")?;
    let mut rows = artifacts.query([])?;
    while let Some(row) = rows.next()? {
        let hash = row.get_ref(0)?.as_str()?;
        let bytes = row.get_ref(1)?.as_blob()?;
        ensure!(
            hex::encode(Sha256::digest(bytes)) == hash,
            "workflow artifact digest mismatch for {hash}"
        );
    }

    let mut runs = db.prepare(
        "SELECT id, revision FROM workflow_runs
         WHERE state IN ('pending', 'waiting', 'running', 'cancelling')",
    )?;
    let mut rows = runs.query([])?;
    while let Some(row) = rows.next()? {
        let id = row.get_ref(0)?.as_str()?;
        let revision = row.get_ref(1)?.as_str()?;
        ensure!(
            published.contains(revision),
            "workflow run {id} requires missing published revision {revision}"
        );
    }

    // Dispatch uses the active rule tables. Check that they agree with what
    // the user will see when reviewing restored schedules before resuming.
    let mut schedules = db.prepare(
        "SELECT s.summary, d.upstream_revision, d.downstream_revision, c.work_unit_id, c.revision
         FROM workflow_schedules s
         LEFT JOIN workflow_dependency_rules d ON d.schedule_id = s.id
         LEFT JOIN workflow_completion_rules c ON c.schedule_id = s.id",
    )?;
    let mut rows = schedules.query([])?;
    while let Some(row) = rows.next()? {
        let schedule: ScheduleSummary = serde_json::from_str(row.get_ref(0)?.as_str()?)?;
        let id = schedule.id;
        let revision = schedule.revision.as_str();
        let mut dependency = (None, None);
        let mut completion = (None, None);
        if schedule.enabled {
            ensure!(
                published.contains(revision),
                "workflow schedule {id} requires missing published revision {revision}"
            );
            match &schedule.trigger {
                Trigger::Dependency { upstream_revision } => {
                    ensure!(
                        published.contains(upstream_revision),
                        "workflow schedule {id} requires missing upstream revision {upstream_revision}"
                    );
                    dependency = (Some(upstream_revision.as_str()), Some(revision));
                }
                Trigger::WorkUnitCompleted { work_unit_id } => {
                    completion = (Some(work_unit_id.to_string()), Some(revision));
                }
                Trigger::Interval { .. } | Trigger::Cron { .. } => {}
            }
        }
        let field = |i: usize| {
            row.get_ref(i)?
                .as_str_or_null()
                .map_err(rusqlite::Error::from)
        };
        ensure!(
            (field(1)?, field(2)?) == dependency
                && (field(3)?, field(4)?) == (completion.0.as_deref(), completion.1),
            "active workflow rules disagree with schedule {id}"
        );
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_ports::workflow::{
        ScriptAuthorizationStore, WorkflowProgressStore, WorkflowRunCatalog, WorkflowScheduleStore,
    };
    use mcbtodo_workflow::{
        RevisionStore, WorkflowDraft,
        run::RunState,
        schedule::{Missed, Overlap},
    };

    fn publish(state: &Path, name: &str) -> Result<String> {
        let graph = format!(
            "schema: mcbtodo.workflow/v1\nid: {name}\nname: Report\nentry: report\n\
             nodes:\n  report: {{kind: action, action: report.create}}\n\
             literals:\n  - {{to: {{node: report, port: summary}}, value: Completed}}\n"
        );
        let draft = WorkflowDraft::new(graph, Default::default())?;
        Ok(RevisionStore::new(state)
            .publish_draft(&draft)?
            .hash()
            .to_owned())
    }

    #[test]
    fn only_unfinished_runs_require_published_code_and_validation_never_recovers_them() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workflow.sqlite3");
        let revision = publish(dir.path(), "sample")?;
        let published = BTreeSet::from([revision.clone()]);
        let store = run_store::RunStore::open(&path)?;
        let id = Id::new_v4();
        let mut run = store.enqueue_if_absent(id, &revision, None)?;
        assert!(validate_workflow_snapshot(&path, &BTreeSet::new()).is_err());
        validate_workflow_snapshot(&path, &published)?;
        for state in [RunState::Waiting, RunState::Running, RunState::Cancelling] {
            store.transition(&run, state, Some("report"), None)?;
            let before = std::fs::read(&path)?;
            let error = validate_workflow_snapshot(&path, &BTreeSet::new()).unwrap_err();
            assert!(error.to_string().contains(&revision));
            validate_workflow_snapshot(&path, &published)?;
            assert_eq!(std::fs::read(&path)?, before);
            run = store.get(id)?.unwrap();
            assert_eq!(run.state, state);
        }
        store.transition(&run, RunState::Cancelled, None, None)?;
        validate_workflow_snapshot(&path, &BTreeSet::new())?;
        Ok(())
    }

    #[test]
    fn workflow_snapshot_detects_corrupt_artifact_bytes_even_with_intact_links() -> Result<()> {
        use mcbtodo_ports::workflow::WorkflowArtifact;

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workflow.sqlite3");
        let revision = publish(dir.path(), "sample")?;
        let store = run_store::RunStore::open(&path)?;
        let run = store.enqueue_if_absent(Id::new_v4(), &revision, None)?;
        store.append_host_step(
            &run,
            r#"{"node":"report","status":"succeeded","outcome":null,"inputs":{},"outputs":{},"reason":"done"}"#,
            Some(&WorkflowArtifact {
                bytes: b"Completed".to_vec(),
                media_type: "text/markdown",
            }),
        )?;
        let published = BTreeSet::from([revision]);
        validate_workflow_snapshot(&path, &published)?;
        Connection::open(&path)?.execute("UPDATE workflow_artifacts SET data=x'424144'", [])?;
        SnapshotKind::Workflow.validate(&path)?;
        let error = validate_workflow_snapshot(&path, &published).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("workflow artifact digest mismatch")
        );
        Ok(())
    }

    #[test]
    fn enabled_schedules_require_both_revisions_and_matching_dispatch_rules() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workflow.sqlite3");
        let upstream = publish(dir.path(), "upstream")?;
        let revision = publish(dir.path(), "report")?;
        let store = run_store::RunStore::open(&path)?;
        let mut schedule = ScheduleSummary {
            id: Id::new_v4(),
            revision: revision.clone(),
            trigger: Trigger::Dependency {
                upstream_revision: upstream.clone(),
            },
            missed: Missed::Skip,
            overlap: Overlap::Queue,
            enabled: true,
            next_at: None,
            missed_occurrences: 0,
            overlap_skipped: 0,
            cascade_skipped: 0,
        };
        store.insert_schedule(&schedule, None)?;
        let published = BTreeSet::from([upstream.clone(), revision.clone()]);
        validate_workflow_snapshot(&path, &published)?;
        for missing in [&upstream, &revision] {
            let mut partial = published.clone();
            partial.remove(missing);
            let error = validate_workflow_snapshot(&path, &partial).unwrap_err();
            assert!(error.to_string().contains(missing));
        }
        store.disable_schedule(schedule.id)?;
        validate_workflow_snapshot(&path, &BTreeSet::new())?;
        let anchor = chrono::Utc::now();
        schedule.id = Id::new_v4();
        schedule.trigger = Trigger::Interval {
            anchor,
            seconds: 60,
        };
        schedule.next_at = Some(anchor);
        store.insert_schedule(&schedule, None)?;
        validate_workflow_snapshot(&path, &published)?;
        assert!(validate_workflow_snapshot(&path, &BTreeSet::new()).is_err());
        store.disable_schedule(schedule.id)?;
        schedule.id = Id::new_v4();
        schedule.next_at = None;
        schedule.trigger = Trigger::WorkUnitCompleted {
            work_unit_id: Id::new_v4(),
        };
        store.insert_schedule(&schedule, Some(0))?;
        validate_workflow_snapshot(&path, &published)?;
        assert!(validate_workflow_snapshot(&path, &BTreeSet::new()).is_err());
        Connection::open(&path)?.execute(
            "UPDATE workflow_completion_rules SET revision=?1",
            [&upstream],
        )?;
        let error = validate_workflow_snapshot(&path, &published).unwrap_err();
        assert!(error.to_string().contains("rules disagree"));
        Ok(())
    }

    #[test]
    fn private_capture_rejects_untrusted_files_before_creating_the_copy() -> Result<()> {
        use mcbtodo_platform::private_file::open_private_file;
        use std::{
            fs,
            os::unix::fs::{PermissionsExt, symlink},
        };

        let dir = tempfile::tempdir()?;
        let source = dir.path().join("workflow.sqlite3");
        let copy = dir.path().join("copy.sqlite3");
        capture_private(&source, &copy)?;
        assert!(!copy.exists());
        for suffix in ["-shm", "-wal", "-journal"] {
            let sidecar = dir.path().join(format!("workflow.sqlite3{suffix}"));
            open_private_file(&sidecar)?;
            assert!(capture_private(&source, &copy).is_err());
            assert!(!copy.exists());
            fs::remove_file(sidecar)?;
        }

        drop(run_store::RunStore::open(&source)?);
        let wal = dir.path().join("workflow.sqlite3-wal");
        symlink(&source, &wal)?;
        assert!(capture_private(&source, &copy).is_err());
        fs::remove_file(&wal)?;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o644))?;
        assert!(capture_private(&source, &copy).is_err());
        assert!(!copy.exists());
        fs::set_permissions(&source, fs::Permissions::from_mode(0o600))?;
        fs::write(&copy, b"existing")?;
        assert!(capture_private(&source, &copy).is_err());
        assert_eq!(fs::read(copy)?, b"existing");
        Ok(())
    }

    #[test]
    fn grant_removal_is_standalone_idempotent_and_leaves_source_untouched() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("workflow.sqlite3");
        let store = run_store::RunStore::open(&source)?;
        store.set_authorization("release", "publish", true)?;
        store.set_authorization("release", "upload", true)?;
        let copy = dir.path().join("copy.sqlite3");
        capture_private(&source, &copy)?;
        assert_eq!(copy.metadata()?.mode() & 0o777, 0o600);
        SnapshotKind::Workflow.validate(&copy)?;

        assert_eq!(clear_script_authorizations(&copy)?, 2);
        let cleared = std::fs::read(&copy)?;
        assert_eq!(clear_script_authorizations(&copy)?, 0);
        assert_eq!(std::fs::read(&copy)?, cleared);
        SnapshotKind::Workflow.validate(&copy)?;
        let restored = run_store::RunStore::open(&copy)?;
        assert!(!restored.authorized("release", "publish")?);
        assert!(store.authorized("release", "publish")?);
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 2);
        Ok(())
    }

    #[test]
    fn grant_removal_rejects_missing_database_sidecars_and_grant_triggers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workflow.sqlite3");
        assert!(clear_script_authorizations(&path).is_err());
        assert!(!path.exists());
        let store = run_store::RunStore::open(&path)?;
        store.set_authorization("release", "upload", true)?;
        drop(store);
        let sidecar = dir.path().join("workflow.sqlite3-journal");
        std::fs::write(&sidecar, b"")?;
        assert!(clear_script_authorizations(&path).is_err());
        std::fs::remove_file(sidecar)?;
        let db = Connection::open(&path)?;
        db.execute_batch(
            "CREATE TRIGGER regrant AFTER DELETE ON script_authorizations BEGIN
                 INSERT INTO script_authorizations VALUES ('release', 'unreviewed');
                 DELETE FROM workflow_attempt_clock;
             END;",
        )?;
        drop(db);
        SnapshotKind::Workflow.validate(&path)?;
        let before = std::fs::read(&path)?;
        assert!(clear_script_authorizations(&path).is_err());
        assert_eq!(std::fs::read(&path)?, before);
        Ok(())
    }
}
