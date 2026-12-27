use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono_tz::UTC;
use mcbtodo_domain::{
    GraphError as DomainGraphError, Id, Priority, TaskGraph, WorkUnit, WorkUnitStatus,
};
use mcbtodo_meros_adapter::model::{
    EntityKind, KIND_PROJECT, KIND_WORK_UNIT, RefRel, SCHEMA_REF_DEPENDS_ON,
};
use mcbtodo_meros_adapter::snapshot::{Snapshot, SnapshotRecord, SnapshotRef, read_snapshot_dir};
use mcbtodo_meros_adapter::{
    AdapterError, ConstraintError, codes, stage_with_meros_schema_only, validate_candidate,
};
use mcbtodo_vault::projection::export_projection;
use mcbtodo_vault::{CreateWorkUnit, Vault, VaultStore, WriteError};
use meros::MerosError;

const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
const PROJECT_TWO: &str = "10000000-0000-4000-8000-000000000002";
const TASK: &str = "02051d37-d7d9-4331-88f5-ce38a1a36f05";
const UNIT_ONE: &str = "30000000-0000-4000-8000-000000000001";
const UNIT_TWO: &str = "30000000-0000-4000-8000-000000000002";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn example_snapshot() -> Snapshot {
    read_snapshot_dir(&repo_root().join("docs/contracts/vectors/valid/complete-snapshot")).unwrap()
}

fn with_second_project(snapshot: &Snapshot) -> Snapshot {
    let mut snapshot = snapshot.clone();
    snapshot.records.push(SnapshotRecord {
        kind: EntityKind::Project,
        id: PROJECT_TWO.to_owned(),
        attributes: serde_json::json!({
            "status": "active",
            "active_period": null,
            "deadline": null,
            "tags": []
        }),
        refs: Vec::new(),
    });
    snapshot
}

fn work_unit_mut<'a>(snapshot: &'a mut Snapshot, id: &str) -> &'a mut SnapshotRecord {
    snapshot
        .records
        .iter_mut()
        .find(|record| record.id == id)
        .expect("known work unit")
}

#[test]
fn valid_candidate_passes_and_commits_in_one_transaction() {
    let snapshot = example_snapshot();
    let candidate = validate_candidate(&snapshot).unwrap();
    assert_eq!(candidate.report.entities, 8);
    assert_eq!(candidate.report.relations, 10);
    assert_eq!(candidate.report.work_units, 2);
    assert_eq!(candidate.store.objects_of_type(KIND_WORK_UNIT).count(), 2);
    assert_eq!(candidate.store.objects_of_type(KIND_PROJECT).count(), 1);
    assert!(candidate.store.revision().as_u64() > 0);
}

#[test]
fn a_uuid_cannot_bind_two_candidate_objects_even_of_different_kinds() {
    let mut snapshot = example_snapshot();
    work_unit_mut(&mut snapshot, UNIT_TWO).id = PROJECT.to_owned();
    let duplicate = stage_with_meros_schema_only(&snapshot).err().unwrap();
    assert_eq!(duplicate.code(), codes::DUPLICATE_EXTERNAL_ID);
    assert_eq!(
        validate_candidate(&snapshot).err().unwrap(),
        ConstraintError::Adapter(duplicate)
    );
}

#[test]
fn meros_schema_alone_accepts_cross_project_mismatch() {
    let mut snapshot = with_second_project(&example_snapshot());
    let unit = work_unit_mut(&mut snapshot, UNIT_TWO);
    let project_ref = unit
        .refs
        .iter_mut()
        .find(|reference| reference.rel == RefRel::Project)
        .unwrap();
    project_ref.target_id = PROJECT_TWO.to_owned();

    // Per-instance Meros schema accepts every relation endpoint; it does not
    // compare the WorkUnit project with the parent Task project.
    let staged = stage_with_meros_schema_only(&snapshot).unwrap();
    assert_eq!(staged.objects_of_type(KIND_WORK_UNIT).count(), 2);

    let error = validate_candidate(&snapshot).err().unwrap();
    assert_eq!(
        error,
        ConstraintError::WorkUnitProjectMismatch {
            work_unit: UNIT_TWO.to_owned(),
            project: PROJECT_TWO.to_owned(),
            parent_task: TASK.to_owned(),
            parent_project: PROJECT.to_owned(),
        }
    );
}

#[test]
fn meros_schema_alone_accepts_missing_required_relation() {
    let mut snapshot = example_snapshot();
    let unit = work_unit_mut(&mut snapshot, UNIT_TWO);
    unit.refs
        .retain(|reference| reference.rel != RefRel::Project);

    let staged = stage_with_meros_schema_only(&snapshot).unwrap();
    assert_eq!(staged.objects_of_type(KIND_WORK_UNIT).count(), 2);

    let error = validate_candidate(&snapshot).err().unwrap();
    assert_eq!(
        error,
        ConstraintError::RelationCardinality {
            entity: format!("WorkUnit {UNIT_TWO}"),
            relation: "project",
            expected: 1,
            actual: 0,
        }
    );
}

#[test]
fn meros_schema_rejects_wrong_target_type() {
    let mut snapshot = example_snapshot();
    let unit = work_unit_mut(&mut snapshot, UNIT_TWO);
    let project_ref = unit
        .refs
        .iter_mut()
        .find(|reference| reference.rel == RefRel::Project)
        .unwrap();
    project_ref.target_id = TASK.to_owned();

    let error = stage_with_meros_schema_only(&snapshot).err().unwrap();
    assert!(
        matches!(error, AdapterError::Meros(MerosError::TypeMismatch { .. })),
        "unexpected error: {error:?}"
    );
    let error = validate_candidate(&snapshot).err().unwrap();
    assert!(matches!(
        error,
        ConstraintError::Meros(MerosError::TypeMismatch { .. })
    ));
}

#[test]
fn meros_schema_alone_accepts_cycle_and_adapter_matches_domain_cycle_choice() {
    let mut snapshot = example_snapshot();
    let first = work_unit_mut(&mut snapshot, UNIT_ONE);
    first.refs.push(SnapshotRef {
        rel: RefRel::DependsOn,
        target_kind: EntityKind::WorkUnit,
        target_id: UNIT_TWO.to_owned(),
    });

    let staged = stage_with_meros_schema_only(&snapshot).unwrap();
    assert!(staged.relations_of(SCHEMA_REF_DEPENDS_ON).unwrap().count() == 2);

    let error = validate_candidate(&snapshot).err().unwrap();
    assert_eq!(
        error,
        ConstraintError::DependencyCycle {
            unresolved: UNIT_ONE.to_owned(),
            witness: [UNIT_ONE, UNIT_TWO, UNIT_ONE].map(str::to_owned).into(),
        }
    );

    let unit = |id: &str, deps: &[&str]| WorkUnit {
        id: Id::parse_str(id).unwrap(),
        project_id: Id::parse_str(PROJECT).unwrap(),
        parent_task_id: Id::parse_str(TASK).unwrap(),
        status: WorkUnitStatus::Todo,
        priority: Priority::Normal,
        depends_on: deps.iter().map(|dep| Id::parse_str(dep).unwrap()).collect(),
        estimated_minutes: None,
        deadline: None,
        time_blocks: Vec::new(),
        workflow_revision: None,
        evidence: Vec::new(),
        tags: Vec::new(),
    };
    let units = vec![unit(UNIT_ONE, &[UNIT_TWO]), unit(UNIT_TWO, &[UNIT_ONE])];
    let domain_error = TaskGraph::build(&units).unwrap_err();
    let DomainGraphError::Cycle {
        unresolved: first,
        witness,
    } = domain_error
    else {
        panic!("expected cycle");
    };
    assert_eq!(first.to_string(), UNIT_ONE);
    assert_eq!(
        witness.iter().map(Id::to_string).collect::<Vec<_>>(),
        [UNIT_ONE, UNIT_TWO, UNIT_ONE]
    );
}

#[test]
fn meros_schema_instances_allow_duplicate_edges_but_adapter_reports_them() {
    let mut snapshot = example_snapshot();
    let second = work_unit_mut(&mut snapshot, UNIT_TWO);
    second.refs.push(SnapshotRef {
        rel: RefRel::DependsOn,
        target_kind: EntityKind::WorkUnit,
        target_id: UNIT_ONE.to_owned(),
    });
    let staged = stage_with_meros_schema_only(&snapshot).unwrap();
    assert_eq!(
        staged.relations_of(SCHEMA_REF_DEPENDS_ON).unwrap().count(),
        2
    );

    let error = validate_candidate(&snapshot).err().unwrap();
    assert_eq!(
        error,
        ConstraintError::DuplicateDependency {
            unit: UNIT_TWO.to_owned(),
            prerequisite: UNIT_ONE.to_owned(),
        }
    );
}

#[test]
fn schema_catalog_contains_projection_relations() {
    use mcbtodo_meros_adapter::model::{SCHEMA_KEYS, TYPE_KEYS, register_adapter, rel_from_schema};
    use meros::CodecState;

    let mut store = meros::Store::new();
    register_adapter(&mut store).unwrap();
    assert_eq!(store.schemas().count(), SCHEMA_KEYS.len());
    for key in SCHEMA_KEYS {
        let relation = rel_from_schema(key).unwrap();
        assert!(store.schema(key).is_some());
        assert_eq!(relation.schema_key(), key);
        assert_eq!(RefRel::from_contract(relation.as_str()), Some(relation));
    }
    for key in TYPE_KEYS {
        assert!(store.type_id_for_key(key).is_some());
        assert_eq!(EntityKind::from_contract(key).unwrap().as_str(), key);
    }
}

fn copy_tree(source: &Path, destination: &Path) {
    fs::create_dir_all(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let target = destination.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn fixture_vault_copy() -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    copy_tree(
        &repo_root().join("tests/fixtures/projection-vault"),
        temp.path(),
    );
    temp
}

fn add_second_project(root: &Path) {
    let directory = root.join("projects/second");
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("project.md"),
        format!(
            "---\nschema: mcbtodo.project/v1\nid: {PROJECT_TWO}\nstatus: active\nactive_period: null\ndeadline: null\ntags: []\n---\n\n# Second Project\n"
        ),
    )
    .unwrap();
}

#[test]
fn vault_build_and_write_path_report_cross_project_mismatch_as_text() {
    // Vault::load (Vault::build) rejects the same ownership mismatch.
    let temp = fixture_vault_copy();
    add_second_project(temp.path());
    let implement = temp.path().join("projects/demo/units/implement.md");
    let source = fs::read_to_string(&implement).unwrap();
    fs::write(&implement, source.replacen(PROJECT, PROJECT_TWO, 1)).unwrap();
    let error = Vault::load(temp.path(), UTC).err().unwrap();
    let chain = format!("{error:#}");
    assert!(
        chain.contains("differs from the effective project inherited from the root")
            && chain.contains(PROJECT_TWO)
            && chain.contains(PROJECT),
        "unexpected Vault error: {chain}"
    );

    // VaultStore::create_work_unit rejects it on the write path.
    let write_temp = fixture_vault_copy();
    add_second_project(write_temp.path());
    let vault = Vault::load(write_temp.path(), UTC).unwrap();
    let task_id = Id::parse_str(TASK).unwrap();
    let expected_revision = vault.revision(task_id).unwrap().clone();
    let request = CreateWorkUnit {
        unit: WorkUnit {
            id: Id::from_u128(0x3000_0000_0000_4000_8000_0000_0000_0099),
            project_id: Id::parse_str(PROJECT_TWO).unwrap(),
            parent_task_id: task_id,
            status: WorkUnitStatus::Todo,
            priority: Priority::Normal,
            depends_on: Vec::new(),
            estimated_minutes: None,
            deadline: None,
            time_blocks: Vec::new(),
            workflow_revision: None,
            evidence: Vec::new(),
            tags: Vec::new(),
        },
        title: "Mismatched owner".to_owned(),
        body: String::new(),
        expected_revision,
    };
    let error = VaultStore::new(write_temp.path(), UTC)
        .create_work_unit(request)
        .unwrap_err();
    let WriteError::InvalidDocument(error) = error else {
        panic!("expected InvalidDocument, got {error:?}");
    };
    assert!(
        error
            .to_string()
            .contains("different project from its parent task"),
        "unexpected write error: {error}"
    );
}

#[test]
fn adapter_projection_does_not_modify_snapshot_or_vault_fixture() {
    let fixture = repo_root().join("tests/fixtures/projection-vault");
    let output = tempfile::tempdir().unwrap();
    let snapshot_dir = output.path().join("snapshot");
    export_projection(&fixture, UTC, &snapshot_dir, None).unwrap();
    let manifest_before = fs::read(snapshot_dir.join("manifest.json")).unwrap();
    let records_before = fs::read(snapshot_dir.join("records.ndjson")).unwrap();
    let index = mcbtodo_meros_adapter::ProjectionIndex::from_snapshot_dir(&snapshot_dir).unwrap();
    assert_eq!(index.directory().len(), 8);
    let _ = index.work_unit_graph().unwrap();
    assert_eq!(
        fs::read(snapshot_dir.join("manifest.json")).unwrap(),
        manifest_before
    );
    assert_eq!(
        fs::read(snapshot_dir.join("records.ndjson")).unwrap(),
        records_before
    );
}

#[test]
fn independently_exported_edits_converge_by_business_identity_after_merge() {
    use mcbtodo_meros_adapter::{ImportOptions, ImportOutcome, ProjectionConsumer};

    const REVIEW: &str = "30000000-0000-4000-8000-000000000003";
    let left = fixture_vault_copy();
    let right = fixture_vault_copy();
    let units = Path::new("projects/demo/units");
    let exports = tempfile::tempdir().unwrap();
    let export = |vault: &Path, name: &str| {
        let path = exports.path().join(name);
        export_projection(vault, UTC, &path, None).unwrap();
        path
    };

    // One edit renames and completes the implementation. An extra project
    // shifts local allocation order relative to the other export.
    add_second_project(left.path());
    let implement = left.path().join(units).join("implement.md");
    let done = implement.with_file_name("implemented.md");
    fs::rename(&implement, &done).unwrap();
    let text = fs::read_to_string(&done).unwrap();
    fs::write(
        &done,
        text.replace("status: in_progress", "status: completed"),
    )
    .unwrap();
    let completed = export(left.path(), "completed");

    // The other edit adds a follow-up depending on the same business UUID.
    let review = right.path().join(units).join("review.md");
    let text = fs::read_to_string(review.with_file_name("read-spec.md")).unwrap();
    fs::write(
        &review,
        text.replace(UNIT_ONE, REVIEW)
            .replace("Read Specification", "Review Implementation")
            .replace("status: completed", "status: todo")
            .replace("depends_on: []", &format!("depends_on: [{UNIT_TWO}]")),
    )
    .unwrap();
    let pending = export(right.path(), "pending");

    // The source owner resolves the edits. The consumer only sees full snapshots.
    fs::copy(&review, left.path().join(units).join("review.md")).unwrap();
    let merged = export(left.path(), "merged");
    let mut fresh = ProjectionConsumer::new();
    fresh.import_snapshot_dir(&merged).unwrap();
    let graph = fresh.work_unit_graph().unwrap();
    assert_eq!(graph.statuses[UNIT_TWO], "completed");
    assert!(graph.incoming[REVIEW].contains(UNIT_TWO));
    assert!(!graph.blocked(REVIEW));
    assert_eq!(fresh.summary().entity_count, 10);
    assert_eq!(fresh.summary().relation_count, 13);

    // Simply appending the old version of the implementation must be rejected.
    let mut conflict = read_snapshot_dir(&merged).unwrap();
    let mut old_source = read_snapshot_dir(&pending).unwrap();
    conflict
        .records
        .push(work_unit_mut(&mut old_source, UNIT_TWO).clone());

    for prior in [&completed, &pending] {
        let mut current = ProjectionConsumer::new();
        current.import_snapshot_dir(prior).unwrap();
        let old = current.directory().unwrap().clone();
        let before = current.summary();
        let before_graph = current.work_unit_graph().unwrap();
        if prior == &pending {
            let review = current
                .entry_by_business_id(EntityKind::WorkUnit, REVIEW)
                .unwrap();
            assert!(before_graph.blocked(REVIEW));
            let implementation = fresh
                .entry_by_business_id(EntityKind::WorkUnit, UNIT_TWO)
                .unwrap();
            // Independent consumers can reuse both the generation label and raw ID.
            assert_eq!(review.store_id, implementation.store_id);
            assert_eq!(review.object_id, implementation.object_id);
            assert_ne!(review.key, implementation.key);
        }
        let error = current
            .update_snapshot(&conflict, &ImportOptions::default())
            .unwrap_err();
        assert_eq!(error.code(), codes::DUPLICATE_EXTERNAL_ID);
        assert_eq!(current.summary(), before);
        assert_eq!(current.directory().unwrap(), &old);
        let failing = ImportOptions {
            inject_failure_after_inserts: Some(1),
        };
        let error = current
            .update_snapshot_dir_with_options(&merged, &failing)
            .unwrap_err();
        assert_eq!(error.code(), codes::INJECTED_BUILD_FAILURE);
        assert_eq!(current.summary(), before);
        assert_eq!(current.directory().unwrap(), &old);
        assert_eq!(current.work_unit_graph().unwrap(), before_graph);

        current.update_snapshot_dir(&merged).unwrap();
        assert_eq!(current.work_unit_graph().unwrap(), graph);
        assert_eq!(current.content_digest(), fresh.content_digest());
        assert!(current.tombstones().is_empty());
        assert_eq!(
            current.directory().unwrap().len(),
            fresh.directory().unwrap().len()
        );
        for (key, entry) in fresh.directory().unwrap() {
            let updated = current.entry(key).unwrap();
            assert_eq!(updated.record_digest, entry.record_digest);
            assert_eq!(
                current.references_of(key.kind, &key.business_id).unwrap(),
                fresh.references_of(key.kind, &key.business_id).unwrap()
            );
            if let Some(original) = old.get(key) {
                assert_eq!(updated.object_id, original.object_id);
            }
        }
        assert!(matches!(
            current.update_snapshot_dir(&merged).unwrap(),
            ImportOutcome::Replayed(_)
        ));
    }
}
