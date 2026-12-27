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
fn incremental_without_a_cursor_verifies_instead_of_trusting_silence() -> Result<()> {
    let root = fixture()?;
    let session = VaultSession::default();
    let read = || session.observe_local(root.path(), UTC, CaptureMode::Incremental);
    let previous = read()?;
    let path = root.path().join(IMPLEMENT);
    fs::write(
        &path,
        fs::read_to_string(&path)?.replace("Implement Projection", "No watcher"),
    )?;
    let updated = read()?;
    assert!(updated.timings.scans > 0);
    assert_ne!(previous.changes.revision, updated.changes.revision);
    assert_fresh(root.path(), &updated)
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
    assert_eq!(next.timings.graph_splices, 1);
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
        (
            next.timings.graph_reused,
            next.timings.graph_builds,
            next.timings.edge_edits
        ),
        (0, 0, 1)
    );
    assert!(next.vault.task_graph().blocked(UNIT));
    assert_fresh(root, &next)?;
    Ok(())
}

#[test]
fn replacing_an_open_blocker_and_completing_a_mixed_selection_report_net_changes() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    let [a, b, waiting] = [111, 112, 113].map(Id::from_u128);
    let open = fs::read_to_string(root.join(READ))?.replace("completed", "todo");
    let joined = format!("depends_on: [{READ_ID}, {a}]");
    for (id, file) in [(a, "a.md"), (b, "b.md"), (waiting, "waiting.md")] {
        let mut doc = open.replace(&READ_ID.to_string(), &id.to_string());
        if id == waiting {
            doc = doc.replace("depends_on: []", &joined);
        }
        fs::write(root.join("projects/demo/units").join(file), doc)?;
    }
    let path = root.join(IMPLEMENT);
    let before = fs::read_to_string(&path)?.replace(&format!("depends_on: [{READ_ID}]"), &joined);
    fs::write(&path, &before)?;
    let session = VaultSession::default();
    session.observe(root, UTC)?;
    fs::write(&path, before.replace(&a.to_string(), &b.to_string()))?;
    let swapped = session.observe(root, UTC)?;
    assert_eq!(swapped.changes.blocked_changes, Some(Default::default()));
    assert!(swapped.vault.task_graph().blocked(UNIT));
    assert_eq!(swapped.timings.edge_edits, 2);
    drop(swapped);

    // READ_ID is already complete. Only B changes, so waiting still needs A.
    let (receipt, after) =
        session.publish_completions(root, UTC, Id::new_v4(), |_| Ok(vec![READ_ID, b]))?;
    assert!(receipt.items[0].event_id.is_none());
    assert!(receipt.items[1].event_id.is_some());
    assert_eq!(receipt.unlocked.len(), 1);
    assert_eq!(receipt.unlocked[0].id, UNIT);
    let after = after?;
    assert!(after.vault.task_graph().actionable(UNIT));
    assert!(after.vault.task_graph().blocked(waiting));
    assert_fresh(root, &after)
}

#[test]
fn overwritten_receipt_reconciles_final_edges_status_and_renamed_errors() -> Result<()> {
    let dir = fixture()?;
    let root = dir.path();
    let extra = Id::from_u128(111);
    let read = fs::read_to_string(root.join(READ))?;
    fs::write(
        root.join("projects/demo/units/other.md"),
        read.replace(&READ_ID.to_string(), &extra.to_string()),
    )?;
    let source = fs::read_to_string(root.join(IMPLEMENT))?;
    let session = VaultSession::default();
    let initial = session.observe(root, UTC)?;
    let baseline = initial.changes.revision;
    let expected_revision = initial.vault.revision(UNIT).unwrap().clone();
    drop(initial);
    let store = VaultStore::new(root, UTC).with_session(session.clone());
    store.set_work_unit_dependencies(SetWorkUnitDependencies {
        work_unit_id: UNIT,
        expected_revision,
        depends_on: vec![],
    })?;
    // An editor publishes a third image before the next verified read.
    fs::write(
        root.join(IMPLEMENT),
        source.replace(&READ_ID.to_string(), &extra.to_string()),
    )?;
    fs::write(
        root.join("projects/demo/units/other.md"),
        read.replace(&READ_ID.to_string(), &extra.to_string())
            .replace("completed", "todo"),
    )?;
    let next = session.observe(root, UTC)?;
    assert_eq!(next.changes.base, Some(baseline));
    assert_eq!(
        (
            next.timings.graph_reused,
            next.timings.graph_builds,
            next.timings.edge_edits
        ),
        (0, 0, 2)
    );
    let delta = next.changes.dependencies.as_ref().unwrap();
    assert_eq!(delta.added, [(UNIT, extra)].into());
    assert_eq!(delta.removed, [(UNIT, READ_ID)].into());
    assert_eq!(next.changes.blocked_changes, Some([UNIT].into()));
    assert!(next.vault.task_graph().blocked(UNIT));
    assert_fresh(root, &next)?;
    drop(next);

    let moved = root.join("projects/demo/units/moved.md");
    fs::rename(root.join(IMPLEMENT), &moved)?;
    fs::write(
        &moved,
        source.replace(&READ_ID.to_string(), &UNIT.to_string()),
    )?;
    let error = session.observe(root, UTC).err().expect("self dependency");
    assert!(
        matches!(error.graph(), Some(mcbtodo_domain::GraphError::Cycle { witness, .. }) if witness.as_ref() == [UNIT,UNIT])
    );
    assert!(
        std::error::Error::source(&error)
            .unwrap()
            .to_string()
            .contains("moved.md")
    );
    fs::write(&moved, source)?;
    let repaired = session.observe(root, UTC)?;
    assert!(repaired.changes.base.is_none());
    assert!(repaired.changes.dependencies.is_none());
    assert_fresh(root, &repaired)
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
    fn shared_watch_takes_each_external_edit_once_and_preserves_writes() -> Result<()> {
        for owner in [VaultSession::local_incremental(), VaultSession::managed()] {
            let tmp = fixture()?;
            let root = tmp.path();
            let mut watcher = VaultWatcher::new(root)?;
            let owner = owner.with_watcher(Some(watcher.clone()));
            let watch = || CaptureMode::Watch(WatchChange::Paths(Default::default()));
            let initial = owner.observe_local(root, UTC, CaptureMode::Verify)?;
            let original = initial.vault.revision(UNIT).unwrap().clone();
            drop(initial);
            if !supported(root) {
                continue;
            }
            assert!(owner.can_replay());

            // Public poll first, then a read that never received the hint.
            let file = root.join(IMPLEMENT);
            let edit = fs::read_to_string(&file)?.replace("Implement Projection", "External");
            fs::write(&file, &edit)?;
            assert!(watcher.drain_changes()?.is_some());
            assert!(!owner.can_replay());
            let changed = owner.observe_local(root, UTC, watch())?;
            assert_eq!(changed.vault.work_unit(UNIT).unwrap().title, "External");
            assert_fresh(root, &changed)?;
            let t = &changed.timings;
            assert_eq!(
                (t.scans, t.path_reads, t.parsed, t.validations),
                (0, 1, 1, 1)
            );
            drop(changed);
            assert!(owner.can_replay());
            assert_eq!(watcher.drain_changes()?, None);
            let t = owner.observe_local(root, UTC, watch())?.timings;
            assert_eq!(
                (t.scan_reads, t.path_reads, t.parsed, t.validations),
                (0, 0, 0, 0)
            );

            // Session barrier first, then the public subscriber. The poll can
            // be dropped without allowing a stale writer through.
            fs::write(&file, edit.replace("External", "Newest"))?;
            assert!(!owner.can_replay());
            assert!(watcher.drain_changes()?.is_some());
            let writer = VaultStore::new(root, UTC).with_session(owner.clone());
            assert!(matches!(
                writer.set_deadline(SetDeadline {
                    id: UNIT,
                    deadline: None,
                    expected_revision: original
                }),
                Err(WriteError::StaleRevision { .. })
            ));
            assert!(!owner.can_replay());
            let t = owner.take_write_timings();
            assert_eq!((t.path_reads, t.parsed, t.validations), (1, 1, 1));
            let next = owner.observe_local(root, UTC, watch())?;
            assert_eq!(next.changes.external, 1);
            assert_eq!(next.timings.validations, 0);
            assert_fresh(root, &next)?;
            drop(next);

            writer.set_current_deadline(UNIT, None)?;
            let next = owner.observe_local(root, UTC, CaptureMode::Committed)?;
            let t = &next.timings;
            assert_eq!(
                (t.reused_edits, t.path_reads, t.parsed, t.validations),
                (1, 0, 0, 1)
            );
            assert_fresh(root, &next)?;
            drop(next);
            assert_eq!(owner.take_write_timings().echoes, 1);
            assert_eq!(watcher.drain_changes()?, None);
            assert!(owner.can_replay());
            let t = owner.observe_local(root, UTC, watch())?.timings;
            assert_eq!(
                (t.scans, t.path_reads, t.parsed, t.validations),
                (0, 0, 0, 0)
            );
        }
        Ok(())
    }

    #[test]
    fn local_edit_followed_by_an_overwrite_reaches_the_next_reader() -> Result<()> {
        for owner in [VaultSession::local_incremental(), VaultSession::managed()] {
            let tmp = fixture()?;
            let root = tmp.path();
            let mut watcher = VaultWatcher::new(root)?;
            let owner = owner.with_watcher(Some(watcher.clone()));
            drop(owner.observe_local(root, UTC, CaptureMode::Verify)?);
            let (_, captured) = owner.publish_edit(root, UTC, |_| {
                Ok(mcbtodo_vault::DailyEdit::Rename {
                    id: UNIT,
                    title: "Local".into(),
                    revision: None,
                })
            })?;
            let committed = captured?;
            assert_eq!(committed.vault.work_unit(UNIT).unwrap().title, "Local");
            let path = root.join(IMPLEMENT);
            fs::write(
                &path,
                fs::read_to_string(&path)?.replace("# Local", "# Other"),
            )?;
            drop(committed);
            let writes = owner.take_write_timings();
            assert_eq!(writes.target_guard_reads, 1);
            if supported(root) {
                assert_eq!(writes.echoes, 1);
            }
            assert!(!owner.can_replay());
            let current = owner.observe_local(
                root,
                UTC,
                CaptureMode::Watch(watcher.drain_changes()?.unwrap()),
            )?;
            assert_eq!(current.vault.work_unit(UNIT).unwrap().title, "Other");
            assert_eq!(current.changes.external, 1);
            assert_fresh(root, &current)?;
        }
        Ok(())
    }

    #[test]
    fn rebinding_a_shared_root_disarms_the_old_replay_barrier() -> Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempdir()?;
        let first = fixture()?;
        let second = fixture()?;
        let alias = dir.path().join("alias");
        symlink(first.path(), &alias)?;
        let mut watcher = VaultWatcher::new(&alias)?;
        let session = VaultSession::local_incremental().with_watcher(Some(watcher.clone()));
        drop(session.observe_local(first.path(), UTC, CaptureMode::Verify)?);
        let file = second.path().join(IMPLEMENT);
        let data = fs::read_to_string(&file)?;
        fs::write(&file, data.replace("Implement Projection", "Second"))?;
        fs::remove_file(&alias)?;
        symlink(second.path(), &alias)?;
        assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
        assert!(!session.can_replay());
        let watch = || CaptureMode::Watch(WatchChange::Paths(Default::default()));
        let next = session.observe_local(second.path(), UTC, watch())?;
        assert!(next.timings.scans > 0);
        assert_eq!(next.vault.work_unit(UNIT).unwrap().title, "Second");
        drop(next);
        fs::write(&file, data)?;
        assert_eq!(
            watcher.drain_changes()?,
            Some(WatchChange::Paths([file].into()))
        );
        let final_view = session.observe_local(second.path(), UTC, watch())?;
        assert_fresh(second.path(), &final_view)
    }

    #[test]
    fn native_work_item_title_keeps_metadata_and_guarded_rebuild() -> Result<()> {
        use mcbtodo_domain::WorkItem;
        use mcbtodo_vault::CreateWorkItem;
        let tmp = fixture()?;
        let root = tmp.path();
        let mut item = WorkItem::new(Id::from_u128(101));
        item.parent_id = Some(TASK);
        item.depends_on.push(UNIT);
        let id = item.id;
        let saved = VaultStore::new(root, UTC).create_work_item(CreateWorkItem {
            item,
            title: "Read".into(),
            body: "".into(),
        })?;
        let mut watcher = VaultWatcher::new(root)?;
        let session = VaultSession::local_incremental().with_watcher(Some(watcher.clone()));
        drop(session.observe_local(root, UTC, CaptureMode::Verify)?);
        let source = fs::read_to_string(&saved.path)?;
        fs::write(
            &saved.path,
            source.replace("# Read", "# Edit\n\nSome notes"),
        )?;
        let next = session.observe_local(
            root,
            UTC,
            CaptureMode::Watch(watcher.drain_changes()?.unwrap()),
        )?;
        assert_eq!(next.vault.work_item(id).unwrap().title, "Edit");
        assert_eq!(next.vault.work_item(id).unwrap().data.parent_id, Some(TASK));
        assert_fresh(root, &next)?;
        let t = &next.timings;
        assert_eq!(
            (t.parsed, t.validations, t.patched_documents, t.graph_builds),
            (0, 1, 1, 0)
        );
        drop(next);
        fs::write(
            &saved.path,
            source.replace(&TASK.to_string(), &id.to_string()),
        )?;
        assert!(Vault::load(root, UTC).is_err());
        assert!(
            session
                .observe_local(
                    root,
                    UTC,
                    CaptureMode::Watch(watcher.drain_changes()?.unwrap())
                )
                .is_err()
        );
        assert!(!session.can_replay());
        Ok(())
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
