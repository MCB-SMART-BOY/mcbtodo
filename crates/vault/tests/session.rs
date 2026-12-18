use std::{fs, path::Path};

use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_domain::Id;
use mcbtodo_vault::{
    CaptureMode, CompleteWorkUnit, DocumentChange, SetDeadline, SetWorkUnitDependencies, Vault,
    VaultObservation, VaultSession, VaultStore, WriteError, projection::VAULT_METADATA_FILE,
};
use tempfile::{TempDir, tempdir};

const READ: &str = "projects/demo/units/read-spec.md";
const IMPLEMENT: &str = "projects/demo/units/implement.md";
const UNIT: Id = Id::from_u128(0x30000000_0000_4000_8000_000000000002);
const READ_ID: Id = Id::from_u128(0x30000000_0000_4000_8000_000000000001);
const TASK: Id = Id::from_u128(0x02051d37_d7d9_4331_88f5_ce38a1a36f05);

fn assert_fresh(root: &Path, next: &VaultObservation) -> Result<()> {
    let fresh = Vault::load(root, UTC)?;
    assert!(next.vault.has_same_documents(&fresh));
    let outline = |v: &Vault| {
        v.outline()
            .into_iter()
            .map(|row| (row.id, row.project_id, row.task_id, row.depth))
            .collect::<Vec<_>>()
    };
    assert_eq!(outline(&next.vault), outline(&fresh));
    let graph = next.vault.task_graph();
    assert_eq!(graph.order(), fresh.task_graph().order());
    assert!(graph.edges().eq(fresh.task_graph().edges()));
    for &id in graph.order() {
        assert_eq!(graph.blocked(id), fresh.task_graph().blocked(id));
        let current = next.vault.work_unit(id).unwrap();
        let expected = fresh.work_unit(id).unwrap();
        assert_eq!(current.title, expected.title);
        assert_eq!(
            serde_json::to_value(&current.data)?,
            serde_json::to_value(&expected.data)?
        );
    }
    Ok(())
}

fn fixture() -> Result<TempDir> {
    let root = tempdir()?;
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/projection-vault");
    for path in [
        VAULT_METADATA_FILE,
        "projects/demo/project.md",
        "projects/demo/tasks/template.md",
        READ,
        IMPLEMENT,
    ] {
        let target = root.path().join(path);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(source.join(path), target)?;
    }
    Ok(root)
}

#[test]
fn native_creations_and_external_edits_survive_a_shared_session_and_checkpoint() -> Result<()> {
    use mcbtodo_domain::{WorkItem, time::DateSpan};
    use mcbtodo_vault::CreateWorkItem;
    let root = fixture()?;
    let cache = tempdir()?;
    let owner = || VaultSession::default().with_parse_cache(cache.path().to_owned(), [37; 32]);
    let session = owner();
    let store = VaultStore::new(root.path(), UTC).with_session(session.clone());
    session.observe_local(root.path(), UTC, CaptureMode::Verify)?;
    let id = Id::from_u128(101);
    let mut item = WorkItem::new(id);
    item.parent_id = Some(TASK);
    item.depends_on.push(UNIT);
    let saved = store.create_work_item(CreateWorkItem {
        item,
        title: "Follow up".into(),
        body: "".into(),
    })?;
    let after = session.observe_local(root.path(), UTC, CaptureMode::Committed)?;
    assert_eq!(after.changes.documents[&id], DocumentChange::Committed);
    assert_eq!(after.timings.reused_edits, 1);
    assert_fresh(root.path(), &after)?;
    let text = fs::read_to_string(&saved.path)?.replacen(
        "---\n",
        "---\ndeadline: {kind: date, value: 2026-11-25}\n",
        1,
    );
    fs::write(&saved.path, text)?;
    let next = session.observe_local(root.path(), UTC, CaptureMode::Verify)?;
    assert_eq!(next.changes.documents[&id], DocumentChange::External);
    assert!(after.vault.work_item(id).unwrap().data.deadline.is_none());
    let day = "2026-11-25".parse()?;
    let window = DateSpan::new(day, day)?;
    let restored = owner().observe_local(root.path(), UTC, CaptureMode::Verify)?;
    assert_fresh(root.path(), &restored)?;
    assert_eq!(restored.vault.calendar_order(id), 3);
    let expected = restored
        .vault
        .calendar_between(window)?
        .into_iter()
        .filter(|entry| entry.id == id)
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), 1);
    assert_eq!(
        serde_json::to_value(restored.vault.calendar_for(id, window)?)?,
        serde_json::to_value(expected)?
    );
    Ok(())
}

#[test]
fn retained_view_is_immutable_and_new_view_reports_only_changed_ids() -> Result<()> {
    let root = fixture()?;
    let session = VaultSession::default();
    let old = session.observe(root.path(), UTC)?;
    assert_eq!(old.timings.scans, 2);
    assert!(old.changes.base.is_none());
    let path = root.path().join(IMPLEMENT);
    fs::write(
        &path,
        fs::read_to_string(&path)?.replace("Implement Projection", "Edited"),
    )?;
    let edited = session.observe(root.path(), UTC)?;
    assert_eq!(edited.timings.parsed, 1);
    assert_eq!(edited.changes.base, Some(old.changes.revision));
    assert_eq!(
        edited.changes.documents,
        [(UNIT, DocumentChange::External)].into()
    );
    assert_eq!(
        old.vault.work_unit(UNIT).unwrap().title,
        "Implement Projection"
    );
    assert_eq!(edited.vault.work_unit(UNIT).unwrap().title, "Edited");
    fs::remove_file(path)?;
    let deleted = session.observe(root.path(), UTC)?;
    assert_eq!(
        deleted.changes.documents,
        [(UNIT, DocumentChange::Deleted)].into()
    );
    assert_eq!(deleted.timings.parsed, 0);
    assert!(deleted.vault.work_unit(UNIT).is_none());
    let next = session.observe(root.path(), UTC)?;
    assert_eq!(next.timings.scans, 1);
    assert!(next.changes.documents.is_empty());
    assert_eq!(next.changes.revision, deleted.changes.revision);
    Ok(())
}

#[test]
fn exact_receipts_do_not_mask_external_overwrites_or_stale_failures() -> Result<()> {
    let root = fixture()?;
    let session = VaultSession::default();
    let store = VaultStore::new(root.path(), UTC).with_session(session.clone());
    let revision = session
        .observe(root.path(), UTC)?
        .vault
        .revision(UNIT)
        .unwrap()
        .clone();
    let published = store.set_deadline(SetDeadline {
        id: UNIT,
        deadline: None,
        expected_revision: revision,
    })?;
    let path = root.path().join(IMPLEMENT);
    let mtime = fs::metadata(&path)?.modified()?;
    fs::write(
        &path,
        fs::read_to_string(&path)?.replace("Implement Projection", "Implement Something!"),
    )?;
    fs::OpenOptions::new()
        .write(true)
        .open(&path)?
        .set_modified(mtime)?;
    let edited = session.observe(root.path(), UTC)?;
    assert_eq!(edited.timings.scans, 2);
    assert_eq!(edited.changes.publications, 1);
    assert_eq!(edited.changes.committed, 0);
    assert_eq!(
        edited.changes.documents,
        [(UNIT, DocumentChange::External)].into()
    );
    let fresh = edited.vault.revision(UNIT).unwrap().clone();
    drop(edited);
    assert!(matches!(
        store.complete_work_unit(CompleteWorkUnit {
            id: UNIT,
            expected_revision: published.revision,
        }),
        Err(WriteError::StaleRevision { .. })
    ));
    let failed = session.observe(root.path(), UTC)?;
    assert!(failed.changes.documents.is_empty());
    assert_eq!(failed.changes.publications, 0);
    drop(failed);
    let completed = store.complete_work_unit(CompleteWorkUnit {
        id: UNIT,
        expected_revision: fresh,
    })?;
    let observed = session.observe(root.path(), UTC)?;
    assert_eq!(observed.timings.scans, 1);
    assert_eq!(
        observed.changes.documents,
        [(UNIT, DocumentChange::Committed)].into()
    );
    assert_eq!(observed.changes.publications, 1);
    store.complete_work_unit(CompleteWorkUnit {
        id: UNIT,
        expected_revision: completed.revision,
    })?;
    let retry = session.observe(root.path(), UTC)?;
    assert_eq!(retry.changes.publications, 0);
    assert!(retry.changes.documents.is_empty());
    assert_eq!(retry.changes.revision, observed.changes.revision);
    Ok(())
}

#[test]
fn failed_input_scan_keeps_prior_timings_and_requires_valid_input_before_reuse() -> Result<()> {
    let root = fixture()?;
    let session = VaultSession::default();
    let store = VaultStore::new(root.path(), UTC).with_session(session.clone());
    let revision = session
        .observe(root.path(), UTC)?
        .vault
        .revision(UNIT)
        .unwrap()
        .clone();
    let request = || SetDeadline {
        id: UNIT,
        expected_revision: revision.clone(),
        deadline: None,
    };
    store.set_deadline(request())?;
    let path = root.path().join("work-items");
    fs::create_dir(&path)?;
    fs::write(path.join("occupied.md"), "# Other")?;
    assert!(store.set_deadline(request()).is_err());
    assert!(session.take_write_timings().scans >= 1);
    assert!(
        session
            .observe_local(root.path(), UTC, CaptureMode::Committed)
            .is_err()
    );
    assert!(session.observe(root.path(), UTC).is_err());
    fs::remove_file(path.join("occupied.md"))?;
    let recovered = session.observe(root.path(), UTC)?;
    assert!(recovered.changes.base.is_none());
    assert_eq!(recovered.timings.scans, 2);
    assert_eq!(recovered.timings.parsed, 4);
    Ok(())
}

#[test]
fn watcher_reuses_unmodified_documents_and_keeps_the_last_valid_graph() -> Result<()> {
    let fixture = fixture()?;
    let root = fixture.path();
    let mut current = mcbtodo_vault::Vault::load(root, UTC)?;
    assert_eq!(current.refresh_local(root, UTC)?.parsed, 0);
    let path = root.join(READ);
    let before = fs::read_to_string(&path)?;
    let reopen = before.replace("completed", "cancelled");
    fs::write(&path, &reopen)?;
    assert_eq!(current.refresh_local(root, UTC)?.parsed, 1);
    assert!(current.task_graph().blocked(UNIT));
    fs::write(
        &path,
        before.replace("depends_on: []", &format!("depends_on: [{UNIT}]")),
    )?;
    assert!(current.refresh_local(root, UTC).is_err());
    assert!(current.task_graph().blocked(UNIT));
    fs::write(&path, before)?;
    assert_eq!(current.refresh_local(root, UTC)?.parsed, 1);
    assert!(!current.task_graph().blocked(UNIT));
    assert!(current.has_same_documents(&mcbtodo_vault::Vault::load(root, UTC)?));
    Ok(())
}

#[test]
fn committed_creations_and_task_edits_reuse_the_exact_rendered_document() -> Result<()> {
    use mcbtodo_domain::Task;
    use mcbtodo_vault::CaptureTask;
    let root = fixture()?;
    let session = VaultSession::default();
    let store = VaultStore::new(root.path(), UTC).with_session(session.clone());
    let project = Id::from_u128(0x10000000_0000_4000_8000_000000000001);
    let old = session.observe(root.path(), UTC)?;
    let id = Id::new_v4();
    store.capture_task(CaptureTask {
        task: Task::new(id, project),
        title: "New task".into(),
        body: String::new(),
        expected_revision: old.vault.revision(project).unwrap().clone(),
    })?;
    let next = session.observe_local(root.path(), UTC, CaptureMode::Committed)?;
    assert_eq!(
        next.changes.documents,
        [(id, DocumentChange::Committed)].into()
    );
    assert_eq!(
        (
            next.timings.scans,
            next.timings.path_reads,
            next.timings.parsed,
            next.timings.reused_edits
        ),
        (0, 0, 0, 1)
    );
    assert!(old.vault.source(id).is_none());
    assert!(
        next.vault
            .has_same_documents(&mcbtodo_vault::Vault::load(root.path(), UTC)?)
    );
    store.set_deadline(SetDeadline {
        id: project,
        deadline: None,
        expected_revision: next.vault.revision(project).unwrap().clone(),
    })?;
    let edited = session.observe_local(root.path(), UTC, CaptureMode::Committed)?;
    assert_eq!(edited.timings.parsed, 0);
    assert_eq!(edited.timings.reused_edits, 1);
    assert_eq!(edited.vault.deadline(project), Some(None));
    assert_ne!(edited.vault.deadline(project), next.vault.deadline(project));
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn watched_overwrite_beats_the_receipt_and_audit_repairs_missing_hints() -> Result<()> {
    use mcbtodo_vault::{VaultWatcher, WatchChange};
    let root = fixture()?;
    let mut watch = VaultWatcher::new(root.path())?;
    let session = VaultSession::default();
    let store = VaultStore::new(root.path(), UTC).with_session(session.clone());
    let revision = session
        .observe(root.path(), UTC)?
        .vault
        .revision(UNIT)
        .unwrap()
        .clone();
    store.set_deadline(SetDeadline {
        id: UNIT,
        deadline: None,
        expected_revision: revision,
    })?;
    let path = root.path().join(IMPLEMENT);
    let source = fs::read_to_string(&path)?;
    fs::write(&path, source.replace("Implement Projection", "Overwritten"))?;
    let next = session.observe_local(
        root.path(),
        UTC,
        CaptureMode::Watch(watch.drain_changes()?.unwrap()),
    )?;
    assert_eq!(
        next.changes.documents,
        [(UNIT, DocumentChange::External)].into()
    );
    assert_eq!(
        (
            next.timings.scans,
            next.timings.path_reads,
            next.timings.parsed,
            next.timings.reused_edits
        ),
        (0, 1, 1, 0)
    );
    assert_eq!(next.vault.work_unit(UNIT).unwrap().title, "Overwritten");
    drop(next);
    fs::write(&path, &source)?;
    let _lost = watch.drain_changes()?;
    let audited = session.observe_local(root.path(), UTC, CaptureMode::Verify)?;
    assert_eq!(audited.timings.scans, 2);
    assert_eq!(
        audited.vault.work_unit(UNIT).unwrap().title,
        "Implement Projection"
    );
    fs::write(root.path().join("misplaced.md"), &source)?;
    assert!(
        session
            .observe_local(
                root.path(),
                UTC,
                CaptureMode::Watch(watch.drain_changes()?.unwrap())
            )
            .is_err()
    );
    fs::remove_file(root.path().join("misplaced.md"))?;
    let recovered = session.observe_local(
        root.path(),
        UTC,
        CaptureMode::Watch(WatchChange::Paths(Default::default())),
    )?;
    assert!(recovered.changes.base.is_none());
    assert_eq!(recovered.timings.scans, 2);
    Ok(())
}

#[test]
fn only_a_complete_exact_publication_can_supply_the_validated_graph() -> Result<()> {
    use mcbtodo_vault::CreateWorkUnit;
    let fixture = fixture()?;
    let root = fixture.path();
    let session = VaultSession::default();
    let store = VaultStore::new(root, UTC).with_session(session.clone());
    let initial = session.observe(root, UTC)?;
    let mut unit = initial.vault.work_unit(UNIT).unwrap().data.clone();
    unit.id = Id::new_v4();
    unit.depends_on = vec![UNIT];
    let task_revision = initial.vault.revision(TASK).unwrap().clone();
    let unit_revision = initial.vault.revision(UNIT).unwrap().clone();
    drop(initial);
    let created = store.create_work_unit(CreateWorkUnit {
        unit,
        title: "Validate".into(),
        body: String::new(),
        expected_revision: task_revision,
    })?;
    let next = session.observe_local(root, UTC, CaptureMode::Committed)?;
    assert_eq!(next.timings.graph_reused, 1);
    assert_eq!(
        (
            next.timings.graph_builds,
            next.timings.parsed,
            next.timings.scans
        ),
        (0, 0, 0)
    );
    assert!(next.vault.task_graph().blocked(created.id));
    assert_fresh(root, &next)?;
    drop(next);

    let cleared = store.set_work_unit_dependencies(SetWorkUnitDependencies {
        work_unit_id: UNIT,
        depends_on: vec![],
        expected_revision: unit_revision,
    })?;
    let next = session.observe(root, UTC)?;
    assert_eq!(next.timings.graph_reused, 1);
    assert_eq!((next.timings.graph_builds, next.timings.scans), (0, 1));
    assert_fresh(root, &next)?;
    drop(next);

    store.set_work_unit_dependencies(SetWorkUnitDependencies {
        work_unit_id: UNIT,
        depends_on: vec![READ_ID],
        expected_revision: cleared.revision,
    })?;
    let read = root.join(READ);
    fs::write(
        &read,
        fs::read_to_string(&read)?.replace("completed", "todo"),
    )?;
    let next = session.observe(root, UTC)?;
    assert_eq!(next.timings.reused_edits, 1);
    assert_eq!(
        (next.timings.graph_reused, next.timings.graph_builds),
        (0, 1)
    );
    assert!(next.vault.task_graph().blocked(UNIT));
    assert_fresh(root, &next)?;
    Ok(())
}

#[cfg(target_os = "linux")]
mod writer {
    use super::*;
    use mcbtodo_vault::{VaultWatcher, WatchChange};

    fn supported(root: &Path) -> bool {
        matches!(
            rustix::fs::statfs(root).unwrap().f_type as u32,
            0x0102_1994 | 0xef53 | 0x9123_683e | 0x5846_5342
        )
    }

    #[test]
    fn missed_ordinary_edits_and_same_mtime_overwrites_beat_pending_receipts() -> Result<()> {
        let dir = fixture()?;
        let root = dir.path();
        let session = VaultSession::local_incremental();
        let store = VaultStore::new(root, UTC).with_session(session.clone());
        let mut reader = VaultWatcher::new(root)?;
        let revision = session
            .observe(root, UTC)?
            .vault
            .revision(UNIT)
            .unwrap()
            .clone();
        let read = root.join(READ);
        let mtime = fs::metadata(&read)?.modified()?;
        let earlier = fs::read_to_string(&read)?;
        let changed = earlier.replace("Read Specification", "Edit Specification");
        assert_eq!(earlier.len(), changed.len());
        fs::write(&read, changed)?;
        fs::File::options()
            .write(true)
            .open(&read)?
            .set_modified(mtime)?;
        // No hints from the application reach the writer.
        assert!(reader.drain_changes()?.is_some());
        let posted = store.set_deadline(SetDeadline {
            id: UNIT,
            deadline: None,
            expected_revision: revision,
        })?;
        let stats = session.take_write_timings();
        if supported(root) {
            assert_eq!(
                (
                    stats.incremental_checks,
                    stats.metadata_checks,
                    stats.path_reads,
                    stats.parsed,
                    stats.scans
                ),
                (1, 4, 1, 1, 0)
            );
        } else {
            assert_eq!(stats.scans, 1);
        }
        let path = root.join(IMPLEMENT);
        let replaced = path.with_extension("tmp");
        fs::write(
            &replaced,
            fs::read_to_string(&path)?.replace("Implement Projection", "External Overwrite"),
        )?;
        fs::rename(replaced, &path)?;
        assert!(matches!(
            store.set_deadline(SetDeadline {
                id: UNIT,
                deadline: None,
                expected_revision: posted.revision
            }),
            Err(WriteError::StaleRevision { .. })
        ));
        let next = session.observe_local(root, UTC, CaptureMode::Committed)?;
        assert!(next.timings.scans > 0);
        assert_eq!(next.changes.publications, 1);
        assert_eq!((next.changes.external, next.changes.committed), (2, 0));
        assert_eq!(
            next.vault.work_unit(UNIT).unwrap().title,
            "External Overwrite"
        );
        assert_fresh(root, &next)
    }

    #[test]
    fn watcher_reads_echo_once_then_writes_recheck_metadata_and_guard_bytes() -> Result<()> {
        let dir = fixture()?;
        let root = dir.path();
        let mut reader = VaultWatcher::new(root)?;
        let session = VaultSession::local_incremental();
        let store = VaultStore::new(root, UTC).with_session(session.clone());
        session.observe_local(root, UTC, CaptureMode::Verify)?;
        let rev = store.set_current_deadline(UNIT, None)?.revision;
        let update = session.observe_local(root, UTC, CaptureMode::Committed)?;
        assert_eq!(update.timings.reused_edits, 1);
        drop(update);
        session.take_write_timings();
        let echo = session.observe_local(
            root,
            UTC,
            CaptureMode::Watch(reader.drain_changes()?.unwrap()),
        )?;
        assert_eq!((echo.timings.path_reads, echo.timings.parsed), (1, 0));
        drop(echo);
        let check = || {
            store.set_deadline(SetDeadline {
                id: UNIT,
                expected_revision: rev.clone(),
                deadline: None,
            })
        };
        check()?;
        let stats = session.take_write_timings();
        if supported(root) {
            assert_eq!(
                (
                    stats.incremental_checks,
                    stats.metadata_checks,
                    stats.path_reads,
                    stats.scan_reads
                ),
                (1, 4, 0, 0)
            );
        }
        let noop = session.observe_local(root, UTC, CaptureMode::Committed)?;
        assert_eq!((noop.timings.scans, noop.changes.publications), (0, 0));
        drop(noop);
        let lost = root.join(READ);
        fs::write(
            &lost,
            fs::read_to_string(&lost)?.replace("Read Specification", "Found"),
        )?;
        reader.drain_changes()?;
        if supported(root) {
            // Even an empty watch poll joins the private cursor.
            let current = session.observe_local(
                root,
                UTC,
                CaptureMode::Watch(WatchChange::Paths(Default::default())),
            )?;
            assert_eq!(current.vault.work_unit(READ_ID).unwrap().title, "Found");
            assert_eq!(current.timings.path_reads, 1);
        }
        assert!(
            session
                .observe_local(root, UTC, CaptureMode::Committed)?
                .timings
                .scans
                > 0
        );
        Ok(())
    }

    #[test]
    fn verify_reads_every_byte_and_renames_keep_the_writer_inventory_current() -> Result<()> {
        let dir = fixture()?;
        let root = dir.path();
        let session = VaultSession::local_incremental();
        let store = VaultStore::new(root, UTC).with_session(session.clone());
        session.observe(root, UTC)?;
        let quiet = session.observe(root, UTC)?.timings;
        assert_eq!((quiet.scans, quiet.scan_reads), (1, 4));

        let path = root.join(IMPLEMENT);
        let moved = path.with_file_name("renamed.md");
        fs::rename(&path, &moved)?;
        let changed = session.observe(root, UTC)?;
        assert_eq!((changed.timings.scans, changed.timings.scan_reads), (2, 8));
        assert_eq!(changed.vault.source(UNIT), Some(moved.as_path()));
        drop(changed);
        store.set_current_deadline(UNIT, None)?;
        let stats = session.take_write_timings();
        if supported(root) {
            assert_eq!(
                (
                    stats.incremental_checks,
                    stats.metadata_checks,
                    stats.path_reads
                ),
                (1, 4, 0)
            );
        }
        assert!(!path.exists());
        let updated = session.observe_local(root, UTC, CaptureMode::Committed)?;
        assert_fresh(root, &updated)?;
        drop(updated);
        fs::rename(&moved, &path)?;
        store.set_current_deadline(UNIT, None)?;
        let restored = session.observe_local(root, UTC, CaptureMode::Committed)?;
        assert_eq!(restored.vault.source(UNIT), Some(path.as_path()));
        assert_fresh(root, &restored)?;
        let stats = session.take_write_timings();
        if supported(root) {
            assert_eq!(
                (stats.incremental_checks, stats.path_reads, stats.parsed),
                (1, 1, 0)
            );
        }
        Ok(())
    }

    #[test]
    fn fallback_and_recovery_do_not_allow_a_partial_or_cross_root_preflight() -> Result<()> {
        let dir = fixture()?;
        let root = dir.path();
        let session = VaultSession::local_incremental();
        let store = VaultStore::new(root, UTC).with_session(session.clone());
        let rev = session
            .observe(root, UTC)?
            .vault
            .revision(UNIT)
            .unwrap()
            .clone();
        let check = || {
            store.set_deadline(SetDeadline {
                id: UNIT,
                expected_revision: rev.clone(),
                deadline: None,
            })
        };
        let unrelated = root.join("misplaced.md");
        fs::copy(root.join(READ), &unrelated)?;
        assert!(matches!(check(), Err(WriteError::InvalidVault(_))));
        assert!(Vault::load(root, UTC).is_err());
        fs::remove_file(unrelated)?;
        session.take_write_timings();
        check()?;
        assert_eq!(session.take_write_timings().scans, 1);
        let restored = session.observe_local(root, UTC, CaptureMode::Committed)?;
        assert_fresh(root, &restored)?;
        assert!(restored.changes.base.is_none());
        drop(restored);
        let id = root.join(VAULT_METADATA_FILE);
        let saved = fs::read(&id)?;
        fs::write(&id, "invalid")?;
        assert!(matches!(check(), Err(WriteError::InvalidVault(_))));
        fs::write(&id, saved)?;
        session.observe(root, UTC)?;
        let outside = tempdir()?;
        let alias = outside.path().join("alias");
        fs::hard_link(root.join(READ), &alias)?;
        fs::write(&alias, "invalid")?;
        assert!(matches!(check(), Err(WriteError::InvalidVault(_))));
        let other = fixture()?;
        let second = VaultStore::new(other.path(), UTC).with_session(session.clone());
        session.take_write_timings();
        second.set_current_deadline(UNIT, None)?;
        assert_eq!(session.take_write_timings().scans, 1);
        assert!(matches!(check(), Err(WriteError::InvalidVault(_))));
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod structural {
    use super::*;
    use mcbtodo_vault::{VaultWatcher, WatchChange, projection::codes};

    fn poll(watch: &mut VaultWatcher) -> Result<CaptureMode> {
        let change = watch.drain_changes()?.expect("file event");
        assert!(matches!(change, WatchChange::Paths(_)));
        Ok(CaptureMode::Watch(change))
    }

    #[test]
    fn add_rename_reparent_and_delete_use_only_reported_unit_paths() -> Result<()> {
        let fixture = fixture()?;
        let root = fixture.path();
        let task = root.join("projects/demo/tasks/template.md");
        let other_task = Id::new_v4();
        fs::write(
            task.with_file_name("another.md"),
            fs::read_to_string(&task)?.replace(&TASK.to_string(), &other_task.to_string()),
        )?;
        let mut watch = VaultWatcher::new(root)?;
        let session = VaultSession::default();
        session.observe(root, UTC)?;
        let id = Id::new_v4();
        let new = root.join("projects/demo/units/extra.md");
        fs::write(
            &new,
            fs::read_to_string(root.join(IMPLEMENT))?.replace(&UNIT.to_string(), &id.to_string()),
        )?;
        let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
        assert_eq!(
            next.changes.documents,
            [(id, DocumentChange::External)].into()
        );
        assert_eq!(
            (
                next.timings.scans,
                next.timings.path_reads,
                next.timings.parsed
            ),
            (0, 1, 1)
        );
        assert_eq!(
            (
                next.timings.patched_units,
                next.timings.graph_builds,
                next.timings.graph_splices
            ),
            (1, 0, 1)
        );
        assert_fresh(root, &next)?;
        drop(next);

        let renamed = new.with_file_name("renamed.md");
        fs::rename(&new, &renamed)?;
        let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
        assert_eq!(
            next.changes.documents,
            [(id, DocumentChange::External)].into()
        );
        assert_eq!(next.changes.external, 1);
        assert_eq!(
            (
                next.timings.scans,
                next.timings.path_reads,
                next.timings.parsed
            ),
            (0, 1, 0)
        );
        assert_eq!(next.timings.graph_builds, 0);
        assert_fresh(root, &next)?;
        drop(next);

        fs::write(
            &new,
            fs::read_to_string(&renamed)?.replace(&TASK.to_string(), &other_task.to_string()),
        )?;
        fs::remove_file(&renamed)?;
        let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
        assert_eq!(
            (
                next.timings.scans,
                next.timings.path_reads,
                next.timings.parsed
            ),
            (0, 1, 1)
        );
        assert_eq!(
            (next.timings.patched_units, next.timings.graph_builds),
            (1, 0)
        );
        assert_eq!(
            next.vault.work_unit(id).unwrap().data.parent_task_id,
            other_task
        );
        assert_fresh(root, &next)?;
        drop(next);

        fs::remove_file(new)?;
        let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
        assert_eq!(
            next.changes.documents,
            [(id, DocumentChange::Deleted)].into()
        );
        assert_eq!(
            (
                next.timings.scans,
                next.timings.path_reads,
                next.timings.parsed
            ),
            (0, 0, 0)
        );
        assert_eq!(
            (next.timings.graph_builds, next.timings.graph_splices),
            (0, 1)
        );
        assert_fresh(root, &next)?;
        Ok(())
    }

    #[test]
    fn swapped_names_and_replaced_ids_resolve_against_the_final_batch() -> Result<()> {
        let fixture = fixture()?;
        let root = fixture.path();
        let mut watch = VaultWatcher::new(root)?;
        let session = VaultSession::default();
        session.observe(root, UTC)?;
        let first = root.join(READ);
        let second = root.join(IMPLEMENT);
        let a = fs::read_to_string(&first)?;
        let b = fs::read_to_string(&second)?;
        fs::write(&first, &b)?;
        fs::write(&second, &a)?;
        let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
        assert_eq!(next.changes.external, 2);
        assert_eq!((next.timings.scans, next.timings.graph_builds), (0, 0));
        assert_fresh(root, &next)?;
        drop(next);

        let replacement = Id::new_v4();
        fs::write(
            &first,
            b.replace(&UNIT.to_string(), &replacement.to_string()),
        )?;
        let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
        assert_eq!(
            next.changes.documents,
            [
                (UNIT, DocumentChange::Deleted),
                (replacement, DocumentChange::External),
            ]
            .into()
        );
        assert_eq!((next.timings.scans, next.timings.graph_builds), (0, 1));
        assert_fresh(root, &next)?;
        drop(next);

        fs::remove_file(second)?;
        fs::write(
            &first,
            fs::read_to_string(&first)?.replace(&format!("[{READ_ID}]"), "[]"),
        )?;
        let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
        assert_eq!(
            (
                next.timings.scans,
                next.timings.path_reads,
                next.timings.graph_builds
            ),
            (0, 1, 1)
        );
        assert_fresh(root, &next)?;
        Ok(())
    }

    #[test]
    fn leaf_splice_requires_a_single_valid_change() -> Result<()> {
        let fixture = fixture()?;
        let root = fixture.path();
        let mut watch = VaultWatcher::new(root)?;
        let session = VaultSession::default();
        session.observe(root, UTC)?;
        let unit = fs::read_to_string(root.join(IMPLEMENT))?;
        let path = root.join("projects/demo/units/extra.md");
        let id = Id::new_v4();
        let new = unit.replace(&UNIT.to_string(), &id.to_string());
        for (dependencies, code) in [
            (id.to_string(), codes::INVALID_VAULT_DOCUMENT),
            (
                format!("{READ_ID}, {READ_ID}"),
                codes::INVALID_VAULT_DOCUMENT,
            ),
            (Id::new_v4().to_string(), codes::DANGLING_REF),
        ] {
            fs::write(&path, new.replace(&READ_ID.to_string(), &dependencies))?;
            let error = session
                .observe_local(root, UTC, poll(&mut watch)?)
                .err()
                .expect("invalid new leaf");
            assert_eq!(error.code(), code, "{error}");
            fs::remove_file(&path)?;
            session.observe_local(root, UTC, poll(&mut watch)?)?;
        }

        fs::write(path, new)?;
        fs::write(
            root.join(IMPLEMENT),
            unit.replace("in_progress", "completed"),
        )?;
        let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
        assert_eq!(
            (next.timings.graph_builds, next.timings.graph_splices),
            (1, 0)
        );
        assert_fresh(root, &next)?;
        Ok(())
    }

    #[test]
    fn invalid_structural_edits_are_rejected_and_force_recovery_from_disk() -> Result<()> {
        let fixture = fixture()?;
        let root = fixture.path();
        let reminder = "reminders/review.md";
        fs::create_dir(root.join("reminders"))?;
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures/projection-vault")
                .join(reminder),
            root.join(reminder),
        )?;
        let mut watch = VaultWatcher::new(root)?;
        let session = VaultSession::default();
        session.observe(root, UTC)?;
        let read = fs::read_to_string(root.join(READ))?;
        let unit = fs::read_to_string(root.join(IMPLEMENT))?;
        for (path, content, code) in [
            (READ, None, codes::DANGLING_REF),
            (IMPLEMENT, None, codes::DANGLING_REF),
            (
                READ,
                Some(read.replace("depends_on: []", &format!("depends_on: [{UNIT}]"))),
                codes::INVALID_VAULT_DOCUMENT,
            ),
            (
                IMPLEMENT,
                Some(unit.replace(&TASK.to_string(), &Id::new_v4().to_string())),
                codes::DANGLING_REF,
            ),
            (
                IMPLEMENT,
                Some(unit.replace("project_id: 1", "project_id: 2")),
                codes::INVALID_VAULT_DOCUMENT,
            ),
            (IMPLEMENT, Some(read.clone()), codes::DUPLICATE_EXTERNAL_ID),
            (
                IMPLEMENT,
                Some(unit.replace(&UNIT.to_string(), &TASK.to_string())),
                codes::DUPLICATE_EXTERNAL_ID,
            ),
        ] {
            let file = root.join(path);
            match content {
                Some(data) => fs::write(&file, data)?,
                None => fs::remove_file(&file)?,
            }
            assert!(Vault::load(root, UTC).is_err());
            let error = session
                .observe_local(root, UTC, poll(&mut watch)?)
                .err()
                .expect("must reject invalid batch");
            assert_eq!(error.code(), code, "{error}");
            fs::write(&file, if path == READ { &read } else { &unit })?;
            let next = session.observe_local(root, UTC, poll(&mut watch)?)?;
            assert_eq!(next.timings.scans, 2);
            assert!(next.changes.base.is_none());
            assert_fresh(root, &next)?;
        }
        Ok(())
    }
}
