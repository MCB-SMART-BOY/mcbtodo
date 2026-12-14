use std::{
    fs,
    path::{Path, PathBuf},
};

use mcbtodo_meros_adapter::snapshot::{
    Manifest, Snapshot, read_snapshot_dir, validate_snapshot_bytes,
};
use mcbtodo_meros_adapter::{AdapterError, ProjectionIndex, codes};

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
