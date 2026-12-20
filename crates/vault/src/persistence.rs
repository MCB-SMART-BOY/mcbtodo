use std::{
    collections::BTreeSet,
    error::Error,
    fmt,
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use anyhow::{Context, Result, anyhow, ensure};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use mcbtodo_domain::{
    CalendarEvent, DependencyOperation, EvidenceRef, Id, InboxEntry, Project, Task, TaskGraph,
    TimeBlock, WorkItem, WorkItemDependencyEdit, WorkItemPatch, WorkItemPlanningEdit,
    WorkItemReadiness, WorkItemStatus, WorkUnit, WorkUnitCompleted, WorkUnitStatus,
    WorkflowRevisionHash, recurrence::Reminder, time::Deadline,
};
use mcbtodo_storage_sqlite::completion_journal::{CompletionJournal, PendingCompletion};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use crate::{CompletionEventRecord, Vault, document, is_kind};

mod daily;
#[cfg(unix)]
pub(crate) mod daily_state;
mod graph_batch;
pub(crate) mod undo;
pub use daily::DailyEdit;
pub(super) use daily::inbox_unit;
mod plan;
pub use graph_batch::{AddWorkUnitGraph, GRAPH_STAGE_PREFIX, NewWorkUnit};
pub(super) use plan::require_settled;
pub(super) const PLAN_FILE: &str = ".mcbtodo-plan.pending";
pub use plan::{CommitReceipt, PlanChange, PlanEdit, PlanPublication, PlanResult, PlanTimings};
mod scheduling;
mod task_effect;
mod work_item_batch;
pub use scheduling::{SCHEDULE_STAGE_PREFIX, ScheduleBlockChange, ScheduleDraft, ScheduleReview};
pub use task_effect::{TaskEffectEvent, TaskEffectObservation, TaskEffectTarget};
pub use work_item_batch::{
    BatchCommit, BatchDisposition, BatchReview, BatchRow, BatchTarget, BatchValues,
};

/// An opaque, byte-exact comparison token for one Markdown document.
/// Clone it from a validated `Vault` snapshot or a successful write result.
/// The token holds shared source bytes; use [`Self::digest`] for a fingerprint.
#[derive(Clone, PartialEq, Eq)]
pub struct Revision(Arc<str>);

impl Revision {
    pub(crate) fn from_source(source: String) -> Self {
        Self(source.into())
    }

    /// Returns the lowercase hexadecimal SHA-256 digest of the exact Markdown bytes.
    pub fn digest(&self) -> String {
        hex::encode(Sha256::digest(self.0.as_bytes()))
    }

    pub(crate) fn source_bytes(&self) -> &str {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use rusqlite::Connection;

    use super::*;

    const UNIT: Id = Id::from_u128(3);
    const DATABASE: &str = ".mcbtodo-events.sqlite3";
    const ROLLBACK: &str = ".mcbtodo-events.sqlite3-journal";

    #[cfg(unix)]
    #[test]
    fn work_item_is_published_under_the_root_locked_before_an_alias_is_retargeted() -> Result<()> {
        use std::os::unix::fs::symlink;

        let directory = tempfile::tempdir()?;
        let original = directory.path().join("original");
        let redirected = directory.path().join("redirected");
        let alias = directory.path().join("alias");
        fs::create_dir(&original)?;
        fs::create_dir(&redirected)?;
        symlink(&original, &alias)?;
        let id = Id::new_v4();
        let saved = VaultStore::new(&alias, chrono_tz::UTC).create_work_item_with(
            CreateWorkItem {
                item: WorkItem::new(id),
                title: "Under the locked root".into(),
                body: String::new(),
            },
            None,
            |root| {
                let guard = lock(root)?;
                assert_eq!(root, original.canonicalize()?);
                fs::remove_file(&alias)?;
                symlink(&redirected, &alias)?;
                Ok(guard)
            },
        )?;

        assert_eq!(
            saved.path,
            original.canonicalize()?.join(format!("work-items/{id}.md"))
        );
        assert!(
            Vault::load(&original, chrono_tz::UTC)?
                .work_item(id)
                .is_some()
        );
        assert!(!redirected.join("work-items").exists());
        Ok(())
    }

    #[test]
    fn last_guard_rejects_same_length_external_saves_during_staging() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().canonicalize()?.join("target.md");
        fs::write(&path, "first")?;
        let result = replace_checked(
            path.clone(),
            UNIT,
            &Revision::from_source("first".into()),
            Revision::from_source("local".into()),
            || {
                fs::write(&path, "other").unwrap();
                Ok(())
            },
        );
        assert!(matches!(
            result,
            Err(WriteError::StaleRevision { id: UNIT })
        ));
        assert_eq!(fs::read_to_string(&path)?, "other");
        assert_eq!(fs::read_dir(root.path())?.count(), 1);
        Ok(())
    }

    struct InterruptedCompletion {
        root: tempfile::TempDir,
        path: PathBuf,
        before: Revision,
        after: Revision,
        event: WorkUnitCompleted,
        origin: Id,
    }

    impl InterruptedCompletion {
        fn prepare() -> Self {
            Self::prepare_with_delivery(true)
        }

        fn prepare_with_delivery(trigger_workflows: bool) -> Self {
            let root = tempfile::tempdir().unwrap();
            let project = root.path().join("projects/project");
            fs::create_dir_all(project.join("tasks")).unwrap();
            fs::create_dir_all(project.join("units")).unwrap();
            let project_id = Id::from_u128(1);
            let task_id = Id::from_u128(2);
            fs::write(
                project.join("project.md"),
                format!("---\nschema: mcbtodo.project/v1\nid: {project_id}\n---\n\n# Project\n"),
            )
            .unwrap();
            fs::write(
                project.join("tasks/task.md"),
                format!(
                    "---\nschema: mcbtodo.task/v1\nid: {task_id}\nproject_id: {project_id}\n---\n\n# Task\n"
                ),
            )
            .unwrap();
            let path = project.join("units/unit.md");
            let before = Revision::from_source(format!(
                "---\nschema: mcbtodo.work-unit/v1\nid: {UNIT}\nproject_id: {project_id}\nparent_task_id: {task_id}\nstatus: todo\n---\n\n# Unit\n"
            ));
            fs::write(&path, before.0.as_bytes()).unwrap();
            let after =
                Revision::from_source(before.0.replace("status: todo", "status: completed"));
            let event = WorkUnitCompleted {
                event_id: Id::new_v4(),
                work_unit_id: UNIT,
                project_id,
                parent_task_id: task_id,
                occurred_at: Utc::now(),
                previous_status: WorkUnitStatus::Todo,
                evidence: Vec::new(),
            };
            let _lock = lock(root.path()).unwrap();
            let journal = CompletionJournal::open(root.path(), true).unwrap().unwrap();
            let origin = Id::new_v4();
            journal
                .prepare(
                    &event,
                    &before.digest(),
                    &after.digest(),
                    Some(origin),
                    trigger_workflows,
                )
                .unwrap();
            assert!(journal.events().unwrap().is_empty());
            Self {
                root,
                path,
                before,
                after,
                event,
                origin,
            }
        }

        fn store(&self) -> VaultStore {
            VaultStore::new(self.root.path(), chrono_tz::UTC)
        }

        fn publish_markdown(&self) {
            let _lock = lock(self.root.path()).unwrap();
            replace(self.path.clone(), UNIT, &self.before, self.after.clone()).unwrap();
        }

        fn validate_staged(&self) -> Result<()> {
            fs::remove_file(self.root.path().join(".mcbtodo-vault.lock")).unwrap();
            assert_staged_validation_preserves_files(&self.store())
        }
    }

    fn staged_files(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
        let mut files = BTreeMap::new();
        for entry in fs::read_dir(root).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                files.insert(path.clone(), None);
                files.extend(staged_files(&path));
            } else {
                files.insert(path.clone(), Some(fs::read(&path).unwrap()));
            }
        }
        files
    }

    fn assert_staged_validation_preserves_files(store: &VaultStore) -> Result<()> {
        let before = staged_files(&store.root);
        let result = store.validate_staged_snapshot();
        assert!(
            before == staged_files(&store.root),
            "snapshot files changed"
        );
        result
    }

    #[test]
    fn external_prerequisite_edit_aborts_prepared_completion() -> Result<()> {
        conflicting_prerequisites(1, &[0])
    }

    #[test]
    fn wide_completion_aborts_on_the_first_stale_prerequisite_in_document_order() -> Result<()> {
        // Uneven chunks. First change just the last input. Leave it stale
        // while introducing earlier conflicts in a worker and in the caller.
        conflicting_prerequisites(131, &[130, 65, 1])
    }

    fn conflicting_prerequisites(count: u128, edits: &[usize]) -> Result<()> {
        let fixture = InterruptedCompletion::prepare();
        let store = fixture.store();
        // Recover the fixture's interrupted event before taking the snapshot.
        drop(store.locked_snapshot()?);
        let deps: Vec<_> = (4..4 + count)
            .rev()
            .map(|i| Id::from_u128(i).to_string())
            .collect();
        for dep in &deps {
            let peer = fixture.path.with_file_name(format!("{dep}.md"));
            fs::write(
                peer,
                fixture.after.source_bytes().replace(&UNIT.to_string(), dep),
            )?;
        }
        fs::write(
            &fixture.path,
            fixture.before.source_bytes().replace(
                "status: todo",
                &format!("status: todo\ndepends_on: [{}]", deps.join(", ")),
            ),
        )?;
        let (lock, vault) = store.locked_snapshot()?;
        assert!(!vault.graph.blocked(UNIT));
        let revision = vault.revisions[&UNIT].clone();
        let publish = || {
            publish_completion(
                &lock,
                &vault,
                PersistedDocument {
                    path: fixture.path.clone(),
                    id: UNIT,
                    revision: revision.clone(),
                },
                Revision::from_source(
                    revision
                        .source_bytes()
                        .replace("todo\ndepends_on", "completed\ndepends_on"),
                ),
                &fixture.event,
                None,
                true,
            )
        };
        let journal = lock.completions.as_ref().unwrap();
        let dependencies = &vault.units[&UNIT].data.depends_on;
        for &index in edits {
            let dep = dependencies[index];
            let prior = vault.revisions[&dep].source_bytes();
            // A same-length edit that leaves the status unchanged still conflicts.
            let changed = if count == 1 {
                prior.replace("completed", "todo")
            } else {
                prior.replace("# Unit", "# Edit")
            };
            fs::write(&vault.units[&dep].path, changed)?;
            assert!(matches!(publish(), Err(WriteError::StaleRevision { id }) if id == dep));
            assert!(journal.pending()?.is_none());
            assert!(journal.events()?.is_empty());
            assert_eq!(fs::read_to_string(&fixture.path)?, revision.source_bytes());
        }
        for &index in edits {
            let dep = dependencies[index];
            fs::write(
                &vault.units[&dep].path,
                vault.revisions[&dep].source_bytes(),
            )?;
        }
        publish()?;
        assert!(journal.pending()?.is_none());
        assert_eq!(journal.events()?.len(), 1);
        Ok(())
    }

    #[test]
    fn completion_snapshot_accepts_vault_without_an_event_store() {
        let root = tempfile::tempdir().unwrap();
        let store = VaultStore::new(root.path(), chrono_tz::UTC);
        assert_staged_validation_preserves_files(&store).unwrap();
    }

    #[test]
    fn completion_snapshot_rejects_invalid_markdown_without_an_event_store() {
        let root = tempfile::tempdir().unwrap();
        let calendar = root.path().join("calendar");
        fs::create_dir(&calendar).unwrap();
        fs::write(calendar.join("invalid.md"), "Missing front matter").unwrap();
        let store = VaultStore::new(root.path(), chrono_tz::UTC);
        let error = assert_staged_validation_preserves_files(&store).unwrap_err();
        assert!(format!("{error:#}").contains("invalid.md"));
    }

    #[test]
    fn completion_snapshot_accepts_pending_before_markdown_publication() {
        InterruptedCompletion::prepare().validate_staged().unwrap();
    }

    #[test]
    fn completion_snapshot_accepts_pending_after_markdown_publication() {
        let interrupted = InterruptedCompletion::prepare();
        interrupted.publish_markdown();
        interrupted.validate_staged().unwrap();
    }

    #[test]
    fn completion_snapshot_rejects_a_pending_digest_conflict() {
        let interrupted = InterruptedCompletion::prepare();
        fs::write(
            &interrupted.path,
            format!("{}\nHuman edit.\n", interrupted.after.0),
        )
        .unwrap();
        let error = interrupted.validate_staged().unwrap_err();
        assert!(matches!(
            error.downcast_ref::<WriteError>(),
            Some(WriteError::CompletionRecoveryConflict { id: UNIT, .. })
        ));
    }

    #[test]
    fn completion_snapshot_accepts_committed_events_after_markdown_edits() {
        let interrupted = InterruptedCompletion::prepare();
        interrupted.publish_markdown();
        assert_eq!(
            interrupted.store().work_unit_completed_events().unwrap(),
            std::slice::from_ref(&interrupted.event)
        );
        fs::write(
            &interrupted.path,
            format!("{}\nHuman edit.\n", interrupted.after.0),
        )
        .unwrap();
        interrupted.validate_staged().unwrap();
    }

    #[test]
    fn completion_snapshot_rejects_an_invalid_committed_event() {
        let interrupted = InterruptedCompletion::prepare();
        let db = rusqlite::Connection::open(interrupted.root.path().join(DATABASE)).unwrap();
        db.execute(
            "UPDATE work_unit_completions SET pending = 0, event = '{}'",
            [],
        )
        .unwrap();
        db.close().unwrap();
        assert!(interrupted.validate_staged().is_err());
    }

    #[test]
    fn completion_reuses_an_empty_rollback_file_across_recovery() -> Result<()> {
        let interrupted = InterruptedCompletion::prepare();
        let rollback = interrupted.root.path().join(ROLLBACK);
        assert_eq!(fs::metadata(&rollback)?.len(), 0);
        interrupted.publish_markdown();
        let store = interrupted.store();
        let events = store.work_unit_completed_events()?;
        assert_eq!(events.as_slice(), std::slice::from_ref(&interrupted.event));
        assert_eq!(fs::metadata(&rollback)?.len(), 0);
        // A clean rollback file may be missing after a backup or cleanup.
        fs::remove_file(&rollback)?;
        assert_eq!(store.work_unit_completed_events()?, events);
        Ok(())
    }

    #[test]
    fn completion_snapshot_rejects_an_orphan_rollback_journal() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join(ROLLBACK), b"orphan journal").unwrap();
        let store = VaultStore::new(root.path(), chrono_tz::UTC);
        assert!(assert_staged_validation_preserves_files(&store).is_err());
    }

    #[test]
    fn completion_snapshot_rejects_wal_sidecars() {
        let interrupted = InterruptedCompletion::prepare();
        fs::write(interrupted.root.path().join(format!("{DATABASE}-wal")), []).unwrap();
        assert!(interrupted.validate_staged().is_err());
    }

    #[test]
    fn completion_snapshot_rejects_super_journal_framing() {
        let interrupted = InterruptedCompletion::prepare();
        // This synthetic footer has zero length and no filename.
        let mut footer = [0_u8; 16];
        footer[8..].copy_from_slice(&[0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7]);
        fs::write(interrupted.root.path().join(ROLLBACK), footer).unwrap();
        let error = interrupted.validate_staged().unwrap_err();
        assert!(format!("{error:#}").contains("super-journal"));
        for apply in [false, true] {
            let error = interrupted
                .store()
                .upgrade_completion_journal(apply)
                .unwrap_err();
            assert!(format!("{error:#}").contains("super-journal"));
            assert_eq!(
                fs::read(interrupted.root.path().join(ROLLBACK)).unwrap(),
                footer
            );
        }
    }

    #[test]
    fn completion_upgrade_refuses_invisible_or_ambiguous_history() -> Result<()> {
        for corrupt in [
            "UPDATE work_unit_completions SET sequence=0",
            "DROP INDEX completion_event_identity",
            "DROP INDEX one_pending_completion;
             CREATE UNIQUE INDEX one_pending_completion ON work_unit_completions(sequence) WHERE pending=1",
            "UPDATE work_unit_completions SET pending=0;
             INSERT INTO work_unit_completions(event,before_digest,after_digest,pending,trigger_workflows)
              SELECT json_set(event,'$.event_id',replace(json_extract(event,'$.event_id'),'-','')),
                     before_digest,after_digest,0,1 FROM work_unit_completions",
        ] {
            let interrupted = InterruptedCompletion::prepare();
            let database = interrupted.root.path().join(DATABASE);
            Connection::open(&database)?.execute_batch(corrupt)?;
            let before = fs::read(&database)?;
            let store = interrupted.store();
            for apply in [false, true] {
                assert!(store.upgrade_completion_journal(apply).is_err(), "{corrupt}");
                assert_eq!(fs::read(&database)?, before);
            }
        }
        Ok(())
    }

    #[test]
    fn completion_snapshot_recovers_a_hot_journal_on_a_disposable_copy() {
        let interrupted = InterruptedCompletion::prepare();
        let database = interrupted.root.path().join(DATABASE);
        let rollback = interrupted.root.path().join(ROLLBACK);
        let mut db = rusqlite::Connection::open(&database).unwrap();
        let tx = db.transaction().unwrap();
        // Valid JSON so SQLite can index it, but not a valid completion event.
        let invalid_event = r#"{"uncommitted":"invalid event"}"#;
        tx.execute(
            "UPDATE work_unit_completions SET event = ?1",
            [invalid_event],
        )
        .unwrap();
        tx.cache_flush().unwrap();
        let hot_database = fs::read(&database).unwrap();
        let hot_rollback = fs::read(&rollback).unwrap();
        assert!(
            hot_database
                .windows(invalid_event.len())
                .any(|bytes| bytes == invalid_event.as_bytes()),
            "the test requires an uncommitted change on disk"
        );
        tx.rollback().unwrap();
        db.close().unwrap();

        // Re-create the file pair left by an interruption after the page was flushed.
        fs::write(&database, hot_database).unwrap();
        fs::write(&rollback, hot_rollback).unwrap();
        interrupted.validate_staged().unwrap();
    }

    #[test]
    fn revision_digest_is_lowercase_sha256() {
        assert_eq!(
            Revision::from_source("abc".into()).digest(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn completion_watermark_reports_contention_without_waiting() {
        let root = tempfile::tempdir().unwrap();
        let held = lock(root.path()).unwrap();
        let store = VaultStore::new(root.path(), chrono_tz::UTC);
        let (send, receive) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            send.send(store.work_unit_completion_watermark()).unwrap();
        });
        let result = receive.recv_timeout(std::time::Duration::from_secs(2));
        drop(held);
        reader.join().unwrap();
        assert!(matches!(
            result.expect("watermark waited for the writer lock"),
            Err(WriteError::Storage(error))
                if error.downcast_ref::<io::Error>().map(io::Error::kind)
                    == Some(io::ErrorKind::WouldBlock)
        ));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn writer_lock_is_released_while_an_inherited_descriptor_is_open() -> Result<()> {
        let root = tempfile::tempdir()?;
        for acquire in [lock, try_lock] {
            let held = acquire(root.path())?;
            // Like a child before exec, this descriptor shares the writer's open file description.
            let inherited = held.0.try_clone()?;
            let blocked = try_lock(root.path()).expect_err("the writer still holds the lock");
            assert_eq!(
                blocked.downcast_ref::<io::Error>().map(io::Error::kind),
                Some(io::ErrorKind::WouldBlock)
            );
            drop(held);
            let _next = try_lock(root.path()).context("reacquiring after the writer returned")?;
            drop(inherited);
        }
        Ok(())
    }

    #[test]
    fn completion_watermark_and_page_are_empty_without_an_event_store() {
        let root = tempfile::tempdir().unwrap();
        let store = VaultStore::new(root.path(), chrono_tz::UTC);
        assert_eq!(store.work_unit_completion_watermark().unwrap(), 0);
        assert!(store.work_unit_completion_page(0).unwrap().is_empty());
        assert!(!root.path().join(DATABASE).exists());
    }

    #[test]
    fn completion_watermark_reconciles_before_returning_the_latest_sequence() {
        let interrupted = InterruptedCompletion::prepare();
        let unpublished = InterruptedCompletion::prepare();
        interrupted.publish_markdown();
        assert_eq!(
            interrupted
                .store()
                .work_unit_completion_watermark()
                .unwrap(),
            1
        );
        assert_eq!(
            unpublished
                .store()
                .work_unit_completion_watermark()
                .unwrap(),
            0
        );
        let journal = CompletionJournal::open(unpublished.root.path(), false)
            .unwrap()
            .unwrap();
        assert!(journal.pending().unwrap().is_none());
    }

    #[test]
    fn completion_page_reconciles_a_pending_publication() {
        let interrupted = InterruptedCompletion::prepare();
        interrupted.publish_markdown();
        let records = interrupted
            .store()
            .with_completion_origin(Id::new_v4())
            .work_unit_completion_export_page(0)
            .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].origin_device_id, Some(interrupted.origin));
        assert_eq!(
            interrupted.store().work_unit_completion_page(0).unwrap(),
            [(1, interrupted.event)]
        );
    }

    #[test]
    fn unsupported_completion_journals_are_rejected_without_rewriting_them() {
        for version in [1, 2, 4] {
            let interrupted = InterruptedCompletion::prepare();
            let database = interrupted.root.path().join(DATABASE);
            Connection::open(&database)
                .unwrap()
                .pragma_update(None, "user_version", version)
                .unwrap();
            let original = fs::read(&database).unwrap();
            assert!(interrupted.store().work_unit_completed_events().is_err());
            assert!(interrupted.validate_staged().is_err());
            assert_eq!(original, fs::read(&database).unwrap());
        }
    }

    #[test]
    fn native_dependency_edits_leave_pending_legacy_completion_for_its_existing_reader() {
        let interrupted = InterruptedCompletion::prepare();
        interrupted.publish_markdown();
        let id = Id::from_u128(4);
        let root = interrupted.root.path();
        fs::create_dir(root.join("work-items")).unwrap();
        let path = root.join("work-items/native.md");
        fs::write(
            &path,
            format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\n---\n\n# Native\n"),
        )
        .unwrap();
        let revision = Vault::load(root, chrono_tz::UTC)
            .unwrap()
            .revision(id)
            .unwrap()
            .digest();
        let edit = WorkItemDependencyEdit {
            operation: DependencyOperation::Add,
            prerequisite_id: UNIT,
        };
        let journal_before = fs::read(root.join(DATABASE)).unwrap();
        let store = interrupted.store();
        assert!(matches!(
            store.edit_work_item_dependency(id, "stale", edit, false),
            Err(WriteError::StaleRevision { .. })
        ));
        store
            .edit_work_item_dependency(id, &revision, edit, false)
            .unwrap();
        assert_eq!(fs::read(root.join(DATABASE)).unwrap(), journal_before);
        assert_eq!(
            fs::read_to_string(&interrupted.path).unwrap(),
            interrupted.after.0.as_ref()
        );
        assert_eq!(
            store.work_unit_completed_events().unwrap(),
            [interrupted.event]
        );
    }

    #[test]
    fn version_one_pending_completion_migrates_without_assigning_an_origin() {
        let interrupted = InterruptedCompletion::prepare();
        let database = interrupted.root.path().join(DATABASE);
        let old_db = Connection::open(&database).unwrap();
        old_db
            .execute_batch(
                "DROP INDEX completion_event_identity;
                 DROP INDEX completion_workflow_delivery;
                 ALTER TABLE work_unit_completions DROP COLUMN trigger_workflows;
                 ALTER TABLE work_unit_completions DROP COLUMN origin_device_id;
                 PRAGMA user_version = 1;",
            )
            .unwrap();
        drop(old_db);
        interrupted.publish_markdown();
        assert!(interrupted.validate_staged().is_err());
        let store = interrupted.store().with_completion_origin(Id::new_v4());
        let before = staged_files(&store.root);
        assert_eq!(
            store
                .upgrade_completion_journal(false)
                .unwrap()
                .source_version,
            1
        );
        assert_eq!(staged_files(&store.root), before);
        assert!(store.work_unit_completion_export_page(0).is_err());
        assert_eq!(
            store
                .upgrade_completion_journal(true)
                .unwrap()
                .source_version,
            1
        );
        assert_eq!(
            store
                .upgrade_completion_journal(true)
                .unwrap()
                .source_version,
            3
        );
        let page = store.work_unit_completion_export_page(0).unwrap();
        assert_eq!(page.len(), 1);
        assert_eq!(page[0].sequence, 1);
        assert_eq!(page[0].event, interrupted.event);
        assert_eq!(page[0].observed_revision, interrupted.before.digest());
        assert_eq!(page[0].origin_device_id, None);
        let current_db = Connection::open(database).unwrap();
        let version: i64 = current_db
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 3);
        assert_eq!(
            store.work_unit_completion_page(0).unwrap(),
            [(1, interrupted.event)]
        );
    }

    #[test]
    fn version_two_journal_retains_origin_and_workflow_delivery() {
        let interrupted = InterruptedCompletion::prepare();
        let database = interrupted.root.path().join(DATABASE);
        Connection::open(&database)
            .unwrap()
            .execute_batch(
                "DROP INDEX completion_event_identity;
             DROP INDEX completion_workflow_delivery;
             ALTER TABLE work_unit_completions DROP COLUMN trigger_workflows;
             PRAGMA user_version = 2;",
            )
            .unwrap();
        let store = interrupted.store();
        assert!(store.work_unit_completion_page(0).is_err());
        let before = staged_files(&store.root);
        assert_eq!(
            store
                .upgrade_completion_journal(false)
                .unwrap()
                .source_version,
            2
        );
        assert_eq!(staged_files(&store.root), before);
        fs::write(&interrupted.path, format!("{}\nedit", interrupted.before.0)).unwrap();
        assert!(store.upgrade_completion_journal(false).is_err());
        assert!(store.upgrade_completion_journal(true).is_err());
        // The failed transaction must not leave v3 columns or indexes behind.
        fs::write(&interrupted.path, &*interrupted.before.0).unwrap();
        interrupted.publish_markdown();
        assert_eq!(
            store
                .upgrade_completion_journal(true)
                .unwrap()
                .source_version,
            2
        );
        assert_eq!(
            store.work_unit_completion_export_page(0).unwrap()[0].origin_device_id,
            Some(interrupted.origin)
        );
        assert_eq!(
            store.work_unit_completion_page(0).unwrap(),
            [(1, interrupted.event)]
        );
    }

    #[test]
    fn import_recovers_both_pending_states_without_workflow_delivery() {
        for already_published in [false, true] {
            let interrupted = InterruptedCompletion::prepare_with_delivery(false);
            if already_published {
                interrupted.publish_markdown();
            }
            let store = interrupted.store();
            let revision = interrupted.before.digest();
            let origin = Some(interrupted.origin);
            assert_eq!(
                store
                    .import_work_unit_completion(&interrupted.event, &revision, origin)
                    .unwrap(),
                !already_published
            );
            assert!(
                !store
                    .import_work_unit_completion(&interrupted.event, &revision, origin)
                    .unwrap()
            );
            assert_eq!(
                fs::read_to_string(interrupted.path).unwrap(),
                &*interrupted.after.0
            );
            assert!(store.work_unit_completion_page(0).unwrap().is_empty());
            let page = store.work_unit_completion_export_page(0).unwrap();
            assert_eq!(page.len(), 1);
            assert_eq!(page[0].event, interrupted.event);
            assert_eq!(page[0].origin_device_id, origin);
        }
    }

    #[test]
    fn import_cannot_change_evidence_or_use_a_stale_revision() {
        let interrupted = InterruptedCompletion::prepare();
        let store = interrupted.store();
        let mut event = interrupted.event.clone();
        event.evidence.push(EvidenceRef {
            run_id: Id::new_v4(),
            step_index: 0,
        });
        let revision = interrupted.before.digest();
        assert!(matches!(
            store.import_work_unit_completion(&event, &revision, None),
            Err(WriteError::InvalidDocument(error)) if error.to_string().contains("evidence references")
        ));
        assert!(matches!(
            store.import_work_unit_completion(&interrupted.event, "invalid", None),
            Err(WriteError::StaleRevision { id: UNIT })
        ));
        assert!(
            store
                .work_unit_completion_export_page(0)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            fs::read_to_string(interrupted.path).unwrap(),
            &*interrupted.before.0
        );
    }

    #[test]
    fn completion_snapshot_rejects_a_malformed_origin_identity() {
        let interrupted = InterruptedCompletion::prepare();
        interrupted.publish_markdown();
        let db = Connection::open(interrupted.root.path().join(DATABASE)).unwrap();
        db.execute(
            "UPDATE work_unit_completions SET origin_device_id = 'invalid'",
            [],
        )
        .unwrap();
        drop(db);
        let error = interrupted.validate_staged().unwrap_err();
        assert!(format!("{error:#}").contains("invalid completion origin device identity"));
    }

    #[test]
    fn completion_pages_are_bounded_and_resume_after_an_exclusive_cursor() {
        let interrupted = InterruptedCompletion::prepare();
        let expected: Vec<_> = (1_i64..=129)
            .map(|sequence| {
                let event = WorkUnitCompleted {
                    event_id: Id::new_v4(),
                    ..interrupted.event.clone()
                };
                (sequence, event)
            })
            .collect();
        {
            let _lock = lock(interrupted.root.path()).unwrap();
            let journal = CompletionJournal::open(interrupted.root.path(), false)
                .unwrap()
                .unwrap();
            journal.abort().unwrap();
            let before = interrupted.before.digest();
            let after = interrupted.after.digest();
            for (_, event) in &expected {
                journal.prepare(event, &before, &after, None, true).unwrap();
                journal.commit().unwrap();
            }
        }

        let store = interrupted.store();
        assert_eq!(store.work_unit_completion_watermark().unwrap(), 129);
        assert_eq!(store.work_unit_completion_page(0).unwrap(), expected[..64]);
        assert_eq!(
            store.work_unit_completion_page(64).unwrap(),
            expected[64..128]
        );
        assert_eq!(
            store.work_unit_completion_page(128).unwrap(),
            expected[128..]
        );
        assert!(store.work_unit_completion_page(129).unwrap().is_empty());
    }

    #[test]
    fn recovery_discards_intent_before_markdown_publication() {
        let interrupted = InterruptedCompletion::prepare();
        assert!(
            interrupted
                .store()
                .work_unit_completed_events()
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            fs::read(&interrupted.path).unwrap(),
            interrupted.before.0.as_bytes()
        );
        interrupted
            .store()
            .complete_work_unit(CompleteWorkUnit {
                id: UNIT,
                expected_revision: interrupted.before.clone(),
            })
            .unwrap();
        let events = interrupted.store().work_unit_completed_events().unwrap();
        assert_eq!(events.len(), 1);
        assert_ne!(events[0].event_id, interrupted.event.event_id);
    }

    #[test]
    fn recovery_commits_the_original_event_after_markdown_publication() {
        let interrupted = InterruptedCompletion::prepare();
        interrupted.publish_markdown();
        // A retry with a current revision reconciles before applying its no-op.
        interrupted
            .store()
            .complete_work_unit(CompleteWorkUnit {
                id: UNIT,
                expected_revision: interrupted.after.clone(),
            })
            .unwrap();
        assert_eq!(
            interrupted.store().work_unit_completed_events().unwrap(),
            [interrupted.event]
        );
    }

    #[test]
    fn recovery_retains_an_ambiguous_event_and_preserves_the_human_edit() {
        let interrupted = InterruptedCompletion::prepare();
        interrupted.publish_markdown();
        let edited = format!("{}\nHuman edit.\n", interrupted.after.0);
        fs::write(&interrupted.path, &edited).unwrap();
        let store = interrupted.store();
        assert!(matches!(
            store.work_unit_completed_events(),
            Err(WriteError::CompletionRecoveryConflict { id: UNIT, .. })
        ));
        assert!(matches!(
            store.complete_work_unit(CompleteWorkUnit {
                id: UNIT,
                expected_revision: Revision::from_source(edited.clone()),
            }),
            Err(WriteError::CompletionRecoveryConflict { id: UNIT, .. })
        ));
        assert_eq!(fs::read_to_string(&interrupted.path).unwrap(), edited);
        fs::write(&interrupted.path, interrupted.after.0.as_bytes()).unwrap();
        assert_eq!(
            store.work_unit_completed_events().unwrap(),
            [interrupted.event]
        );
    }
}

impl fmt::Debug for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Revision").finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct CaptureTask {
    pub task: Task,
    pub title: String,
    /// Markdown after the generated title, included verbatim.
    pub body: String,
    /// Revision of the destination Project document.
    pub expected_revision: Revision,
}

#[derive(Debug)]
pub struct CaptureInboxEntry {
    pub entry: InboxEntry,
    pub title: String,
    pub body: String,
}

#[derive(Debug)]
pub struct CreateWorkItem {
    pub item: WorkItem,
    pub title: String,
    pub body: String,
}

#[derive(Debug)]
pub struct TriageInboxEntry {
    pub id: Id,
    pub project_id: Id,
    pub expected_revision: Revision,
}

/// The exact v1 publication bytes are also the retry token for interrupted triage.
pub(super) fn inbox_task_source(
    entry: &InboxEntry,
    source: &str,
    project_id: Id,
) -> Result<document::Rendered> {
    let (title, body) = document::inbox_task_content(source)?;
    let mut task = Task::new(entry.task_id(), project_id);
    task.tags = entry.tags.clone();
    document::render("mcbtodo.task/v1", &task, &title, &body)
}

#[derive(Debug)]
pub struct MaterializeTaskOccurrences {
    pub template_id: Id,
    pub window: mcbtodo_domain::time::DateSpan,
    pub expected_revision: Revision,
}

#[derive(Debug)]
pub struct CompleteWorkUnit {
    pub id: Id,
    /// Revision of the WorkUnit document.
    pub expected_revision: Revision,
}

#[derive(Debug)]
pub struct BindWorkflow {
    pub work_unit_id: Id,
    pub workflow_revision: WorkflowRevisionHash,
    /// Revision of the WorkUnit receiving the binding.
    pub expected_revision: Revision,
}

#[derive(Debug)]
pub struct CreateTimeBlock {
    pub work_unit_id: Id,
    pub block: TimeBlock,
    /// Revision of the WorkUnit receiving the block.
    pub expected_revision: Revision,
}

#[derive(Debug)]
pub struct SetDeadline {
    pub id: Id,
    pub deadline: Option<Deadline>,
    /// Revision of the Project, Task or WorkUnit document.
    pub expected_revision: Revision,
}

#[derive(Debug)]
pub struct SetWorkUnitDependencies {
    pub work_unit_id: Id,
    pub depends_on: Vec<Id>,
    pub expected_revision: Revision,
}

#[derive(Debug)]
pub struct CreateProject {
    pub project: Project,
    /// Single directory name under `projects/`. Defaults to the project UUID.
    pub slug: Option<String>,
    pub title: String,
    pub body: String,
}

#[derive(Debug)]
pub struct CreateEvent {
    pub event: CalendarEvent,
    pub title: String,
    pub body: String,
}

#[derive(Debug)]
pub struct CreateReminder {
    pub reminder: Reminder,
    pub title: String,
    pub body: String,
}

#[derive(Debug)]
pub struct CreateWorkUnit {
    pub unit: WorkUnit,
    pub title: String,
    pub body: String,
    /// Revision of the parent Task.
    pub expected_revision: Revision,
}

#[derive(Debug, Clone)]
pub struct PersistedDocument {
    pub id: Id,
    pub path: PathBuf,
    pub revision: Revision,
}

#[derive(Debug)]
pub enum WriteError {
    ProjectNotFound {
        id: Id,
    },
    TaskNotFound {
        id: Id,
    },
    InboxEntryNotFound {
        id: Id,
    },
    WorkUnitNotFound {
        id: Id,
    },
    NativeWorkItemRequired {
        id: Id,
    },
    UnsupportedWorkItemField {
        id: Id,
        field: &'static str,
    },
    WorkItemBlocked {
        id: Id,
        prerequisites: Vec<Id>,
    },
    InvalidWorkItemTransition {
        id: Id,
        from: WorkItemStatus,
        to: WorkItemStatus,
    },
    DeadlineTargetNotFound {
        id: Id,
    },
    ReminderTargetNotFound {
        id: Id,
    },
    StaleRevision {
        id: Id,
    },
    DuplicateId {
        id: Id,
    },
    DestinationExists {
        path: PathBuf,
    },
    Blocked {
        id: Id,
    },
    Cancelled {
        id: Id,
    },
    CompletionRecoveryConflict {
        id: Id,
        before: String,
        after: String,
    },
    CompletionIdentityConflict {
        event_id: Id,
    },
    BatchUncertain(anyhow::Error),
    FilingUncertain {
        entry: Id,
        work: Id,
        source: anyhow::Error,
    },
    InvalidVault(anyhow::Error),
    InvalidDocument(anyhow::Error),
    Storage(anyhow::Error),
    /// The file is visible at its destination, but durability could not be
    /// confirmed. A prepared completion may still need reconciliation.
    PublishedButNotSynced {
        document: PersistedDocument,
        source: io::Error,
    },
    /// The directory swap succeeded, but durability or the final directory
    /// check failed. Do not replay the batch.
    GraphPublicationUncertain {
        directory: PathBuf,
        source: anyhow::Error,
    },
    /// The calendar directory swap succeeded, but durability could not be confirmed.
    CalendarPublicationUncertain {
        directory: PathBuf,
        source: anyhow::Error,
    },
    ScheduleRejected(Box<mcbtodo_domain::scheduling::CommitVerification>),
    SchedulePublicationUncertain {
        directory: PathBuf,
        source: anyhow::Error,
    },
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProjectNotFound { id } => write!(f, "project {id} was not found"),
            Self::TaskNotFound { id } => write!(f, "task {id} was not found"),
            Self::InboxEntryNotFound { id } => write!(f, "inbox entry {id} was not found"),
            Self::WorkUnitNotFound { id } => write!(f, "work unit {id} was not found"),
            Self::NativeWorkItemRequired { id } => write!(f, "native WorkItem {id} was not found"),
            Self::UnsupportedWorkItemField { id, field } => {
                write!(f, "WorkItem {id} does not support editing {field}")
            }
            Self::WorkItemBlocked { id, prerequisites } => {
                write!(f, "WorkItem {id} is blocked by incomplete prerequisites")?;
                for prerequisite in prerequisites {
                    write!(f, " {prerequisite}")?;
                }
                Ok(())
            }
            Self::InvalidWorkItemTransition { id, from, to } => {
                write!(f, "WorkItem {id} cannot transition from {from:?} to {to:?}")
            }
            Self::DeadlineTargetNotFound { id } => {
                write!(f, "project, task or work unit {id} was not found")
            }
            Self::ReminderTargetNotFound { id } => {
                write!(f, "reminder Task or WorkUnit target {id} was not found")
            }
            Self::StaleRevision { id } => write!(f, "stale revision for document {id}"),
            Self::CompletionIdentityConflict { event_id } => {
                write!(
                    f,
                    "completion event {event_id} already exists with different content"
                )
            }
            Self::DuplicateId { id } => write!(f, "document ID {id} already exists"),
            Self::DestinationExists { path } => write!(f, "{} already exists", path.display()),
            Self::Blocked { id } => write!(f, "work unit {id} has incomplete prerequisites"),
            Self::Cancelled { id } => write!(f, "work unit {id} is cancelled"),
            Self::CompletionRecoveryConflict { id, before, after } => write!(
                f,
                "cannot recover completion for work unit {id}: expected Markdown revision \
                 {before} (before) or {after} (after); the journal has been retained"
            ),
            Self::FilingUncertain {
                entry,
                work,
                source,
            } => write!(
                f,
                "Work {work} exists. Check the inbox. If entry {entry} remains unfiled, fix the cause and retry mcbtodo inbox file {entry} with the original documents intact. {source:#}"
            ),
            Self::BatchUncertain(error) => write!(
                f,
                "plan publication uncertain, run vault recover-plan before retrying: {error:#}"
            ),
            Self::InvalidVault(error) => write!(f, "invalid vault snapshot: {error:#}"),
            Self::InvalidDocument(error) => write!(f, "invalid Markdown update: {error:#}"),
            Self::Storage(error) => write!(f, "vault write failed: {error:#}"),
            Self::PublishedButNotSynced { document, source } => write!(
                f,
                "published {} but could not confirm durability: {source}",
                document.path.display()
            ),
            Self::GraphPublicationUncertain { directory, source } => write!(
                f,
                "published graph at {} but its outcome is uncertain: {source:#}",
                directory.display()
            ),
            Self::CalendarPublicationUncertain { directory, source } => write!(
                f,
                "published calendar at {} but its outcome is uncertain: {source:#}",
                directory.display()
            ),
            Self::ScheduleRejected(result) => {
                write!(f, "schedule rejected")?;
                if !result.stale_revisions.is_empty() {
                    write!(f, " (stale revision)")?;
                }
                if result.conflicts.has_conflicts() {
                    write!(f, " (conflict)")?;
                }
                write!(
                    f,
                    ": {}",
                    serde_json::to_string(result).map_err(|_| fmt::Error)?
                )
            }
            Self::SchedulePublicationUncertain { directory, source } => write!(
                f,
                "published schedule at {} but its outcome is uncertain: {source:#}",
                directory.display()
            ),
        }
    }
}

impl Error for WriteError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidVault(error)
            | Self::FilingUncertain { source: error, .. }
            | Self::BatchUncertain(error)
            | Self::InvalidDocument(error)
            | Self::Storage(error)
            | Self::GraphPublicationUncertain { source: error, .. }
            | Self::SchedulePublicationUncertain { source: error, .. }
            | Self::CalendarPublicationUncertain { source: error, .. } => Some(error.as_ref()),
            Self::PublishedButNotSynced { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Durable writes against freshly validated Markdown snapshots.
///
/// Writers using this API serialize on `.mcbtodo-vault.lock` in the canonical
/// vault root. Keep the lock file in place so writers all lock the same inode.
/// External editors can bypass the lock. The source is checked again just before
/// publication, leaving a race between the final check and the atomic operation.
///
/// For a completion, SQLite records intent before publication and commits the
/// event after the Markdown is synced. If interrupted, the next write or event
/// query reconciles using the recorded byte digests. If neither digest matches,
/// the pending entry is retained and callers get a recovery conflict.
#[derive(Debug)]
pub struct VaultStore {
    pub(super) root: PathBuf,
    pub(super) timezone: Tz,
    completion_origin: Option<Id>,
    session: Option<crate::VaultSession>,
}

impl VaultStore {
    pub fn new(root: impl Into<PathBuf>, timezone: Tz) -> Self {
        Self {
            root: root.into(),
            timezone,
            completion_origin: None,
            session: None,
        }
    }

    pub fn with_session(mut self, session: crate::VaultSession) -> Self {
        self.session = Some(session);
        self
    }

    /// Attributes new WorkUnit completions to the calling installation.
    pub fn with_completion_origin(mut self, origin_device_id: Id) -> Self {
        self.completion_origin = Some(origin_device_id);
        self
    }

    /// Captures a Task under its Project's `tasks/<uuid>.md` without replacing an existing file.
    pub fn capture_task(&self, request: CaptureTask) -> Result<PersistedDocument, WriteError> {
        self.capture_task_with(
            request.task,
            &request.title,
            &request.body,
            lock,
            |revision| revision == &request.expected_revision,
        )
    }

    /// Capture without an earlier review. Bind the project to its revision
    /// under this writer lock and recheck its exact bytes before publishing.
    pub fn try_capture_current_task(
        &self,
        task: Task,
        title: &str,
    ) -> Result<PersistedDocument, WriteError> {
        self.capture_task_with(task, title, "", try_lock, |_| true)
    }

    /// Captures a Task using a cross-process revision digest, with no wait for the writer lock.
    pub fn try_capture_task(
        &self,
        task: Task,
        title: &str,
        body: &str,
        project_revision: &str,
    ) -> Result<PersistedDocument, WriteError> {
        self.capture_task_with(task, title, body, try_lock, |revision| {
            revision.digest() == project_revision
        })
    }

    fn capture_task_with(
        &self,
        task: Task,
        title: &str,
        body: &str,
        acquire_lock: fn(&Path) -> Result<WriterLock>,
        matches_revision: impl FnOnce(&Revision) -> bool,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot_with(acquire_lock)?;
        let project_id = task.project_id;
        let project = vault
            .projects
            .get(&project_id)
            .ok_or(WriteError::ProjectNotFound { id: project_id })?;
        let revision = vault
            .revision(project_id)
            .filter(|revision| matches_revision(revision))
            .ok_or(WriteError::StaleRevision { id: project_id })?;
        let id = task.id;
        check_new_id(&vault, id)?;
        let (source, parsed) = document::render("mcbtodo.task/v1", &task, title, body)
            .map_err(WriteError::InvalidDocument)?;
        publish_child(&project.path, "tasks", id, source, || {
            check_on_disk(&project.path, project_id, revision)?;
            Ok(())
        })
        .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    /// Captures an unclassified Markdown item in `inbox/<uuid>.md`.
    pub fn capture_inbox_entry(
        &self,
        request: CaptureInboxEntry,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot()?;
        if request.entry.filed_work_id.is_some() {
            return Err(WriteError::InvalidDocument(anyhow!(
                "cannot capture an already filed entry"
            )));
        }
        if let Some(project_id) = request.entry.project_id
            && !vault.projects.contains_key(&project_id)
        {
            return Err(WriteError::ProjectNotFound { id: project_id });
        }
        check_new_id(&vault, request.entry.id)?;
        let id = request.entry.id;
        let (source, parsed) = document::render(
            "mcbtodo.inbox-entry/v1",
            &request.entry,
            &request.title,
            &request.body,
        )
        .map_err(WriteError::InvalidDocument)?;
        publish_in_directory(&lock_guard.root, "inbox", id, source)
            .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    /// Creates a WorkItem against the current locked snapshot.
    pub fn create_work_item(
        &self,
        request: CreateWorkItem,
    ) -> Result<PersistedDocument, WriteError> {
        self.create_work_item_with(request, None, lock)
    }

    /// Creates a WorkItem without waiting for the writer lock.
    pub fn try_create_work_item(
        &self,
        request: CreateWorkItem,
    ) -> Result<PersistedDocument, WriteError> {
        self.create_work_item_with(request, None, try_lock)
    }

    /// Checks the observed placement document revision under the writer lock.
    pub fn create_work_item_at(
        &self,
        request: CreateWorkItem,
        expected_revision: &str,
        nonblocking: bool,
    ) -> Result<PersistedDocument, WriteError> {
        self.create_work_item_with(
            request,
            Some(expected_revision),
            if nonblocking { try_lock } else { lock },
        )
    }

    fn create_work_item_with(
        &self,
        request: CreateWorkItem,
        expected_revision: Option<&str>,
        acquire_lock: impl FnOnce(&Path) -> Result<WriterLock>,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock, vault) = self.locked_snapshot_with(acquire_lock)?;
        let id = request.item.id;
        let links = request.item.links();
        links
            .check_parent(id)
            .map_err(|error| WriteError::InvalidDocument(error.into()))?;
        if let Some(project_id) = request.item.project_id
            && !vault.projects.contains_key(&project_id)
        {
            return Err(WriteError::ProjectNotFound { id: project_id });
        }
        if let Some(parent_id) = request.item.parent_id {
            let parent = vault.work_item_locations.get(&parent_id).ok_or_else(|| {
                WriteError::InvalidDocument(anyhow!("WorkItem parent {parent_id} was not found"))
            })?;
            links
                .child_location(id, *parent)
                .map_err(|error| WriteError::InvalidDocument(error.into()))?;
        }
        let observed = if let Some(expected) = expected_revision {
            let target = links.parent_id.or(links.project_id).ok_or_else(|| {
                WriteError::InvalidDocument(anyhow!(
                    "a placement revision requires a parent or Project"
                ))
            })?;
            let revision = vault.revision(target).expect("validated placement target");
            if revision.digest() != expected {
                return Err(WriteError::StaleRevision { id: target });
            }
            Some((
                target,
                vault.source(target).expect("validated target path"),
                revision,
            ))
        } else {
            None
        };
        let (source, parsed) = document::render(
            "mcbtodo.work-item/v2",
            &request.item,
            &request.title,
            &request.body,
        )
        .map_err(WriteError::InvalidDocument)?;
        let verify = || {
            if let Some((target, path, revision)) = observed {
                check_on_disk(path, target, revision)?;
            }
            check_work_item_prerequisite_sources(&vault, &request.item.depends_on)
        };
        let directory = lock.root.join("work-items");
        let path = directory.join(format!("{id}.md"));
        if observed.is_some()
            && let Some(existing) = vault.work_item(id)
            && existing.path == path
            && let Some(revision) = vault.revision(id)
            && revision.0.as_ref() == source
        {
            verify()?;
            check_on_disk(&path, id, revision)?;
            return sync_published(
                open_directory(&directory).map_err(WriteError::Storage)?,
                id,
                path,
                revision.clone(),
            );
        }
        check_new_id(&vault, id)?;
        if !request.item.depends_on.is_empty() {
            crate::check_work_item_dependencies(
                vault
                    .work_items
                    .values()
                    .map(|doc| &doc.data)
                    .chain([&request.item]),
                vault.tasks.keys().copied(),
                vault.units.values().map(|doc| &doc.data),
                |id| vault.source(id),
            )
            .map_err(WriteError::InvalidDocument)?;
            if request.item.status == WorkItemStatus::Completed {
                check_work_item_completion(&vault, id, &request.item.depends_on)?;
            }
        }
        publish_in_directory_checked(&lock.root, "work-items", id, source, verify)
            .inspect(|doc| lock.record_edit(doc, parsed))
    }

    /// Compare-and-set a native WorkItem's status. The daemon uses the nonblocking lock.
    pub fn set_work_item_status(
        &self,
        id: Id,
        expected_revision: &str,
        status: WorkItemStatus,
        nonblocking: bool,
    ) -> Result<PersistedDocument, WriteError> {
        let (_lock, vault) =
            self.locked_native_status_snapshot(if nonblocking { try_lock } else { lock })?;
        let doc = vault
            .work_item(id)
            .ok_or(WriteError::NativeWorkItemRequired { id })?;
        let revision = vault
            .revision(id)
            .filter(|revision| revision.digest() == expected_revision)
            .ok_or(WriteError::StaleRevision { id })?;
        let path = doc.path.clone();
        let updated =
            prepare_work_item_status(&doc.data, revision, status, Utc::now(), |dependencies| {
                check_work_item_completion(&vault, id, dependencies)
            })?;
        if updated == *revision {
            check_on_disk(&path, id, revision)?;
            return Ok(PersistedDocument {
                id,
                path,
                revision: revision.clone(),
            });
        }
        replace_checked(path, id, revision, updated, || {
            if status == WorkItemStatus::Completed {
                check_work_item_prerequisite_sources(&vault, &doc.data.depends_on)?;
            }
            Ok(())
        })
    }

    /// Changes one planning field without losing the other field or recorded Evidence.
    pub fn edit_work_item_planning(
        &self,
        id: Id,
        expected_revision: &str,
        edit: WorkItemPlanningEdit,
        nonblocking: bool,
    ) -> Result<PersistedDocument, WriteError> {
        self.patch_work_item_with(id, expected_revision, edit.into(), nonblocking, true)
    }

    pub fn patch_work_item(
        &self,
        id: Id,
        expected_revision: &str,
        patch: WorkItemPatch,
        nonblocking: bool,
    ) -> Result<PersistedDocument, WriteError> {
        self.patch_work_item_with(id, expected_revision, patch, nonblocking, false)
    }

    fn patch_work_item_with(
        &self,
        id: Id,
        expected_revision: &str,
        patch: WorkItemPatch,
        nonblocking: bool,
        require_native: bool,
    ) -> Result<PersistedDocument, WriteError> {
        let (_lock, vault) =
            self.locked_snapshot_with(if nonblocking { try_lock } else { lock })?;
        let native = vault.work_item(id).is_some();
        if require_native && !native {
            return Err(WriteError::NativeWorkItemRequired { id });
        }
        let path = vault
            .source(id)
            .filter(|_| vault.work_item_locations.contains_key(&id))
            .ok_or(WriteError::StaleRevision { id })?
            .to_owned();
        let revision = vault
            .revision(id)
            .filter(|revision| revision.digest() == expected_revision)
            .ok_or(WriteError::StaleRevision { id })?;
        let updated = prepare_work_item_patch(&vault, id, revision, patch)?;
        if updated == *revision {
            check_on_disk(&path, id, revision)?;
            return Ok(PersistedDocument {
                id,
                path,
                revision: revision.clone(),
            });
        }
        replace(path, id, revision, updated)
    }

    /// Edits one native prerequisite using the complete, lock-held WorkItem snapshot.
    pub fn edit_work_item_dependency(
        &self,
        id: Id,
        expected_revision: &str,
        edit: WorkItemDependencyEdit,
        nonblocking: bool,
    ) -> Result<PersistedDocument, WriteError> {
        // This command only edits native Markdown. Leave legacy completion
        // journal recovery to its existing entry points.
        let (root, _lock) = self.lock_canonical_root(if nonblocking { try_lock } else { lock })?;
        let vault =
            crate::coverage::load(&root, self.timezone).map_err(WriteError::InvalidVault)?;
        let doc = vault
            .work_item(id)
            .ok_or(WriteError::NativeWorkItemRequired { id })?;
        let revision = vault
            .revision(id)
            .filter(|revision| revision.digest() == expected_revision)
            .ok_or(WriteError::StaleRevision { id })?;
        let WorkItemDependencyEdit {
            operation,
            prerequisite_id,
        } = edit;
        if prerequisite_id == id {
            return Err(WriteError::InvalidDocument(anyhow!(
                "WorkItem {id} cannot depend on itself"
            )));
        }
        if vault.work_item_status(prerequisite_id).is_none() {
            return Err(WriteError::InvalidDocument(anyhow!(
                "WorkItem {id} references missing WorkItem prerequisite {prerequisite_id}"
            )));
        }

        let mut updated_item = doc.data.clone();
        match operation {
            DependencyOperation::Add => updated_item.depends_on.push(prerequisite_id),
            DependencyOperation::Remove => {
                updated_item.depends_on.retain(|&id| id != prerequisite_id);
            }
        }
        let path = doc.path.clone();
        if updated_item == doc.data {
            check_work_item_prerequisite_sources(&vault, &[prerequisite_id])?;
            check_on_disk(&path, id, revision)?;
            return Ok(PersistedDocument {
                id,
                path,
                revision: revision.clone(),
            });
        }
        if doc.data.status == WorkItemStatus::Archived {
            return Err(WriteError::InvalidDocument(anyhow!(
                "archived WorkItem {id} is read-only"
            )));
        }
        crate::check_work_item_dependencies(
            vault
                .work_items
                .values()
                .filter(|other| other.data.id != id)
                .map(|other| &other.data)
                .chain([&updated_item]),
            vault.tasks.keys().copied(),
            vault.units.values().map(|doc| &doc.data),
            |id| vault.source(id),
        )
        .map_err(WriteError::InvalidDocument)?;
        if doc.data.status == WorkItemStatus::Completed {
            check_work_item_completion(&vault, id, &updated_item.depends_on)?;
        }
        let updated = document::set_work_item_dependencies(&revision.0, &updated_item)
            .map_err(WriteError::InvalidDocument)?;
        replace_checked(path, id, revision, Revision::from_source(updated), || {
            // Recheck sources that could change reachability or completion if
            // an external editor saved since the lock-held snapshot.
            let mut pending = updated_item.depends_on.clone();
            pending.push(prerequisite_id);
            let mut seen = BTreeSet::new();
            while let Some(id) = pending.pop() {
                if seen.insert(id) {
                    check_work_item_prerequisite_sources(&vault, &[id])?;
                    if let Some(item) = vault.work_item(id) {
                        pending.extend(&item.data.depends_on);
                    } else if let Some(unit) = vault.work_unit(id) {
                        pending.extend(&unit.data.depends_on);
                    }
                }
            }
            Ok(())
        })
    }

    /// Converts an Inbox entry into a Task while retaining the source entry.
    ///
    /// The Task ID is deterministic. If interrupted after Task publication, retry
    /// verifies the exact generated document before completing Inbox triage.
    pub fn triage_inbox_entry(
        &self,
        request: TriageInboxEntry,
    ) -> Result<PersistedDocument, WriteError> {
        self.triage_inbox_with(request.id, request.project_id, lock, |revision| {
            revision == &request.expected_revision
        })
    }

    pub fn try_triage_inbox_entry(
        &self,
        id: Id,
        project_id: Id,
        expected_digest: &str,
    ) -> Result<PersistedDocument, WriteError> {
        self.triage_inbox_with(id, project_id, try_lock, |revision| {
            revision.digest() == expected_digest
        })
    }

    fn triage_inbox_with(
        &self,
        id: Id,
        project_id: Id,
        acquire_lock: fn(&Path) -> Result<WriterLock>,
        matches_revision: impl FnOnce(&Revision) -> bool,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot_with(acquire_lock)?;
        let entry = vault
            .inbox
            .get(&id)
            .ok_or(WriteError::InboxEntryNotFound { id })?;
        let revision = vault
            .revision(id)
            .filter(|revision| matches_revision(revision))
            .ok_or(WriteError::StaleRevision { id })?;
        let project = vault
            .projects
            .get(&project_id)
            .ok_or(WriteError::ProjectNotFound { id: project_id })?;
        if entry.data.filed_work_id.is_some() {
            return Err(WriteError::InvalidDocument(anyhow!(
                "already filed as work"
            )));
        }
        let source = revision.0.as_ref();
        let (task_source, task_parsed) = inbox_task_source(&entry.data, source, project_id)
            .map_err(WriteError::InvalidDocument)?;
        let (updated, parsed) = document::set_inbox_project(source, project_id, None)
            .map_err(WriteError::InvalidDocument)?;
        let task_id = entry.data.task_id();
        if let Some(existing) = vault.tasks.get(&task_id) {
            let existing_source = fs::read_to_string(&existing.path)
                .map_err(|error| storage(error, "reading", &existing.path))?;
            if existing_source != task_source {
                return Err(WriteError::DestinationExists {
                    path: existing.path.clone(),
                });
            }
        } else {
            publish_child(&project.path, "tasks", task_id, task_source, || {
                check_on_disk(&entry.path, id, revision)?;
                check_on_disk(
                    &project.path,
                    project_id,
                    vault.revision(project_id).expect("loaded Project revision"),
                )
                .map(|_| ())
            })
            .inspect(|doc| lock_guard.record_edit(doc, task_parsed))?;
        }
        replace(
            entry.path.clone(),
            id,
            revision,
            Revision::from_source(updated),
        )
        .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    /// Materializes recurring Task dates as stable, independent Markdown Tasks.
    /// Existing occurrences are retained unchanged, making retries idempotent.
    pub fn materialize_task_occurrences(
        &self,
        request: MaterializeTaskOccurrences,
    ) -> Result<Vec<Id>, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot()?;
        let template = vault
            .tasks
            .get(&request.template_id)
            .ok_or(WriteError::TaskNotFound {
                id: request.template_id,
            })?;
        check_revision(&vault, request.template_id, &request.expected_revision)?;
        let rule = template.data.recurrence.ok_or_else(|| {
            WriteError::InvalidDocument(anyhow!(
                "Task {} is not a recurring template",
                request.template_id
            ))
        })?;
        let template_id = request.template_id;
        let project_id = template.data.project_id;
        let project = vault
            .projects
            .get(&project_id)
            .expect("validated Task project exists");
        let template_path = template.path.clone();
        let title = template.title.clone();
        let template_revision = request.expected_revision.clone();
        let project_path = project.path.clone();
        let project_revision = vault
            .revision(project_id)
            .expect("validated Project has a revision")
            .clone();
        let (_, _, _, markdown_body) = document::split(template_revision.source_bytes())
            .map_err(WriteError::InvalidDocument)?;
        let title_heading = format!("\n# {title}\n\n");
        let body = markdown_body.strip_prefix(&title_heading).ok_or_else(|| {
            WriteError::InvalidDocument(anyhow!(
                "Task template body no longer matches its parsed title"
            ))
        })?;
        let mut ids = Vec::new();
        for date in rule
            .occurrence_dates(request.window)
            .map_err(|error| WriteError::InvalidDocument(error.into()))?
        {
            let occurrence = mcbtodo_domain::TaskOccurrence { template_id, date };
            let id = occurrence.id();
            if let Some(existing) = vault.tasks.get(&id) {
                if existing.data.occurrence != Some(occurrence) {
                    return Err(WriteError::DuplicateId { id });
                }
                ids.push(id);
                continue;
            }
            check_new_id(&vault, id)?;
            let mut task = template.data.clone();
            task.id = id;
            task.status = mcbtodo_domain::TaskStatus::Todo;
            task.recurrence = None;
            task.occurrence = Some(occurrence);
            task.active_period = None;
            task.deadline = Some(mcbtodo_domain::time::Deadline::Date { value: date });
            let (source, parsed) =
                document::render("mcbtodo.task/v1", &task, &format!("{title} ({date})"), body)
                    .map_err(WriteError::InvalidDocument)?;
            publish_child(&project.path, "tasks", id, source, || {
                check_on_disk(&template_path, template_id, &template_revision)?;
                check_on_disk(&project_path, project_id, &project_revision)?;
                Ok(())
            })
            .inspect(|doc| lock_guard.record_edit(doc, parsed))?;
            ids.push(id);
        }
        Ok(ids)
    }

    /// Completes an unblocked WorkUnit. An already completed unit with the
    /// expected revision succeeds without rewriting the file.
    pub fn complete_work_unit(
        &self,
        request: CompleteWorkUnit,
    ) -> Result<PersistedDocument, WriteError> {
        self.complete_work_unit_with_evidence(request, &[])
    }

    /// Completes a WorkUnit and appends references in the same atomic replacement.
    /// Callers validate the references against the runtime store before invoking this method.
    /// A status transition also records a durable [`WorkUnitCompleted`] event.
    pub fn complete_work_unit_with_evidence(
        &self,
        request: CompleteWorkUnit,
        evidence: &[EvidenceRef],
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot()?;
        let id = request.id;
        let unit = vault
            .units
            .get(&id)
            .ok_or(WriteError::WorkUnitNotFound { id })?;
        let revision = request.expected_revision;
        check_revision(&vault, id, &revision)?;
        let path = unit.path.clone();
        ensure_completion_allowed(&vault, id, unit.data.status)?;
        let mut added = Vec::new();
        for &reference in evidence {
            if !unit.data.evidence.contains(&reference) && !added.contains(&reference) {
                added.push(reference);
            }
        }
        if unit.data.status == WorkUnitStatus::Completed && added.is_empty() {
            check_on_disk(&path, id, &revision)?;
            if let Some(session) = &lock_guard.session {
                session.committed(&lock_guard.root, []);
            }
            let doc = PersistedDocument { id, path, revision };
            return Ok(doc);
        }
        let (updated, parsed) = document::complete_unit(&revision.0, &unit.data, &added)
            .map_err(WriteError::InvalidDocument)?;
        let next_revision = Revision::from_source(updated);
        if unit.data.status == WorkUnitStatus::Completed {
            let doc = lock_guard.replace_recorded(path, id, &revision, next_revision)?;
            lock_guard.record_edit(&doc, parsed);
            return Ok(doc);
        }

        let event = WorkUnitCompleted {
            event_id: Id::new_v4(),
            work_unit_id: id,
            project_id: unit.data.project_id,
            parent_task_id: unit.data.parent_task_id,
            occurred_at: Utc::now(),
            previous_status: unit.data.status,
            evidence: unit.data.evidence.iter().copied().chain(added).collect(),
        };
        if let Some(session) = &lock_guard.session {
            session
                .undo
                .save(&lock_guard.root, id, &revision, &next_revision)?;
        }
        let doc = publish_completion(
            &lock_guard,
            &vault,
            PersistedDocument { id, path, revision },
            next_revision,
            &event,
            self.completion_origin,
            true,
        )?;
        lock_guard.record_edit(&doc, parsed);
        Ok(doc)
    }

    /// Replays a historical completion against its exact pre-completion
    /// Markdown. Returns false when the identical fact is already committed.
    /// Imported facts do not trigger local workflows or add evidence links.
    pub fn import_work_unit_completion(
        &self,
        event: &WorkUnitCompleted,
        observed_revision: &str,
        origin_device_id: Option<Id>,
    ) -> Result<bool, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot()?;
        if let Some(journal) = &lock_guard.completions
            && let Some(existing) = journal
                .committed_event(event.event_id)
                .map_err(WriteError::Storage)?
        {
            return if existing.event == *event
                && existing.observed_revision == observed_revision
                && existing.origin_device_id == origin_device_id
            {
                Ok(false)
            } else {
                Err(WriteError::CompletionIdentityConflict {
                    event_id: event.event_id,
                })
            };
        }

        let id = event.work_unit_id;
        let unit = vault
            .units
            .get(&id)
            .ok_or(WriteError::WorkUnitNotFound { id })?;
        let revision = vault.revision(id).expect("loaded WorkUnit has a revision");
        if revision.digest() != observed_revision {
            return Err(WriteError::StaleRevision { id });
        }
        ensure_completion_allowed(&vault, id, unit.data.status)?;
        if unit.data.status == WorkUnitStatus::Completed
            || unit.data.status != event.previous_status
            || unit.data.project_id != event.project_id
            || unit.data.parent_task_id != event.parent_task_id
        {
            return Err(WriteError::InvalidDocument(anyhow!(
                "completion event does not describe a transition from WorkUnit {id}'s current state"
            )));
        }
        if unit.data.evidence != event.evidence {
            return Err(WriteError::InvalidDocument(anyhow!(
                "import cannot change the local evidence references for WorkUnit {id}"
            )));
        }

        let (updated, parsed) = document::complete_unit(&revision.0, &unit.data, &[])
            .map_err(WriteError::InvalidDocument)?;
        publish_completion(
            &lock_guard,
            &vault,
            PersistedDocument {
                id,
                path: unit.path.clone(),
                revision: revision.clone(),
            },
            Revision::from_source(updated),
            event,
            origin_device_id,
            false,
        )
        .inspect(|doc| lock_guard.record_edit(doc, parsed))?;
        Ok(true)
    }

    /// Reads committed completion events in publication order, reconciling any
    /// interrupted publication under the same lock used by completion.
    pub fn work_unit_completed_events(&self) -> Result<Vec<WorkUnitCompleted>, WriteError> {
        let lock = self.lock_completion_reader(lock)?;
        match lock.completions.as_ref() {
            Some(journal) => journal.events().map_err(WriteError::Storage),
            None => Ok(Vec::new()),
        }
    }

    /// Returns the latest committed completion sequence after reconciliation, or
    /// zero when no events are committed. If the Vault writer lock is held,
    /// returns [`WriteError::Storage`] with [`io::ErrorKind::WouldBlock`].
    pub fn work_unit_completion_watermark(&self) -> Result<i64, WriteError> {
        let lock = self.lock_completion_reader(try_lock)?;
        match lock.completions.as_ref() {
            Some(journal) => journal.watermark().map_err(WriteError::Storage),
            None => Ok(0),
        }
    }

    /// Reconciles interrupted publication and returns up to 64 committed local
    /// events for workflow delivery after `after`, in ascending sequence order.
    /// Reports [`io::ErrorKind::WouldBlock`] when the Vault writer lock is held.
    pub fn work_unit_completion_page(
        &self,
        after: i64,
    ) -> Result<Vec<(i64, WorkUnitCompleted)>, WriteError> {
        self.read_completion_page(after, try_lock, true)
            .map(|page| {
                page.into_iter()
                    .map(|record| (record.sequence, record.event))
                    .collect()
            })
    }

    /// Returns a bounded completion page with the original observed Markdown revisions.
    /// Waits for the Vault writer lock before reading.
    pub fn work_unit_completion_export_page(
        &self,
        after: i64,
    ) -> Result<Vec<CompletionEventRecord>, WriteError> {
        self.read_completion_page(after, lock, false)
    }

    fn read_completion_page(
        &self,
        after: i64,
        acquire_lock: fn(&Path) -> Result<WriterLock>,
        workflow_only: bool,
    ) -> Result<Vec<CompletionEventRecord>, WriteError> {
        let lock = self.lock_completion_reader(acquire_lock)?;
        match lock.completions.as_ref() {
            Some(journal) => journal
                .page(after, workflow_only)
                .map_err(WriteError::Storage),
            None => Ok(Vec::new()),
        }
    }

    fn lock_completion_reader(
        &self,
        acquire_lock: fn(&Path) -> Result<WriterLock>,
    ) -> Result<LockedRoot, WriteError> {
        let lock = self.lock_root_with(acquire_lock)?;
        if let Some(journal) = lock.completions.as_ref()
            && let Some(pending) = journal.pending().map_err(WriteError::Storage)?
        {
            let vault = crate::coverage::load(&lock.root, self.timezone)
                .map_err(WriteError::InvalidVault)?;
            reconcile_completion(journal, pending, &vault)?;
        }
        Ok(lock)
    }

    /// Rehearse on a private copy, or explicitly upgrade under the Vault writer lock.
    /// Pending events remain pending until normal recovery.
    pub fn upgrade_completion_journal(&self, apply: bool) -> Result<crate::CompletionUpgrade> {
        let upgrade = |root: &Path| {
            let vault = crate::coverage::load(root, self.timezone)?;
            CompletionJournal::upgrade(root, apply, |pending| {
                match_pending_completion(&vault, pending)?;
                Ok(())
            })
        };
        if apply {
            let (root, _lock) = self.lock_canonical_root(try_lock)?;
            upgrade(&root)
        } else {
            let root = self.root.canonicalize()?;
            let lock = crate::projection::read_lock(&root, false)?;
            crate::migration::read_generation(&root)?;
            let version = upgrade(&root)?;
            crate::projection::verify_read_lock(&root, lock.as_ref())?;
            Ok(version)
        }
    }

    /// Validates Markdown and completion events in a private, stable staging directory.
    ///
    /// This never creates a lock or modifies the snapshot. SQLite recovery
    /// runs on a disposable copy. A pending completion may match either the
    /// before or after digest of a document in the validated Markdown snapshot.
    pub fn validate_staged_snapshot(&self) -> Result<()> {
        let root = self.root.canonicalize()?;
        let lock = crate::projection::read_lock(&root, false)?;
        let vault =
            crate::coverage::load(&root, self.timezone).context("validating staged Markdown")?;
        crate::migration::validate_archives(&root)?;
        if let Some(pending) = CompletionJournal::validate_snapshot(&root)
            .context("validating WorkUnit completion journal")?
        {
            match_pending_completion(&vault, pending)?;
        }
        crate::projection::verify_read_lock(&root, lock.as_ref())?;
        Ok(())
    }

    /// Records a published workflow hash. Callers verify publication in their revision store.
    pub fn bind_workflow(&self, request: BindWorkflow) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot()?;
        let id = request.work_unit_id;
        let unit = vault
            .units
            .get(&id)
            .ok_or(WriteError::WorkUnitNotFound { id })?;
        let revision = request.expected_revision;
        check_revision(&vault, id, &revision)?;
        let path = unit.path.clone();
        if unit.data.workflow_revision.as_ref() == Some(&request.workflow_revision) {
            check_on_disk(&path, id, &revision)?;
            return Ok(PersistedDocument { id, path, revision });
        }
        let (updated, parsed) = document::bind_workflow(&revision.0, &request.workflow_revision)
            .map_err(WriteError::InvalidDocument)?;
        lock_guard
            .replace_recorded(path, id, &revision, Revision::from_source(updated))
            .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    /// Appends a validated calendar block to the WorkUnit's Markdown front matter.
    pub fn create_time_block(
        &self,
        request: CreateTimeBlock,
    ) -> Result<PersistedDocument, WriteError> {
        self.create_time_block_with(request.work_unit_id, request.block, lock, |revision| {
            revision == &request.expected_revision
        })
    }

    /// Appends a block without waiting for the writer lock, using a snapshot digest.
    pub fn try_create_time_block(
        &self,
        id: Id,
        block: TimeBlock,
        expected_digest: &str,
    ) -> Result<PersistedDocument, WriteError> {
        self.create_time_block_with(id, block, try_lock, |revision| {
            revision.digest() == expected_digest
        })
    }

    fn create_time_block_with(
        &self,
        id: Id,
        block: TimeBlock,
        acquire_lock: fn(&Path) -> Result<WriterLock>,
        matches_revision: impl FnOnce(&Revision) -> bool,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot_with(acquire_lock)?;
        let unit = vault
            .units
            .get(&id)
            .ok_or(WriteError::WorkUnitNotFound { id })?;
        let revision = vault
            .revision(id)
            .filter(|revision| matches_revision(revision))
            .ok_or(WriteError::StaleRevision { id })?;
        let (updated, parsed) = document::append_time_block(&revision.0, &unit.data, &block)
            .map_err(WriteError::InvalidDocument)?;
        lock_guard
            .replace_recorded(
                unit.path.clone(),
                id,
                revision,
                Revision::from_source(updated),
            )
            .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    /// Publishes a Project with a new UUID and an unused directory name.
    pub fn create_project(&self, request: CreateProject) -> Result<PersistedDocument, WriteError> {
        self.create_project_with(request, lock)
    }

    /// Publishes a Project without waiting for the writer lock.
    pub fn try_create_project(
        &self,
        request: CreateProject,
    ) -> Result<PersistedDocument, WriteError> {
        self.create_project_with(request, try_lock)
    }

    fn create_project_with(
        &self,
        request: CreateProject,
        acquire_lock: fn(&Path) -> Result<WriterLock>,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot_with(acquire_lock)?;
        let id = request.project.id;
        check_new_id(&vault, id)?;
        let slug = request.slug.unwrap_or_else(|| id.to_string());
        if slug.is_empty()
            || !slug
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || slug.starts_with('-')
            || slug.ends_with('-')
        {
            return Err(WriteError::InvalidDocument(anyhow!(
                "project slug must contain only lowercase ASCII letters, digits and internal hyphens"
            )));
        }
        let (source, parsed) = document::render(
            "mcbtodo.project/v1",
            &request.project,
            &request.title,
            &request.body,
        )
        .map_err(WriteError::InvalidDocument)?;
        publish_project(&lock_guard.root, &slug, id, source, |_| Ok(()))
            .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    /// Publishes an independent calendar event under `calendar/`.
    pub fn create_event(&self, request: CreateEvent) -> Result<PersistedDocument, WriteError> {
        self.create_event_with(request, lock)
    }

    /// Publishes an independent calendar event without waiting for the writer lock.
    pub fn try_create_event(&self, request: CreateEvent) -> Result<PersistedDocument, WriteError> {
        self.create_event_with(request, try_lock)
    }

    fn create_event_with(
        &self,
        request: CreateEvent,
        acquire_lock: fn(&Path) -> Result<WriterLock>,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot_with(acquire_lock)?;
        let id = request.event.id;
        check_new_id(&vault, id)?;
        let (source, parsed) = document::render(
            "mcbtodo.calendar-event/v1",
            &request.event,
            &request.title,
            &request.body,
        )
        .map_err(WriteError::InvalidDocument)?;
        publish_calendar_event(&lock_guard.root, id, source)
            .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    /// Publishes a batch of independent calendar events with one directory swap.
    ///
    /// Existing calendar documents are retained byte-for-byte. The batch is
    /// rejected before publication if any event has an invalid or duplicate ID.
    pub fn create_events_atomic(&self, requests: Vec<CreateEvent>) -> Result<usize, WriteError> {
        if requests.is_empty() {
            return Ok(0);
        }
        let (lock_guard, vault) = self.locked_snapshot()?;
        let mut ids = std::collections::BTreeSet::new();
        let mut rendered = Vec::with_capacity(requests.len());
        let mut edits = Vec::with_capacity(requests.len());
        for request in requests {
            let id = request.event.id;
            check_new_id(&vault, id)?;
            if !ids.insert(id) {
                return Err(WriteError::DuplicateId { id });
            }
            let (source, parsed) = document::render(
                "mcbtodo.calendar-event/v1",
                &request.event,
                &request.title,
                &request.body,
            )
            .map_err(WriteError::InvalidDocument)?;
            rendered.push((id, source));
            edits.push(parsed);
        }
        publish_calendar_batch(&lock_guard.root, &rendered)?;
        let count = rendered.len();
        if let Some(session) = &lock_guard.session {
            let directory = lock_guard.root.join("calendar");
            session.committed(
                &lock_guard.root,
                rendered
                    .into_iter()
                    .zip(edits)
                    .map(|((id, source), parsed)| {
                        (
                            PersistedDocument {
                                id,
                                path: directory.join(format!("{id}.md")),
                                revision: Revision::from_source(source),
                            },
                            parsed,
                        )
                    }),
            );
        }
        Ok(count)
    }

    /// Publishes a reminder after validating its optional Task or WorkUnit target.
    pub fn create_reminder(
        &self,
        request: CreateReminder,
    ) -> Result<PersistedDocument, WriteError> {
        self.create_reminder_with(request, lock)
    }

    /// Publishes a reminder without waiting for the writer lock.
    pub fn try_create_reminder(
        &self,
        request: CreateReminder,
    ) -> Result<PersistedDocument, WriteError> {
        self.create_reminder_with(request, try_lock)
    }

    fn create_reminder_with(
        &self,
        request: CreateReminder,
        acquire_lock: fn(&Path) -> Result<WriterLock>,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot_with(acquire_lock)?;
        let id = request.reminder.id;
        check_new_id(&vault, id)?;
        if let Some(target_id) = request.reminder.target_id
            && !vault.is_reminder_target(target_id)
        {
            return Err(WriteError::ReminderTargetNotFound { id: target_id });
        }
        let (source, parsed) = document::render(
            "mcbtodo.reminder/v1",
            &request.reminder,
            &request.title,
            &request.body,
        )
        .map_err(WriteError::InvalidDocument)?;
        publish_reminder(&lock_guard.root, id, source)
            .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    /// Creates a WorkUnit under its Project after validating the candidate DAG.
    pub fn create_work_unit(
        &self,
        request: CreateWorkUnit,
    ) -> Result<PersistedDocument, WriteError> {
        let (lock_guard, vault) = self.locked_snapshot()?;
        let unit = &request.unit;
        let project_id = unit.project_id;
        let project = vault
            .projects
            .get(&project_id)
            .ok_or(WriteError::ProjectNotFound { id: project_id })?;
        let task_id = unit.parent_task_id;
        let task = vault
            .tasks
            .get(&task_id)
            .ok_or(WriteError::TaskNotFound { id: task_id })?;
        check_revision(&vault, task_id, &request.expected_revision)?;
        if task.data.project_id != project_id {
            return Err(WriteError::InvalidDocument(anyhow!(
                "work unit has a different project from its parent task {task_id}"
            )));
        }
        let id = unit.id;
        check_new_id(&vault, id)?;
        // Fresh UUIDs have no incoming references in a valid snapshot.
        // Existing prerequisites are sufficient to certify a new leaf.
        check_new_prerequisites(&vault, unit)?;
        let (source, parsed) =
            document::render("mcbtodo.work-unit/v1", unit, &request.title, &request.body)
                .map_err(WriteError::InvalidDocument)?;
        let project_revision = vault.revision(project_id).expect("project has a revision");
        publish_child(&project.path, "units", id, source, || {
            check_on_disk(&project.path, project_id, project_revision)?;
            check_on_disk(&task.path, task_id, &request.expected_revision)?;
            check_sources(&vault, &unit.depends_on)
        })
        .inspect(|doc| lock_guard.record_edit(doc, parsed))
    }

    fn locked_snapshot(&self) -> Result<(LockedRoot, Arc<Vault>), WriteError> {
        self.locked_snapshot_with(lock)
    }

    fn locked_native_status_snapshot(
        &self,
        acquire_lock: impl FnOnce(&Path) -> Result<WriterLock>,
    ) -> Result<(LockedRoot, Arc<Vault>), WriteError> {
        // Leave WorkUnit journal recovery to its existing entry points.
        let (root, guard) = self.lock_canonical_root(acquire_lock)?;
        let vault =
            crate::coverage::load(&root, self.timezone).map_err(WriteError::InvalidVault)?;
        Ok((
            LockedRoot {
                root,
                completions: None,
                session: self.session.clone(),
                _lock: guard,
            },
            Arc::new(vault),
        ))
    }

    fn locked_snapshot_with(
        &self,
        acquire_lock: impl FnOnce(&Path) -> Result<WriterLock>,
    ) -> Result<(LockedRoot, Arc<Vault>), WriteError> {
        let lock = self.lock_root_with(acquire_lock)?;
        let vault = self.read_locked(&lock)?;
        if let Some(journal) = lock.completions.as_ref()
            && let Some(pending) = journal.pending().map_err(WriteError::Storage)?
        {
            reconcile_completion(journal, pending, &vault)?;
        }
        Ok((lock, vault))
    }

    fn read_locked(&self, lock: &LockedRoot) -> Result<Arc<Vault>, WriteError> {
        match &self.session {
            Some(session) => session.before_write(&lock.root, self.timezone),
            None => crate::coverage::load(&lock.root, self.timezone).map(Arc::new),
        }
        .map_err(WriteError::InvalidVault)
    }

    fn lock_root_with(
        &self,
        acquire_lock: impl FnOnce(&Path) -> Result<WriterLock>,
    ) -> Result<LockedRoot, WriteError> {
        let (root, lock) = self.lock_canonical_root(acquire_lock)?;
        let completions = CompletionJournal::open(&root, false)
            .context("opening WorkUnit completion journal")
            .map_err(WriteError::Storage)?;
        Ok(LockedRoot {
            root,
            completions,
            _lock: lock,
            session: self.session.clone(),
        })
    }

    pub(super) fn lock_canonical_root(
        &self,
        acquire_lock: impl FnOnce(&Path) -> Result<WriterLock>,
    ) -> Result<(PathBuf, WriterLock), WriteError> {
        let root = self
            .root
            .canonicalize()
            .map_err(|err| storage(err, "opening", &self.root))?;
        let lock = acquire_lock(&root).map_err(WriteError::Storage)?;
        require_settled(&root).map_err(WriteError::Storage)?;
        crate::migration::read_generation(&root).map_err(WriteError::Storage)?;
        Ok((root, lock))
    }
}

fn check_work_item_completion(
    vault: &Vault,
    id: Id,
    dependencies: &[Id],
) -> Result<(), WriteError> {
    check_work_item_completion_with(id, dependencies, |id| {
        vault.work_item_status(id).expect("validated prerequisite")
    })
}

fn check_work_item_completion_with(
    id: Id,
    dependencies: &[Id],
    status: impl Fn(Id) -> WorkItemStatus,
) -> Result<(), WriteError> {
    let readiness = WorkItemReadiness::derive(
        WorkItemStatus::Todo,
        dependencies.iter().map(|&id| (id, status(id))),
    );
    match readiness {
        WorkItemReadiness::Blocked { prerequisite_ids } => Err(WriteError::WorkItemBlocked {
            id,
            prerequisites: prerequisite_ids,
        }),
        _ => Ok(()),
    }
}

fn prepare_work_item_status(
    item: &WorkItem,
    revision: &Revision,
    status: WorkItemStatus,
    recorded_at: DateTime<Utc>,
    check_completion: impl FnOnce(&[Id]) -> Result<(), WriteError>,
) -> Result<Revision, WriteError> {
    if item.status == status {
        return Ok(revision.clone());
    }
    if !item.status.can_transition_to(status) {
        return Err(WriteError::InvalidWorkItemTransition {
            id: item.id,
            from: item.status,
            to: status,
        });
    }
    if status == WorkItemStatus::Completed {
        check_completion(&item.depends_on)?;
    }
    document::set_work_item_status(&revision.0, item, status, recorded_at)
        .map(Revision::from_source)
        .map_err(WriteError::InvalidDocument)
}

fn prepare_work_item_patch(
    vault: &Vault,
    id: Id,
    revision: &Revision,
    patch: WorkItemPatch,
) -> Result<Revision, WriteError> {
    if !vault.work_items.contains_key(&id) {
        if patch.plan.is_some() {
            return Err(WriteError::UnsupportedWorkItemField {
                id,
                field: "planned time",
            });
        }
        if patch.estimate.is_some() && !vault.units.contains_key(&id) {
            return Err(WriteError::UnsupportedWorkItemField {
                id,
                field: "estimate",
            });
        }
    }
    let updated = document::patch_work_item(&revision.0, patch, vault.timezone())
        .map_err(WriteError::InvalidDocument)?;
    if updated != revision.0.as_ref()
        && vault.work_item_status(id) == Some(WorkItemStatus::Archived)
    {
        return Err(WriteError::InvalidDocument(anyhow!(
            "archived WorkItem {id} is read-only"
        )));
    }
    Ok(Revision::from_source(updated))
}

fn check_work_item_prerequisite_sources(
    vault: &Vault,
    dependencies: &[Id],
) -> Result<(), WriteError> {
    for &id in dependencies {
        check_on_disk(
            vault.source(id).expect("validated prerequisite path"),
            id,
            vault.revision(id).expect("validated prerequisite revision"),
        )?;
    }
    Ok(())
}

fn ensure_completion_allowed(
    vault: &Vault,
    id: Id,
    status: WorkUnitStatus,
) -> Result<(), WriteError> {
    match status {
        WorkUnitStatus::Completed => Ok(()),
        WorkUnitStatus::Cancelled => Err(WriteError::Cancelled { id }),
        _ if vault.graph.blocked(id) => Err(WriteError::Blocked { id }),
        _ => Ok(()),
    }
}

fn check_new_prerequisites(vault: &Vault, unit: &WorkUnit) -> Result<BTreeSet<Id>, WriteError> {
    let unique: BTreeSet<_> = unit.depends_on.iter().copied().collect();
    if unique.len() != unit.depends_on.len()
        || unique.iter().any(|id| !vault.units.contains_key(id))
    {
        return Err(WriteError::InvalidDocument(anyhow!(
            "Invalid prerequisites"
        )));
    }
    Ok(unique)
}

/// Parallel reads preserve the first conflict in the caller's order.
fn check_sources(vault: &Vault, dependencies: &[Id]) -> Result<(), WriteError> {
    let check = |chunk: &[Id]| {
        chunk.iter().try_for_each(|&dep| {
            check_on_disk(
                vault.source(dep).expect("validated guard"),
                dep,
                &vault.revisions[&dep],
            )
            .map(|_| ())
        })
    };
    if dependencies.len() < 128 {
        check(dependencies)
    } else {
        // Keep the journal on its owner. Join in document order so the
        // first conflict is the same one a sequential scan would report.
        std::thread::scope(|scope| {
            let mut chunks = dependencies.chunks(dependencies.len().div_ceil(4));
            let local = chunks.next().unwrap();
            let mut threads = Vec::with_capacity(chunks.len());
            for chunk in chunks {
                let worker = std::thread::Builder::new().spawn_scoped(scope, move || check(chunk));
                threads.push((chunk, worker));
            }
            let mut result = check(local);
            for (chunk, worker) in threads {
                let checked = match worker {
                    Ok(handle) => handle.join().unwrap_or_else(|_| {
                        Err(WriteError::Storage(anyhow!(
                            "prerequisite check thread failed"
                        )))
                    }),
                    Err(_) => check(chunk),
                };
                result = result.and(checked);
            }
            result
        })
    }
}

fn publish_completion(
    lock: &LockedRoot,
    vault: &Vault,
    current: PersistedDocument,
    next_revision: Revision,
    event: &WorkUnitCompleted,
    origin_device_id: Option<Id>,
    trigger_workflows: bool,
) -> Result<PersistedDocument, WriteError> {
    let start = Instant::now();
    let PersistedDocument { path, id, revision } = current;
    let journal = match lock.completions.as_ref() {
        Some(journal) => journal,
        None => &CompletionJournal::open(&lock.root, true)
            .map_err(WriteError::Storage)?
            .expect("create requested"),
    };
    check_on_disk(&path, id, &revision)?;
    // The database directory entry must survive a crash before Markdown is published.
    let sync_started = Instant::now();
    sync_directory(open_directory(&lock.root).map_err(WriteError::Storage)?)
        .map_err(|error| storage(error, "syncing", &lock.root))?;
    if let Some(session) = &lock.session {
        session.record_sync(
            &lock.root,
            sync_started.elapsed().as_nanos() >= u128::from(plan::SLOW_SYNC_NS),
        );
    }
    journal
        .prepare(
            event,
            &revision.digest(),
            &next_revision.digest(),
            origin_device_id,
            trigger_workflows,
        )
        .context("preparing WorkUnit completion event")
        .map_err(WriteError::Storage)?;
    // External editors need not honour the Vault lock. Recheck the inputs
    // that made completion legal, and abort the prepared event on conflict.
    let guard = Instant::now();
    let dependencies = &vault.units[&id].data.depends_on;
    let checked = check_sources(vault, dependencies);
    let replace_start = Instant::now();
    let replaced = checked.and_then(|()| lock.replace_recorded(path, id, &revision, next_revision));
    let finalize = Instant::now();
    let publication = match replaced {
        Ok(document) => match journal.commit() {
            Ok(()) => Ok(document),
            Err(error) => Err(WriteError::PublishedButNotSynced {
                document,
                source: io::Error::other(error.context("committing WorkUnit completion event")),
            }),
        },
        Err(error @ WriteError::PublishedButNotSynced { .. }) => Err(error),
        Err(error) => {
            journal
                .abort()
                .with_context(|| format!("{error}. Could not clear the prepared completion"))
                .map_err(WriteError::Storage)?;
            Err(error)
        }
    };
    if let Some(session) = &lock.session {
        session.record_publication(
            dependencies.len(),
            guard.duration_since(start).as_nanos() as u64,
            replace_start.duration_since(guard).as_nanos() as u64,
            finalize.duration_since(replace_start).as_nanos() as u64,
            finalize.elapsed().as_nanos() as u64,
        );
    }
    publication
}

fn publish_calendar_event(
    root: &Path,
    id: Id,
    source: String,
) -> Result<PersistedDocument, WriteError> {
    let calendar = root.join("calendar");
    ensure_subdirectory(root, &calendar).map_err(WriteError::Storage)?;
    let path = calendar.join(format!("{id}.md"));
    let temp = stage(&calendar, &source, None).map_err(WriteError::Storage)?;
    let directory = open_directory(&calendar).map_err(WriteError::Storage)?;
    temp.persist_noclobber(&path)
        .map_err(|err| publish_error(err.error, &path))?;
    sync_published(directory, id, path, Revision::from_source(source))
}

#[cfg(unix)]
fn publish_calendar_batch(root: &Path, events: &[(Id, String)]) -> Result<(), WriteError> {
    use std::os::unix::fs::PermissionsExt;

    let destination = root.join("calendar");
    ensure_subdirectory(root, &destination).map_err(WriteError::Storage)?;
    let parent_dir = open_directory(root).map_err(WriteError::Storage)?;
    let before = CalendarDirectorySnapshot::read(&destination).map_err(WriteError::Storage)?;
    let staged = tempfile::Builder::new()
        .prefix(".mcbtodo-calendar-")
        .tempdir_in(root)
        .map_err(|error| storage(error, "staging calendar events in", root))?;

    for name in before.entries.keys() {
        fs::hard_link(destination.join(name), staged.path().join(name)).map_err(|error| {
            storage(
                error,
                "staging existing calendar file",
                &destination.join(name),
            )
        })?;
    }
    for (id, source) in events {
        let name = format!("{id}.md");
        let path = staged.path().join(&name);
        stage(staged.path(), source, None)
            .map_err(WriteError::Storage)?
            .persist_noclobber(&path)
            .map_err(|error| publish_error(error.error, &destination.join(name)))?;
    }
    let linked = CalendarDirectorySnapshot::read(staged.path()).map_err(WriteError::Storage)?;
    if !before
        .entries
        .iter()
        .all(|(name, identity)| linked.entries.get(name) == Some(identity))
    {
        return Err(WriteError::Storage(anyhow!(
            "calendar changed while staging imported events"
        )));
    }
    fs::set_permissions(staged.path(), fs::Permissions::from_mode(before.mode))
        .map_err(|error| storage(error, "setting permissions for", staged.path()))?;
    sync_directory(open_directory(staged.path()).map_err(WriteError::Storage)?)
        .map_err(|error| storage(error, "syncing", staged.path()))?;

    if CalendarDirectorySnapshot::read(&destination).map_err(WriteError::Storage)? != before {
        return Err(WriteError::Storage(anyhow!(
            "calendar changed while staging imported events"
        )));
    }
    exchange_directories(staged.path(), &destination)
        .map_err(|error| storage(error, "publishing calendar events at", &destination))?;

    let result = sync_directory(parent_dir)
        .context("syncing the Vault root after calendar publication")
        .and_then(|()| {
            ensure!(
                CalendarDirectorySnapshot::read(staged.path())? == before,
                "the displaced calendar directory changed during publication"
            );
            Ok(())
        });
    if let Err(source) = result {
        return Err(WriteError::CalendarPublicationUncertain {
            directory: destination,
            source: source.context(format!(
                "previous calendar retained at {}",
                staged.keep().display()
            )),
        });
    }
    Ok(())
}

#[cfg(not(unix))]
fn publish_calendar_batch(_root: &Path, _events: &[(Id, String)]) -> Result<(), WriteError> {
    Err(WriteError::Storage(anyhow!(
        "atomic calendar publication is unsupported on this platform"
    )))
}

#[cfg(unix)]
#[derive(Debug, PartialEq, Eq)]
struct CalendarDirectorySnapshot {
    identity: (u64, u64),
    mode: u32,
    entries: std::collections::BTreeMap<std::ffi::OsString, (u64, u64)>,
}

#[cfg(unix)]
impl CalendarDirectorySnapshot {
    fn read(directory: &Path) -> Result<Self> {
        use std::os::unix::fs::MetadataExt;

        let metadata = fs::symlink_metadata(directory)?;
        ensure!(
            metadata.is_dir(),
            "expected directory at {}",
            directory.display()
        );
        let mut entries = std::collections::BTreeMap::new();
        for item in fs::read_dir(directory)? {
            let item = item?;
            ensure!(
                item.file_type()?.is_file(),
                "expected regular file at {}",
                item.path().display()
            );
            let file = item.metadata()?;
            entries.insert(item.file_name(), (file.dev(), file.ino()));
        }
        Ok(Self {
            identity: (metadata.dev(), metadata.ino()),
            mode: metadata.mode(),
            entries,
        })
    }
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
pub(super) fn exchange_directories(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::EXCHANGE).map_err(Into::into)
}

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "android", target_vendor = "apple"))
))]
pub(super) fn exchange_directories(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic calendar directory exchange unavailable",
    ))
}

fn publish_reminder(root: &Path, id: Id, source: String) -> Result<PersistedDocument, WriteError> {
    ensure_subdirectory(root, &root.join("reminders")).map_err(WriteError::Storage)?;
    let reminders = root.join("reminders");
    let path = reminders.join(format!("{id}.md"));
    let temp = stage(&reminders, &source, None).map_err(WriteError::Storage)?;
    let directory = open_directory(&reminders).map_err(WriteError::Storage)?;
    temp.persist_noclobber(&path)
        .map_err(|err| publish_error(err.error, &path))?;
    sync_published(directory, id, path, Revision::from_source(source))
}

impl LockedRoot {
    fn owns_dependencies(&self, vault: &Vault) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.owns_dependencies(vault))
    }

    fn replace_recorded(
        &self,
        path: PathBuf,
        id: Id,
        revision: &Revision,
        updated: Revision,
    ) -> Result<PersistedDocument, WriteError> {
        replace_with(
            path,
            id,
            revision,
            updated,
            || Ok(()),
            self.session.as_ref(),
        )
    }

    fn record_edit(&self, doc: &PersistedDocument, parsed: document::Parsed) {
        if let Some(session) = &self.session {
            session.committed(&self.root, std::iter::once((doc.clone(), parsed)));
        }
    }
}

struct LockedRoot {
    session: Option<crate::VaultSession>,
    root: PathBuf,
    completions: Option<CompletionJournal>,
    _lock: WriterLock,
}

fn reconcile_completion(
    journal: &CompletionJournal,
    pending: PendingCompletion,
    vault: &Vault,
) -> Result<(), WriteError> {
    let id = pending.event.work_unit_id;
    let (path, revision, published) = match_pending_completion(vault, pending)?;
    check_on_disk(path, id, revision)?;
    // Both branches rely on this path surviving a subsequent crash.
    let parent = path.parent().expect("work unit has a directory");
    sync_directory(open_directory(parent).map_err(WriteError::Storage)?)
        .map_err(|error| storage(error, "syncing", parent))?;
    if published {
        journal.commit()
    } else {
        journal.abort()
    }
    .context("reconciling the WorkUnit completion journal")
    .map_err(WriteError::Storage)
}

fn match_pending_completion(
    vault: &Vault,
    pending: PendingCompletion,
) -> Result<(&Path, &Revision, bool), WriteError> {
    let id = pending.event.work_unit_id;
    if let Some(unit) = vault.units.get(&id)
        && let Some(revision) = vault.revision(id)
    {
        let digest = revision.digest();
        let published = digest == pending.after;
        if published || digest == pending.before {
            return Ok((&unit.path, revision, published));
        }
    }
    Err(WriteError::CompletionRecoveryConflict {
        id,
        before: pending.before,
        after: pending.after,
    })
}

// A concurrent process launch can briefly inherit an open file description
// before exec closes it. Release the advisory lock at the end of the operation
// even while another process still holds a duplicate descriptor.
#[derive(Debug)]
pub(super) struct WriterLock(File);

impl Drop for WriterLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub(super) fn lock(root: &Path) -> Result<WriterLock> {
    crate::require_markdown(root)?;
    let path = root.join(".mcbtodo-vault.lock");
    let file = open_lock_file(&path)?;
    file.lock()
        .with_context(|| format!("locking {}", path.display()))?;
    Ok(WriterLock(file))
}

pub(super) fn try_lock(root: &Path) -> Result<WriterLock> {
    crate::require_markdown(root)?;
    let path = root.join(".mcbtodo-vault.lock");
    let file = open_lock_file(&path)?;
    file.try_lock()
        .map_err(|error| match error {
            TryLockError::WouldBlock => io::Error::from(io::ErrorKind::WouldBlock),
            TryLockError::Error(error) => error,
        })
        .with_context(|| format!("locking {}", path.display()))?;
    Ok(WriterLock(file))
}

fn open_lock_file(path: &Path) -> Result<File> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => Ok(file),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            ensure!(
                is_kind(path, fs::FileType::is_file)?,
                "expected a file at {}",
                path.display()
            );
            OpenOptions::new()
                .write(true)
                .open(path)
                .with_context(|| format!("opening {}", path.display()))
        }
        Err(err) => Err(err).with_context(|| format!("creating {}", path.display())),
    }
}

fn check_revision(vault: &Vault, id: Id, expected: &Revision) -> Result<(), WriteError> {
    if vault.revision(id) != Some(expected) {
        return Err(WriteError::StaleRevision { id });
    }
    Ok(())
}

fn check_new_id(vault: &Vault, id: Id) -> Result<(), WriteError> {
    if vault.source(id).is_some() {
        return Err(WriteError::DuplicateId { id });
    }
    Ok(())
}

fn target_error(err: io::Error, path: &Path, id: Id) -> WriteError {
    if err.kind() == io::ErrorKind::NotFound {
        WriteError::StaleRevision { id }
    } else {
        storage(err, "reading", path)
    }
}

fn target_metadata(path: &Path, id: Id, revision: &Revision) -> Result<fs::Metadata, WriteError> {
    let parent = path.parent().expect("document has a directory");
    check_directory(parent).map_err(WriteError::Storage)?;
    let metadata = fs::symlink_metadata(path).map_err(|e| target_error(e, path, id))?;
    if !metadata.is_file() || metadata.len() != revision.0.len() as u64 {
        return Err(WriteError::StaleRevision { id });
    }
    Ok(metadata)
}

fn check_on_disk(path: &Path, id: Id, revision: &Revision) -> Result<fs::Metadata, WriteError> {
    let metadata = target_metadata(path, id, revision)?;
    if fs::read(path).map_err(|e| target_error(e, path, id))? != revision.0.as_bytes() {
        return Err(WriteError::StaleRevision { id });
    }
    Ok(metadata)
}

fn check_directory(dir: &Path) -> Result<()> {
    ensure!(
        is_kind(dir, fs::FileType::is_dir)? && dir.canonicalize()? == dir,
        "expected a canonical directory at {}",
        dir.display()
    );
    Ok(())
}

fn ensure_subdirectory(parent: &Path, child: &Path) -> Result<()> {
    check_directory(parent)?;
    match fs::create_dir(child) {
        Ok(()) => sync_directory(open_directory(parent)?)
            .with_context(|| format!("syncing {}", parent.display())),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => check_directory(child),
        Err(err) => Err(err).with_context(|| format!("creating {}", child.display())),
    }
}

fn publish_child(
    project: &Path,
    subdirectory: &str,
    id: Id,
    source: String,
    verify: impl Fn() -> Result<(), WriteError>,
) -> Result<PersistedDocument, WriteError> {
    let parent = project.parent().expect("project has a directory");
    publish_in_directory_checked(parent, subdirectory, id, source, verify)
}

fn publish_in_directory(
    root: &Path,
    subdirectory: &str,
    id: Id,
    source: String,
) -> Result<PersistedDocument, WriteError> {
    publish_in_directory_checked(root, subdirectory, id, source, || Ok(()))
}

fn publish_in_directory_checked(
    root: &Path,
    subdirectory: &str,
    id: Id,
    source: String,
    verify: impl Fn() -> Result<(), WriteError>,
) -> Result<PersistedDocument, WriteError> {
    let child_dir = root.join(subdirectory);
    verify()?;
    ensure_subdirectory(root, &child_dir).map_err(WriteError::Storage)?;
    let path = child_dir.join(format!("{id}.md"));
    let temp = stage(&child_dir, &source, None).map_err(WriteError::Storage)?;
    let directory = open_directory(&child_dir).map_err(WriteError::Storage)?;
    verify()?;
    temp.persist_noclobber(&path)
        .map_err(|err| publish_error(err.error, &path))?;
    sync_published(directory, id, path, Revision::from_source(source))
}

fn replace(
    path: PathBuf,
    id: Id,
    revision: &Revision,
    updated: Revision,
) -> Result<PersistedDocument, WriteError> {
    replace_checked(path, id, revision, updated, || Ok(()))
}

fn replace_checked(
    path: PathBuf,
    id: Id,
    revision: &Revision,
    updated: Revision,
    verify: impl FnOnce() -> Result<(), WriteError>,
) -> Result<PersistedDocument, WriteError> {
    replace_with(path, id, revision, updated, verify, None)
}

fn replace_with(
    path: PathBuf,
    id: Id,
    revision: &Revision,
    updated: Revision,
    verify: impl FnOnce() -> Result<(), WriteError>,
    session: Option<&crate::VaultSession>,
) -> Result<PersistedDocument, WriteError> {
    let parent = path.parent().expect("document has a directory");
    // Staging needs only the mode. Compare exact bytes after all other
    // guards have run, immediately before replacing the target.
    let permissions = target_metadata(&path, id, revision)?.permissions();
    let temp = stage(parent, &updated.0, Some(permissions.clone())).map_err(WriteError::Storage)?;
    if let Some(session) = session
        && let Ok(metadata) = temp.as_file().metadata()
    {
        session.record_stage(&path, &metadata);
    }
    let directory = open_directory(parent).map_err(WriteError::Storage)?;
    verify()?;
    let start = Instant::now();
    let current = check_on_disk(&path, id, revision)?;
    let elapsed = start.elapsed();
    if current.permissions() != permissions {
        return Err(WriteError::StaleRevision { id });
    }
    let persisted = temp.persist(&path);
    if let Some(session) = session {
        session.record_target_guard(elapsed.as_nanos() as u64);
    }
    persisted.map_err(|err| storage(err.error, "replacing", &path))?;
    sync_published(directory, id, path, updated)
}

fn publish_project(
    root: &Path,
    slug: &str,
    id: Id,
    source: String,
    prepare: impl FnOnce(&Path) -> Result<(), WriteError>,
) -> Result<PersistedDocument, WriteError> {
    let projects = root.join("projects");
    ensure_subdirectory(root, &projects).map_err(WriteError::Storage)?;
    // Stage outside the loader's `projects/` scan. A reader sees the whole
    // project directory appear in a single rename.
    let staged =
        tempfile::tempdir_in(root).map_err(|err| storage(err, "staging a project in", root))?;
    let staged_file = staged.path().join("project.md");
    stage(staged.path(), &source, None)
        .map_err(WriteError::Storage)?
        .persist_noclobber(&staged_file)
        .map_err(|err| publish_error(err.error, &staged_file))?;
    prepare(staged.path())?;
    sync_directory(open_directory(staged.path()).map_err(WriteError::Storage)?)
        .map_err(|err| storage(err, "syncing", staged.path()))?;

    let destination = projects.join(slug);
    let root_dir = open_directory(root).map_err(WriteError::Storage)?;
    let projects_dir = open_directory(&projects).map_err(WriteError::Storage)?;
    rename_directory_noclobber(staged.path(), &destination)
        .map_err(|err| publish_error(err, &destination))?;
    let document = sync_published(
        projects_dir,
        id,
        destination.join("project.md"),
        Revision::from_source(source),
    )?;
    if let Err(source) = sync_directory(root_dir) {
        return Err(WriteError::PublishedButNotSynced { document, source });
    }
    Ok(document)
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
pub(super) fn rename_directory_noclobber(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
pub(super) fn rename_directory_noclobber(_from: &Path, _to: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "atomic no-replace directory rename is unsupported on this platform",
    ))
}

fn publish_error(error: io::Error, path: &Path) -> WriteError {
    if error.kind() == io::ErrorKind::AlreadyExists {
        WriteError::DestinationExists {
            path: path.to_owned(),
        }
    } else {
        storage(error, "publishing", path)
    }
}

pub(super) fn open_directory(dir: &Path) -> Result<Option<File>> {
    check_directory(dir)?;
    #[cfg(unix)]
    return File::open(dir)
        .map(Some)
        .with_context(|| format!("opening {} for sync", dir.display()));
    #[cfg(not(unix))]
    Ok(None)
}

pub(super) fn stage(
    dir: &Path,
    source: &str,
    permissions: Option<fs::Permissions>,
) -> Result<NamedTempFile> {
    check_directory(dir)?;
    let temp = NamedTempFile::new_in(dir)
        .with_context(|| format!("staging an update in {}", dir.display()))?;
    let temp = write_stage(temp, source, permissions)?;
    temp.as_file().sync_all().context("syncing staged file")?;
    Ok(temp)
}

fn write_stage(
    mut temp: NamedTempFile,
    source: &str,
    permissions: Option<fs::Permissions>,
) -> Result<NamedTempFile> {
    temp.write_all(source.as_bytes())
        .context("writing staged Markdown")?;
    if let Some(permissions) = permissions {
        temp.as_file()
            .set_permissions(permissions)
            .context("setting staged file permissions")?;
    }
    Ok(temp)
}

pub(super) fn sync_directory(directory: Option<File>) -> io::Result<()> {
    match directory {
        Some(directory) => directory.sync_all(),
        None => Ok(()),
    }
}

fn sync_published(
    directory: Option<File>,
    id: Id,
    path: PathBuf,
    revision: Revision,
) -> Result<PersistedDocument, WriteError> {
    let document = PersistedDocument { id, path, revision };
    match sync_directory(directory) {
        Ok(()) => Ok(document),
        Err(source) => Err(WriteError::PublishedButNotSynced { document, source }),
    }
}

fn storage(error: io::Error, action: &str, path: &Path) -> WriteError {
    WriteError::Storage(anyhow::Error::new(error).context(format!("{action} {}", path.display())))
}
