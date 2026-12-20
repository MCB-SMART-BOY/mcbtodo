use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use chrono_tz::UTC;
use mcbtodo_meros_adapter::model::{EntityKind, RefRel};
use mcbtodo_meros_adapter::snapshot::{
    Snapshot, SnapshotRecord, SnapshotRef, Source, ValidatedSnapshot, canonical_record_json,
    read_snapshot_dir, validate_snapshot,
};
use mcbtodo_meros_adapter::{
    ImportOptions, ImportOutcome, ProjectionConsumer, ProjectionIndex, codes,
};
use mcbtodo_vault::Vault;
use mcbtodo_vault::projection::export_projection;
use serde_json::json;

const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
const TASK: &str = "02051d37-d7d9-4331-88f5-ce38a1a36f05";
const UNIT_ONE: &str = "30000000-0000-4000-8000-000000000001";
const UNIT_TWO: &str = "30000000-0000-4000-8000-000000000002";
const UNIT_THREE: &str = "30000000-0000-4000-8000-000000000003";
const CALENDAR: &str = "40000000-0000-4000-8000-000000000001";
const REMINDER: &str = "50000000-0000-4000-8000-000000000001";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn fixture_vault() -> PathBuf {
    repo_root().join("tests/fixtures/projection-vault")
}

fn example_snapshot() -> Snapshot {
    read_snapshot_dir(&repo_root().join("docs/contracts/vectors/valid/complete-snapshot")).unwrap()
}

fn records_bytes(snapshot: &Snapshot) -> Vec<u8> {
    let mut records: Vec<&SnapshotRecord> = snapshot.records.iter().collect();
    records.sort_by(|left, right| {
        (left.kind.as_str(), left.id.as_str()).cmp(&(right.kind.as_str(), right.id.as_str()))
    });
    let mut bytes = Vec::new();
    for record in records {
        let line = canonical_record_json(record.kind, &record.id, &record.attributes, &record.refs)
            .unwrap();
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
    }
    bytes
}

fn resign(snapshot: &mut Snapshot) {
    // Each synthetic record stands in for one document of the same kind.
    let mut sources: Vec<_> = snapshot
        .records
        .iter()
        .map(|record| {
            let id = &record.id;
            let path = match record.kind {
                EntityKind::Project => "projects/demo/project.md".to_owned(),
                EntityKind::Task => format!("projects/demo/tasks/{id}.md"),
                EntityKind::WorkUnit => format!("projects/demo/units/{id}.md"),
                EntityKind::CalendarEvent => format!("calendar/{id}.md"),
                EntityKind::Reminder => format!("reminders/{id}.md"),
                EntityKind::InboxEntry => format!("inbox/{id}.md"),
            };
            Source {
                path,
                sha256: record.record_digest().unwrap()["sha256:".len()..].to_owned(),
            }
        })
        .collect();
    sources.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    snapshot.manifest.sources = sources;
    let bytes = records_bytes(snapshot);
    snapshot.manifest.snapshot_id = snapshot.manifest.compute_snapshot_id(&bytes).unwrap();
    validate_snapshot(snapshot).unwrap();
}

fn verified(snapshot: &Snapshot) -> ValidatedSnapshot {
    ValidatedSnapshot::from_bytes(
        &snapshot.manifest.canonical_bytes().unwrap(),
        &records_bytes(snapshot),
    )
    .unwrap()
}

fn unit_two_links(consumer: &ProjectionConsumer) -> Vec<meros::ObjectId> {
    let source = consumer
        .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
        .unwrap()
        .object_id;
    [RefRel::Project, RefRel::ParentTask, RefRel::DependsOn]
        .into_iter()
        .flat_map(|rel| {
            consumer
                .store()
                .unwrap()
                .involving_role(rel.schema_key(), "source", source)
                .unwrap()
        })
        .collect()
}

fn record_mut<'a>(snapshot: &'a mut Snapshot, id: &str) -> &'a mut SnapshotRecord {
    snapshot
        .records
        .iter_mut()
        .find(|record| record.id == id)
        .expect("known fixture record")
}

fn modified_snapshot() -> Snapshot {
    let mut snapshot = example_snapshot();
    let unit_two = record_mut(&mut snapshot, UNIT_TWO);
    unit_two
        .attributes
        .as_object_mut()
        .unwrap()
        .insert("status".to_owned(), json!("completed"));
    unit_two
        .refs
        .retain(|reference| reference.rel != RefRel::DependsOn);
    snapshot.records.retain(|record| record.id != CALENDAR);
    snapshot.records.push(SnapshotRecord {
        kind: EntityKind::WorkUnit,
        id: UNIT_THREE.to_owned(),
        attributes: json!({
            "status": "todo",
            "priority": "normal",
            "estimated_minutes": null,
            "deadline": null,
            "time_blocks": [],
            "workflow_revision": null,
            "tags": []
        }),
        refs: vec![
            SnapshotRef {
                rel: RefRel::Project,
                target_kind: EntityKind::Project,
                target_id: PROJECT.to_owned(),
            },
            SnapshotRef {
                rel: RefRel::ParentTask,
                target_kind: EntityKind::Task,
                target_id: TASK.to_owned(),
            },
            SnapshotRef {
                rel: RefRel::DependsOn,
                target_kind: EntityKind::WorkUnit,
                target_id: UNIT_TWO.to_owned(),
            },
        ],
    });
    resign(&mut snapshot);
    snapshot
}

fn vault_parity(consumer: &ProjectionConsumer) {
    let vault = Vault::load(&fixture_vault(), UTC).unwrap();
    let expected = vault.task_graph();
    let actual = consumer.work_unit_graph().unwrap();
    let expected_order: Vec<String> = expected.order().iter().map(ToString::to_string).collect();
    assert_eq!(actual.order, expected_order);
    let expected_edges: Vec<(String, String)> = expected
        .edges()
        .map(|(from, to)| (from.to_string(), to.to_string()))
        .collect();
    let actual_edges: Vec<(String, String)> = actual
        .edges()
        .map(|(from, to)| (from.to_owned(), to.to_owned()))
        .collect();
    assert_eq!(actual_edges, expected_edges);
    for &id in expected.order() {
        assert_eq!(actual.blocked(&id.to_string()), expected.blocked(id));
    }
}

#[test]
fn initial_import_replay_and_external_identity_directory() {
    let snapshot = example_snapshot();
    let mut consumer = ProjectionConsumer::new();
    assert_eq!(consumer.generation(), None);
    assert_eq!(
        consumer.work_unit_graph().unwrap_err().to_string(),
        "meros store error: no projection generation is published"
    );

    let outcome = consumer
        .import_snapshot(&snapshot, &ImportOptions::default())
        .unwrap();
    assert!(matches!(
        outcome,
        ImportOutcome::Published(ref summary)
            if summary.generation == 1
                && summary.vault_id == "11111111-1111-4111-8111-111111111111"
                && summary.entity_count == 8
                && summary.relation_count == 10
                && summary.tombstone_count == 0
    ));
    let summary = outcome.summary().clone();
    assert_eq!(summary.content_digest, snapshot.content_digest().unwrap());
    assert_eq!(consumer.generation(), Some(1));
    assert_eq!(consumer.directory().unwrap().len(), 8);
    let entry = consumer
        .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
        .unwrap();
    assert_eq!(entry.key.vault_id, snapshot.manifest.vault_id);
    assert_eq!(entry.key.kind, EntityKind::WorkUnit);
    assert_eq!(entry.generation, 1);
    assert_eq!(entry.snapshot_id, snapshot.manifest.snapshot_id);
    assert_eq!(
        entry.record_digest,
        snapshot
            .records
            .iter()
            .find(|r| r.id == UNIT_TWO)
            .unwrap()
            .record_digest()
            .unwrap()
    );
    assert_eq!(
        entry.store_id.as_bytes(),
        b"mcbtodo-projection/11111111-1111-4111-8111-111111111111/generation/1"
    );

    let replay = consumer
        .import_snapshot(&snapshot, &ImportOptions::default())
        .unwrap();
    assert!(matches!(replay, ImportOutcome::Replayed(ref s) if s.generation == 1));
    assert_eq!(consumer.generation(), Some(1));
    vault_parity(&consumer);

    let refs = consumer
        .references_of(EntityKind::WorkUnit, UNIT_TWO)
        .unwrap();
    let relations: BTreeSet<_> = refs.iter().map(|reference| reference.rel).collect();
    assert!(relations.contains(&RefRel::Project));
    assert!(relations.contains(&RefRel::ParentTask));
    assert!(relations.contains(&RefRel::DependsOn));
    assert!(
        refs.iter()
            .all(|reference| reference.target_business_id != UNIT_TWO
                || reference.rel != RefRel::Project)
    );
}

#[test]
fn changing_only_the_exporter_version_publishes_without_rewriting_dependencies() {
    let mut snapshot = example_snapshot();
    let options = ImportOptions::default();
    let mut consumer = ProjectionConsumer::new();
    let first = consumer.import_snapshot(&snapshot, &options).unwrap();
    let links = unit_two_links(&consumer);
    let graph = consumer.work_unit_graph().unwrap();

    // Keep the source inventory and records exactly as exported.
    snapshot.manifest.exporter.version.push_str("-next");
    snapshot.manifest.snapshot_id = snapshot
        .manifest
        .compute_snapshot_id(&records_bytes(&snapshot))
        .unwrap();
    let updated = verified(&snapshot);
    let second = consumer.update_validated(&updated, &options).unwrap();
    assert_ne!(second.summary().snapshot_id, first.summary().snapshot_id);
    assert_eq!(second.summary().generation, first.summary().generation + 1);
    assert_eq!(second.summary().revision, first.summary().revision);
    assert_eq!(unit_two_links(&consumer), links);
    assert_eq!(consumer.work_unit_graph().unwrap(), graph);
    assert_eq!(
        consumer.update_validated(&updated, &options).unwrap(),
        ImportOutcome::Replayed(second.summary().clone()),
    );
}

#[test]
fn incremental_update_preserves_unchanged_object_ids_and_records_tombstones() {
    let initial = example_snapshot();
    let modified = modified_snapshot();
    let mut consumer = ProjectionConsumer::new();
    consumer
        .import_snapshot(&initial, &ImportOptions::default())
        .unwrap();
    let object_ids_before: Vec<(String, String)> = [PROJECT, TASK, UNIT_ONE, UNIT_TWO, REMINDER]
        .into_iter()
        .map(|id| {
            consumer
                .directory()
                .unwrap()
                .iter()
                .find(|(key, _)| key.business_id == id)
                .map(|(_, entry)| (id.to_owned(), format!("{:?}", entry.object_id)))
                .unwrap()
        })
        .collect();

    let outcome = consumer
        .update_snapshot(&modified, &ImportOptions::default())
        .unwrap();
    assert!(matches!(
        outcome,
        ImportOutcome::Published(ref summary)
            if summary.generation == 2
                && summary.entity_count == 8
                && summary.tombstone_count == 1
    ));
    for (id, object_id) in &object_ids_before {
        let after = consumer
            .directory()
            .unwrap()
            .iter()
            .find(|(key, _)| key.business_id == *id)
            .map(|(_, entry)| format!("{:?}", entry.object_id))
            .unwrap();
        assert_eq!(
            &after, object_id,
            "incrementally unchanged entity {id} moved ObjectId"
        );
        let entry = consumer
            .directory()
            .unwrap()
            .iter()
            .find(|(key, _)| key.business_id == *id)
            .map(|(_, entry)| entry)
            .unwrap();
        assert_eq!(entry.generation, 2);
    }
    let added = consumer
        .entry_by_business_id(EntityKind::WorkUnit, UNIT_THREE)
        .unwrap();
    assert_eq!(added.generation, 2);
    assert!(
        consumer
            .entry_by_business_id(EntityKind::CalendarEvent, CALENDAR)
            .is_none()
    );
    let tombstone = consumer
        .tombstones()
        .values()
        .find(|tombstone| tombstone.key.business_id == CALENDAR)
        .unwrap();
    assert_eq!(tombstone.previous_generation, 1);
    assert_eq!(tombstone.removed_by_generation, 2);
    assert_eq!(
        tombstone.removed_by_snapshot_id,
        modified.manifest.snapshot_id
    );

    assert!(
        consumer.directory().unwrap().values().all(
            |entry| entry.generation == 2 && entry.snapshot_id == modified.manifest.snapshot_id
        )
    );
    let actual = consumer.work_unit_graph().unwrap();
    assert_eq!(actual.order, [UNIT_ONE, UNIT_TWO, UNIT_THREE]);
    assert!(actual.incoming[UNIT_TWO].is_empty());
    assert_eq!(
        actual.incoming[UNIT_THREE],
        BTreeSet::from([UNIT_TWO.to_owned()])
    );
    assert_eq!(actual.statuses[UNIT_TWO], "completed");
    assert!(!actual.blocked(UNIT_TWO));
    assert!(!actual.blocked(UNIT_THREE));

    // A fresh import of the modified snapshot builds the same graph in a new
    // full-rebuild generation (which is allowed to reassign ObjectIds).
    let index = ProjectionIndex::from_snapshot(&modified).unwrap();
    let expected = index.work_unit_graph().unwrap();
    assert_eq!(actual, expected);

    // Adding the removed entity back clears its tombstone.
    let mut restored = modified.clone();
    restored.records.push(
        initial
            .records
            .iter()
            .find(|record| record.id == CALENDAR)
            .unwrap()
            .clone(),
    );
    resign(&mut restored);
    let outcome = consumer
        .update_snapshot(&restored, &ImportOptions::default())
        .unwrap();
    assert!(matches!(
        outcome,
        ImportOutcome::Published(ref summary)
            if summary.generation == 3 && summary.tombstone_count == 0
    ));
    assert!(
        consumer
            .entry_by_business_id(EntityKind::CalendarEvent, CALENDAR)
            .is_some()
    );
    assert!(consumer.tombstones().is_empty());
}

#[test]
fn invalid_update_access_and_injected_failure_leave_generation_untouched_and_can_rebuild() {
    let initial = example_snapshot();
    let modified = modified_snapshot();
    let mut consumer = ProjectionConsumer::new();
    consumer
        .import_snapshot(&initial, &ImportOptions::default())
        .unwrap();
    let before = consumer.summary();
    let directory_before = consumer.directory().unwrap().clone();
    let graph_before = consumer.work_unit_graph().unwrap();

    // Invalid snapshot directory is rejected by the single validator.
    let invalid = repo_root().join("docs/contracts/vectors/invalid/duplicate_uuid");
    let error = consumer.update_snapshot_dir(&invalid).unwrap_err();
    assert_eq!(error.code(), codes::DUPLICATE_EXTERNAL_ID);
    assert_eq!(consumer.summary(), before);
    assert_eq!(consumer.directory().unwrap(), &directory_before);
    assert_eq!(consumer.work_unit_graph().unwrap(), graph_before);

    // Injected failure inside the incremental transaction rolls back fully.
    let error = consumer
        .update_snapshot(
            &modified,
            &ImportOptions {
                inject_failure_after_inserts: Some(1),
            },
        )
        .unwrap_err();
    assert_eq!(error.code(), codes::INJECTED_BUILD_FAILURE);
    assert_eq!(consumer.summary(), before);
    assert_eq!(consumer.directory().unwrap(), &directory_before);
    assert_eq!(consumer.work_unit_graph().unwrap(), graph_before);

    // A full rebuild from the current validated snapshot recovers cleanly.
    let rebuilt = consumer
        .import_snapshot(&modified, &ImportOptions::default())
        .unwrap();
    assert!(matches!(
        rebuilt,
        ImportOutcome::Published(ref summary) if summary.generation == 2
    ));
    assert_eq!(
        consumer.work_unit_graph().unwrap().order,
        [UNIT_ONE, UNIT_TWO, UNIT_THREE]
    );
    assert!(
        consumer
            .tombstones()
            .values()
            .any(|t| t.key.business_id == CALENDAR)
    );

    // A different vault_id is rejected and leaves this consumer isolated.
    let summary_before_mismatch = consumer.summary();
    let mut other_vault = modified.clone();
    other_vault.manifest.vault_id = "22222222-2222-4222-8222-222222222222".to_owned();
    resign(&mut other_vault);
    let error = consumer
        .update_snapshot(&other_vault, &ImportOptions::default())
        .unwrap_err();
    assert_eq!(error.code(), codes::VAULT_ID_MISMATCH);
    assert_eq!(consumer.summary(), summary_before_mismatch);
    let error = consumer
        .import_snapshot(&other_vault, &ImportOptions::default())
        .unwrap_err();
    assert_eq!(error.code(), codes::VAULT_ID_MISMATCH);
    assert_eq!(consumer.summary(), summary_before_mismatch);

    // A fresh consumer may project the other Vault independently.
    let mut other_consumer = ProjectionConsumer::new();
    other_consumer
        .import_snapshot(&other_vault, &ImportOptions::default())
        .unwrap();
    assert_eq!(other_consumer.generation(), Some(1));
    let here = consumer
        .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
        .unwrap();
    let there = other_consumer
        .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
        .unwrap();
    assert_eq!(here.key.business_id, there.key.business_id);
    assert_ne!(here.key.vault_id, there.key.vault_id);
    assert!(consumer.entry(&there.key).is_none());
    assert!(other_consumer.entry(&here.key).is_none());
    assert_eq!(
        other_consumer.vault_id(),
        Some("22222222-2222-4222-8222-222222222222")
    );

    // Update without a generation reports no_generation.
    let mut empty = ProjectionConsumer::new();
    let error = empty
        .update_snapshot(&initial, &ImportOptions::default())
        .unwrap_err();
    assert_eq!(error.code(), codes::NO_GENERATION);
}

#[test]
fn full_import_can_fail_after_the_last_insert_before_publishing() {
    let snapshot = example_snapshot();
    let mut consumer = ProjectionConsumer::new();
    let fail = ImportOptions {
        inject_failure_after_inserts: Some(snapshot.records.len()),
    };
    let error = consumer.import_snapshot(&snapshot, &fail).unwrap_err();
    assert_eq!(error.code(), codes::INJECTED_BUILD_FAILURE);
    assert_eq!(consumer.generation(), None);
    assert!(consumer.store().is_none());
    assert!(consumer.directory().is_none());

    let beyond = ImportOptions {
        inject_failure_after_inserts: Some(snapshot.records.len() + 1),
    };
    consumer.import_snapshot(&snapshot, &beyond).unwrap();
    assert_eq!(consumer.generation(), Some(1));
    vault_parity(&consumer);
}

#[test]
fn full_import_can_fail_at_zero_without_publishing_an_empty_generation() {
    let mut consumer = ProjectionConsumer::new();
    let options = ImportOptions::default();
    consumer
        .import_snapshot(&example_snapshot(), &options)
        .unwrap();
    let before = consumer.summary();
    let directory = consumer.directory().unwrap().clone();
    let empty = repo_root().join("docs/contracts/vectors/valid/empty-snapshot");
    let fail = ImportOptions {
        inject_failure_after_inserts: Some(0),
    };
    let error = consumer
        .import_snapshot_dir_with_options(&empty, &fail)
        .unwrap_err();
    assert_eq!(error.code(), codes::INJECTED_BUILD_FAILURE);
    assert_eq!(consumer.summary(), before);
    assert_eq!(consumer.directory().unwrap(), &directory);
    assert!(consumer.tombstones().is_empty());
    vault_parity(&consumer);

    consumer.import_snapshot_dir(&empty).unwrap();
    assert_eq!(consumer.generation(), Some(2));
    assert!(consumer.directory().unwrap().is_empty());
    assert_eq!(consumer.tombstones().len(), directory.len());
}

#[test]
fn full_rebuild_publishes_its_own_directory_even_when_local_ids_repeat() {
    let initial = example_snapshot();
    let options = ImportOptions::default();
    let mut consumer = ProjectionConsumer::new();
    consumer.import_snapshot(&initial, &options).unwrap();
    let before = consumer.directory().unwrap().clone();
    let old = consumer
        .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
        .unwrap()
        .clone();
    let mut next = modified_snapshot();
    next.records.reverse();
    let failed = ImportOptions {
        inject_failure_after_inserts: Some(2),
    };
    assert_eq!(
        consumer.import_snapshot(&next, &failed).unwrap_err().code(),
        codes::INJECTED_BUILD_FAILURE
    );
    assert_eq!(consumer.directory().unwrap(), &before);
    assert!(consumer.tombstones().is_empty());
    vault_parity(&consumer);

    consumer.import_snapshot(&next, &options).unwrap();
    let reused = consumer
        .directory()
        .unwrap()
        .values()
        .find(|entry| entry.object_id == old.object_id)
        .unwrap();
    assert_ne!(reused.key, old.key);
    assert_ne!(reused.store_id, old.store_id);
    assert_eq!(reused.generation, old.generation + 1);
    let expected = ProjectionIndex::from_snapshot(&next).unwrap();
    assert_eq!(
        consumer.work_unit_graph().unwrap(),
        expected.work_unit_graph().unwrap()
    );
    for record in &next.records {
        let mut refs: Vec<_> = record
            .refs
            .iter()
            .map(|r| mcbtodo_meros_adapter::ExternalRef {
                rel: r.rel,
                target_kind: r.target_kind,
                target_business_id: r.target_id.clone(),
            })
            .collect();
        refs.sort_unstable();
        assert_eq!(
            consumer.references_of(record.kind, &record.id).unwrap(),
            refs
        );
    }
}

#[test]
fn verified_bytes_share_digests_with_unsorted_structured_input_and_keep_unmodified_edges() {
    let mut initial = example_snapshot();
    let options = ImportOptions::default();
    let mut consumer = ProjectionConsumer::new();
    assert!(consumer.work_unit_status_changes().is_none());
    let validated = verified(&initial);
    assert_eq!(validated.snapshot(), &initial);
    assert_eq!(
        consumer
            .update_validated(&validated, &options)
            .unwrap_err()
            .code(),
        codes::NO_GENERATION
    );
    let first = consumer.import_validated(&validated, &options).unwrap();
    assert!(consumer.work_unit_status_changes().is_none());
    let links = unit_two_links(&consumer);
    assert_eq!(links.len(), 3);
    let mut structured = ProjectionConsumer::new();
    initial.records.reverse();
    assert_eq!(
        structured.import_snapshot(&initial, &options).unwrap(),
        first
    );
    for record in &initial.records {
        let digest = record.record_digest().unwrap();
        for reader in [&consumer, &structured] {
            assert_eq!(
                reader
                    .entry_by_business_id(record.kind, &record.id)
                    .unwrap()
                    .record_digest,
                digest
            );
        }
    }
    record_mut(&mut initial, UNIT_TWO).attributes["status"] = json!("completed");
    // A mutable snapshot with a stale manifest cannot pass the replay check.
    assert_eq!(
        consumer
            .update_snapshot(&initial, &options)
            .unwrap_err()
            .code(),
        codes::SNAPSHOT_DIGEST_MISMATCH
    );
    assert_eq!(
        ValidatedSnapshot::from_bytes(
            &initial.manifest.canonical_bytes().unwrap(),
            &records_bytes(&initial)
        )
        .unwrap_err()
        .code(),
        codes::SNAPSHOT_DIGEST_MISMATCH
    );
    assert_eq!(consumer.summary(), *first.summary());
    resign(&mut initial);
    let changed = verified(&initial);
    let updated = consumer.update_validated(&changed, &options).unwrap();
    assert_eq!(
        consumer.work_unit_status_changes().unwrap(),
        [(UNIT_TWO.to_owned(), "completed".to_owned())]
    );
    assert_eq!(
        structured.update_snapshot(&initial, &options).unwrap(),
        updated
    );
    assert_eq!(
        updated.summary().content_digest,
        initial.content_digest().unwrap()
    );
    assert_eq!(unit_two_links(&consumer), links);
    assert_eq!(
        consumer.work_unit_graph().unwrap().statuses[UNIT_TWO],
        "completed"
    );
    assert_eq!(
        consumer.update_validated(&changed, &options).unwrap(),
        ImportOutcome::Replayed(consumer.summary())
    );
    assert!(consumer.work_unit_status_changes().unwrap().is_empty());
}

#[test]
fn status_changes_track_committed_work_units_and_invalidate_on_topology_edits() {
    let options = ImportOptions::default();
    let mut snapshot = modified_snapshot();
    let mut consumer = ProjectionConsumer::new();
    consumer.import_snapshot(&snapshot, &options).unwrap();
    record_mut(&mut snapshot, UNIT_TWO).attributes["priority"] = json!("normal");
    record_mut(&mut snapshot, UNIT_ONE).attributes["status"] = json!("todo");
    resign(&mut snapshot);
    consumer.update_snapshot(&snapshot, &options).unwrap();
    let statuses = consumer.work_unit_graph().unwrap().statuses;
    let expected = [UNIT_ONE, UNIT_TWO].map(|id| (id.to_owned(), statuses[id].clone()));
    assert_eq!(consumer.work_unit_status_changes().unwrap(), expected);

    // Replacing a dependency changes the graph even though its size is stable.
    record_mut(&mut snapshot, UNIT_THREE).refs[2].target_id = UNIT_ONE.to_owned();
    resign(&mut snapshot);
    let fail = ImportOptions {
        inject_failure_after_inserts: Some(1),
    };
    consumer.update_snapshot(&snapshot, &fail).unwrap_err();
    assert_eq!(consumer.work_unit_status_changes().unwrap(), expected);
    consumer.update_snapshot(&snapshot, &options).unwrap();
    assert!(consumer.work_unit_status_changes().is_none());
    let edge = record_mut(&mut snapshot, UNIT_THREE).refs.pop().unwrap();
    resign(&mut snapshot);
    consumer.update_snapshot(&snapshot, &options).unwrap();
    assert!(consumer.work_unit_status_changes().is_none());
    record_mut(&mut snapshot, UNIT_THREE).refs.push(edge);
    resign(&mut snapshot);
    consumer.update_snapshot(&snapshot, &options).unwrap();
    assert!(consumer.work_unit_status_changes().is_none());

    // Non-dependency references can change without invalidating the graph.
    record_mut(&mut snapshot, REMINDER).refs[0].target_id = UNIT_ONE.to_owned();
    resign(&mut snapshot);
    consumer.update_snapshot(&snapshot, &options).unwrap();
    assert!(consumer.work_unit_status_changes().unwrap().is_empty());
    consumer.import_snapshot(&snapshot, &options).unwrap();
    assert!(consumer.work_unit_status_changes().is_none());

    // Keep the UUID but change the kind of an isolated WorkUnit, then restore it.
    let original = snapshot.clone();
    let mut calendar = record_mut(&mut example_snapshot(), CALENDAR).clone();
    calendar.id = UNIT_TWO.to_owned();
    *record_mut(&mut snapshot, UNIT_TWO) = calendar;
    resign(&mut snapshot);
    consumer.update_snapshot(&snapshot, &options).unwrap();
    assert!(consumer.work_unit_status_changes().is_none());
    assert!(
        consumer
            .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
            .is_none()
    );
    assert!(
        consumer
            .entry_by_business_id(EntityKind::CalendarEvent, UNIT_TWO)
            .is_some()
    );
    consumer.update_snapshot(&original, &options).unwrap();
    assert!(consumer.work_unit_status_changes().is_none());
    assert!(
        consumer
            .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
            .is_some()
    );
    assert!(
        consumer
            .entry_by_business_id(EntityKind::CalendarEvent, UNIT_TWO)
            .is_none()
    );
}

#[test]
fn removal_of_a_dependency_target_and_its_edge_is_atomic_and_reversible() {
    let initial = example_snapshot();
    let options = ImportOptions::default();
    let mut consumer = ProjectionConsumer::new();
    consumer
        .import_validated(&verified(&initial), &options)
        .unwrap();
    let before = consumer.summary();
    let links = unit_two_links(&consumer);
    let mut modified = initial.clone();
    record_mut(&mut modified, UNIT_TWO).refs.pop();
    modified.records.retain(|record| record.id != UNIT_ONE);
    resign(&mut modified);
    let verified_change = verified(&modified);
    for limit in 0..=2 {
        let failure = ImportOptions {
            inject_failure_after_inserts: Some(limit),
        };
        let error = consumer
            .update_validated(&verified_change, &failure)
            .unwrap_err();
        assert_eq!(error.code(), codes::INJECTED_BUILD_FAILURE);
        assert_eq!(consumer.summary(), before);
        assert_eq!(unit_two_links(&consumer), links);
        assert!(consumer.tombstones().is_empty());
    }
    consumer
        .update_validated(&verified_change, &options)
        .unwrap();
    assert_eq!(unit_two_links(&consumer), links[..2]);
    assert_eq!(consumer.tombstones().len(), 1);
    let mut rebuilt = ProjectionConsumer::new();
    rebuilt.import_snapshot(&modified, &options).unwrap();
    assert_eq!(
        consumer.summary().counts_by_kind,
        rebuilt.summary().counts_by_kind
    );
    assert_eq!(
        consumer.summary().relation_counts,
        rebuilt.summary().relation_counts
    );
    assert_eq!(
        consumer.work_unit_graph().unwrap(),
        rebuilt.work_unit_graph().unwrap()
    );
    // Restoring the removed endpoint and the edge to it in one update must
    // resolve the new ObjectId and clear the tombstone.
    consumer
        .update_validated(&verified(&initial), &options)
        .unwrap();
    assert_eq!(consumer.summary().relation_counts, before.relation_counts);
    assert_eq!(consumer.summary().counts_by_kind, before.counts_by_kind);
    assert!(consumer.tombstones().is_empty());
    vault_parity(&consumer);
}

#[test]
fn replacement_at_same_uuid_rebinds_incoming_references_after_commit_only() {
    let mut snapshot = example_snapshot();
    let mut consumer = ProjectionConsumer::new();
    let options = ImportOptions::default();
    consumer.import_snapshot(&snapshot, &options).unwrap();
    let summary = consumer.summary();
    let edge = |consumer: &ProjectionConsumer, rel: RefRel| {
        let mut ids = consumer
            .store()
            .unwrap()
            .relations_of(rel.schema_key())
            .unwrap();
        let id = ids.next().unwrap();
        assert_eq!(ids.next(), None);
        id
    };
    let old_target = edge(&consumer, RefRel::Target);
    let template = edge(&consumer, RefRel::Template);
    let old_unit = consumer
        .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
        .unwrap()
        .object_id;
    let mut task = record_mut(&mut snapshot, TASK).clone();
    task.id = UNIT_TWO.to_owned();
    *record_mut(&mut snapshot, UNIT_TWO) = task;
    record_mut(&mut snapshot, REMINDER).refs[0].target_kind = EntityKind::Task;
    resign(&mut snapshot);
    let changed = verified(&snapshot);

    // The third mutation removes the old endpoint after the reminder was relinked.
    let fail = ImportOptions {
        inject_failure_after_inserts: Some(3),
    };
    assert_eq!(
        consumer
            .update_validated(&changed, &fail)
            .unwrap_err()
            .code(),
        codes::INJECTED_BUILD_FAILURE
    );
    assert_eq!(consumer.summary(), summary);
    assert!(consumer.tombstones().is_empty());
    assert_eq!(edge(&consumer, RefRel::Target), old_target);
    assert_eq!(
        consumer
            .references_of(EntityKind::Reminder, REMINDER)
            .unwrap()[0]
            .target_kind,
        EntityKind::WorkUnit
    );

    consumer.update_validated(&changed, &options).unwrap();
    assert_ne!(
        consumer
            .entry_by_business_id(EntityKind::Task, UNIT_TWO)
            .unwrap()
            .object_id,
        old_unit
    );
    assert_ne!(edge(&consumer, RefRel::Target), old_target);
    assert_eq!(edge(&consumer, RefRel::Template), template);
    assert!(consumer.work_unit_status_changes().is_none());
    let mut rebuilt = ProjectionConsumer::new();
    rebuilt.import_validated(&changed, &options).unwrap();
    assert_eq!(
        consumer.summary().relation_counts,
        rebuilt.summary().relation_counts
    );
    assert_eq!(
        consumer.summary().counts_by_kind,
        rebuilt.summary().counts_by_kind
    );
    for record in &snapshot.records {
        assert_eq!(
            consumer.references_of(record.kind, &record.id).unwrap(),
            rebuilt.references_of(record.kind, &record.id).unwrap()
        );
    }
}

#[test]
fn production_export_fixture_validates_and_stages_without_file_transport() {
    let temp = tempfile::tempdir().unwrap();
    let snapshot_dir = temp.path().join("snapshot");
    let receipt = export_projection(&fixture_vault(), UTC, &snapshot_dir, None).unwrap();
    let manifest = fs::read(snapshot_dir.join("manifest.json")).unwrap();
    let records = fs::read(snapshot_dir.join("records.ndjson")).unwrap();
    let index = ProjectionIndex::from_snapshot_bytes(&manifest, &records).unwrap();
    assert_eq!(index.manifest().snapshot_id, receipt.snapshot_id);
    let from_snapshot =
        ProjectionIndex::from_snapshot(&read_snapshot_dir(&snapshot_dir).unwrap()).unwrap();
    assert_eq!(
        index.work_unit_graph().unwrap(),
        from_snapshot.work_unit_graph().unwrap()
    );
    let snapshot = read_snapshot_dir(&snapshot_dir).unwrap();
    let mut consumer = ProjectionConsumer::new();
    consumer
        .import_snapshot(&snapshot, &ImportOptions::default())
        .unwrap();
    vault_parity(&consumer);
}
