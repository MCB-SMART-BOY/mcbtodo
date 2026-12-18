//! A migration preview measures semantic coverage of one quiescent v1 snapshot.
use std::{fs, path::Path};

use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_domain::{INBOX_TASK_NAMESPACE, Id, WorkItem, WorkUnitCompleted, WorkUnitStatus};
use mcbtodo_storage_sqlite::completion_journal::CompletionJournal;
use mcbtodo_vault::{TriageInboxEntry, Vault, VaultStore, WriteError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::{TempDir, tempdir};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures");
const PROJECT: &str = "10000000-0000-4000-8000-000000000001";
const TASK: &str = "20000000-0000-4000-8000-000000000001";
const SPEC: &str = "30000000-0000-4000-8000-000000000001";
const MAPPING: &str = "30000000-0000-4000-8000-000000000002";
const TRANSLATION: &str = "30000000-0000-4000-8000-000000000003";
const TEMPLATE: &str = "02051d37-d7d9-4331-88f5-ce38a1a36f05";
const TASK_PATH: &str = "projects/demo/tasks/memory.md";
const UNIT_PATH: &str = "projects/demo/units/mapping.md";
const SPEC_PATH: &str = "projects/demo/units/read-spec.md";

fn demo() -> Result<TempDir> {
    let dir = tempdir()?;
    let project = dir.path().join("projects/demo");
    fs::create_dir_all(project.join("tasks"))?;
    fs::create_dir(project.join("units"))?;
    for name in [
        "project.md",
        "tasks/memory.md",
        "units/read-spec.md",
        "units/mapping.md",
    ] {
        fs::copy(
            Path::new(FIXTURES)
                .join("vault/projects/rust-os")
                .join(name),
            project.join(name),
        )?;
    }
    Ok(dir)
}

fn preview(root: &Path) -> Result<Value> {
    let report = Vault::preview_work_item_migration(root, UTC)?;
    Ok(serde_json::to_value(report)?)
}

fn rehearse(root: &Path) -> Result<Value> {
    let report = Vault::rehearse_work_item_migration(root, UTC, None)?;
    Ok(serde_json::to_value(report)?)
}

fn row<'a>(report: &'a Value, id: &str) -> &'a Value {
    report["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap()
}

fn has_reference(row: &Value, relation: &str, id: &str) -> bool {
    row["references"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["relation"] == relation && r["id"] == id)
}

#[test]
fn maps_the_validated_batch_preserving_bytes_relations_and_order() -> Result<()> {
    let dir = demo()?;
    let root = dir.path();
    let path = root.join(UNIT_PATH);
    let unit = fs::read_to_string(&path)?
        .replace("timezone: Asia/Shanghai", "timezone: Asia/Shanghai\n  - when: {start: '2026-11-19T15:00:00Z', end: '2026-11-19T17:00:00Z', timezone: UTC}\n    availability: free")
        .replace('\n', "\r\n");
    fs::write(&path, &unit)?;
    let task = fs::read_to_string(root.join(TASK_PATH))?
        .replace("priority: high", "priority: high\ntags: [b, a]\nactive_period: {kind: date_span, start: '2026-11-20', through: '2026-11-26'}");
    fs::write(root.join(TASK_PATH), task)?;
    let report = preview(root)?;
    assert_eq!(report, preview(root)?);
    assert_eq!(report["schema"], "mcbtodo.work-item-migration-preview/v2");
    assert_eq!(report["vault_id"], Value::Null);
    assert_eq!(report["blocked"], false);
    assert_eq!(
        report["summary"],
        json!({"tasks": 1, "work_units": 2, "total": 3, "previewable": 3, "blocked": 0})
    );
    let rows = report["items"].as_array().unwrap();
    assert_eq!(
        rows.iter().map(|r| &r["id"]).collect::<Vec<_>>(),
        [TASK, SPEC, MAPPING]
    );
    for item in rows {
        assert_eq!(item["disposition"], "previewable");
        let fields: WorkItem = serde_json::from_value(item["proposed"]["fields"].clone())?;
        assert_eq!(item["id"], fields.id.to_string());
        assert_eq!(item["proposed"]["schema"], "mcbtodo.work-item/v2");
        assert!(has_reference(item, "project", PROJECT));
    }
    let task = row(&report, TASK);
    assert_eq!(task["source"]["schema"], "mcbtodo.task/v1");
    assert_eq!(
        task["proposed"]["fields"]["active_period"]["through"],
        "2026-11-26"
    );
    assert_eq!(task["proposed"]["fields"]["tags"], json!(["b", "a"]));
    assert!(has_reference(task, "child", SPEC));
    assert!(has_reference(task, "child", MAPPING));
    let mapping = row(&report, MAPPING);
    assert_eq!(mapping["source"]["schema"], "mcbtodo.work-unit/v1");
    assert_eq!(mapping["source"]["path"], UNIT_PATH);
    assert_eq!(
        mapping["source"]["revision"],
        hex::encode(Sha256::digest(unit.as_bytes()))
    );
    assert!(has_reference(mapping, "parent", TASK));
    assert!(has_reference(mapping, "prerequisite", SPEC));
    assert!(has_reference(row(&report, SPEC), "dependent", MAPPING));
    let proposed = &mapping["proposed"];
    assert_eq!(proposed["title"], "实现 Sv39 页表映射");
    assert_eq!(proposed["path"], format!("work-items/{MAPPING}.md"));
    assert_eq!(
        proposed["markdown"],
        unit.split_once("\r\n---\r\n").unwrap().1
    );
    let fields = &proposed["fields"];
    assert_eq!(fields["project_id"], PROJECT);
    assert_eq!(fields["parent_id"], TASK);
    assert_eq!(fields["status"], "in_progress");
    assert_eq!(fields["priority"], "high");
    assert_eq!(fields["estimated_minutes"], 120);
    assert_eq!(fields["depends_on"], json!([SPEC]));
    assert_eq!(
        fields["deadline"],
        json!({"kind": "date", "value": "2026-11-25"})
    );
    assert_eq!(
        fields["time_blocks"][0]["when"]["timezone"],
        "Asia/Shanghai"
    );
    assert_eq!(fields["time_blocks"][1]["availability"], "free");
    assert!(fields.get("planned_time").is_none());
    assert_eq!(proposed["readiness"]["kind"], "ready");
    assert_eq!(
        row(&report, SPEC)["proposed"]["readiness"]["kind"],
        "not_applicable"
    );
    assert_eq!(fs::read_to_string(path)?, unit);
    let rehearsal = rehearse(root)?;
    assert_eq!(rehearsal["preview"], report);
    assert_eq!(rehearsal["verified"]["temporary_identity"], true);
    assert_eq!(rehearsal["verified"]["work_items"], 3);
    assert_eq!(rehearsal["verified"]["completions"], 0);
    assert_eq!(rehearsal["rolled_back"], true);
    assert_eq!(
        fs::read_dir(root)?.count(),
        1,
        "only projects/ should exist"
    );
    Ok(())
}

#[test]
fn preserves_recurrence_without_duplicating_occurrence_deadlines() -> Result<()> {
    let root = Path::new(FIXTURES).join("vault");
    let report = preview(&root)?;
    assert_eq!(
        report["summary"],
        json!({"tasks": 4, "work_units": 3, "total": 7, "previewable": 7, "blocked": 0})
    );
    assert_eq!(report["blocked"], false);
    let template = row(&report, TEMPLATE);
    let recurrence = &template["proposed"]["fields"]["recurrence"];
    assert_eq!(recurrence["frequency"], "weekly");
    assert_eq!(recurrence["through"], "2026-11-28");
    assert_eq!(recurrence["dst"], json!({"gap":"skip","fold":"earlier"}));
    let occurrence = "c737d9df-a15d-5428-848c-af8d3f810dde";
    assert!(has_reference(template, "recurrence_occurrence", occurrence));
    assert_eq!(
        row(&report, occurrence)["proposed"]["fields"]["occurrence"],
        json!({"date":"2026-11-28", "template_id":TEMPLATE})
    );
    assert!(has_reference(
        row(&report, occurrence),
        "recurrence_template",
        TEMPLATE
    ));
    let translation = row(&report, TRANSLATION);
    assert_eq!(
        translation["proposed"]["readiness"],
        json!({"kind":"blocked", "prerequisite_ids":[MAPPING]})
    );
    assert_eq!(translation["disposition"], "previewable");
    let rehearsal = rehearse(&root)?;
    assert_eq!(rehearsal["verified"]["templates"], 1);
    assert_eq!(rehearsal["verified"]["occurrences"], 2);
    assert_eq!(rehearsal["verified"]["dependencies"], 2);
    assert_eq!(rehearsal["workspace_audit"], Value::Null);
    assert_eq!(rehearsal["switched"], true);
    assert_eq!(rehearsal["rolled_back"], true);
    Ok(())
}

#[test]
fn workflow_evidence_reminder_and_inbox_keep_their_original_targets() -> Result<()> {
    let fixtures = Path::new(FIXTURES).join("projection-vault");
    let report = preview(&fixtures)?;
    assert_eq!(report["vault_id"], "11111111-1111-4111-8111-111111111111");
    let unit = row(&report, MAPPING);
    let fields = &unit["proposed"]["fields"];
    assert_eq!(fields["workflow_revision"], "0123456789abcdef".repeat(4));
    assert_eq!(
        fields["evidence"],
        json!([{"run_id":"70000000-0000-4000-8000-000000000001", "step_index":1}])
    );
    let reminder = "50000000-0000-4000-8000-000000000001";
    assert!(has_reference(unit, "reminder", reminder));
    assert_eq!(unit["issues"], json!([]));
    let verified = &rehearse(&fixtures)?["verified"];
    assert_eq!(verified["temporary_identity"], false);
    assert_eq!(verified["vault_id"], report["vault_id"]);
    assert_eq!(verified["reminders"], 1);
    assert_eq!(verified["workflow_bindings"], 1);
    assert_eq!(verified["evidence"], 1);
    assert_eq!(verified["inbox_entries"], 1);
    assert_eq!(verified["inbox_targets"], 0);
    assert!(
        !report["workspace_checks_required"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let dir = demo()?;
    let root = dir.path();
    let inbox = "60000000-0000-4000-8000-000000000001";
    let task = Id::new_v5(&INBOX_TASK_NAMESPACE, inbox.parse::<Id>()?.as_bytes()).to_string();
    fs::create_dir(root.join("inbox"))?;
    fs::copy(
        fixtures.join("inbox/capture.md"),
        root.join("inbox/capture.md"),
    )?;
    fs::write(
        root.join("projects/demo/tasks/captured.md"),
        fs::read_to_string(root.join(TASK_PATH))?.replace(TASK, &task),
    )?;
    let report = preview(root)?;
    assert!(has_reference(row(&report, &task), "inbox_capture", inbox));
    assert_eq!(row(&report, &task)["disposition"], "previewable");
    assert_eq!(rehearse(root)?["verified"]["inbox_targets"], 1);
    fs::remove_file(root.join("projects/demo/tasks/captured.md"))?;
    fs::write(
        root.join(UNIT_PATH),
        fs::read_to_string(root.join(UNIT_PATH))?.replace(MAPPING, &task),
    )?;
    let report = rehearse(root)?;
    assert_eq!(
        report["preview"]["blockers"][0]["code"],
        "inbox_identity_conflict"
    );
    assert_eq!(report["switched"], false);
    Ok(())
}

#[test]
fn interrupted_inbox_triage_requires_the_same_exact_task_as_a_v1_retry() -> Result<()> {
    let dir = demo()?;
    let root = dir.path();
    let capture = root.join("inbox/capture.md");
    let unassigned =
        fs::read_to_string(Path::new(FIXTURES).join("projection-vault/inbox/capture.md"))?
            .replace(&format!("project_id: {PROJECT}\n"), "");
    fs::create_dir(root.join("inbox"))?;
    fs::write(&capture, &unassigned)?;
    let vault = Vault::load(root, UTC)?;
    let entry = &vault.inbox_entries().next().unwrap().data;
    let task = entry.task_id().to_string();
    let store = VaultStore::new(root, UTC);
    let request = || TriageInboxEntry {
        id: entry.id,
        project_id: PROJECT.parse().unwrap(),
        expected_revision: vault.revision(entry.id).unwrap().clone(),
    };
    store.triage_inbox_entry(request())?;
    let assigned = fs::read(&capture)?;
    let path = root.join(format!("projects/demo/tasks/{task}.md"));
    let generated = fs::read_to_string(&path)?;

    // Crash after publishing the Task but before recording the assignment.
    fs::write(&capture, unassigned)?;
    assert_eq!(rehearse(root)?["verified"]["inbox_targets"], 1);
    fs::write(&path, format!("{generated}\n"))?;
    assert!(matches!(
        store.triage_inbox_entry(request()),
        Err(WriteError::DestinationExists { .. })
    ));
    let result = rehearse(root)?;
    assert_eq!(result["switched"], false);
    assert_eq!(
        result["preview"]["blockers"],
        json!([{"code":"inbox_identity_conflict", "inbox_id":entry.id, "work_item_id":task}])
    );
    assert!(!has_reference(
        row(&result["preview"], &task),
        "inbox_capture",
        &entry.id.to_string()
    ));

    // Once assigned, the Task can legitimately acquire independent edits.
    fs::write(&capture, assigned)?;
    fs::write(&path, format!("{generated}\nFurther notes.\n"))?;
    assert_eq!(rehearse(root)?["verified"]["inbox_targets"], 1);
    Ok(())
}

#[test]
fn unknown_fields_zero_estimates_and_invalid_graphs_cannot_be_silently_migrated() -> Result<()> {
    let dir = demo()?;
    let root = dir.path();
    let path = root.join(UNIT_PATH);
    let source = fs::read_to_string(&path)?
        .replace(
            "estimated_minutes: 120",
            "estimated_minutes: 0\nmanual/link~: keep",
        )
        .replace(
            "timezone: Asia/Shanghai",
            "timezone: Asia/Shanghai\n      label: keep",
        );
    fs::write(path, &source)?;
    let report = preview(root)?;
    assert_eq!(report["blocked"], true);
    let issues = row(&report, MAPPING)["issues"].as_array().unwrap();
    assert!(issues.contains(&json!({"code":"unsupported_estimate", "minutes":0})));
    assert_eq!(rehearse(root)?["switched"], false);
    for pointer in ["/manual~1link~0", "/time_blocks/0/when/label"] {
        assert!(issues.contains(&json!({"code":"unknown_field", "pointer":pointer})));
    }
    fs::remove_file(root.join(SPEC_PATH))?;
    assert!(preview(root).is_err(), "missing direct prerequisite");
    Ok(())
}

#[test]
fn migration_reserves_the_exact_work_items_directory_spelling_only_at_root() -> Result<()> {
    let dir = demo()?;
    let root = dir.path();
    fs::create_dir_all(root.join("notes/WORK-ITEMS"))?;
    assert_eq!(preview(root)?["blocked"], false);
    for (name, directory) in [("WORK-ITEMS", false), ("Work-Items", true)] {
        let path = root.join(name);
        if directory {
            fs::create_dir(&path)?;
        } else {
            fs::write(&path, "keep")?;
        }
        Vault::load(root, UTC)?;
        assert!(Vault::coverage(root, UTC)?.complete);
        let report = preview(root)?;
        assert_eq!(report["blocked"], true);
        assert_eq!(
            report["blockers"],
            json!([{"code":"unsupported_work_item_layout", "paths":[name]}])
        );
        assert_eq!(rehearse(root)?["switched"], false);
        if directory {
            fs::remove_dir(path)?;
        } else {
            assert_eq!(fs::read_to_string(&path)?, "keep");
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

#[test]
fn occupied_or_hidden_targets_block_the_entire_preview_even_without_legacy_rows() -> Result<()> {
    let dir = demo()?;
    let root = dir.path();
    fs::create_dir(root.join("work-items"))?;
    fs::write(root.join("work-items/notes.txt"), "notes")?;
    assert_eq!(preview(root)?["blocked"], false);
    let path = format!("work-items/{MAPPING}.MD");
    fs::write(root.join(&path), "occupied")?;
    let directory = format!("work-items/{TASK}.md");
    fs::create_dir(root.join(&directory))?;
    fs::write(root.join("work-items/.draft.md"), "hidden")?;
    let report = preview(root)?;
    assert_eq!(report["blocked"], true);
    assert_eq!(report["summary"]["previewable"], 0);
    let blocked = rehearse(root)?;
    assert_eq!(blocked["verified"], Value::Null);
    assert_eq!(blocked["switched"], false);
    assert_eq!(
        report["blockers"],
        json!([{"code":"unsupported_work_item_layout", "paths":["work-items/.draft.md", directory, path]}])
    );
    assert_eq!(
        row(&report, TASK)["issues"],
        json!([{"code":"target_path_occupied", "path":directory}])
    );
    assert_eq!(
        row(&report, MAPPING)["issues"],
        json!([{"code":"target_path_occupied", "path":path}])
    );
    assert_eq!(fs::read_to_string(root.join(path))?, "occupied");
    let empty = tempdir()?;
    fs::create_dir(empty.path().join("work-items"))?;
    fs::write(empty.path().join("work-items/only.md"), "occupied")?;
    let report = preview(empty.path())?;
    assert_eq!(report["summary"]["total"], 0);
    assert_eq!(report["blocked"], true);
    // A misplaced source is not an exception for occupied migration targets.
    fs::copy(root.join(TASK_PATH), root.join(directory).join("stray.md"))?;
    assert!(preview(root).is_err());
    Ok(())
}

#[test]
fn preserves_the_original_journal_and_reports_prepared_committed_and_orphaned_facts() -> Result<()>
{
    let dir = demo()?;
    let root = dir.path();
    let event = WorkUnitCompleted {
        event_id: Id::new_v4(),
        work_unit_id: MAPPING.parse()?,
        project_id: PROJECT.parse()?,
        parent_task_id: TASK.parse()?,
        occurred_at: "2026-11-20T15:34:22Z".parse()?,
        previous_status: WorkUnitStatus::InProgress,
        evidence: vec![],
    };
    let origin = Id::new_v4();
    let before = hex::encode(Sha256::digest(fs::read(root.join(UNIT_PATH))?));
    let after = "b".repeat(64);
    let db = root.join(".mcbtodo-events.sqlite3");
    CompletionJournal::open(root, true)?.unwrap().prepare(
        &event,
        &before,
        &after,
        Some(origin),
        true,
    )?;
    let bytes = fs::read(&db)?;
    let report = preview(root)?;
    assert_eq!(fs::read(&db)?, bytes);
    assert_eq!(
        report["completion_journal"],
        json!([{
            "sequence":1, "observed_revision":before, "resulting_revision":after,
            "origin_device_id":origin, "pending":true, "trigger_workflows":true, "event":event
        }])
    );
    assert_eq!(
        report["blockers"],
        json!([{"code":"pending_completion_in_vault","event_id":event.event_id}])
    );
    assert_eq!(report["summary"]["previewable"], 0);
    let pending = rehearse(root)?;
    assert_eq!(pending["switched"], false);
    assert_eq!(pending["preview"]["completion_targets"], json!([]));
    CompletionJournal::open(root, false)?.unwrap().commit()?;
    let bytes = fs::read(&db)?;
    let report = preview(root)?;
    assert_eq!(fs::read(&db)?, bytes);
    assert_eq!(report["completion_journal"][0]["pending"], false);
    assert_eq!(report["summary"]["blocked"], 0);
    assert_eq!(report["blocked"], false);
    assert_eq!(
        report["completion_targets"],
        json!([{
            "event_id": event.event_id, "work_item_id": MAPPING, "project_id": PROJECT, "parent_id": TASK,
            "previous_status": "in_progress", "occurred_at": event.occurred_at, "evidence": []
        }])
    );
    for _ in 0..2 {
        let rehearsal = rehearse(root)?;
        assert_eq!(rehearsal["preview"], report);
        assert_eq!(rehearsal["verified"]["completions"], 1);
        assert_eq!(rehearsal["verified"]["workflow_eligible_completions"], 1);
        assert_eq!(rehearsal["rolled_back"], true);
        assert_eq!(fs::read(&db)?, bytes);
    }
    fs::remove_file(root.join(UNIT_PATH))?;
    let report = preview(root)?;
    assert_eq!(
        report["blockers"],
        json!([{"code":"unresolved_completion","event_id":event.event_id}])
    );
    assert_eq!(report["summary"]["previewable"], 0);
    assert_eq!(rehearse(root)?["switched"], false);
    assert_eq!(fs::read(&db)?, bytes);
    Ok(())
}

#[test]
fn renamed_and_reparented_units_keep_event_time_references_and_delivery_flags() -> Result<()> {
    let dir = demo()?;
    let root = dir.path();
    let event = WorkUnitCompleted {
        event_id: Id::new_v4(),
        work_unit_id: MAPPING.parse()?,
        project_id: PROJECT.parse()?,
        parent_task_id: TASK.parse()?,
        occurred_at: "2026-11-20T15:34:22Z".parse()?,
        previous_status: WorkUnitStatus::WaitingReview,
        evidence: vec![mcbtodo_domain::EvidenceRef {
            run_id: Id::new_v4(),
            step_index: 3,
        }],
    };
    let next_parent = Id::new_v4().to_string();
    fs::write(
        root.join("projects/demo/tasks/other.md"),
        fs::read_to_string(root.join(TASK_PATH))?.replace(TASK, &next_parent),
    )?;
    fs::write(
        root.join("projects/demo/units/moved.md"),
        fs::read_to_string(root.join(UNIT_PATH))?.replace(TASK, &next_parent),
    )?;
    fs::remove_file(root.join(UNIT_PATH))?;
    fs::create_dir(root.join("attachments"))?;
    fs::write(root.join("attachments/manual.bin"), [0xff, 0x00, 0xfe])?;
    let journal = CompletionJournal::open(root, true)?.unwrap();
    journal.prepare(&event, &"a".repeat(64), &"b".repeat(64), None, false)?;
    journal.commit()?;
    let newer = WorkUnitCompleted {
        event_id: Id::new_v4(),
        parent_task_id: next_parent.parse()?,
        ..event.clone()
    };
    journal.prepare(
        &newer,
        &"c".repeat(64),
        &"d".repeat(64),
        Some(Id::new_v4()),
        true,
    )?;
    journal.commit()?;
    drop(journal);
    let report = rehearse(root)?;
    assert_eq!(report["verified"]["completions"], 2);
    assert_eq!(report["verified"]["workflow_eligible_completions"], 1);
    let preview = &report["preview"];
    assert_eq!(preview["completion_targets"][0]["parent_id"], TASK);
    assert_eq!(preview["completion_targets"][1]["parent_id"], next_parent);
    assert_eq!(
        preview["completion_targets"][0]["evidence"],
        json!(event.evidence)
    );
    assert_eq!(preview["completion_journal"][0]["event"], json!(event));
    assert_eq!(preview["completion_journal"][1]["event"], json!(newer));
    assert_eq!(preview["completion_journal"][0]["trigger_workflows"], false);
    assert_eq!(preview["completion_journal"][1]["sequence"], 2);
    assert_eq!(
        row(preview, MAPPING)["proposed"]["fields"]["parent_id"],
        next_parent
    );
    assert_eq!(
        fs::read(root.join("attachments/manual.bin"))?,
        [0xff, 0x00, 0xfe]
    );
    Ok(())
}

#[test]
fn rejects_an_older_journal_and_sidecars_without_changing_the_source() -> Result<()> {
    let dir = demo()?;
    let root = dir.path();
    let db = root.join(".mcbtodo-events.sqlite3");
    rusqlite::Connection::open(&db)?.execute_batch(
        "PRAGMA application_id = 0x4d434245;
         PRAGMA user_version = 1;
         CREATE TABLE work_unit_completions (
            sequence INTEGER PRIMARY KEY, event TEXT NOT NULL, before_digest TEXT NOT NULL,
            after_digest TEXT NOT NULL, pending INTEGER NOT NULL
         ) STRICT;",
    )?;
    let bytes = fs::read(&db)?;
    assert!(preview(root).is_err());
    assert!(rehearse(root).is_err());
    assert_eq!(fs::read(&db)?, bytes);
    assert_eq!(
        fs::read_dir(root)?.count(),
        2,
        "no journal sidecars or lock"
    );
    fs::remove_file(&db)?;
    drop(CompletionJournal::open(root, true)?);
    let bytes = fs::read(&db)?;
    preview(root)?;
    for suffix in ["wal", "shm"] {
        let sidecar = root.join(format!(".mcbtodo-events.sqlite3-{suffix}"));
        fs::write(&sidecar, "untouched")?;
        assert!(preview(root).is_err());
        assert_eq!(fs::read_to_string(&sidecar)?, "untouched");
        assert_eq!(fs::read(&db)?, bytes);
        fs::remove_file(sidecar)?;
    }
    Ok(())
}
