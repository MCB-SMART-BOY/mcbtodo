use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use mcbtodo_meros_adapter::snapshot::{
    Manifest, Snapshot, SnapshotRef, ValidatedSnapshot, canonical_record_json, read_snapshot_dir,
    validate_snapshot_bytes,
};
use mcbtodo_meros_adapter::{
    AdapterError, ConstraintError, EntityKind, ProjectionConsumer, ProjectionIndex, RefRel, codes,
    stage_with_meros_schema_only, validate_candidate,
};

fn vectors() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/contracts/vectors")
}

fn base_manifest_and_records() -> (Manifest, String) {
    let dir = vectors().join("valid/complete-snapshot");
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let records = fs::read_to_string(dir.join("records.ndjson")).unwrap();
    (manifest, records)
}

fn validate_with_manifest(manifest: &Manifest, records: &str) -> Result<Snapshot, AdapterError> {
    let records_bytes = records.as_bytes();
    let mut manifest = manifest.clone();
    manifest.snapshot_id = manifest.compute_snapshot_id(records_bytes).unwrap();
    let mut manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    manifest_bytes.push(b'\n');
    validate_snapshot_bytes(&manifest_bytes, records_bytes)
}

fn validate_records_with_recomputed_digest(
    manifest: &Manifest,
    records: &str,
) -> Result<Snapshot, AdapterError> {
    let mut manifest = manifest.clone();
    manifest.snapshot_id = manifest.compute_snapshot_id(records.as_bytes()).unwrap();
    validate_snapshot_bytes(&manifest.canonical_bytes().unwrap(), records.as_bytes())
}

fn canonical_records_bytes(snapshot: &Snapshot) -> Vec<u8> {
    let mut records: Vec<_> = snapshot.records.iter().collect();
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

fn records_values(records: &str) -> Vec<Value> {
    records
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn render_records(records: &[Value]) -> String {
    let mut output = String::new();
    for record in records {
        let kind = EntityKind::from_contract(record["kind"].as_str().expect("record kind"))
            .expect("known record kind");
        let id = record["id"].as_str().expect("record id");
        let mut refs = Vec::new();
        for reference in record["refs"].as_array().expect("record refs") {
            refs.push(SnapshotRef {
                rel: RefRel::from_contract(reference["rel"].as_str().expect("ref rel"))
                    .expect("known rel"),
                target_kind: EntityKind::from_contract(
                    reference["target_kind"].as_str().expect("ref target_kind"),
                )
                .expect("known target_kind"),
                target_id: reference["target_id"]
                    .as_str()
                    .expect("ref target_id")
                    .to_owned(),
            });
        }
        let line = canonical_record_json(kind, id, &record["attributes"], &refs)
            .expect("canonical record JSON");
        output.push_str(&line);
        output.push('\n');
    }
    output
}

type RecordMutation = Box<dyn Fn(&mut Vec<Value>)>;
type ManifestMutation = Box<dyn Fn(&mut Manifest)>;
type SnapshotCase = (&'static str, Box<dyn Fn(&mut Snapshot)>, &'static str);

fn find_record_mut<'a>(records: &'a mut [Value], id: &str) -> &'a mut Value {
    records
        .iter_mut()
        .find(|record| record["id"] == id)
        .unwrap_or_else(|| panic!("missing record {id}"))
}

#[test]
fn refresh_only_parses_changed_lines_even_after_insertions_and_deletions() {
    let (mut manifest, records) = base_manifest_and_records();
    let bytes = manifest.canonical_bytes().unwrap();
    let cold = ValidatedSnapshot::from_bytes(&bytes, records.as_bytes()).unwrap();
    assert_eq!(cold.validated_records(), records.lines().count());
    let replay = cold.refresh(&bytes, records.as_bytes()).unwrap();
    assert_eq!(replay.validated_records(), 0);

    // Remove the first record and change the first WorkUnit, leaving all
    // subsequent lines at different offsets in the new NDJSON.
    let (_, suffix) = records.split_once('\n').unwrap();
    let removed = manifest.sources.remove(0);
    let edited = suffix.replacen("\"completed\"", "\"todo\"", 1);
    assert_ne!(edited, suffix);
    manifest.snapshot_id = manifest.compute_snapshot_id(edited.as_bytes()).unwrap();
    let changed = replay
        .refresh(&manifest.canonical_bytes().unwrap(), edited.as_bytes())
        .unwrap();
    assert_eq!(changed.validated_records(), 1);
    assert_eq!(
        *changed.snapshot(),
        validate_with_manifest(&manifest, &edited).unwrap()
    );

    let restored = changed.refresh(&bytes, records.as_bytes()).unwrap();
    assert_eq!(restored.validated_records(), 2);
    manifest.sources.insert(0, removed);
    assert_eq!(
        *restored.snapshot(),
        validate_snapshot_bytes(&bytes, records.as_bytes()).unwrap()
    );
    manifest.vault_id = "22222222-2222-4222-8222-222222222222".to_owned();
    manifest.snapshot_id = manifest.compute_snapshot_id(records.as_bytes()).unwrap();
    let switched = restored
        .refresh(&manifest.canonical_bytes().unwrap(), records.as_bytes())
        .unwrap();
    assert_eq!(switched.validated_records(), records.lines().count());
    manifest.sources.clear();
    manifest.snapshot_id = manifest.compute_snapshot_id(&[]).unwrap();
    let empty = switched
        .refresh(&manifest.canonical_bytes().unwrap(), &[])
        .unwrap();
    assert_eq!(empty.validated_records(), 0);
    assert!(empty.snapshot().records.is_empty());
}

#[test]
fn refresh_rechecks_global_constraints_and_rejects_noncanonical_edits() {
    let (manifest, records) = base_manifest_and_records();
    let bytes = manifest.canonical_bytes().unwrap();
    let cold = || ValidatedSnapshot::from_bytes(&bytes, records.as_bytes()).unwrap();
    let mut lines: Vec<_> = records.split_inclusive('\n').collect();
    let missing_project: String = lines
        .iter()
        .copied()
        .filter(|line| !line.starts_with(r#"{"kind":"mcbtodo.project/v1""#))
        .collect();
    lines.swap(0, 1);
    let wrong_order = lines.concat();
    let duplicate = format!("{}{}", lines[1], records);
    let invalid_status = records.replacen("\"completed\"", "\"unknown\"", 1);
    let padded = records.replacen("\"completed\"", " \"completed\"", 1);
    for (changed, code) in [
        (missing_project, codes::DANGLING_REF),
        (wrong_order, codes::INVALID_RECORD),
        (duplicate, codes::DUPLICATE_EXTERNAL_ID),
        (invalid_status, codes::INVALID_RECORD),
        (padded, codes::INVALID_RECORD),
    ] {
        let mut next = manifest.clone();
        next.snapshot_id = next.compute_snapshot_id(changed.as_bytes()).unwrap();
        let signed = next.canonical_bytes().unwrap();
        let error = cold().refresh(&signed, changed.as_bytes()).unwrap_err();
        assert_eq!(error.code(), code);
        assert_eq!(
            error,
            validate_snapshot_bytes(&signed, changed.as_bytes()).unwrap_err()
        );
    }
    let mut stale = manifest.clone();
    stale.observed_at = "2030-01-01T00:00:00Z".to_owned();
    let error = cold()
        .refresh(&stale.canonical_bytes().unwrap(), records.as_bytes())
        .unwrap_err();
    assert_eq!(error.code(), codes::SNAPSHOT_DIGEST_MISMATCH);
}

#[test]
fn valid_vectors_import_into_read_only_generations() {
    for name in ["complete-snapshot", "empty-snapshot"] {
        let dir = vectors().join("valid").join(name);
        let snapshot = read_snapshot_dir(&dir).unwrap();
        let index = ProjectionIndex::from_snapshot_dir(&dir).unwrap();
        assert_eq!(index.directory().len(), snapshot.records.len());
        let graph = index.work_unit_graph().unwrap();
        assert_eq!(
            graph.order.len(),
            snapshot
                .records
                .iter()
                .filter(|record| record.kind.as_str() == "mcbtodo.work-unit/v1")
                .count()
        );
    }
    let empty =
        ProjectionIndex::from_snapshot_dir(&vectors().join("valid/empty-snapshot")).unwrap();
    assert!(empty.directory().is_empty());
    assert_eq!(empty.relation_count(), 0);
    let graph = empty.work_unit_graph().unwrap();
    assert!(graph.order.is_empty());
}

#[test]
fn invalid_vectors_report_contract_diagnostic_codes() {
    for (name, expected) in [
        ("duplicate_uuid", codes::DUPLICATE_EXTERNAL_ID),
        ("dangling_ref", codes::DANGLING_REF),
        (
            "unsupported_contract_version",
            codes::UNSUPPORTED_CONTRACT_VERSION,
        ),
        ("snapshot_digest_mismatch", codes::SNAPSHOT_DIGEST_MISMATCH),
        ("unknown_kind", codes::UNSUPPORTED_KIND),
    ] {
        let dir = vectors().join("invalid").join(name);
        let error = read_snapshot_dir(&dir).err().unwrap();
        assert_eq!(error.code(), expected, "vector {name}: {error}");
    }
}

#[test]
fn snapshots_with_missing_duplicate_or_wrong_references_are_rejected() {
    let (base_manifest, base_records) = base_manifest_and_records();
    let task_id = "02051d37-d7d9-4331-88f5-ce38a1a36f05";
    let unit_id = "30000000-0000-4000-8000-000000000002";
    let project_id = "10000000-0000-4000-8000-000000000001";
    let calendar_id = "40000000-0000-4000-8000-000000000001";
    let reminder_id = "50000000-0000-4000-8000-000000000001";
    let inbox_id = "60000000-0000-4000-8000-000000000001";

    let mut cases: Vec<(&str, RecordMutation)> = vec![
        (
            "task missing project",
            Box::new(move |records| {
                find_record_mut(records, task_id)["refs"] = json!([]);
            }),
        ),
        (
            "task duplicate project",
            Box::new(move |records| {
                let record = find_record_mut(records, task_id);
                let duplicate = record["refs"][0].clone();
                record["refs"].as_array_mut().unwrap().push(duplicate);
            }),
        ),
        (
            "task wrong target_kind",
            Box::new(move |records| {
                find_record_mut(records, task_id)["refs"][0]["target_kind"] =
                    json!("mcbtodo.task/v1");
            }),
        ),
        (
            "work-unit missing parent_task",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["refs"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|reference| reference["rel"] != "parent_task");
            }),
        ),
        (
            "work-unit duplicate project position",
            Box::new(move |records| {
                let record = find_record_mut(records, unit_id);
                let project = record["refs"][0].clone();
                record["refs"][1] = project;
            }),
        ),
        (
            "work-unit wrong parent_task target_kind",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["refs"][1]["target_kind"] =
                    json!("mcbtodo.project/v1");
            }),
        ),
        (
            "work-unit duplicate depends_on",
            Box::new(move |records| {
                let record = find_record_mut(records, unit_id);
                let depends_on = record["refs"][2].clone();
                record["refs"].as_array_mut().unwrap().push(depends_on);
            }),
        ),
        (
            "project unexpected ref",
            Box::new(move |records| {
                find_record_mut(records, project_id)["refs"] = json!([{
                    "rel": "project",
                    "target_kind": "mcbtodo.project/v1",
                    "target_id": project_id,
                }]);
            }),
        ),
        (
            "calendar-event unexpected ref",
            Box::new(move |records| {
                find_record_mut(records, calendar_id)["refs"] = json!([{
                    "rel": "project",
                    "target_kind": "mcbtodo.project/v1",
                    "target_id": project_id,
                }]);
            }),
        ),
        (
            "reminder two targets",
            Box::new(move |records| {
                let record = find_record_mut(records, reminder_id);
                record["refs"].as_array_mut().unwrap().push(json!({
                    "rel": "target",
                    "target_kind": "mcbtodo.task/v1",
                    "target_id": task_id,
                }));
            }),
        ),
        (
            "inbox-entry two projects",
            Box::new(move |records| {
                let record = find_record_mut(records, inbox_id);
                let project = record["refs"][0].clone();
                record["refs"].as_array_mut().unwrap().push(project);
            }),
        ),
    ];

    for (name, mutate) in cases.drain(..) {
        let mut values = records_values(&base_records);
        mutate(&mut values);
        let records = render_records(&values);
        assert_ne!(records, base_records, "mutation for {name} did not match");
        let error = validate_with_manifest(&base_manifest, &records).unwrap_err();
        assert_eq!(error.code(), codes::INVALID_REFERENCE, "{name}: {error}");
    }

    // ProjectionIndex::from_snapshot_dir rejects a digest-valid incomplete
    // snapshot and leaves an earlier valid index and source snapshot intact.
    let valid_dir = vectors().join("valid/complete-snapshot");
    let valid_manifest_before = fs::read(valid_dir.join("manifest.json")).unwrap();
    let valid_records_before = fs::read(valid_dir.join("records.ndjson")).unwrap();
    let valid_index = ProjectionIndex::from_snapshot_dir(&valid_dir).unwrap();
    let graph_before = valid_index.work_unit_graph().unwrap();

    let mut values = records_values(&base_records);
    find_record_mut(&mut values, task_id)["refs"] = json!([]);
    let records = render_records(&values);
    let mut manifest = base_manifest.clone();
    manifest.snapshot_id = manifest.compute_snapshot_id(records.as_bytes()).unwrap();
    let mut manifest_bytes = serde_json::to_vec(&manifest).unwrap();
    manifest_bytes.push(b'\n');

    let temp = tempfile::tempdir().unwrap();
    let invalid_dir = temp.path().join("invalid");
    fs::create_dir(&invalid_dir).unwrap();
    fs::write(invalid_dir.join("manifest.json"), &manifest_bytes).unwrap();
    fs::write(invalid_dir.join("records.ndjson"), records.as_bytes()).unwrap();

    let error = read_snapshot_dir(&invalid_dir).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_REFERENCE, "{error}");
    let error = match ProjectionIndex::from_snapshot_dir(&invalid_dir) {
        Ok(_) => panic!("incomplete snapshot must be rejected by from_snapshot_dir"),
        Err(error) => error,
    };
    assert_eq!(error.code(), codes::INVALID_REFERENCE, "{error}");
    assert_eq!(
        fs::read(valid_dir.join("manifest.json")).unwrap(),
        valid_manifest_before
    );
    assert_eq!(
        fs::read(valid_dir.join("records.ndjson")).unwrap(),
        valid_records_before
    );
    assert_eq!(valid_index.work_unit_graph().unwrap(), graph_before);
}

#[test]
fn mismatched_source_inventory_cannot_publish_deletions() {
    let (mut manifest, records) = base_manifest_and_records();
    let bytes = manifest.canonical_bytes().unwrap();
    let cold = ValidatedSnapshot::from_bytes(&bytes, records.as_bytes()).unwrap();
    let mut consumer = ProjectionConsumer::new();
    consumer
        .import_validated(&cold, &Default::default())
        .unwrap();
    let before = consumer.summary();
    let mut structured = cold.snapshot().clone();
    structured.records.clear();

    // The digest is correct for an empty record stream, but the manifest
    // still lists the original sources. This is not a valid empty Vault.
    manifest.snapshot_id = manifest.compute_snapshot_id(&[]).unwrap();
    structured.manifest = manifest.clone();
    let signed = manifest.canonical_bytes().unwrap();
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("manifest.json"), &signed).unwrap();
    fs::write(temp.path().join("records.ndjson"), []).unwrap();
    for error in [
        validate_snapshot_bytes(&signed, &[]).unwrap_err(),
        ValidatedSnapshot::from_bytes(&signed, &[]).unwrap_err(),
        cold.refresh(&signed, &[]).unwrap_err(),
        consumer.update_snapshot_dir(temp.path()).unwrap_err(),
        consumer
            .update_snapshot(&structured, &Default::default())
            .unwrap_err(),
    ] {
        assert_eq!(error.code(), codes::INVALID_MANIFEST, "{error}");
    }
    assert_eq!(consumer.summary(), before);
    assert!(consumer.tombstones().is_empty());
}

#[test]
fn snapshots_with_invalid_source_metadata_are_rejected() {
    let (base_manifest, base_records) = base_manifest_and_records();
    let mut cases: Vec<(&str, ManifestMutation)> = vec![
        (
            "missing source",
            Box::new(|manifest| {
                manifest.sources.pop();
            }),
        ),
        (
            "same count but wrong kind",
            Box::new(|manifest| manifest.sources[0].path = "inbox/another.md".to_owned()),
        ),
        (
            "nested source",
            Box::new(|manifest| {
                manifest.sources[0].path = "calendar/sub/planning.md".to_owned();
            }),
        ),
        (
            "unsupported source",
            Box::new(|manifest| {
                manifest.sources.last_mut().unwrap().path = "work-items/plan.md".to_owned();
            }),
        ),
        (
            "empty path",
            Box::new(|manifest| manifest.sources[0].path.clear()),
        ),
        (
            "absolute path",
            Box::new(|manifest| {
                manifest.sources[0].path = "/calendar/planning.md".to_owned();
            }),
        ),
        (
            "parent traversal",
            Box::new(|manifest| {
                manifest.sources[0].path = "../outside.md".to_owned();
            }),
        ),
        (
            "interior parent traversal",
            Box::new(|manifest| {
                manifest.sources[0].path = "projects/demo/../secret.md".to_owned();
            }),
        ),
        (
            "dot segment",
            Box::new(|manifest| {
                manifest.sources[0].path = "./calendar/planning.md".to_owned();
            }),
        ),
        (
            "empty segment",
            Box::new(|manifest| {
                manifest.sources[0].path = "calendar//planning.md".to_owned();
            }),
        ),
        (
            "trailing slash",
            Box::new(|manifest| {
                manifest.sources[0].path = "calendar/planning.md/".to_owned();
            }),
        ),
        (
            "backslash path",
            Box::new(|manifest| {
                manifest.sources[0].path = "calendar\\planning.md".to_owned();
            }),
        ),
        (
            "uppercase hash",
            Box::new(|manifest| {
                manifest.sources[0].sha256 = manifest.sources[0].sha256.to_uppercase();
            }),
        ),
        (
            "short hash",
            Box::new(|manifest| {
                manifest.sources[0].sha256.truncate(63);
            }),
        ),
        (
            "non-hex hash",
            Box::new(|manifest| {
                manifest.sources[0].sha256 = "z".repeat(64);
            }),
        ),
        (
            "duplicate path",
            Box::new(|manifest| {
                manifest.sources[1].path = manifest.sources[0].path.clone();
            }),
        ),
        (
            "duplicate identical entry",
            Box::new(|manifest| {
                let duplicate = manifest.sources[0].clone();
                manifest.sources.push(duplicate);
            }),
        ),
        (
            "unsorted paths",
            Box::new(|manifest| manifest.sources.swap(0, 1)),
        ),
    ];

    for (name, mutate) in cases.drain(..) {
        let mut manifest = base_manifest.clone();
        mutate(&mut manifest);
        let error = validate_with_manifest(&manifest, &base_records).unwrap_err();
        assert_eq!(error.code(), codes::INVALID_MANIFEST, "{name}: {error}");
    }
}

#[test]
fn snapshots_with_invalid_or_missing_attributes_are_rejected() {
    let (base_manifest, base_records) = base_manifest_and_records();
    let project_id = "10000000-0000-4000-8000-000000000001";
    let task_id = "02051d37-d7d9-4331-88f5-ce38a1a36f05";
    let unit_id = "30000000-0000-4000-8000-000000000002";
    let calendar_id = "40000000-0000-4000-8000-000000000001";
    let reminder_id = "50000000-0000-4000-8000-000000000001";
    let inbox_id = "60000000-0000-4000-8000-000000000001";

    let mut cases: Vec<(&str, RecordMutation)> = vec![
        (
            "project missing status",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("status");
            }),
        ),
        (
            "project status wrong type",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["status"] = json!(true);
            }),
        ),
        (
            "project status invalid enum",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["status"] = json!("paused");
            }),
        ),
        (
            "project missing tags",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("tags");
            }),
        ),
        (
            "project tags wrong type",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["tags"] = json!("tag");
            }),
        ),
        (
            "project tags item wrong type",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["tags"] = json!(["ok", 2]);
            }),
        ),
        (
            "project active_period wrong kind",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["active_period"] = json!({
                    "kind": "week_span",
                    "start": "2026-11-01",
                    "through": "2026-12-31"
                });
            }),
        ),
        (
            "project active_period unknown nested field",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["active_period"] = json!({
                    "kind": "date_span",
                    "start": "2026-11-01",
                    "through": "2026-12-31",
                    "extra": true
                });
            }),
        ),
        (
            "project deadline unknown nested field",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["deadline"] = json!({
                    "kind": "date",
                    "value": "2026-12-31",
                    "extra": true
                });
            }),
        ),
        (
            "task missing priority",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("priority");
            }),
        ),
        (
            "task status invalid enum",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["status"] = json!("active");
            }),
        ),
        (
            "task priority invalid enum",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["priority"] = json!("critical");
            }),
        ),
        (
            "task deadline wrong type",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["deadline"] = json!("2026-11-21");
            }),
        ),
        (
            "task deadline invalid nested kind",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["deadline"] = json!({
                    "kind": "month",
                    "value": "2026-11"
                });
            }),
        ),
        (
            "task active_period wrong type",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!(123);
            }),
        ),
        (
            "work-unit missing status",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("status");
            }),
        ),
        (
            "work-unit missing priority",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("priority");
            }),
        ),
        (
            "work-unit missing tags",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("tags");
            }),
        ),
        (
            "work-unit status invalid enum",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["status"] = json!("archived");
            }),
        ),
        (
            "work-unit priority wrong type",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["priority"] = json!(1);
            }),
        ),
        (
            "work-unit estimated_minutes negative",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["estimated_minutes"] = json!(-1);
            }),
        ),
        (
            "work-unit estimated_minutes float",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["estimated_minutes"] = json!(1.5);
            }),
        ),
        (
            "work-unit estimated_minutes wrong type",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["estimated_minutes"] = json!("30");
            }),
        ),
        (
            "work-unit time_blocks wrong type",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["time_blocks"] = json!({});
            }),
        ),
        (
            "work-unit time_blocks missing when",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["time_blocks"] =
                    json!([{"availability": "busy"}]);
            }),
        ),
        (
            "work-unit time_blocks availability invalid enum",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["time_blocks"][0]["availability"] =
                    json!("maybe");
            }),
        ),
        (
            "work-unit time_blocks when unknown field",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["time_blocks"][0]["when"]["extra"] =
                    json!(true);
            }),
        ),
        (
            "work-unit workflow_revision wrong type",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["workflow_revision"] = json!(42);
            }),
        ),
        (
            "work-unit deadline missing kind",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["deadline"] =
                    json!({"value": "2026-11-25"});
            }),
        ),
        (
            "calendar-event missing when",
            Box::new(move |records| {
                find_record_mut(records, calendar_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("when");
            }),
        ),
        (
            "calendar-event when null",
            Box::new(move |records| {
                find_record_mut(records, calendar_id)["attributes"]["when"] = json!(null);
            }),
        ),
        (
            "calendar-event availability invalid enum",
            Box::new(move |records| {
                find_record_mut(records, calendar_id)["attributes"]["availability"] =
                    json!("tentative");
            }),
        ),
        (
            "calendar-event tags wrong type",
            Box::new(move |records| {
                find_record_mut(records, calendar_id)["attributes"]["tags"] = json!({});
            }),
        ),
        (
            "calendar-event when unknown nested field",
            Box::new(move |records| {
                find_record_mut(records, calendar_id)["attributes"]["when"]["extra"] = json!(1);
            }),
        ),
        (
            "reminder missing schedule",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("schedule");
            }),
        ),
        (
            "reminder schedule invalid kind",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] =
                    json!({"kind": "cron"});
            }),
        ),
        (
            "reminder once missing at",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] =
                    json!({"kind": "once"});
            }),
        ),
        (
            "reminder once at wrong type",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] = json!({
                    "kind": "once",
                    "at": "2026-11-21T09:00:00Z"
                });
            }),
        ),
        (
            "reminder once timezone empty",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] = json!({
                    "kind": "once",
                    "at": {"value": "2026-11-21T09:00:00Z", "timezone": ""}
                });
            }),
        ),
        (
            "reminder once at unknown field",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] = json!({
                    "kind": "once",
                    "at": {
                        "value": "2026-11-21T09:00:00Z",
                        "timezone": "UTC",
                        "extra": true
                    }
                });
            }),
        ),
        (
            "reminder recurring missing rule",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] =
                    json!({"kind": "recurring"});
            }),
        ),
        (
            "reminder recurring interval zero",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] = json!({
                    "kind": "recurring",
                    "rule": {
                        "start": "2026-01-01",
                        "through": null,
                        "time": "09:00:00",
                        "timezone": "UTC",
                        "frequency": "daily",
                        "interval": 0,
                        "dst": {"gap": "skip", "fold": "earlier"}
                    }
                });
            }),
        ),
        (
            "reminder recurring frequency invalid",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] = json!({
                    "kind": "recurring",
                    "rule": {
                        "start": "2026-01-01",
                        "through": null,
                        "time": "09:00:00",
                        "timezone": "UTC",
                        "frequency": "monthly",
                        "interval": 1,
                        "dst": {"gap": "skip", "fold": "earlier"}
                    }
                });
            }),
        ),
        (
            "reminder recurring dst invalid",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] = json!({
                    "kind": "recurring",
                    "rule": {
                        "start": "2026-01-01",
                        "through": null,
                        "time": "09:00:00",
                        "timezone": "UTC",
                        "frequency": "daily",
                        "interval": 1,
                        "dst": {"gap": "later", "fold": "earlier"}
                    }
                });
            }),
        ),
        (
            "reminder recurring unknown rule field",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] = json!({
                    "kind": "recurring",
                    "rule": {
                        "start": "2026-01-01",
                        "through": null,
                        "time": "09:00:00",
                        "timezone": "UTC",
                        "frequency": "daily",
                        "interval": 1,
                        "dst": {"gap": "skip", "fold": "earlier"},
                        "extra": true
                    }
                });
            }),
        ),
        (
            "inbox missing captured_at",
            Box::new(move |records| {
                find_record_mut(records, inbox_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("captured_at");
            }),
        ),
        (
            "inbox missing tags",
            Box::new(move |records| {
                find_record_mut(records, inbox_id)["attributes"]
                    .as_object_mut()
                    .unwrap()
                    .remove("tags");
            }),
        ),
        (
            "inbox captured_at wrong type",
            Box::new(move |records| {
                find_record_mut(records, inbox_id)["attributes"]["captured_at"] = json!(123);
            }),
        ),
        (
            "inbox captured_at invalid format",
            Box::new(move |records| {
                find_record_mut(records, inbox_id)["attributes"]["captured_at"] =
                    json!("2026-11-20");
            }),
        ),
        (
            "inbox tags item wrong type",
            Box::new(move |records| {
                find_record_mut(records, inbox_id)["attributes"]["tags"] = json!([true]);
            }),
        ),
    ];

    for (name, mutate) in cases.drain(..) {
        let mut values = records_values(&base_records);
        mutate(&mut values);
        let records = render_records(&values);
        assert_ne!(records, base_records, "mutation for {name} did not match");
        let error = validate_with_manifest(&base_manifest, &records).unwrap_err();
        assert_eq!(error.code(), codes::INVALID_RECORD, "{name}: {error}");
    }

    // Unknown optional attributes are allowed, but they do not mask required
    // field validation.
    let mut values = records_values(&base_records);
    for id in [
        project_id,
        task_id,
        unit_id,
        calendar_id,
        reminder_id,
        inbox_id,
    ] {
        find_record_mut(&mut values, id)["attributes"]["future_optional"] =
            json!({"preserved": true});
    }
    let records = render_records(&values);
    validate_with_manifest(&base_manifest, &records).unwrap();
    find_record_mut(&mut values, unit_id)["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("status");
    let records = render_records(&values);
    let error = validate_with_manifest(&base_manifest, &records).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_RECORD, "{error}");

    // from_snapshot_dir must reject a digest-valid record with incomplete
    // attributes without requiring validate_candidate.
    let mut values = records_values(&base_records);
    find_record_mut(&mut values, unit_id)["attributes"]
        .as_object_mut()
        .unwrap()
        .remove("status");
    let records = render_records(&values);
    let mut manifest = base_manifest.clone();
    manifest.snapshot_id = manifest.compute_snapshot_id(records.as_bytes()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let snapshot_dir = temp.path().join("invalid-attributes");
    fs::create_dir(&snapshot_dir).unwrap();
    fs::write(
        snapshot_dir.join("manifest.json"),
        manifest.canonical_bytes().unwrap(),
    )
    .unwrap();
    fs::write(snapshot_dir.join("records.ndjson"), records.as_bytes()).unwrap();
    let error = read_snapshot_dir(&snapshot_dir).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_RECORD, "{error}");
    let error = match ProjectionIndex::from_snapshot_dir(&snapshot_dir) {
        Ok(_) => panic!("incomplete attributes must be rejected by from_snapshot_dir"),
        Err(error) => error,
    };
    assert_eq!(error.code(), codes::INVALID_RECORD, "{error}");
}

#[test]
fn non_canonical_manifest_bytes_are_rejected() {
    let dir = vectors().join("valid/complete-snapshot");
    let manifest_bytes = fs::read(dir.join("manifest.json")).unwrap();
    let records_bytes = fs::read(dir.join("records.ndjson")).unwrap();
    validate_snapshot_bytes(&manifest_bytes, &records_bytes).unwrap();
    let text = std::str::from_utf8(&manifest_bytes).unwrap();

    let mut missing_lf = manifest_bytes.clone();
    missing_lf.pop();
    let mut extra_lf = manifest_bytes.clone();
    extra_lf.push(b'\n');
    let mut trailing_space = manifest_bytes.clone();
    trailing_space.push(b' ');
    let mut leading_space = vec![b' '];
    leading_space.extend_from_slice(&manifest_bytes);

    let reordered = text.replacen(
        r#"{"contract":"mcbtodo.projection","contract_version":1,"#,
        r#"{"contract_version":1,"contract":"mcbtodo.projection","#,
        1,
    );
    let spaced = text.replacen(
        r#""contract":"mcbtodo.projection""#,
        r#""contract": "mcbtodo.projection""#,
        1,
    );
    let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes).unwrap();
    let version = &manifest["exporter"]["version"];
    let reordered_exporter = text.replacen(
        &format!(r#""exporter":{{"name":"mcbtodo","version":{version}}}"#),
        &format!(r#""exporter":{{"version":{version},"name":"mcbtodo"}}"#),
        1,
    );
    let escaped = text.replacen(
        r#""contract":"mcbtodo.projection""#,
        r#""contract":"\u006dcbtodo.projection""#,
        1,
    );
    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("missing trailing LF", missing_lf),
        ("extra LF", extra_lf),
        ("trailing whitespace", trailing_space),
        ("leading whitespace", leading_space),
        ("noncanonical inner whitespace", spaced.into_bytes()),
        ("reordered top-level fields", reordered.into_bytes()),
        ("reordered exporter fields", reordered_exporter.into_bytes()),
        ("noncanonical unicode escape", escaped.into_bytes()),
    ];
    for (name, bytes) in cases {
        assert_ne!(bytes, manifest_bytes, "mutation for {name} did not match");
        let error = validate_snapshot_bytes(&bytes, &records_bytes).unwrap_err();
        assert_eq!(error.code(), codes::INVALID_MANIFEST, "{name}: {error}");
    }
}

#[test]
fn non_canonical_record_bytes_are_rejected() {
    let dir = vectors().join("valid/complete-snapshot");
    let manifest: Manifest =
        serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
    let records_text = fs::read_to_string(dir.join("records.ndjson")).unwrap();
    validate_records_with_recomputed_digest(&manifest, &records_text).unwrap();

    let reordered_top_level = records_text.replacen(
        r#"{"kind":"mcbtodo.calendar-event/v1","id":"40000000-0000-4000-8000-000000000001""#,
        r#"{"id":"40000000-0000-4000-8000-000000000001","kind":"mcbtodo.calendar-event/v1""#,
        1,
    );
    let reordered_ref = records_text.replacen(
        r#"{"rel":"project","target_kind":"mcbtodo.project/v1","target_id":"10000000-0000-4000-8000-000000000001"}"#,
        r#"{"target_kind":"mcbtodo.project/v1","rel":"project","target_id":"10000000-0000-4000-8000-000000000001"}"#,
        1,
    );
    let spaced = records_text.replacen(
        r#""kind":"mcbtodo.calendar-event/v1""#,
        r#""kind": "mcbtodo.calendar-event/v1""#,
        1,
    );
    let trailing_space = records_text.replacen("}\n", "} \n", 1);
    let crlf = records_text.replacen('\n', "\r\n", 1);
    let reordered_attributes = records_text.replacen(
        r#""attributes":{"when":{"kind":"date_span","start":"2026-11-25","through":"2026-11-27"},"availability":"free","tags":["planning"]}"#,
        r#""attributes":{"availability":"free","when":{"kind":"date_span","start":"2026-11-25","through":"2026-11-27"},"tags":["planning"]}"#,
        1,
    );
    let reordered_nested_attributes = records_text.replacen(
        r#""when":{"kind":"date_span","start":"2026-11-25","through":"2026-11-27"}"#,
        r#""when":{"start":"2026-11-25","kind":"date_span","through":"2026-11-27"}"#,
        1,
    );

    for (name, mutated) in [
        ("top-level key order", reordered_top_level),
        ("refs key order", reordered_ref),
        ("inline whitespace", spaced),
        ("trailing line whitespace", trailing_space),
        ("CRLF line ending", crlf),
        ("attributes key order", reordered_attributes),
        ("nested attributes key order", reordered_nested_attributes),
    ] {
        assert_ne!(mutated, records_text, "mutation for {name} did not match");
        let error = validate_records_with_recomputed_digest(&manifest, &mutated).unwrap_err();
        assert_eq!(error.code(), codes::INVALID_RECORD, "{name}: {error}");
    }
}

#[test]
fn records_must_be_sorted_by_kind_and_id() {
    let (base_manifest, base_records) = base_manifest_and_records();
    let mut values = records_values(&base_records);
    values.swap(0, 1);
    let records = render_records(&values);
    assert_ne!(records, base_records);
    let error = validate_with_manifest(&base_manifest, &records).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_RECORD, "{error}");

    let mut manifest = base_manifest.clone();
    manifest.snapshot_id = manifest.compute_snapshot_id(records.as_bytes()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let snapshot_dir = temp.path().join("unsorted");
    fs::create_dir(&snapshot_dir).unwrap();
    fs::write(
        snapshot_dir.join("manifest.json"),
        manifest.canonical_bytes().unwrap(),
    )
    .unwrap();
    fs::write(snapshot_dir.join("records.ndjson"), records.as_bytes()).unwrap();
    let error = read_snapshot_dir(&snapshot_dir).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_RECORD, "{error}");
    let error = match ProjectionIndex::from_snapshot_dir(&snapshot_dir) {
        Ok(_) => panic!("unsorted records must be rejected by from_snapshot_dir"),
        Err(error) => error,
    };
    assert_eq!(error.code(), codes::INVALID_RECORD, "{error}");

    // The contract's duplicate_uuid vector is also unsorted; duplicate
    // detection must keep reporting duplicate_external_id.
    let duplicate_dir = vectors().join("invalid/duplicate_uuid");
    let error = read_snapshot_dir(&duplicate_dir).unwrap_err();
    assert_eq!(error.code(), codes::DUPLICATE_EXTERNAL_ID, "{error}");
}

fn recurring_schedule(start: &str, through: Option<&str>) -> Value {
    json!({
        "kind": "recurring",
        "rule": {
            "start": start,
            "through": through,
            "time": "09:00:00",
            "timezone": "UTC",
            "frequency": "daily",
            "interval": 1,
            "dst": {"gap": "skip", "fold": "earlier"}
        }
    })
}

#[test]
fn structured_snapshot_digest_mismatch_is_rejected() {
    let valid_dir = vectors().join("valid/complete-snapshot");
    let manifest_before = fs::read(valid_dir.join("manifest.json")).unwrap();
    let records_before = fs::read(valid_dir.join("records.ndjson")).unwrap();
    let valid_snapshot = read_snapshot_dir(&valid_dir).unwrap();
    let canonical_bytes = canonical_records_bytes(&valid_snapshot);
    assert_eq!(canonical_bytes, records_before);
    assert_eq!(
        valid_snapshot.manifest.snapshot_id,
        valid_snapshot
            .manifest
            .compute_snapshot_id(&canonical_bytes)
            .unwrap()
    );
    let valid_index = ProjectionIndex::from_snapshot(&valid_snapshot).unwrap();
    let directory_before = valid_index.directory().clone();
    let graph_before = valid_index.work_unit_graph().unwrap();

    let task_id = "02051d37-d7d9-4331-88f5-ce38a1a36f05";
    let unit_id = "30000000-0000-4000-8000-000000000002";
    let occurrence_id = "f9ecb4cd-b6d7-5f33-b4fa-c7a9d22d066a";
    let reminder_id = "50000000-0000-4000-8000-000000000001";

    let mut cases: Vec<SnapshotCase> = vec![
        (
            "changed attribute value",
            Box::new(move |snapshot| {
                let task = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == task_id)
                    .unwrap();
                task.attributes["priority"] = json!("urgent");
            }),
            codes::SNAPSHOT_DIGEST_MISMATCH,
        ),
        (
            "added valid reference",
            Box::new(move |snapshot| {
                let unit = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == unit_id)
                    .unwrap();
                unit.refs.push(SnapshotRef {
                    rel: RefRel::DependsOn,
                    target_kind: EntityKind::WorkUnit,
                    target_id: unit_id.to_owned(),
                });
            }),
            codes::SNAPSHOT_DIGEST_MISMATCH,
        ),
        (
            "removed optional reference",
            Box::new(move |snapshot| {
                let occurrence = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == occurrence_id)
                    .unwrap();
                occurrence.refs.pop();
            }),
            codes::SNAPSHOT_DIGEST_MISMATCH,
        ),
        (
            "changed reference target",
            Box::new(move |snapshot| {
                let reminder = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == reminder_id)
                    .unwrap();
                reminder.refs[0].target_kind = EntityKind::Task;
                reminder.refs[0].target_id = task_id.to_owned();
            }),
            codes::SNAPSHOT_DIGEST_MISMATCH,
        ),
        (
            "changed observed_at",
            Box::new(|snapshot| {
                snapshot.manifest.observed_at = "2026-11-20T00:00:01Z".to_owned();
            }),
            codes::SNAPSHOT_DIGEST_MISMATCH,
        ),
        (
            "tampered snapshot_id",
            Box::new(|snapshot| {
                snapshot.manifest.snapshot_id = format!("sha256:{}", "0".repeat(64));
            }),
            codes::SNAPSHOT_DIGEST_MISMATCH,
        ),
    ];

    for (name, mutate, expected) in cases.drain(..) {
        let mut snapshot = valid_snapshot.clone();
        mutate(&mut snapshot);
        let error = match ProjectionIndex::from_snapshot(&snapshot) {
            Ok(_) => panic!("{name} must be rejected by from_snapshot"),
            Err(error) => error,
        };
        assert_eq!(error.code(), expected, "{name}: {error}");
        assert_eq!(valid_index.directory(), &directory_before);
        assert_eq!(valid_index.work_unit_graph().unwrap(), graph_before);
        assert_eq!(
            fs::read(valid_dir.join("manifest.json")).unwrap(),
            manifest_before
        );
        assert_eq!(
            fs::read(valid_dir.join("records.ndjson")).unwrap(),
            records_before
        );
    }

    // Recomputed digest over the delegated canonical records bytes is accepted.
    let mut updated = valid_snapshot.clone();
    let task = updated
        .records
        .iter_mut()
        .find(|record| record.id == task_id)
        .unwrap();
    task.attributes["priority"] = json!("urgent");
    updated.manifest.snapshot_id = updated
        .manifest
        .compute_snapshot_id(&canonical_records_bytes(&updated))
        .unwrap();
    assert_ne!(
        updated.manifest.snapshot_id,
        valid_snapshot.manifest.snapshot_id
    );
    ProjectionIndex::from_snapshot(&updated).unwrap();

    // The digest view excludes snapshot_id itself: replacing an arbitrary but
    // syntactically valid snapshot_id with the expected hash is accepted.
    let mut boundary = valid_snapshot.clone();
    boundary.manifest.snapshot_id = format!("sha256:{}", "f".repeat(64));
    boundary.manifest.snapshot_id = boundary
        .manifest
        .compute_snapshot_id(&canonical_records_bytes(&boundary))
        .unwrap();
    assert_eq!(
        boundary.manifest.snapshot_id,
        valid_snapshot.manifest.snapshot_id
    );
    ProjectionIndex::from_snapshot(&boundary).unwrap();
}

#[test]
fn caller_supplied_invalid_snapshots_are_rejected_by_from_snapshot() {
    let valid_dir = vectors().join("valid/complete-snapshot");
    let manifest_before = fs::read(valid_dir.join("manifest.json")).unwrap();
    let records_before = fs::read(valid_dir.join("records.ndjson")).unwrap();
    let valid_snapshot = read_snapshot_dir(&valid_dir).unwrap();
    let valid_index = ProjectionIndex::from_snapshot(&valid_snapshot).unwrap();
    let directory_before = valid_index.directory().clone();
    let graph_before = valid_index.work_unit_graph().unwrap();

    let project_id = "10000000-0000-4000-8000-000000000001";
    let task_id = "02051d37-d7d9-4331-88f5-ce38a1a36f05";
    let unit_id = "30000000-0000-4000-8000-000000000002";

    let mut cases: Vec<SnapshotCase> = vec![
        (
            "duplicate external ID",
            Box::new(|snapshot| {
                let duplicate = snapshot.records[0].clone();
                snapshot.records.push(duplicate);
            }),
            codes::DUPLICATE_EXTERNAL_ID,
        ),
        (
            "dangling reference target",
            Box::new(move |snapshot| {
                let task = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == task_id)
                    .unwrap();
                task.refs[0].target_id = "99999999-9999-4999-8999-999999999999".to_owned();
            }),
            codes::DANGLING_REF,
        ),
        (
            "missing required reference",
            Box::new(move |snapshot| {
                let task = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == task_id)
                    .unwrap();
                task.refs.clear();
            }),
            codes::INVALID_REFERENCE,
        ),
        (
            "wrong reference shape",
            Box::new(move |snapshot| {
                let task = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == task_id)
                    .unwrap();
                task.refs[0].target_kind = EntityKind::Task;
            }),
            codes::INVALID_REFERENCE,
        ),
        (
            "invalid attributes",
            Box::new(move |snapshot| {
                let project = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == project_id)
                    .unwrap();
                project.attributes["status"] = json!(123);
            }),
            codes::INVALID_RECORD,
        ),
        (
            "invalid attributes missing field",
            Box::new(move |snapshot| {
                let project = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == project_id)
                    .unwrap();
                project.attributes.as_object_mut().unwrap().remove("status");
            }),
            codes::INVALID_RECORD,
        ),
        (
            "invalid time span",
            Box::new(move |snapshot| {
                let unit = snapshot
                    .records
                    .iter_mut()
                    .find(|record| record.id == unit_id)
                    .unwrap();
                unit.attributes["time_blocks"][0]["when"]["start"] =
                    json!("2026-11-20T12:00:00+08:00");
            }),
            codes::INVALID_RECORD,
        ),
        (
            "invalid manifest sources",
            Box::new(|snapshot| {
                snapshot.manifest.sources[0].path = "/absolute.md".to_owned();
            }),
            codes::INVALID_MANIFEST,
        ),
    ];

    for (name, mutate, expected) in cases.drain(..) {
        let mut snapshot = valid_snapshot.clone();
        mutate(&mut snapshot);
        let error = match ProjectionIndex::from_snapshot(&snapshot) {
            Ok(_) => panic!("{name} must be rejected by from_snapshot"),
            Err(error) => error,
        };
        assert_eq!(error.code(), expected, "{name}: {error}");
        assert_eq!(valid_index.directory(), &directory_before);
        assert_eq!(valid_index.work_unit_graph().unwrap(), graph_before);
        assert_eq!(
            fs::read(valid_dir.join("manifest.json")).unwrap(),
            manifest_before
        );
        assert_eq!(
            fs::read(valid_dir.join("records.ndjson")).unwrap(),
            records_before
        );
    }

    // The other structured snapshot entry points also reject duplicate IDs
    // and dangling references without panicking or mutating the directory.
    let mut duplicate = valid_snapshot.clone();
    let copy = duplicate.records[0].clone();
    duplicate.records.push(copy);
    let error = match stage_with_meros_schema_only(&duplicate) {
        Ok(_) => panic!("duplicate ID must be rejected"),
        Err(error) => error,
    };
    assert_eq!(error.code(), codes::DUPLICATE_EXTERNAL_ID);
    assert!(matches!(
        validate_candidate(&duplicate),
        Err(ConstraintError::Adapter(error)) if error.code() == codes::DUPLICATE_EXTERNAL_ID
    ));

    let mut dangling = valid_snapshot.clone();
    let task = dangling
        .records
        .iter_mut()
        .find(|record| record.id == task_id)
        .unwrap();
    task.refs[0].target_id = "99999999-9999-4999-8999-999999999999".to_owned();
    let error = match stage_with_meros_schema_only(&dangling) {
        Ok(_) => panic!("dangling reference must be rejected"),
        Err(error) => error,
    };
    assert_eq!(error.code(), codes::DANGLING_REF);
    assert!(matches!(
        validate_candidate(&dangling),
        Err(ConstraintError::Adapter(error)) if error.code() == codes::DANGLING_REF
    ));
}

#[test]
fn chronologically_inverted_spans_are_rejected() {
    let (base_manifest, base_records) = base_manifest_and_records();
    let project_id = "10000000-0000-4000-8000-000000000001";
    let task_id = "02051d37-d7d9-4331-88f5-ce38a1a36f05";
    let unit_id = "30000000-0000-4000-8000-000000000002";
    let calendar_id = "40000000-0000-4000-8000-000000000001";
    let reminder_id = "50000000-0000-4000-8000-000000000001";

    let mut invalid_cases: Vec<(&str, RecordMutation)> = vec![
        (
            "calendar date_span inverted",
            Box::new(move |records| {
                find_record_mut(records, calendar_id)["attributes"]["when"] = json!({
                    "kind": "date_span",
                    "start": "2026-11-28",
                    "through": "2026-11-27"
                });
            }),
        ),
        (
            "project active_period date_span inverted",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["active_period"] = json!({
                    "kind": "date_span",
                    "start": "2027-01-01",
                    "through": "2026-12-31"
                });
            }),
        ),
        (
            "task date_time_span inverted same offset",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!({
                    "kind": "date_time_span",
                    "start": "2026-11-21T11:00:00Z",
                    "end": "2026-11-21T10:00:00Z",
                    "timezone": "UTC"
                });
            }),
        ),
        (
            "task date_time_span inverted cross offset",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!({
                    "kind": "date_time_span",
                    "start": "2026-11-21T09:00:00+08:00",
                    "end": "2026-11-21T00:30:00Z",
                    "timezone": "Asia/Shanghai"
                });
            }),
        ),
        (
            "task date_time_span fractional inverted",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!({
                    "kind": "date_time_span",
                    "start": "2026-11-21T09:00:00.5Z",
                    "end": "2026-11-21T09:00:00Z",
                    "timezone": "UTC"
                });
            }),
        ),
        (
            "task date_time_span negative offset inverted",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!({
                    "kind": "date_time_span",
                    "start": "2026-11-21T23:00:00-05:00",
                    "end": "2026-11-22T03:00:00Z",
                    "timezone": "America/New_York"
                });
            }),
        ),
        (
            "work-unit time_block inverted",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["time_blocks"][0]["when"] = json!({
                    "start": "2026-11-20T12:00:00+08:00",
                    "end": "2026-11-20T11:00:00+08:00",
                    "timezone": "Asia/Shanghai"
                });
            }),
        ),
        (
            "work-unit time_block inverted cross offset",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["time_blocks"][0]["when"] = json!({
                    "start": "2026-11-20T09:00:00+08:00",
                    "end": "2026-11-20T00:30:00Z",
                    "timezone": "Asia/Shanghai"
                });
            }),
        ),
        (
            "reminder recurring start after through",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] =
                    recurring_schedule("2026-02-01", Some("2026-01-01"));
            }),
        ),
    ];
    for (name, mutate) in invalid_cases.drain(..) {
        let mut values = records_values(&base_records);
        mutate(&mut values);
        let records = render_records(&values);
        let error = validate_with_manifest(&base_manifest, &records).unwrap_err();
        assert_eq!(error.code(), codes::INVALID_RECORD, "{name}: {error}");
    }

    let mut valid_cases: Vec<(&str, RecordMutation)> = vec![
        (
            "calendar date_span zero length",
            Box::new(move |records| {
                find_record_mut(records, calendar_id)["attributes"]["when"] = json!({
                    "kind": "date_span",
                    "start": "2026-11-25",
                    "through": "2026-11-25"
                });
            }),
        ),
        (
            "project active_period date_span zero length",
            Box::new(move |records| {
                find_record_mut(records, project_id)["attributes"]["active_period"] = json!({
                    "kind": "date_span",
                    "start": "2026-11-01",
                    "through": "2026-11-01"
                });
            }),
        ),
        (
            "task date_time_span zero length",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!({
                    "kind": "date_time_span",
                    "start": "2026-11-21T09:00:00Z",
                    "end": "2026-11-21T09:00:00Z",
                    "timezone": "UTC"
                });
            }),
        ),
        (
            "task date_time_span zero length cross offset",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!({
                    "kind": "date_time_span",
                    "start": "2026-11-21T09:00:00+08:00",
                    "end": "2026-11-21T01:00:00Z",
                    "timezone": "Asia/Shanghai"
                });
            }),
        ),
        (
            "task date_time_span start before end despite lexical order",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!({
                    "kind": "date_time_span",
                    "start": "2026-11-21T09:00:00+08:00",
                    "end": "2026-11-21T08:00:00Z",
                    "timezone": "Asia/Shanghai"
                });
            }),
        ),
        (
            "task date_time_span negative offset start before end",
            Box::new(move |records| {
                find_record_mut(records, task_id)["attributes"]["active_period"] = json!({
                    "kind": "date_time_span",
                    "start": "2026-11-21T23:00:00-05:00",
                    "end": "2026-11-22T05:00:00Z",
                    "timezone": "America/New_York"
                });
            }),
        ),
        (
            "work-unit time_block zero length",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["time_blocks"][0]["when"] = json!({
                    "start": "2026-11-20T09:00:00+08:00",
                    "end": "2026-11-20T09:00:00+08:00",
                    "timezone": "Asia/Shanghai"
                });
            }),
        ),
        (
            "work-unit time_block cross offset start before end",
            Box::new(move |records| {
                find_record_mut(records, unit_id)["attributes"]["time_blocks"][0]["when"] = json!({
                    "start": "2026-11-20T09:00:00+08:00",
                    "end": "2026-11-20T08:00:00Z",
                    "timezone": "Asia/Shanghai"
                });
            }),
        ),
        (
            "reminder recurring start equals through",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] =
                    recurring_schedule("2026-01-01", Some("2026-01-01"));
            }),
        ),
        (
            "reminder recurring start before through",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] =
                    recurring_schedule("2026-01-01", Some("2026-01-02"));
            }),
        ),
        (
            "reminder recurring open through",
            Box::new(move |records| {
                find_record_mut(records, reminder_id)["attributes"]["schedule"] =
                    recurring_schedule("2026-01-01", None);
            }),
        ),
    ];
    for (name, mutate) in valid_cases.drain(..) {
        let mut values = records_values(&base_records);
        mutate(&mut values);
        let records = render_records(&values);
        validate_with_manifest(&base_manifest, &records)
            .unwrap_or_else(|error| panic!("{name} should be accepted: {error}"));
    }

    // from_snapshot_dir must reject a digest-valid inverted span.
    let mut values = records_values(&base_records);
    find_record_mut(&mut values, task_id)["attributes"]["active_period"] = json!({
        "kind": "date_time_span",
        "start": "2026-11-21T11:00:00Z",
        "end": "2026-11-21T10:00:00Z",
        "timezone": "UTC"
    });
    let records = render_records(&values);
    let mut manifest = base_manifest.clone();
    manifest.snapshot_id = manifest.compute_snapshot_id(records.as_bytes()).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let snapshot_dir = temp.path().join("inverted-span");
    fs::create_dir(&snapshot_dir).unwrap();
    fs::write(
        snapshot_dir.join("manifest.json"),
        manifest.canonical_bytes().unwrap(),
    )
    .unwrap();
    fs::write(snapshot_dir.join("records.ndjson"), records.as_bytes()).unwrap();
    let error = read_snapshot_dir(&snapshot_dir).unwrap_err();
    assert_eq!(error.code(), codes::INVALID_RECORD, "{error}");
    let error = match ProjectionIndex::from_snapshot_dir(&snapshot_dir) {
        Ok(_) => panic!("inverted span must be rejected by from_snapshot_dir"),
        Err(error) => error,
    };
    assert_eq!(error.code(), codes::INVALID_RECORD, "{error}");
}

#[test]
fn temporal_ranges_are_validated_across_manifest_and_records() {
    let (base_manifest, base_records) = base_manifest_and_records();

    let invalid_manifest_times = [
        "2026-99-99T00:00:00Z",
        "2026-02-30T00:00:00Z",
        "2025-02-29T00:00:00Z",
        "2026-13-01T00:00:00Z",
        "2026-01-01T99:99:99Z",
        "2026-01-01T24:00:00Z",
        "2026-01-01T00:60:00Z",
        "2026-01-01T00:00:60Z",
        "2026-01-01T00:00:00+00:00",
        "2026-01-01T00:00:00+99:99",
    ];
    for observed_at in invalid_manifest_times {
        let mut manifest = base_manifest.clone();
        manifest.observed_at = observed_at.to_owned();
        let error = validate_with_manifest(&manifest, &base_records).unwrap_err();
        assert_eq!(
            error.code(),
            codes::INVALID_MANIFEST,
            "manifest observed_at {observed_at:?}: {error}"
        );
    }

    let once_value = "\"value\":\"2026-11-21T09:00:00Z\",\"timezone\":\"UTC\"";
    let record_cases: Vec<(&str, String, String)> = vec![
        (
            "calendar-date-span-start",
            "\"start\":\"2026-11-25\"".to_owned(),
            "\"start\":\"2026-99-99\"".to_owned(),
        ),
        (
            "calendar-date-span-through",
            "\"through\":\"2026-11-27\"".to_owned(),
            "\"through\":\"2025-02-29\"".to_owned(),
        ),
        (
            "project-active-period-through",
            "\"through\":\"2026-12-31\"".to_owned(),
            "\"through\":\"2026-02-30\"".to_owned(),
        ),
        (
            "project-deadline-date",
            r#"{"kind":"date","value":"2026-12-31"}"#.to_owned(),
            r#"{"kind":"date","value":"2025-02-29"}"#.to_owned(),
        ),
        (
            "task-active-period-hour",
            "\"start\":\"2026-11-21T09:00:00Z\"".to_owned(),
            "\"start\":\"2026-11-21T99:99:99Z\"".to_owned(),
        ),
        (
            "task-deadline-minute",
            "\"value\":\"2026-11-21T18:00:00Z\"".to_owned(),
            "\"value\":\"2026-11-21T18:60:00Z\"".to_owned(),
        ),
        (
            "task-deadline-hour",
            "\"value\":\"2026-11-21T18:00:00Z\"".to_owned(),
            "\"value\":\"2026-11-21T24:00:00Z\"".to_owned(),
        ),
        (
            "work-unit-deadline-date",
            r#"{"kind":"date","value":"2026-11-25"}"#.to_owned(),
            r#"{"kind":"date","value":"2026-02-30"}"#.to_owned(),
        ),
        (
            "work-unit-time-block-hour",
            "\"end\":\"2026-11-20T11:00:00+08:00\"".to_owned(),
            "\"end\":\"2026-11-20T24:00:00+08:00\"".to_owned(),
        ),
        (
            "work-unit-time-block-offset-hour",
            "\"start\":\"2026-11-20T09:00:00+08:00\"".to_owned(),
            "\"start\":\"2026-11-20T09:00:00-25:00\"".to_owned(),
        ),
        (
            "work-unit-time-block-offset-minutes",
            "\"start\":\"2026-11-20T09:00:00+08:00\"".to_owned(),
            "\"start\":\"2026-11-20T09:00:00+12:60\"".to_owned(),
        ),
        (
            "reminder-once-minute",
            once_value.to_owned(),
            "\"value\":\"2026-11-21T09:60:00Z\",\"timezone\":\"UTC\"".to_owned(),
        ),
        (
            "reminder-once-second",
            once_value.to_owned(),
            "\"value\":\"2026-11-21T09:00:60Z\",\"timezone\":\"UTC\"".to_owned(),
        ),
        (
            "reminder-once-offset-overflow",
            once_value.to_owned(),
            "\"value\":\"2026-11-21T09:00:00+99:99\",\"timezone\":\"UTC\"".to_owned(),
        ),
        (
            "reminder-once-offset-negative",
            once_value.to_owned(),
            "\"value\":\"2026-11-21T09:00:00-25:00\",\"timezone\":\"UTC\"".to_owned(),
        ),
        (
            "reminder-once-offset-24",
            once_value.to_owned(),
            "\"value\":\"2026-11-21T09:00:00+24:00\",\"timezone\":\"UTC\"".to_owned(),
        ),
        (
            "reminder-once-offset-minutes",
            once_value.to_owned(),
            "\"value\":\"2026-11-21T09:00:00+12:60\",\"timezone\":\"UTC\"".to_owned(),
        ),
        (
            "inbox-captured-at-date",
            "\"captured_at\":\"2026-11-20T01:02:03Z\"".to_owned(),
            "\"captured_at\":\"2025-02-29T01:02:03Z\"".to_owned(),
        ),
        (
            "inbox-captured-at-second",
            "\"captured_at\":\"2026-11-20T01:02:03Z\"".to_owned(),
            "\"captured_at\":\"2026-11-20T01:02:60Z\"".to_owned(),
        ),
        (
            "inbox-captured-at-offset",
            "\"captured_at\":\"2026-11-20T01:02:03Z\"".to_owned(),
            "\"captured_at\":\"2026-11-20T01:02:03+24:00\"".to_owned(),
        ),
    ];
    for (name, from, to) in record_cases {
        let records = base_records.replacen(&from, &to, 1);
        assert_ne!(records, base_records, "mutation for {name} did not match");
        let error = validate_with_manifest(&base_manifest, &records).unwrap_err();
        assert_eq!(error.code(), codes::INVALID_RECORD, "{name}: {error}");
    }

    let once_schedule = r#"{"kind":"once","at":{"value":"2026-11-21T09:00:00Z","timezone":"UTC"}}"#;
    let recurring = |start: &str, through: &str, time: &str| {
        format!(
            r#"{{"kind":"recurring","rule":{{"start":"{start}","through":{through},"time":"{time}","timezone":"UTC","frequency":"weekly","interval":1,"dst":{{"gap":"skip","fold":"earlier"}}}}}}"#
        )
    };
    let recurring_cases = [
        (
            "reminder-recurring-start",
            recurring("2026-02-30", "null", "09:00:00"),
        ),
        (
            "reminder-recurring-through",
            recurring("2026-01-01", "\"2025-02-29\"", "09:00:00"),
        ),
        (
            "reminder-recurring-hour",
            recurring("2026-01-01", "null", "24:00:00"),
        ),
        (
            "reminder-recurring-minute",
            recurring("2026-01-01", "null", "09:60:00"),
        ),
        (
            "reminder-recurring-second",
            recurring("2026-01-01", "null", "09:00:60"),
        ),
    ];
    for (name, schedule) in recurring_cases {
        let records = base_records.replacen(once_schedule, &schedule, 1);
        assert_ne!(records, base_records, "mutation for {name} did not match");
        let error = validate_with_manifest(&base_manifest, &records).unwrap_err();
        assert_eq!(error.code(), codes::INVALID_RECORD, "{name}: {error}");
    }
    let valid_recurring = recurring("2024-02-29", "\"2024-02-29\"", "23:59:59");
    let records = base_records.replacen(once_schedule, &valid_recurring, 1);
    validate_with_manifest(&base_manifest, &records).unwrap();

    let mut leap_manifest = base_manifest.clone();
    leap_manifest.observed_at = "2024-02-29T23:59:59.123Z".to_owned();
    let leap_records = base_records
        .replacen("\"start\":\"2026-11-25\"", "\"start\":\"2024-02-29\"", 1)
        .replacen(
            "\"through\":\"2026-11-27\"",
            "\"through\":\"2024-02-29\"",
            1,
        )
        .replacen("\"start\":\"2026-11-01\"", "\"start\":\"2024-02-29\"", 1)
        .replacen(
            "\"through\":\"2026-12-31\"",
            "\"through\":\"2024-02-29\"",
            1,
        )
        .replacen(
            r#"{"kind":"date","value":"2026-12-31"}"#,
            r#"{"kind":"date","value":"2024-02-29"}"#,
            1,
        )
        .replacen(
            "\"start\":\"2026-11-21T09:00:00Z\"",
            "\"start\":\"2024-02-29T23:59:59Z\"",
            1,
        )
        .replacen(
            "\"end\":\"2026-11-21T10:00:00Z\"",
            "\"end\":\"2024-02-29T23:59:59Z\"",
            1,
        )
        .replacen(
            "\"value\":\"2026-11-21T18:00:00Z\"",
            "\"value\":\"2024-02-29T23:59:59Z\"",
            1,
        )
        .replacen(
            r#"{"kind":"date","value":"2026-11-25"}"#,
            r#"{"kind":"date","value":"2024-02-29"}"#,
            1,
        )
        .replacen(
            "\"start\":\"2026-11-20T09:00:00+08:00\"",
            "\"start\":\"2024-02-29T23:59:59+23:59\"",
            1,
        )
        .replacen(
            "\"end\":\"2026-11-20T11:00:00+08:00\"",
            "\"end\":\"2024-02-29T23:59:59+23:59\"",
            1,
        )
        .replacen(
            once_value,
            "\"value\":\"2024-02-29T23:59:59.999-23:59\",\"timezone\":\"UTC\"",
            1,
        )
        .replacen(
            "\"captured_at\":\"2026-11-20T01:02:03Z\"",
            "\"captured_at\":\"2024-02-29T23:59:59.999+23:59\"",
            1,
        );
    assert_ne!(leap_records, base_records);
    for needle in [
        "\"start\":\"2024-02-29\"",
        "\"through\":\"2024-02-29\"",
        r#"{"kind":"date","value":"2024-02-29"}"#,
        "\"value\":\"2024-02-29T23:59:59.999-23:59\"",
        "\"start\":\"2024-02-29T23:59:59+23:59\"",
        "\"captured_at\":\"2024-02-29T23:59:59.999+23:59\"",
    ] {
        assert!(
            leap_records.contains(needle),
            "valid leap mutation missing {needle}"
        );
    }
    let snapshot = validate_with_manifest(&leap_manifest, &leap_records).unwrap();
    assert_eq!(snapshot.manifest.observed_at, "2024-02-29T23:59:59.123Z");
}
