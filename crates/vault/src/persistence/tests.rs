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
        let after = Revision::from_source(before.0.replace("status: todo", "status: completed"));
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
