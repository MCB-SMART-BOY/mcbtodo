use std::{fs, path::PathBuf, sync::Barrier, thread};

use chrono_tz::UTC;
use mcbtodo_domain::{
    Availability, CalendarEvent, CalendarKind, DependencyOperation, EvidenceRef, Id, InboxEntry,
    Priority, Task, TaskStatus, TimeBlock, WorkItem, WorkItemDependencyEdit, WorkItemPlacement,
    WorkItemPlanningEdit, WorkItemStatus, WorkUnit, WorkUnitStatus, WorkflowRevisionHash,
    recurrence::Reminder,
    time::{DateSpan, DateTimeSpan, Deadline, Span},
};
use mcbtodo_vault::{
    BindWorkflow, CaptureInboxEntry, CaptureTask, CompleteWorkUnit, CreateEvent, CreateReminder,
    CreateTimeBlock, CreateWorkItem, CreateWorkUnit, MaterializeTaskOccurrences, SetDeadline,
    SetWorkUnitDependencies, TriageInboxEntry, Vault, VaultStore, WriteError,
};
use tempfile::TempDir;

const PROJECT: Id = Id::from_u128(1);
const TASK: Id = Id::from_u128(2);
const UNIT: Id = Id::from_u128(3);
const PREREQUISITE: Id = Id::from_u128(4);
const CAPTURED: Id = Id::from_u128(5);
const EVENT: Id = Id::from_u128(6);
const REMINDER: Id = Id::from_u128(7);
const INBOX: Id = Id::from_u128(8);

#[test]
fn native_work_item_field_validation_reuses_the_typed_storage_rules() {
    let fixture = Fixture::new();
    let id = Id::from_u128(100);
    let directory = fixture.root.path().join("work-items");
    fs::create_dir(&directory).unwrap();
    let path = directory.join(format!("{id}.md"));
    for fields in [
        "estimated_minutes: 0",
        "active_period: {kind: date_span, start: 2026-11-26, through: 2026-11-25}",
        "deadline: {kind: date, value: 2026-11-31}",
        "time_blocks: [{when: {start: '2026-11-25T09:00:00+08:00', end: '2026-11-25T08:00:00+08:00', timezone: Asia/Shanghai}}]",
        "time_blocks: [{when: {start: '2026-11-25T08:00:00Z', end: '2026-11-25T09:00:00Z', timezone: Asia/Shanghai}}]",
        "workflow_revision: unvalidated-revision",
        "evidence: [{run_id: invalid, step_index: 3}]",
        "evidence: [{run_id: 70000000-0000-4000-8000-000000000001, step_index: -1}]",
    ] {
        let source =
            format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\n{fields}\n---\n# Native\n");
        fs::write(&path, &source).unwrap();
        assert!(Vault::load(fixture.root.path(), UTC).is_err(), "{fields}");
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
    }
}

#[test]
fn outlines_and_queries_use_explicit_source_and_readiness() {
    use mcbtodo_domain::{OutlineItem, WorkItemOutline};
    let fixture = Fixture::new();
    let vault = fixture.snapshot();
    for query in vault.work_item_query_rows() {
        let detail = vault.work_item_row(query.id).unwrap().work_item.unwrap();
        let compact = vault.outline_entry(query.id).unwrap().work_item.unwrap();
        assert_eq!(compact.source, query.source);
        assert_eq!(compact.readiness, detail.readiness);
        assert_eq!(detail.estimated_minutes, query.estimated_minutes);
        assert_eq!(detail.deadline, query.deadline);
        assert!(compact.field_capabilities.is_none());
        assert!(detail.field_capabilities.is_some());
        let mut invalid = serde_json::to_value(compact).unwrap();
        invalid.as_object_mut().unwrap().remove("readiness");
        assert!(serde_json::from_value::<WorkItemOutline>(invalid).is_err());
    }
    let mut row: OutlineItem = serde_json::from_value(serde_json::json!({
        "id": TASK, "title": "untyped", "depth": 1, "source_path": "task.md",
        "project_id": PROJECT, "task_id": TASK, "blocked": false, "revision": "source"
    }))
    .unwrap();
    assert!(!row.is_legacy_task());
    row.depth = 2;
    assert!(!row.is_legacy_work_unit());
}

#[test]
fn work_item_status_vocabulary_and_legacy_projections_are_exact() {
    use WorkItemStatus::{Archived, Cancelled, Completed, InProgress, Todo, WaitingReview};
    let states = [
        ("todo", Todo, TaskStatus::Todo, Some(WorkUnitStatus::Todo)),
        (
            "in_progress",
            InProgress,
            TaskStatus::InProgress,
            Some(WorkUnitStatus::InProgress),
        ),
        (
            "waiting_review",
            WaitingReview,
            TaskStatus::WaitingReview,
            Some(WorkUnitStatus::WaitingReview),
        ),
        (
            "completed",
            Completed,
            TaskStatus::Completed,
            Some(WorkUnitStatus::Completed),
        ),
        (
            "cancelled",
            Cancelled,
            TaskStatus::Cancelled,
            Some(WorkUnitStatus::Cancelled),
        ),
        ("archived", Archived, TaskStatus::Archived, None),
    ];
    let fixture = Fixture::new();
    let id = Id::from_u128(100);
    let task = fixture
        .project
        .parent()
        .unwrap()
        .join("tasks/existing-task.md");
    let directory = fixture.root.path().join("work-items");
    fs::create_dir(&directory).unwrap();
    let file = directory.join("manual.md");
    let source =
        |status| format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\n{status}---\n# Native\n");
    fs::write(&file, source(String::new())).unwrap();
    assert_eq!(fixture.snapshot().work_item(id).unwrap().data.status, Todo);
    for (value, status, legacy_task, legacy_unit) in states {
        assert_eq!(status.as_str(), value);
        assert_eq!(serde_saphyr::to_string(&status).unwrap().trim(), value);
        assert_eq!(legacy_task, status);
        fs::write(&task, format!("---\nschema: mcbtodo.task/v1\nid: {TASK}\nproject_id: {PROJECT}\nstatus: {value}\n---\n# Task\n")).unwrap();
        fs::write(&file, source(format!("status: {value}\n"))).unwrap();
        if let Some(legacy_unit) = legacy_unit {
            assert_eq!(WorkItemStatus::from(legacy_unit), status);
            fixture.set_unit(UNIT, &format!("status: {value}\n"));
            assert_eq!(
                fixture
                    .snapshot()
                    .work_item_row(UNIT)
                    .unwrap()
                    .work_item
                    .unwrap()
                    .status,
                status
            );
        }
        let snapshot = fixture.snapshot();
        assert_eq!(
            snapshot
                .work_item_row(id)
                .unwrap()
                .work_item
                .unwrap()
                .status,
            status
        );
        assert_eq!(
            snapshot
                .work_item_row(TASK)
                .unwrap()
                .work_item
                .unwrap()
                .status,
            status
        );
        for (_, next, _, _) in states {
            let expected = match status {
                Todo | InProgress | WaitingReview => next != Archived,
                Completed | Cancelled => next == status || next == Todo,
                Archived => next == Archived,
            };
            assert_eq!(
                status.can_transition_to(next),
                expected,
                "{status:?} → {next:?}"
            );
        }
    }
    for invalid in [
        "done", "blocked", "ready", "Todo", "canceled", "planned", "null",
    ] {
        fs::write(&file, source(format!("status: {invalid}\n"))).unwrap();
        assert!(
            Vault::load(fixture.root.path(), UTC).is_err(),
            "accepted {invalid}"
        );
    }
}

#[test]
fn work_item_status_is_revision_checked_and_preserves_markdown_on_correction() {
    use WorkItemStatus::{Archived, Cancelled, Completed, InProgress, Todo};
    use mcbtodo_domain::WorkItemCompletionKind::{Completed as RecordedCompletion, Reopened};
    let fixture = Fixture::new();
    let id = Id::from_u128(101);
    let store = fixture.store();
    let written = store
        .create_work_item(new_item(id, Some(WorkItemPlacement::Parent(TASK))))
        .unwrap();
    let original = format!(
        "---\r\nschema: mcbtodo.work-item/v2\r\nid: {id}\r\nparent_id: {TASK}\r\nstatus: 'todo' # reviewed\r\npriority: high\r\ntags: [keep, 'exact: tag']\r\n---\r\n\r\n# 手动编辑的标题\r\n\r\n```yaml\r\nstatus: todo\r\n---\r\n```\r\n"
    );
    fs::write(&written.path, &original).unwrap();
    let observed = fixture.snapshot().revision(id).unwrap().digest();
    for status in [Todo, Completed] {
        assert!(matches!(
            store.set_work_item_status(id, &written.revision.digest(), status, false),
            Err(WriteError::StaleRevision { .. })
        ));
    }
    assert!(matches!(
        store.set_work_item_status(id, &observed, Archived, false),
        Err(WriteError::InvalidWorkItemTransition { .. })
    ));
    assert!(matches!(
        store.set_work_item_status(TASK, &observed, Completed, false),
        Err(WriteError::NativeWorkItemRequired { .. })
    ));
    assert_eq!(
        store
            .set_work_item_status(id, &observed, Todo, false)
            .unwrap()
            .revision
            .digest(),
        observed
    );
    assert_eq!(fs::read_to_string(&written.path).unwrap(), original);
    let cancelled = store
        .set_work_item_status(id, &observed, Cancelled, false)
        .unwrap();
    assert_eq!(
        store
            .set_work_item_status(id, &cancelled.revision.digest(), Todo, false)
            .unwrap()
            .revision
            .digest(),
        observed
    );
    let started = chrono::Utc::now();
    let mut current = observed.clone();
    let mut revisions = std::collections::BTreeSet::from([current.clone()]);
    for (status, kinds) in [
        (Completed, &[RecordedCompletion][..]),
        (Todo, &[RecordedCompletion, Reopened]),
        (
            Completed,
            &[RecordedCompletion, Reopened, RecordedCompletion],
        ),
    ] {
        let updated = store
            .set_work_item_status(id, &current, status, false)
            .unwrap();
        assert_eq!(updated.path, written.path);
        assert_eq!(updated.id, id);
        assert!(matches!(
            store.set_work_item_status(id, &current, status, false),
            Err(WriteError::StaleRevision { .. })
        ));
        current = updated.revision.digest();
        assert!(revisions.insert(current.clone()));
        if status == Completed {
            assert!(matches!(
                store.set_work_item_status(id, &current, InProgress, false),
                Err(WriteError::InvalidWorkItemTransition { .. })
            ));
        }
        let bytes = fs::read_to_string(&written.path).unwrap();
        assert_eq!(
            store
                .set_work_item_status(id, &current, status, false)
                .unwrap()
                .revision
                .digest(),
            current
        );
        assert_eq!(fs::read_to_string(&written.path).unwrap(), bytes);
        let snapshot = fixture.snapshot();
        let item = &snapshot.work_item(id).unwrap().data;
        assert_eq!(snapshot.revision(id).unwrap(), &updated.revision);
        assert_eq!(item.status, status);
        let history = snapshot.work_item_history(id).unwrap().unwrap();
        assert!(
            history
                .iter()
                .map(|entry| entry.kind)
                .eq(kinds.iter().copied())
        );
        assert!(
            history
                .iter()
                .all(|entry| (started..=chrono::Utc::now()).contains(&entry.recorded_at))
        );
        let unchanged: String = bytes
            .split_inclusive('\n')
            .filter(|line| !line.starts_with("# mcbtodo completion-history/v1 "))
            .collect();
        assert_eq!(
            unchanged,
            original.replacen("'todo'", &format!("'{}'", status.as_str()), 1)
        );
    }
    assert!(store.work_unit_completed_events().unwrap().is_empty());
}

#[test]
fn work_item_status_edit_handles_flow_and_block_scalars() {
    let fixture = Fixture::new();
    let id = Id::from_u128(101);
    let store = fixture.store();
    let path = store.create_work_item(new_item(id, None)).unwrap().path;
    for source in [
        format!(
            "---\n{{schema: mcbtodo.work-item/v2, id: {id}, status: \"todo\", tags: [keep]}} # comment\n---\n# Native\n"
        ),
        format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: >- # comment\n  todo\ntags: [keep]\n---\n# Native\n"
        ),
        format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: &local todo # comment\ntags: [keep]\n---\n# Native\n"
        ),
    ] {
        fs::write(&path, &source).unwrap();
        let revision = fixture.snapshot().revision(id).unwrap().digest();
        store
            .set_work_item_status(id, &revision, WorkItemStatus::InProgress, false)
            .unwrap();
        let (before, after) = source.rsplit_once("todo").unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{before}in_progress{after}")
        );
        let revision = fixture.snapshot().revision(id).unwrap().digest();
        let completed = store
            .set_work_item_status(id, &revision, WorkItemStatus::Completed, false)
            .unwrap();
        store
            .set_work_item_status(
                id,
                &completed.revision.digest(),
                WorkItemStatus::Todo,
                false,
            )
            .unwrap();
        let snapshot = fixture.snapshot();
        let item = &snapshot.work_item(id).unwrap().data;
        assert_eq!(item.status, WorkItemStatus::Todo);
        assert_eq!(snapshot.work_item_history(id).unwrap().unwrap().len(), 2);
        assert!(fs::read_to_string(&path).unwrap().ends_with("# Native\n"));
    }
}

#[test]
fn work_item_history_does_not_infer_prior_completion_and_validates_reserved_comments() {
    let fixture = Fixture::new();
    let id = Id::from_u128(101);
    let store = fixture.store();
    let path = store.create_work_item(new_item(id, None)).unwrap().path;
    let source = format!(
        "---\n# Keep this comment\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: completed\n---\n# Old item\n\n# mcbtodo completion-history/v1 ignored in the body\n"
    );
    fs::write(&path, &source).unwrap();
    let snapshot = fixture.snapshot();
    assert!(snapshot.work_item_history(TASK).unwrap().is_none());
    assert!(snapshot.work_item_history(id).unwrap().unwrap().is_empty());
    let reopened = store
        .set_work_item_status(
            id,
            &snapshot.revision(id).unwrap().digest(),
            WorkItemStatus::Todo,
            false,
        )
        .unwrap();
    let history = fixture.snapshot().work_item_history(id).unwrap().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].kind,
        mcbtodo_domain::WorkItemCompletionKind::Reopened
    );
    assert_ne!(
        reopened.revision.digest(),
        snapshot.revision(id).unwrap().digest()
    );
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .ends_with("# Old item\n\n# mcbtodo completion-history/v1 ignored in the body\n")
    );
    fs::write(
        &path,
        source.replacen("---\n", "---\n# mcbtodo completion-history/v1 damaged\n", 1),
    )
    .unwrap();
    let error = Vault::load(fixture.root.path(), chrono_tz::UTC).unwrap_err();
    assert!(format!("{error:#}").contains("invalid WorkItem completion-history/v1 comment"));
}

#[test]
fn work_item_planning_edits_hand_written_values_and_preserves_other_bytes() {
    use WorkItemPlanningEdit::{ClearPlan, SetEstimate, SetPlan};

    let fixture = Fixture::new();
    let id = Id::from_u128(101);
    let store = fixture.store();
    let path = store.create_work_item(new_item(id, None)).unwrap().path;
    let revision = || fixture.snapshot().revision(id).unwrap().digest();
    let start = "2026-11-25T09:00:00Z";
    let end = "2026-11-25T10:00:00Z";
    let hash = "a".repeat(64);
    for crlf in [false, true] {
        let lines = |value: &str| {
            if crlf {
                value.replace('\n', "\r\n")
            } else {
                value.to_owned()
            }
        };
        let prefix = format!(
            "---\nschema: mcbtodo.work-item/v2\nid: {id}\nworkflow_revision: {hash}\nestimated_minutes: 15 # initial\n"
        );
        let suffix = concat!(
            "# Keep this comment\n",
            "tags: [keep]\n",
            "active_period: {kind: date_span, start: 2026-11-24, through: 2026-11-26}\n",
            "deadline: {kind: date, value: 2026-11-25}\n",
            "time_blocks: [{when: {start: '2026-11-25T15:00:00Z', end: '2026-11-25T16:00:00Z', timezone: UTC}, availability: free}]\n",
            "evidence: [{run_id: 00000000-0000-0000-0000-000000000099, step_index: 2}]\n",
            "---\n# 手动标题\n\nKeep the body.\n",
        );
        let source = lines(&format!(
            "{prefix}planned_time: # time\n  start: '{start}'\n  end: '{end}'\n  timezone: UTC\n{suffix}"
        ));
        fs::write(&path, &source).unwrap();
        let before = revision();
        let plan = SetPlan {
            start: start.parse().unwrap(),
            end: end.parse().unwrap(),
        };
        assert_eq!(
            store
                .edit_work_item_planning(id, &before, plan, false)
                .unwrap()
                .revision
                .digest(),
            before
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), source);
        store
            .edit_work_item_planning(id, &before, ClearPlan, false)
            .unwrap();
        let expected = lines(&format!("{prefix}planned_time: null # time\n{suffix}"));
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
        assert!(matches!(
            store.edit_work_item_planning(id, &before, ClearPlan, false),
            Err(WriteError::StaleRevision { .. })
        ));
        let estimate = SetEstimate {
            minutes: 25.try_into().unwrap(),
        };
        store
            .edit_work_item_planning(id, &revision(), estimate, false)
            .unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            expected.replace("15 # initial", "25 # initial")
        );
        store
            .edit_work_item_planning(id, &revision(), plan, false)
            .unwrap();
        let snapshot = fixture.snapshot();
        let item = &snapshot.work_item(id).unwrap().data;
        assert_eq!(item.estimated_minutes.unwrap().get(), 25);
        assert_eq!(
            item.planned_time.unwrap().start(),
            start
                .parse::<chrono::DateTime<chrono::FixedOffset>>()
                .unwrap()
        );
        assert_eq!(item.workflow_revision.as_ref().unwrap().as_str(), hash);
        assert_eq!(item.evidence[0].step_index, 2);
    }
    let source = format!(
        "---\nschema: mcbtodo.work-item/v2\nid: {id}\nestimated_minutes: &shared 30\nevidence: [{{run_id: 00000000-0000-0000-0000-000000000099, step_index: *shared}}]\n---\n# Native\n"
    );
    fs::write(&path, &source).unwrap();
    assert!(matches!(
        store.edit_work_item_planning(id, &revision(), WorkItemPlanningEdit::ClearEstimate, false),
        Err(WriteError::InvalidDocument(_))
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
}

#[test]
fn property_patch_is_atomic_and_preserves_legacy_work_unit_data() {
    use mcbtodo_domain::WorkItemPatch;

    let fixture = Fixture::new();
    let store = fixture.store();
    fixture.set_unit(PREREQUISITE, "status: todo\n");
    let original = fixture.set_unit(
        UNIT,
        &format!(
            "depends_on: [{PREREQUISITE}] # graph\nestimated_minutes: 0 # legacy\npriority: normal\n\
             tags: # list\n  - old\n# Keep between fields\ncustom: {{keep: [1, 2]}}\n"
        ),
    );
    let before = fixture.snapshot().revision(UNIT).unwrap().digest();
    for invalid in [
        r#"{"title":"Do not publish","plan":{"operation":"clear"}}"#,
        r#"{"title":"invalid\nheading","tags":[]}"#,
    ] {
        assert!(
            store
                .patch_work_item(UNIT, &before, serde_json::from_str(invalid).unwrap(), false)
                .is_err(),
            "accepted {invalid}"
        );
        assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
    }
    let patch: WorkItemPatch = serde_json::from_str(
        r#"{"title":"Edited","priority":"high","tags":["replaced"],"estimate":{"operation":"set","value":30}}"#,
    )
    .unwrap();
    let saved = store.patch_work_item(UNIT, &before, patch, false).unwrap();
    assert_eq!(saved.id, UNIT);
    assert_eq!(saved.path, fixture.unit);
    let expected = original
        .replace("estimated_minutes: 0", "estimated_minutes: 30")
        .replace("priority: normal", "priority: high")
        .replace("tags: # list\n  - old", "tags: [replaced] # list")
        .replace("# Unit\n", "# Edited\n");
    assert_eq!(fs::read_to_string(&saved.path).unwrap(), expected);
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.revision(UNIT).unwrap(), &saved.revision);
    assert_eq!(snapshot.work_unit(UNIT).unwrap().data.parent_task_id, TASK);
    assert!(matches!(
        store.patch_work_item(UNIT, &before, WorkItemPatch::default(), false),
        Err(WriteError::StaleRevision { id: UNIT })
    ));
    for invalid in [
        r#"{"parent_id":null}"#,
        r#"{"title":null}"#,
        r#"{"priority":"normal","priority":"high"}"#,
        r#"{"estimate":{"operation":"set","value":0}}"#,
        r#"{"deadline":{"operation":"clear","value":3}}"#,
        r#"{"deadline":{"operation":"set","value":{"kind":"date","value":"2026-11-28","custom":true}}}"#,
    ] {
        assert!(
            serde_json::from_str::<WorkItemPatch>(invalid).is_err(),
            "{invalid}"
        );
    }
}

#[test]
fn property_patch_rejects_invalid_native_plan_and_archived_changes() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let id = Id::from_u128(101);
    let document = store.create_work_item(new_item(id, None)).unwrap();
    let original = fs::read_to_string(&document.path).unwrap();
    let patch = serde_json::from_str(
        r#"{"title":"Do not publish","estimate":{"operation":"set","value":45},"plan":{"operation":"set","value":{"start":"2026-11-25T10:00:00Z","end":"2026-11-25T09:00:00Z"}}}"#,
    )
    .unwrap();
    assert!(matches!(
        store.patch_work_item(id, &document.revision.digest(), patch, false),
        Err(WriteError::InvalidDocument(_))
    ));
    assert_eq!(fs::read_to_string(&document.path).unwrap(), original);

    let extended = format!(
        "---\nschema: mcbtodo.work-item/v2\nid: {id}\ndeadline: {{kind: date, value: 2026-11-25, custom: keep}}\n---\n# Native\n"
    );
    fs::write(&document.path, &extended).unwrap();
    let revision = fixture.snapshot().revision(id).unwrap().digest();
    let patch = serde_json::from_str(r#"{"deadline":{"operation":"clear"}}"#).unwrap();
    let error = store
        .patch_work_item(id, &revision, patch, false)
        .unwrap_err();
    assert!(error.to_string().contains("unsupported key custom"));
    assert_eq!(fs::read_to_string(&document.path).unwrap(), extended);

    let archived =
        format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: archived\n---\n# Archived\n");
    fs::write(&document.path, &archived).unwrap();
    let revision = fixture.snapshot().revision(id).unwrap().digest();
    let patch = serde_json::from_str(r#"{"title":"Still archived"}"#).unwrap();
    let error = store
        .patch_work_item(id, &revision, patch, false)
        .unwrap_err();
    assert!(error.to_string().contains("read-only"));
    assert_eq!(fs::read_to_string(&document.path).unwrap(), archived);
}

#[test]
fn work_item_readiness_tracks_mixed_prerequisites_without_state_cascades() {
    use WorkItemStatus::{Cancelled, Completed, Todo};
    use mcbtodo_domain::WorkItemReadiness::{Blocked, NotApplicable, Ready};
    let fixture = Fixture::new();
    let store = fixture.store();
    fixture.set_unit(UNIT, "status: todo\nestimated_minutes: 90\n");
    let native = Id::from_u128(101);
    let successor = Id::from_u128(102);
    let finished = Id::from_u128(103);
    let native_doc = store.create_work_item(new_item(native, None)).unwrap();
    // A parent can depend on its own child. Containment is a separate graph.
    for id in [successor, finished] {
        let mut request = new_item(id, None);
        request.item.depends_on = vec![native, UNIT, TASK];
        if id == successor {
            fs::write(&native_doc.path, format!("---\nschema: mcbtodo.work-item/v2\nid: {native}\nparent_id: {successor}\n---\n# Native prerequisite\n")).unwrap();
            // Publish the parent and its prerequisites together in a hand-authored fixture.
            fs::write(fixture.root.path().join(format!("work-items/{id}.md")), format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\ndepends_on: [{native}, {UNIT}, {TASK}]\n---\n# Successor\n")).unwrap();
        } else {
            request.item.status = Completed;
            assert!(matches!(
                store.create_work_item(CreateWorkItem {
                    item: request.item.clone(),
                    title: request.title.clone(),
                    body: String::new(),
                }),
                Err(WriteError::WorkItemBlocked { .. })
            ));
            request.item.status = Todo;
            store.create_work_item(request).unwrap();
        }
    }
    let readiness = |id| fixture.snapshot().work_item_readiness(id).unwrap();
    let set = |id, status| {
        let revision = fixture.snapshot().revision(id).unwrap().digest();
        store.set_work_item_status(id, &revision, status, false)
    };
    let successor_original = fs::read(fixture.snapshot().source(successor).unwrap()).unwrap();
    assert_eq!(readiness(native), Ready);
    assert_eq!(
        readiness(successor),
        Blocked {
            prerequisite_ids: vec![TASK, UNIT, native]
        }
    );
    assert!(matches!(
        set(successor, Completed),
        Err(WriteError::WorkItemBlocked { .. })
    ));
    set(native, Cancelled).unwrap();
    assert_eq!(readiness(native), NotApplicable);
    assert_eq!(
        readiness(successor),
        Blocked {
            prerequisite_ids: vec![TASK, UNIT, native]
        }
    );
    set(native, Todo).unwrap();
    set(native, Completed).unwrap();
    assert_eq!(
        readiness(successor),
        Blocked {
            prerequisite_ids: vec![TASK, UNIT]
        }
    );
    assert!(store.work_unit_completed_events().unwrap().is_empty());
    let task_path = fixture.snapshot().source(TASK).unwrap().to_owned();
    let task = fs::read_to_string(&task_path).unwrap();
    fs::write(
        &task_path,
        task.replacen("project_id:", "status: completed\nproject_id:", 1),
    )
    .unwrap();
    store.complete_work_unit(fixture.complete()).unwrap();
    assert_eq!(store.work_unit_completed_events().unwrap().len(), 1);
    assert_eq!(
        fixture
            .snapshot()
            .work_unit(UNIT)
            .unwrap()
            .data
            .estimated_minutes,
        Some(90)
    );
    assert_eq!(readiness(successor), Ready);
    set(finished, Completed).unwrap();
    let finished_revision = fixture.snapshot().revision(finished).unwrap().digest();
    set(native, Todo).unwrap();
    assert_eq!(
        readiness(successor),
        Blocked {
            prerequisite_ids: vec![native]
        }
    );
    assert_eq!(readiness(finished), NotApplicable);
    assert_eq!(
        fixture.snapshot().revision(finished).unwrap().digest(),
        finished_revision
    );
    assert_eq!(
        fs::read(fixture.snapshot().source(successor).unwrap()).unwrap(),
        successor_original
    );
    assert!(matches!(
        set(successor, Completed),
        Err(WriteError::WorkItemBlocked { .. })
    ));
    assert_eq!(store.work_unit_completed_events().unwrap().len(), 1);
}

#[test]
fn work_item_dependency_validation_rejects_invalid_targets_self_edges_and_cycles() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let first = Id::from_u128(100);
    let second = Id::from_u128(101);
    let valid = store.create_work_item(new_item(first, None)).unwrap();
    for (edges, diagnostic) in [
        (vec![Id::from_u128(999)], "missing WorkItem prerequisite"),
        (vec![PROJECT], "missing WorkItem prerequisite"),
        (vec![second], "dependency cycle"),
        (vec![first, first], "more than once"),
    ] {
        let mut request = new_item(second, None);
        request.item.depends_on = edges;
        let error = store.create_work_item(request).unwrap_err();
        assert!(format!("{error:#}").contains(diagnostic), "{error:#}");
        assert!(fixture.snapshot().work_item(second).is_none());
    }
    let mut request = new_item(second, None);
    request.item.depends_on = vec![first];
    store.create_work_item(request).unwrap();
    let source = fs::read_to_string(&valid.path).unwrap();
    fs::write(
        &valid.path,
        source.replacen(
            "status: todo",
            &format!("depends_on: [{second}]\nstatus: todo"),
            1,
        ),
    )
    .unwrap();
    let error = Vault::load(fixture.root.path(), UTC).unwrap_err();
    assert!(
        format!("{error:#}").contains("dependency cycle"),
        "{error:#}"
    );
}

#[test]
fn native_dependency_edits_preserve_hierarchy_and_legacy_sources_and_facts() {
    use DependencyOperation::{Add, Remove};
    use mcbtodo_domain::WorkItemReadiness::{Blocked, Ready};

    let fixture = Fixture::new();
    fixture.set_unit(UNIT, "status: todo\n");
    let store = fixture.store();
    let target = Id::from_u128(100);
    let child = Id::from_u128(101);
    let missing = Id::from_u128(999);
    let parent = store.create_work_item(new_item(target, None)).unwrap();
    let child_request = new_item(child, Some(WorkItemPlacement::Parent(target)));
    store
        .create_work_item_at(child_request, &parent.revision.digest(), false)
        .unwrap();

    let revision = |id| fixture.snapshot().revision(id).unwrap().digest();
    let edit = |id, expected: &str, operation, prerequisite_id| {
        store.edit_work_item_dependency(
            id,
            expected,
            WorkItemDependencyEdit {
                operation,
                prerequisite_id,
            },
            false,
        )
    };
    let legacy = [TASK, UNIT].map(|id| {
        let path = fixture.snapshot().source(id).unwrap().to_owned();
        (path.clone(), fs::read(path).unwrap())
    });

    let initial = revision(target);
    for prerequisite in [child, TASK, UNIT] {
        edit(target, &revision(target), Add, prerequisite).unwrap();
    }
    let snapshot = fixture.snapshot();
    assert_eq!(
        snapshot.work_item(target).unwrap().data.depends_on,
        [child, TASK, UNIT]
    );
    assert_eq!(
        snapshot.work_item(child).unwrap().data.parent_id,
        Some(target)
    );
    assert_eq!(snapshot.work_item_readiness(child), Some(Ready));
    assert_eq!(
        snapshot.work_item_readiness(target),
        Some(Blocked {
            prerequisite_ids: vec![TASK, UNIT, child]
        })
    );

    let target_bytes = fs::read(&parent.path).unwrap();
    let child_path = snapshot.source(child).unwrap();
    let child_bytes = fs::read(child_path).unwrap();
    for (id, expected, operation, prerequisite, diagnostic) in [
        (target, initial, Remove, child, "revision"),
        (target, revision(target), Add, UNIT, "more than once"),
        (target, revision(target), Add, target, "itself"),
        (
            target,
            revision(target),
            Add,
            PROJECT,
            "missing WorkItem prerequisite",
        ),
        (
            target,
            revision(target),
            Remove,
            missing,
            "missing WorkItem prerequisite",
        ),
        (child, revision(child), Add, target, "cycle"),
        (UNIT, revision(UNIT), Add, target, "native WorkItem"),
    ] {
        let error = edit(id, &expected, operation, prerequisite).unwrap_err();
        assert!(error.to_string().contains(diagnostic), "{error}");
        assert_eq!(fs::read(&parent.path).unwrap(), target_bytes);
        assert_eq!(fs::read(child_path).unwrap(), child_bytes);
    }
    for prerequisite in [child, TASK, UNIT] {
        edit(target, &revision(target), Remove, prerequisite).unwrap();
    }
    let current = revision(target);
    let bytes = fs::read(&parent.path).unwrap();
    assert_eq!(
        edit(target, &current, Remove, UNIT)
            .unwrap()
            .revision
            .digest(),
        current
    );
    assert_eq!(fs::read(&parent.path).unwrap(), bytes);
    assert_eq!(fixture.snapshot().work_item_readiness(target), Some(Ready));

    for (path, bytes) in legacy {
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
    assert!(store.work_unit_completed_events().unwrap().is_empty());
}

#[test]
fn completed_work_item_can_only_change_to_satisfied_prerequisites() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let target = Id::from_u128(100);
    let done = Id::from_u128(101);
    let mut request = new_item(done, None);
    request.item.status = WorkItemStatus::Completed;
    store.create_work_item(request).unwrap();
    let mut request = new_item(target, None);
    request.item.status = WorkItemStatus::Completed;
    let doc = store.create_work_item(request).unwrap();
    let add = |revision: &str, prerequisite_id| {
        store.edit_work_item_dependency(
            target,
            revision,
            WorkItemDependencyEdit {
                operation: DependencyOperation::Add,
                prerequisite_id,
            },
            false,
        )
    };
    let before = fs::read(&doc.path).unwrap();
    assert!(matches!(
        add(&doc.revision.digest(), TASK),
        Err(WriteError::WorkItemBlocked { id, prerequisites })
            if id == target && prerequisites == [TASK]
    ));
    assert_eq!(fs::read(&doc.path).unwrap(), before);
    let added = add(&doc.revision.digest(), done).unwrap();
    store
        .edit_work_item_dependency(
            target,
            &added.revision.digest(),
            WorkItemDependencyEdit {
                operation: DependencyOperation::Remove,
                prerequisite_id: done,
            },
            false,
        )
        .unwrap();
    assert_eq!(
        fixture.snapshot().work_item(target).unwrap().data.status,
        WorkItemStatus::Completed
    );
    assert!(store.work_unit_completed_events().unwrap().is_empty());
}

fn day(value: &str) -> chrono::NaiveDate {
    value.parse().unwrap()
}

#[test]
fn standalone_work_item_coexists_without_rewriting_v1_and_reopens_by_uuid() {
    let fixture = Fixture::new();
    let legacy_before = fs::read(&fixture.project).unwrap();
    let task_before = fs::read(
        fixture
            .project
            .parent()
            .unwrap()
            .join("tasks/existing-task.md"),
    )
    .unwrap();
    let id = Id::from_u128(0xfeed);
    let written = fixture
        .store()
        .create_work_item(CreateWorkItem {
            item: WorkItem::new(id),
            title: "Independent item".into(),
            body: "Keep this note".into(),
        })
        .unwrap();
    assert_eq!(
        written.path,
        fixture.root.path().join(format!("work-items/{id}.md"))
    );
    assert_eq!(fs::read(&fixture.project).unwrap(), legacy_before);
    assert_eq!(
        fs::read(
            fixture
                .project
                .parent()
                .unwrap()
                .join("tasks/existing-task.md")
        )
        .unwrap(),
        task_before
    );
    assert_eq!(
        fixture.snapshot().revision(id).unwrap().digest(),
        written.revision.digest()
    );
    let item = fs::read_to_string(&written.path).unwrap();
    assert!(item.contains("schema: mcbtodo.work-item/v2"));
    assert!(item.contains(&format!("id: {id}")));

    let duplicate = fixture.store().create_work_item(CreateWorkItem {
        item: WorkItem::new(TASK),
        title: "Collision".into(),
        body: String::new(),
    });
    assert!(matches!(duplicate, Err(WriteError::DuplicateId { id }) if id == TASK));
}

fn new_item(id: Id, placement: Option<WorkItemPlacement>) -> CreateWorkItem {
    CreateWorkItem {
        item: WorkItem::new(id).with_placement(placement),
        title: format!("Item {id}"),
        body: String::new(),
    }
}

#[test]
fn markdown_writers_refuse_workspace_before_creating_their_lock() {
    for marker in [".mcb", ".mcb-init"] {
        let dir = TempDir::new().unwrap();
        let root = dir.path();
        let store = VaultStore::new(root, UTC);
        let inside = root.join(marker).join("objects");
        fs::create_dir_all(&inside).unwrap();
        for create in [
            VaultStore::create_work_item,
            VaultStore::try_create_work_item,
        ] {
            let error = create(&store, new_item(UNIT, None)).unwrap_err();
            assert!(error.to_string().contains(marker), "{error}");
            assert_eq!(fs::read_dir(root).unwrap().count(), 1);
            let inner = VaultStore::new(&inside, UTC);
            let error = create(&inner, new_item(UNIT, None)).unwrap_err();
            assert!(error.to_string().contains(marker), "{error}");
            assert_eq!(fs::read_dir(&inside).unwrap().count(), 0);
        }
    }
}

#[test]
fn recursive_work_items_inherit_scope_and_leave_legacy_dependencies_and_states_alone() {
    let fixture = Fixture::new();
    fixture.set_unit(PREREQUISITE, "status: todo\n");
    let original_unit = fixture.set_unit(UNIT, &format!("depends_on: [{PREREQUISITE}]\n"));
    let store = fixture.store();
    for (first, root, depth, project) in [
        (100, None, 0, None),
        (
            200,
            Some(WorkItemPlacement::Project(PROJECT)),
            1,
            Some(PROJECT),
        ),
        (300, Some(WorkItemPlacement::Parent(TASK)), 2, Some(PROJECT)),
        (400, Some(WorkItemPlacement::Parent(UNIT)), 3, Some(PROJECT)),
    ] {
        for offset in 0..6 {
            let id = Id::from_u128(first + offset);
            let placement = if offset == 0 {
                root
            } else {
                Some(WorkItemPlacement::Parent(Id::from_u128(first + offset - 1)))
            };
            let request = new_item(id, placement);
            let published = if let Some(placement) = placement {
                let revision = fixture
                    .snapshot()
                    .revision(placement.target())
                    .unwrap()
                    .digest();
                store
                    .create_work_item_at(request, &revision, false)
                    .unwrap()
            } else {
                store.create_work_item(request).unwrap()
            };
            let snapshot = fixture.snapshot();
            let row = snapshot.work_item_row(id).unwrap();
            assert_eq!(row.depth, depth + offset as usize);
            assert_eq!(row.project_id, project);
            assert_eq!(snapshot.revision(id), Some(&published.revision));
            let item = &snapshot.work_item(id).unwrap().data;
            assert_eq!(item.status, WorkItemStatus::Todo);
        }
    }
    let leaf = Id::from_u128(405);
    let moved = fixture.root.path().join("work-items/renamed-leaf.md");
    fs::rename(fixture.snapshot().source(leaf).unwrap(), &moved).unwrap();
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.source(leaf), Some(moved.as_path()));
    assert_eq!(snapshot.work_item_row(leaf).unwrap().depth, 8);
    assert_eq!(
        snapshot.task_graph().edges().collect::<Vec<_>>(),
        [(PREREQUISITE, UNIT)]
    );
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original_unit);
}

#[test]
fn scoped_work_item_checks_target_revision_and_confirms_only_an_exact_retry() {
    let fixture = Fixture::new();
    let store = fixture.store();
    let request = || new_item(CAPTURED, Some(WorkItemPlacement::Parent(TASK)));
    let snapshot = fixture.snapshot();
    let stale = snapshot.revision(TASK).unwrap().digest();
    let task = snapshot.source(TASK).unwrap();
    let source = fs::read_to_string(task).unwrap();
    fs::write(task, format!("{source}\nExternal edit\n")).unwrap();
    assert!(matches!(
        store.create_work_item_at(request(), &stale, false),
        Err(WriteError::StaleRevision { id: TASK })
    ));
    assert!(fixture.snapshot().source(CAPTURED).is_none());
    let now = fixture.snapshot().revision(TASK).unwrap().digest();
    let first = store.create_work_item_at(request(), &now, false).unwrap();
    let retry = store.create_work_item_at(request(), &now, false).unwrap();
    assert_eq!(first.revision, retry.revision);
    let mut changed = request();
    changed.body = "Changed retry".into();
    assert!(matches!(
        store.create_work_item_at(changed, &now, false),
        Err(WriteError::DuplicateId { id: CAPTURED })
    ));
    assert_eq!(fixture.snapshot().revision(CAPTURED), Some(&first.revision));
}

#[test]
fn invalid_work_item_placement_is_never_published() {
    let fixture = Fixture::new();
    let store = fixture.store();
    for parent in [CAPTURED, PROJECT, UNIT] {
        assert!(matches!(
            store.create_work_item(new_item(CAPTURED, Some(WorkItemPlacement::Parent(parent)))),
            Err(WriteError::InvalidDocument(_))
        ));
        assert!(fixture.snapshot().source(CAPTURED).is_none());
    }
    store
        .create_work_item(new_item(PREREQUISITE, None))
        .unwrap();
    let mut mismatch = new_item(CAPTURED, Some(WorkItemPlacement::Parent(PREREQUISITE)));
    mismatch.item.project_id = Some(PROJECT);
    assert!(matches!(
        store.create_work_item(mismatch),
        Err(WriteError::InvalidDocument(_))
    ));
    assert!(fixture.snapshot().source(CAPTURED).is_none());
}

#[test]
fn work_item_snapshot_rejects_mixed_schema_parent_cycles_and_invalid_legacy_parents() {
    let fixture = Fixture::new();
    let legacy = fixture.set_unit(UNIT, "").replace(
        &format!("parent_task_id: {TASK}"),
        &format!("parent_task_id: {CAPTURED}"),
    );
    fs::write(&fixture.unit, legacy).unwrap();
    fs::create_dir(fixture.root.path().join("work-items")).unwrap();
    let path = fixture.root.path().join("work-items/native.md");
    let metadata = format!("---\nschema: mcbtodo.work-item/v2\nid: {CAPTURED}\n");
    let validate = |fields: &str, expected: &str| {
        fs::write(&path, format!("{metadata}{fields}---\n\n# Native\n")).unwrap();
        let error = Vault::load(fixture.root.path(), UTC).err().unwrap();
        assert!(format!("{error:#}").contains(expected), "{error:#}");
    };
    validate(&format!("parent_id: {UNIT}\n"), "WorkItem parent cycle");
    validate(&format!("parent_id: {CAPTURED}\n"), "cannot parent itself");
    validate(
        &format!("parent_id: {PROJECT}\n"),
        "missing WorkItem parent",
    );
    validate(
        &format!("project_id: {PROJECT}\n"),
        "references missing task",
    );
    fixture.set_unit(UNIT, "");
    let other_project = fixture.root.path().join("projects/other");
    fs::create_dir(&other_project).unwrap();
    fs::write(
        other_project.join("project.md"),
        format!("---\nschema: mcbtodo.project/v1\nid: {INBOX}\n---\n\n# Other\n"),
    )
    .unwrap();
    validate(
        &format!("parent_id: {TASK}\nproject_id: {INBOX}\n"),
        "differs from the effective project",
    );
}

struct Fixture {
    root: TempDir,
    project: PathBuf,
    unit: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("projects/existing-project");
        fs::create_dir_all(dir.join("tasks")).unwrap();
        fs::create_dir_all(dir.join("units")).unwrap();
        let project = dir.join("project.md");
        fs::write(
            &project,
            format!("---\nschema: mcbtodo.project/v1\nid: {PROJECT}\n---\n\n# Project\n"),
        )
        .unwrap();
        fs::write(
            dir.join("tasks/existing-task.md"),
            format!(
                "---\nschema: mcbtodo.task/v1\nid: {TASK}\nproject_id: {PROJECT}\n---\n\n# Task\n"
            ),
        )
        .unwrap();
        Self {
            root,
            project,
            unit: dir.join("units/unit.md"),
        }
    }

    fn store(&self) -> VaultStore {
        VaultStore::new(self.root.path(), UTC)
    }

    fn snapshot(&self) -> Vault {
        Vault::load(self.root.path(), UTC).unwrap()
    }

    fn capture(&self) -> CaptureTask {
        CaptureTask {
            task: Task {
                id: CAPTURED,
                project_id: PROJECT,
                status: TaskStatus::Todo,
                priority: Priority::High,
                active_period: None,
                deadline: None,
                recurrence: None,
                occurrence: None,
                tags: vec!["design: revision".into()],
            },
            title: "Task: [draft]".into(),
            body: "## Notes\n\n```yaml\n---\n```\n".into(),
            expected_revision: self.snapshot().revision(PROJECT).unwrap().clone(),
        }
    }

    fn complete(&self) -> CompleteWorkUnit {
        CompleteWorkUnit {
            id: UNIT,
            expected_revision: self.snapshot().revision(UNIT).unwrap().clone(),
        }
    }

    fn time_block(&self) -> CreateTimeBlock {
        CreateTimeBlock {
            work_unit_id: UNIT,
            block: TimeBlock {
                when: DateTimeSpan::new(
                    "2026-11-20T09:00:00Z".parse().unwrap(),
                    "2026-11-20T11:00:00Z".parse().unwrap(),
                    UTC,
                )
                .unwrap(),
                availability: Availability::Free,
            },
            expected_revision: self.snapshot().revision(UNIT).unwrap().clone(),
        }
    }

    fn new_unit(&self, depends_on: Vec<Id>) -> CreateWorkUnit {
        CreateWorkUnit {
            unit: WorkUnit {
                id: UNIT,
                project_id: PROJECT,
                parent_task_id: TASK,
                status: Default::default(),
                priority: Priority::High,
                depends_on,
                estimated_minutes: Some(120),
                deadline: None,
                time_blocks: Vec::new(),
                workflow_revision: None,
                evidence: Vec::new(),
                tags: Vec::new(),
            },
            title: "Map pages".into(),
            body: "## Acceptance criteria\n\n- [ ] Tests pass\n".into(),
            expected_revision: self.snapshot().revision(TASK).unwrap().clone(),
        }
    }

    fn set_unit(&self, id: Id, metadata: &str) -> String {
        let source = format!(
            "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {PROJECT}\nparent_task_id: {TASK}\n{metadata}---\n\n# Unit\n\nBody\n"
        );
        let path = if id == UNIT {
            self.unit.clone()
        } else {
            self.unit.with_file_name("prerequisite.md")
        };
        fs::write(path, &source).unwrap();
        source
    }
}

#[test]
fn time_block_preserves_existing_blocks_comments_and_crlf_body() {
    let fixture = Fixture::new();
    let source = fixture.set_unit(
        UNIT,
        "time_blocks: # preserve\n  - when:\n      start: '2026-11-20T07:00:00Z'\n      end: '2026-11-20T08:00:00Z'\n      timezone: UTC\n    extra: keep # metadata\n# before custom\ncustom: {theme: blue}\n",
    );
    let source = source.replace('\n', "\r\n");
    fs::write(&fixture.unit, &source).unwrap();
    fixture
        .store()
        .create_time_block(fixture.time_block())
        .unwrap();
    let after = fs::read_to_string(&fixture.unit).unwrap();
    let new_line = after
        .lines()
        .find(|line| line.contains("09:00:00"))
        .unwrap();
    assert!(new_line.starts_with("  - "));
    assert_eq!(after.replace(&format!("{new_line}\r\n"), ""), source);
    let snapshot = fixture.snapshot();
    let blocks: Vec<_> = snapshot
        .calendar()
        .into_iter()
        .filter(|entry| entry.id == UNIT && entry.kind == CalendarKind::TimeBlock)
        .collect();
    assert_eq!(blocks.len(), 2);
    assert!(blocks[0].busy);
    assert!(!blocks[1].busy);
}

#[test]
fn deadline_updates_and_clears_project_task_and_work_unit_with_revision_checks() {
    let fixture = Fixture::new();
    fixture
        .store()
        .create_work_unit(fixture.new_unit(Vec::new()))
        .unwrap();
    let due = Deadline::Date {
        value: "2026-12-01".parse().unwrap(),
    };
    for id in [PROJECT, TASK, UNIT] {
        let snapshot = fixture.snapshot();
        fixture
            .store()
            .set_deadline(SetDeadline {
                id,
                deadline: Some(due),
                expected_revision: snapshot.revision(id).unwrap().clone(),
            })
            .unwrap();
        assert_eq!(fixture.snapshot().deadline(id), Some(Some(due)));
    }

    let stale = fixture.snapshot();
    fixture
        .store()
        .set_deadline(SetDeadline {
            id: UNIT,
            deadline: None,
            expected_revision: stale.revision(UNIT).unwrap().clone(),
        })
        .unwrap();
    assert!(matches!(
        fixture.store().set_deadline(SetDeadline {
            id: UNIT,
            deadline: Some(due),
            expected_revision: stale.revision(UNIT).unwrap().clone(),
        }),
        Err(WriteError::StaleRevision { id: UNIT })
    ));
    assert_eq!(fixture.snapshot().deadline(UNIT), Some(None));
}

#[test]
fn setting_the_existing_deadline_is_a_byte_exact_noop() {
    let fixture = Fixture::new();
    let source = format!(
        "---\nschema: mcbtodo.project/v1\nid: {PROJECT}\ndeadline: {{kind: date, value: '2026-12-01'}} # retain\ncustom: keep\n---\n\n# Project\n\nBody\n"
    );
    fs::write(&fixture.project, &source).unwrap();
    let snapshot = fixture.snapshot();
    let deadline = Deadline::Date {
        value: "2026-12-01".parse().unwrap(),
    };
    fixture
        .store()
        .set_deadline(SetDeadline {
            id: PROJECT,
            deadline: Some(deadline),
            expected_revision: snapshot.revision(PROJECT).unwrap().clone(),
        })
        .unwrap();
    assert_eq!(fs::read_to_string(fixture.project).unwrap(), source);
}

#[test]
fn time_block_adds_missing_and_appends_to_existing_flow_sequences() {
    for metadata in [
        "custom: [one, two] # preserve\n",
        "time_blocks: [] # preserve\n",
        concat!(
            "time_blocks: [{when: {start: '2026-11-20T07:00:00Z', ",
            "end: '2026-11-20T08:00:00Z', timezone: UTC}}, # existing\n",
            "] # preserve\n",
        ),
    ] {
        let fixture = Fixture::new();
        let source = fixture.set_unit(UNIT, metadata);
        let request = fixture.time_block();
        let before = fixture.snapshot().calendar().len();
        let result = fixture.store().create_time_block(request).unwrap();
        assert_eq!(fixture.snapshot().calendar().len(), before + 1);
        let after = fs::read_to_string(&result.path).unwrap();
        assert!(after.contains("# preserve"));
        assert_eq!(
            after.split_once("\n---\n").unwrap().1,
            source.split_once("\n---\n").unwrap().1
        );
        if metadata.contains("# existing") {
            assert!(after.contains("# existing"));
        }
    }
}

#[test]
fn create_event_publishes_a_valid_calendar_document_atomically() {
    let fixture = Fixture::new();
    let request = CreateEvent {
        event: CalendarEvent {
            id: EVENT,
            when: Span::DateSpan(
                DateSpan::new("2026-11-20".parse().unwrap(), "2026-11-21".parse().unwrap())
                    .unwrap(),
            ),
            recurrence: None,
            availability: Availability::Busy,
            tags: Vec::new(),
        },
        title: "Release review".into(),
        body: "## Agenda\n".into(),
    };

    let persisted = fixture.store().create_event(request).unwrap();
    assert_eq!(persisted.id, EVENT);
    assert_eq!(
        persisted.path,
        fixture.root.path().join(format!("calendar/{EVENT}.md"))
    );
    let vault = fixture.snapshot();
    let entry = vault
        .calendar()
        .into_iter()
        .find(|entry| entry.id == EVENT)
        .unwrap();
    assert_eq!(entry.title, "Release review");
    assert_eq!(entry.kind, CalendarKind::Event);
    assert!(entry.busy);
    assert!(vault.revision(EVENT).is_some());
}

#[test]
fn create_events_atomic_publishes_all_events_and_preserves_existing_bytes() {
    let fixture = Fixture::new();
    let initial = fixture
        .store()
        .create_event(CreateEvent {
            event: CalendarEvent {
                id: EVENT,
                when: Span::DateSpan(DateSpan::new(day("2026-11-20"), day("2026-11-20")).unwrap()),
                recurrence: None,
                availability: Availability::Busy,
                tags: Vec::new(),
            },
            title: "Existing".into(),
            body: "Keep this body.\n".into(),
        })
        .unwrap();
    let original = fs::read(initial.path).unwrap();
    let requests = [8_u128, 9]
        .into_iter()
        .map(|id| CreateEvent {
            event: CalendarEvent {
                id: Id::from_u128(id),
                when: Span::DateSpan(DateSpan::new(day("2026-11-21"), day("2026-11-21")).unwrap()),
                recurrence: None,
                availability: Availability::Busy,
                tags: Vec::new(),
            },
            title: format!("Imported {id}"),
            body: String::new(),
        })
        .collect();

    assert_eq!(fixture.store().create_events_atomic(requests).unwrap(), 2);
    assert_eq!(
        fs::read(fixture.root.path().join(format!("calendar/{EVENT}.md"))).unwrap(),
        original
    );
    let vault = fixture.snapshot();
    assert!(vault.revision(Id::from_u128(8)).is_some());
    assert!(vault.revision(Id::from_u128(9)).is_some());
}

#[test]
fn create_events_atomic_rejects_conflicts_before_publishing_anything() {
    let fixture = Fixture::new();
    let request = |id| CreateEvent {
        event: CalendarEvent {
            id,
            when: Span::DateSpan(DateSpan::new(day("2026-11-21"), day("2026-11-21")).unwrap()),
            recurrence: None,
            availability: Availability::Busy,
            tags: Vec::new(),
        },
        title: "Imported".into(),
        body: String::new(),
    };
    assert!(matches!(
        fixture
            .store()
            .create_events_atomic(vec![request(Id::from_u128(8)), request(Id::from_u128(8))]),
        Err(WriteError::DuplicateId { id }) if id == Id::from_u128(8)
    ));
    assert!(!fixture.root.path().join("calendar").exists());
    assert!(fixture.snapshot().calendar().is_empty());
}

#[test]
fn recurring_date_event_preserves_interval_and_full_spans_at_window_edges() {
    let fixture = Fixture::new();
    let event = format!(
        "---\nschema: mcbtodo.calendar-event/v1\nid: {EVENT}\nwhen:\n  kind: date_span\n  start: '2026-01-05'\n  through: '2026-01-06'\nrecurrence:\n  start: '2026-01-05'\n  through: '2026-02-28'\n  frequency: weekly\n  interval: 2\n  dst: {{gap: skip, fold: earlier}}\n---\n\n# Sprint planning\n"
    );
    let path = fixture.root.path().join("calendar/recurring.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, event).unwrap();
    let vault = fixture.snapshot();
    let window =
        DateSpan::new("2026-01-20".parse().unwrap(), "2026-02-28".parse().unwrap()).unwrap();

    let entries = vault.calendar_between(window).unwrap();
    let occurrences: Vec<_> = entries
        .iter()
        .filter(|entry| entry.id == EVENT && entry.kind == CalendarKind::Event)
        .map(|entry| entry.occurrence)
        .collect();
    assert_eq!(
        occurrences,
        [
            ("2026-01-19", "2026-01-20"),
            ("2026-02-02", "2026-02-03"),
            ("2026-02-16", "2026-02-17"),
        ]
        .map(
            |(start, end)| mcbtodo_domain::Occurrence::Span(Span::DateSpan(
                DateSpan::new(day(start), day(end)).unwrap(),
            ))
        )
    );
}

#[test]
fn recurring_date_event_includes_a_continuation_from_before_the_window() {
    let fixture = Fixture::new();
    let event = format!(
        "\
---
schema: mcbtodo.calendar-event/v1
id: {EVENT}
when: {{kind: date_span, start: '2026-11-29', through: '2026-12-01'}}
recurrence:
  start: '2026-11-29'
  through: '2026-11-29'
  frequency: weekly
  dst: {{gap: skip, fold: earlier}}
---

# Monthly review
"
    );
    let path = fixture.root.path().join("calendar/review.md");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, event).unwrap();
    let vault = fixture.snapshot();

    let dec1 = day("2026-12-01");
    let entries = vault
        .calendar_between(DateSpan::new(dec1, dec1).unwrap())
        .unwrap();
    let occurrences: Vec<_> = entries
        .iter()
        .filter(|entry| entry.id == EVENT)
        .map(|entry| entry.occurrence)
        .collect();
    assert_eq!(
        occurrences,
        [mcbtodo_domain::Occurrence::Span(Span::DateSpan(
            DateSpan::new(day("2026-11-29"), dec1).unwrap()
        ))]
    );
    let dec2 = day("2026-12-02");
    assert!(
        vault
            .calendar_between(DateSpan::new(dec2, dec2).unwrap())
            .unwrap()
            .iter()
            .all(|entry| entry.id != EVENT)
    );
}

#[test]
fn recurring_task_occurrences_have_stable_ids_and_retry_without_resetting_state() {
    let fixture = Fixture::new();
    let template = format!(
        "---\nschema: mcbtodo.task/v1\nid: {CAPTURED}\nproject_id: {PROJECT}\nrecurrence:\n  start: '2026-11-20'\n  through: '2026-11-30'\n  frequency: weekly\n  interval: 1\n  dst: {{gap: skip, fold: earlier}}\n---\n\n# Weekly review\n\nKeep these notes on each occurrence.\n"
    );
    fs::create_dir_all(fixture.root.path().join("projects/existing-project/tasks")).unwrap();
    let path = fixture
        .root
        .path()
        .join(format!("projects/existing-project/tasks/{CAPTURED}.md"));
    fs::write(&path, template).unwrap();
    let vault = fixture.snapshot();
    let request = || MaterializeTaskOccurrences {
        template_id: CAPTURED,
        window: DateSpan::new(day("2026-11-20"), day("2026-11-30")).unwrap(),
        expected_revision: vault.revision(CAPTURED).unwrap().clone(),
    };

    let ids = fixture
        .store()
        .materialize_task_occurrences(request())
        .unwrap();
    assert_eq!(ids.len(), 2);
    assert_eq!(
        ids,
        fixture
            .store()
            .materialize_task_occurrences(request())
            .unwrap()
    );
    let first_date = day("2026-11-20");
    let first_id = mcbtodo_domain::TaskOccurrence {
        template_id: CAPTURED,
        date: first_date,
    }
    .id();
    let instance_path = fixture
        .root
        .path()
        .join(format!("projects/existing-project/tasks/{first_id}.md"));
    let original = fs::read_to_string(&instance_path).unwrap();
    assert!(original.contains("Keep these notes on each occurrence."));
    fs::write(
        &instance_path,
        original.replace("status: todo", "status: completed"),
    )
    .unwrap();
    fixture
        .store()
        .materialize_task_occurrences(request())
        .unwrap();
    assert!(
        fs::read_to_string(instance_path)
            .unwrap()
            .contains("status: completed")
    );
    let vault = fixture.snapshot();
    assert!(
        vault
            .calendar()
            .iter()
            .any(|entry| { entry.id == first_id && entry.kind == CalendarKind::TaskOccurrence })
    );
}

#[test]
fn vault_rejects_a_recurring_task_occurrence_with_an_unstable_id() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.root.path().join("projects/existing-project/tasks")).unwrap();
    fs::write(
        fixture.root.path().join(format!("projects/existing-project/tasks/{CAPTURED}.md")),
        format!(
            "---\nschema: mcbtodo.task/v1\nid: {CAPTURED}\nproject_id: {PROJECT}\nrecurrence:\n  start: '2026-11-20'\n  frequency: weekly\n  interval: 1\n  dst: {{gap: skip, fold: earlier}}\n---\n\n# Weekly review\n"
        ),
    )
    .unwrap();
    fs::write(
        fixture
            .root
            .path()
            .join("projects/existing-project/tasks/8.md"),
        format!(
            "---\nschema: mcbtodo.task/v1\nid: {}\nproject_id: {PROJECT}\noccurrence:\n  template_id: {CAPTURED}\n  date: '2026-11-20'\n---\n\n# Forged occurrence\n",
            Id::from_u128(8)
        ),
    )
    .unwrap();

    let error = Vault::load(fixture.root.path(), UTC).unwrap_err();
    assert!(format!("{error:#}").contains("does not match its template and date"));
}

#[test]
fn vault_rejects_recurring_events_with_mismatched_anchors() {
    for (when, start) in [
        (
            "kind: date_span\n  start: '2026-01-05'\n  through: '2026-01-06'",
            "2026-01-06",
        ),
        (
            "kind: date_time_span\n  start: '2026-01-05T09:00:00+08:00'\n  end: '2026-01-05T10:00:00+08:00'\n  timezone: Asia/Shanghai",
            "2026-01-06",
        ),
    ] {
        let fixture = Fixture::new();
        let event = format!(
            "---\nschema: mcbtodo.calendar-event/v1\nid: {EVENT}\nwhen:\n  {when}\nrecurrence:\n  start: '{start}'\n  frequency: weekly\n  dst: {{gap: skip, fold: earlier}}\n---\n\n# Recurring event\n"
        );
        let path = fixture.root.path().join("calendar/recurring.md");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, event).unwrap();

        let error = Vault::load(fixture.root.path(), UTC).unwrap_err();
        let diagnostic = format!("{error:#}");
        assert!(diagnostic.contains("calendar/recurring.md"), "{diagnostic}");
        assert!(
            diagnostic.contains("recurrence start must match"),
            "{diagnostic}"
        );
    }
}

#[test]
fn create_event_rejects_a_duplicate_uuid_without_replacing_bytes() {
    let fixture = Fixture::new();
    let request = || CreateEvent {
        event: CalendarEvent {
            id: EVENT,
            when: Span::DateSpan(
                DateSpan::new("2026-11-20".parse().unwrap(), "2026-11-20".parse().unwrap())
                    .unwrap(),
            ),
            recurrence: None,
            availability: Availability::Busy,
            tags: Vec::new(),
        },
        title: "Release review".into(),
        body: String::new(),
    };
    let persisted = fixture.store().create_event(request()).unwrap();
    let before = fs::read(&persisted.path).unwrap();

    assert!(matches!(
        fixture.store().create_event(request()),
        Err(WriteError::DuplicateId { id: EVENT })
    ));
    assert_eq!(fs::read(persisted.path).unwrap(), before);
}

#[test]
fn create_reminder_publishes_valid_targeted_markdown_and_rejects_bad_ids_or_targets() {
    let fixture = Fixture::new();
    let schedule = serde_json::from_str(
        r#"{"kind":"once","at":{"value":"2026-11-20T09:00:00+00:00","timezone":"UTC"}}"#,
    )
    .unwrap();
    let request = || CreateReminder {
        reminder: Reminder {
            id: REMINDER,
            target_id: Some(TASK),
            schedule,
        },
        title: "Review design".into(),
        body: "Check the implementation notes.".into(),
    };
    let persisted = fixture.store().create_reminder(request()).unwrap();
    assert_eq!(
        persisted.path,
        fixture.root.path().join(format!("reminders/{REMINDER}.md"))
    );
    let source = fs::read_to_string(&persisted.path).unwrap();
    assert!(source.contains("schema: mcbtodo.reminder/v1"));
    assert!(source.contains(&format!("target_id: {TASK}")));
    let vault = fixture.snapshot();
    assert!(vault.source(REMINDER).is_some());

    assert!(matches!(
        fixture.store().create_reminder(request()),
        Err(WriteError::DuplicateId { id: REMINDER })
    ));

    let invalid_target = CreateReminder {
        reminder: Reminder {
            id: Id::from_u128(8),
            target_id: Some(Id::from_u128(99)),
            schedule,
        },
        title: "Invalid".into(),
        body: String::new(),
    };
    assert!(matches!(
        fixture.store().create_reminder(invalid_target),
        Err(WriteError::ReminderTargetNotFound { id }) if id == Id::from_u128(99)
    ));
}

#[test]
fn create_reminder_allows_an_unassociated_reminder() {
    let fixture = Fixture::new();
    let schedule = serde_json::from_str(
        r#"{"kind":"recurring","rule":{"start":"2026-11-20","time":"09:00:00","timezone":"UTC","frequency":"weekly","interval":2,"dst":{"gap":"skip","fold":"earlier"}}}"#,
    )
    .unwrap();
    fixture
        .store()
        .create_reminder(CreateReminder {
            reminder: Reminder {
                id: REMINDER,
                target_id: None,
                schedule,
            },
            title: "Weekly review".into(),
            body: String::new(),
        })
        .unwrap();
    assert_eq!(fixture.snapshot().reminders().count(), 1);
}

#[test]
fn time_block_rejects_stale_edits_and_shared_sequence_anchors() {
    let fixture = Fixture::new();
    fixture.set_unit(UNIT, "");
    let request = fixture.time_block();
    let edited = fixture.set_unit(UNIT, "custom: edited\n");
    assert!(matches!(
        fixture.store().create_time_block(request),
        Err(WriteError::StaleRevision { id: UNIT })
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), edited);
    let anchored = fixture.set_unit(UNIT, "time_blocks: &blocks []\ncustom: *blocks\n");
    assert!(matches!(
        fixture.store().create_time_block(fixture.time_block()),
        Err(WriteError::InvalidDocument(_))
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), anchored);
}

#[test]
fn time_block_checks_the_current_dag_before_writing() {
    let fixture = Fixture::new();
    fixture.set_unit(UNIT, "");
    let request = fixture.time_block();
    let source = fs::read_to_string(&fixture.unit).unwrap();
    fixture.set_unit(PREREQUISITE, &format!("depends_on: [{PREREQUISITE}]\n"));
    assert!(matches!(
        fixture.store().create_time_block(request),
        Err(WriteError::InvalidVault(_))
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), source);
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
#[test]
fn create_project_checks_uuid_and_directory_without_overwriting() {
    use mcbtodo_domain::Project;
    use mcbtodo_vault::CreateProject;

    let root = tempfile::tempdir().unwrap();
    let store = VaultStore::new(root.path(), UTC);
    let create = |id, slug: &str| CreateProject {
        project: Project {
            id,
            status: Default::default(),
            active_period: None,
            deadline: None,
            tags: vec!["new".into()],
        },
        slug: Some(slug.to_owned()),
        title: "Rust OS".into(),
        body: "## Outcome\n\nRun a kernel.\n".into(),
    };
    assert!(matches!(
        store.create_project(create(PROJECT, "../outside")),
        Err(WriteError::InvalidDocument(_))
    ));
    let document = store.create_project(create(PROJECT, "rust-os")).unwrap();
    let snapshot = Vault::load(root.path(), UTC).unwrap();
    assert!(document.path.ends_with("projects/rust-os/project.md"));
    assert_eq!(snapshot.revision(PROJECT), Some(&document.revision));
    assert_eq!(snapshot.outline()[0].title, "Rust OS");
    let original = fs::read(&document.path).unwrap();
    assert!(matches!(
        store.create_project(create(PROJECT, "other")),
        Err(WriteError::DuplicateId { id: PROJECT })
    ));
    assert!(matches!(
        store.create_project(create(TASK, "rust-os")),
        Err(WriteError::DestinationExists { .. })
    ));
    assert_eq!(fs::read(&document.path).unwrap(), original);
}

#[test]
fn create_work_unit_checks_parent_revision_and_candidate_dag() {
    let fixture = Fixture::new();
    fixture.set_unit(PREREQUISITE, "status: todo\n");
    for depends_on in [vec![CAPTURED], vec![UNIT], vec![PREREQUISITE; 2]] {
        assert!(matches!(
            fixture
                .store()
                .create_work_unit(fixture.new_unit(depends_on)),
            Err(WriteError::InvalidDocument(_))
        ));
        assert_eq!(fixture.snapshot().source(UNIT), None);
    }
    let stale = fixture.new_unit(vec![PREREQUISITE]);
    let task = fixture.snapshot().source(TASK).unwrap().to_owned();
    let mut edited = fs::read_to_string(&task).unwrap();
    edited.push_str("\nTask notes\n");
    fs::write(task, edited).unwrap();
    assert!(matches!(
        fixture.store().create_work_unit(stale),
        Err(WriteError::StaleRevision { id: TASK })
    ));
    let result = fixture
        .store()
        .create_work_unit(fixture.new_unit(vec![PREREQUISITE]))
        .unwrap();
    assert!(result.path.ends_with(format!("units/{UNIT}.md")));
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.revision(UNIT), Some(&result.revision));
    let graph = snapshot.task_graph();
    assert_eq!(graph.order(), &[PREREQUISITE, UNIT]);
    assert_eq!(graph.edges().collect::<Vec<_>>(), [(PREREQUISITE, UNIT)]);
    assert!(
        snapshot
            .outline()
            .iter()
            .any(|row| row.id == UNIT && row.blocked)
    );
}

#[test]
fn capture_creates_a_typed_task_in_the_project_directory() {
    let fixture = Fixture::new();
    let project_before = fs::read(&fixture.project).unwrap();
    let result = fixture.store().capture_task(fixture.capture()).unwrap();
    assert_eq!(result.id, CAPTURED);
    assert_eq!(
        result.path,
        fixture
            .project
            .with_file_name(format!("tasks/{CAPTURED}.md"))
    );
    let content = fs::read_to_string(&result.path).unwrap();
    assert!(content.ends_with("# Task: [draft]\n\n## Notes\n\n```yaml\n---\n```\n"));
    assert!(content.contains("priority: high"));
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.revision(CAPTURED), Some(&result.revision));
    assert!(
        snapshot
            .outline()
            .iter()
            .any(|row| row.id == CAPTURED && row.depth == 1)
    );
    assert_eq!(fs::read(&fixture.project).unwrap(), project_before);
}

#[test]
fn capture_rejects_a_stale_project_revision() {
    let fixture = Fixture::new();
    let request = fixture.capture();
    let mut content = fs::read_to_string(&fixture.project).unwrap();
    content.push_str("\nExternally edited.\n");
    fs::write(&fixture.project, content).unwrap();
    assert!(matches!(
        fixture.store().capture_task(request),
        Err(WriteError::StaleRevision { id: PROJECT })
    ));
    assert!(fixture.snapshot().source(CAPTURED).is_none());
}

#[test]
fn inbox_capture_and_triage_preserve_content_and_use_revisions() {
    let fixture = Fixture::new();
    let captured = fixture
        .store()
        .capture_inbox_entry(CaptureInboxEntry {
            entry: InboxEntry {
                id: INBOX,
                filed_work_id: None,
                captured_at: "2026-11-20T12:00:00Z".parse().unwrap(),
                project_id: None,
                tags: vec!["idea".into()],
            },
            title: "Unsorted idea".into(),
            body: "## Notes\n\nKeep this verbatim.\n".into(),
        })
        .unwrap();
    assert!(captured.path.ends_with(format!("inbox/{INBOX}.md")));
    let captured_source = fs::read(&captured.path).unwrap();
    let snapshot = fixture.snapshot();
    let triaged = fixture
        .store()
        .triage_inbox_entry(TriageInboxEntry {
            id: INBOX,
            project_id: PROJECT,
            expected_revision: snapshot.revision(INBOX).unwrap().clone(),
        })
        .unwrap();
    let after = fs::read_to_string(&triaged.path).unwrap();
    assert!(after.contains(&format!("project_id: {PROJECT}")));
    assert!(after.ends_with("Keep this verbatim.\n"));
    assert_eq!(
        fixture
            .snapshot()
            .inbox_entries()
            .next()
            .unwrap()
            .data
            .project_id,
        Some(PROJECT)
    );
    let task_id = fixture
        .snapshot()
        .inbox_entries()
        .next()
        .unwrap()
        .data
        .task_id();
    let task_path = fixture
        .project
        .parent()
        .unwrap()
        .join("tasks")
        .join(format!("{task_id}.md"));
    let task_source = fs::read_to_string(&task_path).unwrap();
    assert!(task_source.contains("schema: mcbtodo.task/v1"));
    assert!(task_source.ends_with("Keep this verbatim."));

    // Model a crash after Task publication but before Inbox metadata changed.
    fs::write(&captured.path, captured_source).unwrap();
    let retry_revision = fixture.snapshot().revision(INBOX).unwrap().clone();
    let retried = fixture
        .store()
        .triage_inbox_entry(TriageInboxEntry {
            id: INBOX,
            project_id: PROJECT,
            expected_revision: retry_revision,
        })
        .unwrap();
    assert_eq!(retried.revision, triaged.revision);
    assert_eq!(fs::read_to_string(task_path).unwrap(), task_source);

    let conflicting_revision = fixture.snapshot().revision(INBOX).unwrap().clone();
    let task_path = fixture
        .project
        .parent()
        .unwrap()
        .join("tasks")
        .join(format!("{task_id}.md"));
    fs::write(
        &task_path,
        task_source.replace("Keep this verbatim.", "Edited task"),
    )
    .unwrap();
    assert!(matches!(
        fixture.store().triage_inbox_entry(TriageInboxEntry {
            id: INBOX,
            project_id: PROJECT,
            expected_revision: conflicting_revision,
        }),
        Err(WriteError::DestinationExists { .. })
    ));
}

#[test]
fn capture_rejects_an_existing_destination_with_a_different_id() {
    let fixture = Fixture::new();
    let dest = fixture
        .project
        .with_file_name(format!("tasks/{CAPTURED}.md"));
    let original = format!(
        "---\nschema: mcbtodo.task/v1\nid: {PREREQUISITE}\nproject_id: {PROJECT}\n---\n\n# Unrelated task\n"
    );
    fs::write(&dest, &original).unwrap();
    assert!(matches!(
        fixture.store().capture_task(fixture.capture()),
        Err(WriteError::DestinationExists { .. })
    ));
    assert_eq!(fs::read_to_string(dest).unwrap(), original);
}

#[test]
fn complete_changes_only_status_and_unblocks_dependents() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(
        UNIT,
        "# front matter note\n\"status\": 'in_progress' # preserve this\nextra:\n  status: custom\n  text: |\n    extra body\n",
    );
    let original = original.replace("# Unit", "# 单元  ").replace('\n', "\r\n");
    fs::write(&fixture.unit, &original).unwrap();
    fixture.set_unit(PREREQUISITE, &format!("depends_on: [{UNIT}]\n"));
    assert!(
        fixture
            .snapshot()
            .outline()
            .iter()
            .find(|row| row.id == PREREQUISITE)
            .unwrap()
            .blocked
    );
    let request = fixture.complete();
    let old = request.expected_revision.clone();
    let result = fixture.store().complete_work_unit(request).unwrap();
    assert_ne!(result.revision, old);
    assert_eq!(
        fs::read_to_string(&fixture.unit).unwrap(),
        original.replace("'in_progress'", "'completed'")
    );
    let snapshot = fixture.snapshot();
    assert_eq!(snapshot.revision(UNIT), Some(&result.revision));
    assert!(
        !snapshot
            .outline()
            .iter()
            .find(|row| row.id == PREREQUISITE)
            .unwrap()
            .blocked
    );
}

#[test]
fn complete_inserts_missing_status_without_editing_the_body() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "extra: keep\n");
    fixture
        .store()
        .complete_work_unit(fixture.complete())
        .unwrap();
    let updated = fs::read_to_string(&fixture.unit).unwrap();
    assert_eq!(updated.matches("status: completed\n").count(), 1);
    assert_eq!(updated.replace("status: completed\n", ""), original);
}

#[test]
fn complete_rechecks_prerequisites_even_with_a_current_unit_revision() {
    let fixture = Fixture::new();
    fixture.set_unit(PREREQUISITE, "status: completed\n");
    let original = fixture.set_unit(UNIT, &format!("depends_on: [{PREREQUISITE}]\n"));
    let request = fixture.complete();
    fixture.set_unit(PREREQUISITE, "status: todo\n");
    assert!(matches!(
        fixture.store().complete_work_unit(request),
        Err(WriteError::Blocked { id: UNIT })
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
    assert!(
        fixture
            .store()
            .work_unit_completed_events()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn complete_rejects_a_new_cycle_before_writing() {
    let fixture = Fixture::new();
    fixture.set_unit(PREREQUISITE, "status: completed\n");
    let original = fixture.set_unit(UNIT, &format!("depends_on: [{PREREQUISITE}]\n"));
    let request = fixture.complete();
    fixture.set_unit(PREREQUISITE, &format!("depends_on: [{UNIT}]\n"));
    assert!(matches!(
        fixture.store().complete_work_unit(request),
        Err(WriteError::InvalidVault(_))
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
}

#[test]
fn complete_does_not_publish_when_the_event_store_is_unavailable() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "status: todo\n");
    fs::create_dir(fixture.root.path().join(".mcbtodo-events.sqlite3")).unwrap();
    assert!(matches!(
        fixture.store().complete_work_unit(fixture.complete()),
        Err(WriteError::Storage(_))
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
}

#[test]
fn complete_does_not_overwrite_a_human_body_edit() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "status: todo\n");
    let request = fixture.complete();
    let edited = format!("{original}\nHuman edit.\n");
    fs::write(&fixture.unit, &edited).unwrap();
    assert_ne!(
        request.expected_revision.digest(),
        fixture.snapshot().revision(UNIT).unwrap().digest()
    );
    assert!(matches!(
        fixture.store().complete_work_unit(request),
        Err(WriteError::StaleRevision { id: UNIT })
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), edited);
    assert!(
        fixture
            .store()
            .work_unit_completed_events()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn workflow_binding_round_trips_with_stale_and_noop_checks() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(
        UNIT,
        "workflow_revision: null # pinned\ncustom: {keep: yes}\n",
    );
    let hash: WorkflowRevisionHash = "1".repeat(64).parse().unwrap();
    let stale = fixture.complete();
    let request = |expected_revision| BindWorkflow {
        work_unit_id: UNIT,
        workflow_revision: hash.clone(),
        expected_revision,
    };
    let store = fixture.store();
    let written = store
        .bind_workflow(request(stale.expected_revision.clone()))
        .unwrap();
    assert_eq!(
        fs::read_to_string(&fixture.unit).unwrap(),
        original.replace("null # pinned", &format!("'{hash}' # pinned"))
    );
    assert_eq!(
        fixture
            .snapshot()
            .work_unit(UNIT)
            .unwrap()
            .data
            .workflow_revision,
        Some(hash.clone())
    );
    assert!(matches!(
        store.bind_workflow(request(stale.expected_revision)),
        Err(WriteError::StaleRevision { id: UNIT })
    ));
    assert_eq!(
        store
            .bind_workflow(request(written.revision.clone()))
            .unwrap()
            .revision,
        written.revision
    );
}

#[test]
fn vault_rejects_malformed_workflow_revisions_and_evidence() {
    let fixture = Fixture::new();
    for metadata in [
        "workflow_revision: not-a-published-hash\n",
        "evidence: [{run_id: no, step_index: 0}]\n",
        "evidence: [{run_id: 00000000-0000-4000-8000-000000000005, step_index: -1}]\n",
    ] {
        fixture.set_unit(UNIT, metadata);
        assert!(Vault::load(fixture.root.path(), UTC).is_err(), "{metadata}");
    }
}

#[test]
fn binding_an_empty_workflow_field_preserves_its_comment() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "workflow_revision: # keep\n");
    let hash: WorkflowRevisionHash = "a".repeat(64).parse().unwrap();
    fixture
        .store()
        .bind_workflow(BindWorkflow {
            work_unit_id: UNIT,
            workflow_revision: hash.clone(),
            expected_revision: fixture.complete().expected_revision,
        })
        .unwrap();
    assert_eq!(
        fs::read_to_string(&fixture.unit).unwrap(),
        original.replace(
            "workflow_revision:",
            &format!("workflow_revision: '{hash}'")
        )
    );
}

#[test]
fn dependency_edit_preserves_crlf_comments_and_markdown_and_checks_revisions() {
    let fixture = Fixture::new();
    fixture.set_unit(PREREQUISITE, "status: completed\n");
    let original = fixture
        .set_unit(UNIT, "depends_on: [] # reviewed\ncustom: [keep, exact]\n")
        .replace('\n', "\r\n");
    fs::write(&fixture.unit, &original).unwrap();
    let expected_revision = fixture.snapshot().revision(UNIT).unwrap().clone();
    let store = fixture.store();
    store
        .set_work_unit_dependencies(SetWorkUnitDependencies {
            work_unit_id: UNIT,
            depends_on: vec![PREREQUISITE],
            expected_revision: expected_revision.clone(),
        })
        .unwrap();
    let updated = fs::read_to_string(&fixture.unit).unwrap();
    assert!(updated.contains(&format!("depends_on: [{PREREQUISITE}] # reviewed\r\n")));
    assert!(updated.ends_with("custom: [keep, exact]\r\n---\r\n\r\n# Unit\r\n\r\nBody\r\n"));
    assert_eq!(
        fixture.snapshot().work_unit(UNIT).unwrap().data.depends_on,
        [PREREQUISITE]
    );
    assert!(matches!(
        store.set_work_unit_dependencies(SetWorkUnitDependencies {
            work_unit_id: UNIT,
            depends_on: Vec::new(),
            expected_revision,
        }),
        Err(WriteError::StaleRevision { id: UNIT })
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), updated);
}

#[test]
fn dependency_edit_rejects_invalid_edges_and_cycles_without_writing() {
    let fixture = Fixture::new();
    fixture.set_unit(PREREQUISITE, "status: todo\n");
    let original = fixture.set_unit(UNIT, "depends_on: []\n");
    let store = fixture.store();
    for depends_on in [
        vec![UNIT],
        vec![Id::from_u128(99)],
        vec![PREREQUISITE, PREREQUISITE],
    ] {
        let error = store
            .set_work_unit_dependencies(SetWorkUnitDependencies {
                work_unit_id: UNIT,
                depends_on,
                expected_revision: fixture.snapshot().revision(UNIT).unwrap().clone(),
            })
            .unwrap_err();
        assert!(matches!(error, WriteError::InvalidDocument(_)));
        assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
    }
    fixture.set_unit(PREREQUISITE, &format!("depends_on: [{UNIT}]\n"));
    let error = store
        .set_work_unit_dependencies(SetWorkUnitDependencies {
            work_unit_id: UNIT,
            depends_on: vec![PREREQUISITE],
            expected_revision: fixture.snapshot().revision(UNIT).unwrap().clone(),
        })
        .unwrap_err();
    assert!(matches!(error, WriteError::InvalidDocument(_)));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
}

#[test]
fn complete_appends_evidence_once_and_preserves_existing_markdown() {
    let fixture = Fixture::new();
    let original = fixture
        .set_unit(
            UNIT,
            &format!(
                "status: 'todo' # keep\nevidence: # keep sequence\n  - run_id: {TASK}\n    step_index: 0 # keep old ref\ncustom: [one, two]\n"
            ),
        )
        .replace('\n', "\r\n");
    fs::write(&fixture.unit, &original).unwrap();
    let old = EvidenceRef {
        run_id: TASK,
        step_index: 0,
    };
    let new = EvidenceRef {
        run_id: CAPTURED,
        step_index: 2,
    };
    let store = fixture.store();
    let written = store
        .complete_work_unit_with_evidence(fixture.complete(), &[old, new, new])
        .unwrap();
    let snapshot = fixture.snapshot();
    let unit = &snapshot.work_unit(UNIT).unwrap().data;
    assert_eq!(unit.status, WorkUnitStatus::Completed);
    assert_eq!(unit.evidence, [old, new]);
    let updated = fs::read_to_string(&fixture.unit).unwrap();
    let added = updated
        .lines()
        .find(|line| line.contains(&CAPTURED.to_string()))
        .unwrap();
    assert_eq!(
        updated.replace(&format!("{added}\r\n"), ""),
        original.replace("'todo'", "'completed'")
    );
    assert_eq!(
        store
            .complete_work_unit_with_evidence(fixture.complete(), &[new])
            .unwrap()
            .revision,
        written.revision
    );
    let events = fixture.store().work_unit_completed_events().unwrap();
    let [event] = events.as_slice() else {
        panic!("expected one completion event, got {events:?}");
    };
    assert_eq!(event.work_unit_id, UNIT);
    assert_eq!(event.project_id, PROJECT);
    assert_eq!(event.parent_task_id, TASK);
    assert_eq!(event.previous_status, WorkUnitStatus::Todo);
    assert_eq!(event.evidence, [old, new]);

    let later = EvidenceRef {
        step_index: 3,
        ..new
    };
    store
        .complete_work_unit_with_evidence(fixture.complete(), &[later])
        .unwrap();
    assert_eq!(
        fixture.snapshot().work_unit(UNIT).unwrap().data.evidence,
        [old, new, later]
    );
    assert_eq!(
        fixture.store().work_unit_completed_events().unwrap(),
        events
    );
}

#[test]
fn rejected_evidence_completion_never_publishes_the_status_edit() {
    let fixture = Fixture::new();
    let source = fixture.set_unit(
        UNIT,
        "status: todo\nevidence: &shared []\ncustom: *shared\n",
    );
    let result = fixture.store().complete_work_unit_with_evidence(
        fixture.complete(),
        &[EvidenceRef {
            run_id: CAPTURED,
            step_index: 0,
        }],
    );
    assert!(matches!(result, Err(WriteError::InvalidDocument(_))));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), source);
    assert!(
        fixture
            .store()
            .work_unit_completed_events()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn competing_completions_use_the_revision_under_the_same_lock() {
    let fixture = Fixture::new();
    fixture.set_unit(UNIT, "status: todo\n");
    let barrier = Barrier::new(2);
    thread::scope(|scope| {
        let launch = || {
            let store = fixture.store();
            let request = fixture.complete();
            let barrier = &barrier;
            scope.spawn(move || {
                barrier.wait();
                store.complete_work_unit(request)
            })
        };
        let first = launch();
        let second = launch();
        let outcomes = [first.join().unwrap(), second.join().unwrap()];
        assert_eq!(outcomes.iter().filter(|result| result.is_ok()).count(), 1);
        assert!(
            outcomes
                .iter()
                .any(|result| matches!(result, Err(WriteError::StaleRevision { id: UNIT })))
        );
    });
    assert_eq!(
        fixture.store().work_unit_completed_events().unwrap().len(),
        1
    );
}

#[test]
fn capture_creates_the_tasks_directory_when_missing() {
    let fixture = Fixture::new();
    let tasks = fixture.project.with_file_name("tasks");
    fs::remove_dir_all(&tasks).unwrap();
    let result = fixture.store().capture_task(fixture.capture()).unwrap();
    assert_eq!(result.path.parent(), Some(tasks.as_path()));
    assert!(result.path.is_file());
}

#[test]
fn capture_rejects_duplicate_ids_across_document_kinds() {
    let fixture = Fixture::new();
    fixture.set_unit(UNIT, "status: todo\n");
    let mut request = fixture.capture();
    request.task.id = UNIT;
    assert!(matches!(
        fixture.store().capture_task(request),
        Err(WriteError::DuplicateId { id: UNIT })
    ));
    assert_eq!(
        fixture.snapshot().source(UNIT),
        Some(fixture.unit.as_path())
    );
}

#[test]
fn capture_rejects_a_multiline_title_without_creating_a_file() {
    let fixture = Fixture::new();
    let mut request = fixture.capture();
    request.title = "Title\n## A second line".into();
    assert!(matches!(
        fixture.store().capture_task(request),
        Err(WriteError::InvalidDocument(_))
    ));
    assert!(fixture.snapshot().source(CAPTURED).is_none());
}

#[test]
fn complete_preserves_flow_mapping_and_status_alias_definition() {
    let fixture = Fixture::new();
    let source = format!(
        "---\n{{schema: mcbtodo.work-unit/v1, id: {UNIT}, project_id: {PROJECT}, parent_task_id: {TASK}, note: &state todo, status: *state}}\n---\n\n# Unit\n"
    );
    fs::write(&fixture.unit, &source).unwrap();
    fixture
        .store()
        .complete_work_unit(fixture.complete())
        .unwrap();
    assert_eq!(
        fs::read_to_string(&fixture.unit).unwrap(),
        source.replace("status: *state", "status: completed")
    );
}

#[test]
fn complete_preserves_block_scalar_indicator_comment() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "status: |- # status comment\n  in_progress\n");
    fixture
        .store()
        .complete_work_unit(fixture.complete())
        .unwrap();
    assert_eq!(
        fs::read_to_string(&fixture.unit).unwrap(),
        original.replace("  in_progress\n", "  completed\n")
    );
}

#[test]
fn complete_rejects_shared_status_anchors_without_changing_extra_metadata() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "status: &state todo\nextra: *state\n");
    assert!(matches!(
        fixture.store().complete_work_unit(fixture.complete()),
        Err(WriteError::InvalidDocument(_))
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
}

#[test]
fn complete_does_not_rewrite_an_already_completed_unit() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "status: 'completed' # keep\n");
    let request = fixture.complete();
    let revision = request.expected_revision.clone();
    let result = fixture.store().complete_work_unit(request).unwrap();
    assert_eq!(result.revision, revision);
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
    assert!(
        fixture
            .store()
            .work_unit_completed_events()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn complete_does_not_reopen_a_cancelled_unit() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "status: cancelled\n");
    assert!(matches!(
        fixture.store().complete_work_unit(fixture.complete()),
        Err(WriteError::Cancelled { id: UNIT })
    ));
    assert_eq!(fs::read_to_string(&fixture.unit).unwrap(), original);
    assert!(
        fixture
            .store()
            .work_unit_completed_events()
            .unwrap()
            .is_empty()
    );
}

#[cfg(unix)]
#[test]
fn capture_rejects_a_symlinked_tasks_directory() {
    let fixture = Fixture::new();
    let request = fixture.capture();
    let outside = tempfile::tempdir().unwrap();
    let tasks = fixture.project.with_file_name("tasks");
    fs::remove_dir_all(&tasks).unwrap();
    std::os::unix::fs::symlink(outside.path(), tasks).unwrap();
    assert!(matches!(
        fixture.store().capture_task(request),
        Err(WriteError::InvalidVault(_))
    ));
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn complete_rejects_a_symlinked_work_unit() {
    let fixture = Fixture::new();
    let original = fixture.set_unit(UNIT, "status: todo\n");
    let request = fixture.complete();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("external.md");
    fs::write(&target, &original).unwrap();
    fs::remove_file(&fixture.unit).unwrap();
    std::os::unix::fs::symlink(&target, &fixture.unit).unwrap();
    assert!(matches!(
        fixture.store().complete_work_unit(request),
        Err(WriteError::InvalidVault(_))
    ));
    assert_eq!(fs::read_to_string(target).unwrap(), original);
}
