use std::{fs, time::Duration};

use anyhow::{Context, Result};
use chrono::Utc;
use mcbtodo_domain::{EvidenceRef, Id, WorkUnit, WorkUnitCompleted, WorkUnitStatus};
use mcbtodo_ports::{
    focus::{FocusCheckpoint, FocusSessionStore, TimerState},
    notifications::{DueReminder, NotificationStore},
    workflow::{
        CompletionDeliveryStore, WorkflowArtifact, WorkflowProgressStore, WorkflowRunCatalog,
        WorkflowScheduleStore,
    },
};
use mcbtodo_workflow::{
    NodeOutcome, Progress, RevisionStore, WorkflowDraft, advance,
    schedule::{Missed, Overlap, ScheduleSummary, Trigger},
};
use rusqlite::Connection;

use super::{CompletionSnapshotEntry, audit};
use crate::{completion_journal::CompletionEventRecord, focus::FocusStore, run_store::RunStore};

const PROJECT: Id = Id::from_u128(0x10000000000040008000000000000001);
const TASK: Id = Id::from_u128(2);
const UNIT: Id = Id::from_u128(3);
const RUN: Id = Id::from_u128(4);
const REMINDER: Id = Id::from_u128(5);
const SCHEDULE: Id = Id::from_u128(6);
const GRAPH: &str = r#"schema: mcbtodo.workflow/v1
id: sample
name: Sample
entry: create
nodes:
  create: {kind: action, action: task.create}
literals:
  - {to: {node: create, port: project_id}, value: "10000000-0000-4000-8000-000000000001"}
  - {to: {node: create, port: title}, value: "Created"}
"#;

#[test]
fn cross_store_links_and_delivery_state_survive_without_recovery_or_replay() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let state = scratch.path();
    let focus = state.join("focus.sqlite3");
    let workflow = state.join("workflow.sqlite3");
    let (store, _) = FocusStore::open(&focus)?;
    store.save(&FocusCheckpoint {
        id: Id::new_v4(),
        work_unit_id: Some(UNIT),
        state: TimerState::Running,
        started_at: Utc::now(),
        stopped_at: None,
        elapsed: Duration::from_secs(5),
    })?;
    drop(store);
    let revision = RevisionStore::new(state)
        .publish_draft(&WorkflowDraft::new(GRAPH.into(), Default::default())?)?;
    let hash = revision.hash();
    let store = RunStore::open(&workflow)?;
    let run = store.enqueue_if_absent(RUN, hash, None)?;
    let Progress::Next { job, .. } = advance(revision.plan(), &[])? else {
        anyhow::bail!("expected task.create")
    };
    let trace = job.complete(NodeOutcome::Succeeded {
        outputs: Default::default(),
    })?;
    store.append_host_step(
        &run,
        &serde_json::to_string(&trace)?,
        Some(&WorkflowArtifact {
            bytes: serde_json::to_vec(
                &serde_json::json!({"task_id": TASK, "project_id": PROJECT}),
            )?,
            media_type: "application/json",
        }),
    )?;
    store.publish_reminders(
        &[DueReminder {
            reminder_id: REMINDER,
            target_id: Some(TASK),
            title: String::new(),
            scheduled_at: Utc::now(),
        }],
        Utc::now(),
    )?;
    store.insert_schedule(
        &ScheduleSummary {
            id: SCHEDULE,
            revision: hash.to_string(),
            trigger: Trigger::WorkUnitCompleted { work_unit_id: UNIT },
            missed: Missed::Skip,
            overlap: Overlap::Queue,
            next_at: None,
            enabled: true,
            missed_occurrences: 0,
            overlap_skipped: 0,
            cascade_skipped: 0,
        },
        Some(0),
    )?;
    let evidence = EvidenceRef {
        run_id: RUN,
        step_index: 0,
    };
    let mut unit: WorkUnit = serde_json::from_value(serde_json::json!({
        "id":UNIT, "project_id":PROJECT,"parent_task_id":TASK,"status":"completed","workflow_revision":hash,"evidence":[evidence]
    }))?;
    let event = WorkUnitCompleted {
        event_id: Id::new_v4(),
        work_unit_id: UNIT,
        project_id: PROJECT,
        parent_task_id: TASK,
        occurred_at: Utc::now(),
        previous_status: WorkUnitStatus::Todo,
        evidence: vec![evidence],
    };
    store.deliver_completion_page(&[(1, event.clone())])?;
    drop(store);
    let mut history = [CompletionSnapshotEntry {
        record: CompletionEventRecord {
            sequence: 1,
            observed_revision: "a".repeat(64),
            origin_device_id: None,
            event,
        },
        resulting_revision: "b".repeat(64),
        pending: false,
        trigger_workflows: true,
    }];
    let before = (fs::read(&focus)?, fs::read(&workflow)?);
    for _ in 0..2 {
        let report = audit(state, [&unit], [(TASK, PROJECT)], [REMINDER], &history)?;
        assert!(report.blockers.is_empty(), "{:?}", report.blockers);
        assert!(report.unverified.is_empty());
        assert_eq!(report.evidence, 2);
        assert_eq!(report.task_artifacts, 1);
        assert_eq!(report.publications, 1);
        assert_eq!(report.active_timers, 1);
        assert_eq!(report.completion_cursors[&SCHEDULE], 1);
        assert_eq!(report.receipts, 1);
        assert_eq!(report.reminders, 1);
    }
    let missing = audit(state, [], [], [], &[])?;
    for message in [
        "completion rule",
        "receipt",
        "focus session",
        "notification",
        "task.create",
    ] {
        assert!(
            missing.blockers.iter().any(|s| s.contains(message)),
            "{:?}",
            missing.blockers
        );
    }
    history[0].trigger_workflows = false;
    let muted = audit(state, [&unit], [(TASK, PROJECT)], [REMINDER], &history)?;
    assert_eq!(muted.blockers.len(), 1);
    assert!(muted.blockers[0].contains("receipt"));
    history[0].trigger_workflows = true;
    unit.evidence[0].step_index = 1;
    let missing_step = audit(state, [&unit], [(TASK, PROJECT)], [REMINDER], &history)?;
    assert_eq!(missing_step.blockers.len(), 1);
    assert!(missing_step.blockers[0].contains("evidence"));
    unit.evidence[0] = evidence;
    assert!(before == (fs::read(&focus)?, fs::read(&workflow)?));
    assert_eq!(fs::read_dir(state)?.count(), 3);

    let store = RunStore::open(&workflow)?;
    store
        .disable_schedule(SCHEDULE)?
        .context("missing schedule")?;
    drop(store);
    let disabled = audit(state, [&unit], [(TASK, PROJECT)], [REMINDER], &history)?;
    assert!(disabled.blockers.is_empty());
    assert!(disabled.completion_cursors.is_empty());
    assert_eq!(disabled.receipts, 1);

    let db = Connection::open(&workflow)?;
    db.execute("UPDATE workflow_artifacts SET data=zeroblob(1)", [])?;
    db.execute("DELETE FROM workflow_completion_receipts", [])?;
    db.execute(
        "INSERT INTO script_authorizations VALUES(?1,'create')",
        [hash],
    )?;
    drop(db);
    let corrupt = audit(state, [&unit], [(TASK, PROJECT)], [REMINDER], &history)?;
    assert!(
        corrupt
            .blockers
            .iter()
            .any(|b| b.contains("missing completion receipt"))
    );
    assert!(
        corrupt
            .blockers
            .iter()
            .any(|b| b.contains("unknown script"))
    );
    assert!(
        corrupt
            .blockers
            .iter()
            .any(|b| b.contains("artifact digest"))
    );

    // An incomplete offline export can omit the immutable workflow bundles.
    // SQLite still carries enough information to check artifact digests and
    // that step indices cover a contiguous prefix, even for unbound runs.
    fs::rename(state.join("workflows"), state.join("unavailable"))?;
    let db = Connection::open(&workflow)?;
    db.execute("UPDATE workflow_steps SET position=2", [])?;
    drop(db);
    let bytes = fs::read(&workflow)?;
    let partial = audit(state, [&unit], [(TASK, PROJECT)], [REMINDER], &history)?;
    assert_eq!(
        partial.unverified,
        [
            "workflows/revisions",
            "script_authorizations.nodes",
            "workflow_steps.plan_and_task_create_references",
        ]
    );
    for message in ["artifact digest", "inconsistent step 2"] {
        assert!(
            partial.blockers.iter().any(|b| b.contains(message)),
            "{:?}",
            partial.blockers
        );
    }
    assert_eq!(partial.task_artifacts, 0);
    assert_eq!(partial.publications, 0);
    assert_eq!(fs::read(workflow)?, bytes);
    Ok(())
}

#[test]
fn missing_snapshots_are_unverified_and_sqlite_companions_are_never_opened() -> Result<()> {
    let scratch = tempfile::tempdir()?;
    let state = scratch.path();
    let report = audit(state, [], [], [], &[])?;
    assert_eq!(
        report.unverified,
        ["focus.sqlite3", "workflow.sqlite3", "workflows/revisions"]
    );
    assert_eq!(fs::read_dir(state)?.count(), 0);
    let db = state.join("focus.sqlite3");
    drop(FocusStore::open(&db)?);
    let journal = state.join("focus.sqlite3-journal");
    fs::write(&journal, b"not safe for recovery")?;
    assert!(audit(state, [], [], [], &[]).is_err());
    assert_eq!(fs::read(&journal)?, b"not safe for recovery");
    fs::remove_file(journal)?;
    std::os::unix::fs::symlink(&db, state.join("workflow.sqlite3"))?;
    assert!(audit(state, [], [], [], &[]).is_err());
    Ok(())
}
