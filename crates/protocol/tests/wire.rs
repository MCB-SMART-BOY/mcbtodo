use std::io::Cursor;

use mcbtodo_protocol::{ProtocolError, Request, wire};

#[test]
fn native_work_item_dependency_edit_is_additive_and_requires_a_uuid() {
    use serde_json::json;

    let item = "00000000-0000-4000-8000-000000000011";
    let prerequisite = "00000000-0000-4000-8000-000000000012";
    let native = json!({
        "command": "edit_work_item_dependency",
        "item_id": item,
        "revision": "observed",
        "edit": {"operation": "add", "prerequisite_id": prerequisite},
    });
    let legacy = json!({
        "command": "set_work_unit_dependencies",
        "target": item,
        "revision": "observed",
        "prerequisites": [prerequisite],
    });
    for value in [native.clone(), legacy] {
        let decoded: Request = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), value);
    }
    for invalid in [json!(null), json!("invalid")] {
        let mut request = native.clone();
        request["edit"]["prerequisite_id"] = invalid;
        assert!(serde_json::from_value::<Request>(request).is_err());
    }
}

#[test]
fn calendar_occurrences_round_trip_without_changing_the_json_shape() {
    use mcbtodo_protocol::Response;
    use serde_json::json;

    let body = json!({
        "result": "calendar",
        "items": [
            {"id": "00000000-0000-0000-0000-000000000001",
             "title": "跨月活动", "kind": "event", "busy": true,
             "occurrence": {"kind": "date_span", "start": "2026-11-30", "through": "2026-12-01"}},
            {"id": "00000000-0000-0000-0000-000000000002",
             "title": "Repeated hour", "kind": "time_block", "busy": true,
             "occurrence": {"kind": "date_time_span", "timezone": "America/New_York",
                            "start": "2026-11-01T01:50:00-04:00", "end": "2026-11-01T01:10:00-05:00"}},
            {"id": "00000000-0000-0000-0000-000000000003",
             "title": "截止日期", "kind": "deadline", "busy": false,
             "occurrence": {"kind": "date", "value": "2026-11-30"}},
            {"id": "00000000-0000-0000-0000-000000000004",
             "title": "Timed deadline", "kind": "deadline", "busy": false,
             "occurrence": {"kind": "date_time", "value": "2026-12-01T00:00:00+08:00",
                            "timezone": "Asia/Shanghai"}}
        ]
    });
    let decoded: Response = serde_json::from_value(body.clone()).unwrap();
    let mut frame = Vec::new();
    wire::write(&mut frame, &decoded).unwrap();
    let response: Response = wire::read(&mut Cursor::new(frame)).unwrap();
    assert_eq!(serde_json::to_value(response).unwrap(), body);
}

#[test]
fn notification_page_json_stays_compatible_with_existing_clients() -> serde_json::Result<()> {
    use mcbtodo_protocol::Response;
    use serde_json::json;

    let run = "00000000-0000-0000-0000-000000000001";
    let notification = "00000000-0000-0000-0000-000000000002";
    let reminder = "00000000-0000-0000-0000-000000000003";
    let now = "2026-11-22T00:00:00Z";
    for body in [
        json!({
            "result": "notifications",
            "notifications": [{
                "run_id": run, "revision": "published", "schedule_id": null,
                "state": "outcome_unknown", "finished_at": now, "detail": "interrupted",
            }],
            "next_before": run,
        }),
        json!({
            "result": "reminder_notifications",
            "notifications": [{
                "id": notification, "reminder_id": reminder, "target_id": null,
                "title": "提醒", "scheduled_at": now, "created_at": now,
            }],
            "next_before": null,
        }),
    ] {
        let decoded: Response = serde_json::from_value(body.clone())?;
        assert_eq!(serde_json::to_value(decoded)?, body);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn client_sends_a_typed_request_and_returns_the_remote_error() {
    use mcbtodo_protocol::{ErrorCode, Response, request};
    use std::os::unix::net::UnixListener;
    use std::thread;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s");
    let listener = UnixListener::bind(&path).unwrap();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        assert_eq!(wire::read::<Request>(&mut stream).unwrap(), Request::Pause);
        wire::write(
            &mut stream,
            &Response::Error {
                code: ErrorCode::Conflict,
                message: "conflict".to_owned(),
            },
        )
        .unwrap();
    });
    assert_eq!(
        request(path, Request::Pause).unwrap(),
        Response::Error {
            code: ErrorCode::Conflict,
            message: "conflict".to_owned(),
        }
    );
    handle.join().unwrap();
}

#[test]
fn rejects_an_oversized_frame_before_reading_its_body() {
    assert!(matches!(
        wire::read::<Request>(&mut Cursor::new(u32::MAX.to_be_bytes())),
        Err(ProtocolError::FrameSize(_))
    ));
}

#[test]
fn reject_missing_contract_before_dispatching_a_valid_request() {
    let json = br#"{"body":{"command":"status"}}"#;
    let mut contents = u32::try_from(json.len()).unwrap().to_be_bytes().to_vec();
    contents.extend_from_slice(json);
    assert!(matches!(
        wire::read::<Request>(&mut Cursor::new(contents)),
        Err(ProtocolError::Json(_))
    ));
}

#[test]
fn rejection_is_readable_by_legacy_peers_but_never_an_admissible_reply() {
    let mut bytes = Vec::new();
    wire::reject_version(&mut bytes).unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes[4..]).unwrap();
    assert_eq!(
        value,
        serde_json::json!({"protocol_version": 13, "body": null})
    );
    assert!(matches!(
        wire::read::<serde_json::Value>(&mut bytes.as_slice()),
        Err(ProtocolError::UnsupportedContract)
    ));
    assert!(matches!(
        wire::read_reply(&mut bytes.as_slice()),
        Err(ProtocolError::UnsupportedContract)
    ));
}

#[test]
fn reject_obsolete_protocol_before_dispatching_a_valid_request() {
    let json = br#"{"protocol_version":1,"body":{"command":"status"}}"#;
    let mut contents = u32::try_from(json.len()).unwrap().to_be_bytes().to_vec();
    contents.extend_from_slice(json);
    assert!(matches!(
        wire::read::<Request>(&mut Cursor::new(contents)),
        Err(ProtocolError::UnsupportedVersion(1))
    ));
}

#[test]
fn workspace_ipc_thirteen_rejects_legacy_frames_on_both_paths() {
    let mut frame = Vec::new();
    wire::write(&mut frame, &Request::Status).unwrap();
    let envelope: serde_json::Value = serde_json::from_slice(&frame[4..]).unwrap();
    assert_eq!(envelope["protocol_version"], 13);
    assert_eq!(
        envelope["workspace_contract"],
        "segments-v2.plan-set-v2.vault-v1.errors-v1"
    );

    // IPC 8 predates management tickets. IPC 9/10 lack segments or citations.
    // Vault used IPC 11 without a profile, Phase 4 used a schedule-only profile.
    for version in [8, 9, 10, 11, 12] {
        let mut old = serde_json::json!({"protocol_version":version,"body":{"command":"status"}});
        for profile in [
            None,
            Some("segments-v2.plan-set-v1"),
            Some("segments-v2.plan-set-v1.vault-v1"),
        ] {
            if let Some(profile) = profile {
                old["workspace_contract"] = profile.into();
            }
            let bytes = serde_json::to_vec(&old).unwrap();
            let mut frame = (bytes.len() as u32).to_be_bytes().to_vec();
            frame.extend_from_slice(&bytes);
            for err in [
                wire::read::<Request>(&mut frame.as_slice()).unwrap_err(),
                wire::read_reply(&mut frame.as_slice()).unwrap_err(),
            ] {
                assert!(matches!(err, ProtocolError::UnsupportedVersion(v) if v == version));
            }
        }
    }
}

#[test]
fn reports_version_before_decoding_an_unknown_request() {
    let json = br#"{"protocol_version":14,"body":{"command":"future_command"}}"#;
    let mut contents = u32::try_from(json.len()).unwrap().to_be_bytes().to_vec();
    contents.extend_from_slice(json);
    assert!(matches!(
        wire::read::<Request>(&mut Cursor::new(contents)),
        Err(ProtocolError::UnsupportedVersion(14))
    ));
}

#[test]
fn workflow_messages_round_trip_over_the_versioned_wire() {
    use mcbtodo_protocol::{
        Response,
        workflow::{RunState, RunSummary, WorkflowRequest, WorkflowResponse},
    };
    use uuid::Uuid;

    let run_id = Uuid::nil();
    let revision = "a".repeat(64);
    let request = Request::Workflow(WorkflowRequest::Enqueue {
        run_id,
        revision: revision.clone(),
        due_at: None,
    });
    let response = Response::Workflow(WorkflowResponse::Run(RunSummary {
        id: run_id,
        revision,
        due_at: None,
        schedule_id: None,
        source_run_id: None,
        source_event_id: None,
        state: RunState::Pending,
        current_node: None,
        step_count: 0,
        detail: None,
        resolution: None,
    }));
    let mut buffer = Vec::new();
    wire::write(&mut buffer, &request).unwrap();
    assert_eq!(
        wire::read::<Request>(&mut buffer.as_slice()).unwrap(),
        request
    );
    buffer.clear();
    wire::write(&mut buffer, &response).unwrap();
    assert_eq!(
        wire::read::<Response>(&mut buffer.as_slice()).unwrap(),
        response
    );
}

#[test]
fn approval_review_survives_framing_and_legacy_decisions_have_no_review() {
    use mcbtodo_protocol::workflow::WorkflowRequest;
    use uuid::Uuid;

    let review = "a".repeat(64);
    let request = Request::Workflow(WorkflowRequest::Decide {
        run_id: Uuid::nil(),
        node: "review".into(),
        approved: true,
        review: Some(review.clone()),
    });
    let mut buffer = Vec::new();
    wire::write(&mut buffer, &request).unwrap();
    assert_eq!(
        wire::read::<Request>(&mut buffer.as_slice()).unwrap(),
        request
    );

    let mut body = serde_json::to_value(request).unwrap();
    assert_eq!(body["review"], review);
    body.as_object_mut().unwrap().remove("review");
    assert_eq!(
        serde_json::from_value::<Request>(body).unwrap(),
        Request::Workflow(WorkflowRequest::Decide {
            run_id: Uuid::nil(),
            node: "review".into(),
            approved: true,
            review: None,
        })
    );

    let rejection = Request::Workflow(WorkflowRequest::Decide {
        run_id: Uuid::nil(),
        node: "review".into(),
        approved: false,
        review: None,
    });
    let body = serde_json::to_value(&rejection).unwrap();
    assert!(!body.as_object().unwrap().contains_key("review"));
    assert_eq!(serde_json::from_value::<Request>(body).unwrap(), rejection);
}

#[test]
fn cron_schedule_preserves_the_stored_and_wire_json_shape() {
    use mcbtodo_protocol::workflow::{Fold, Missed, Trigger};

    let json = serde_json::json!({
        "kind": "cron",
        "expression": "30 1 * * *",
        "timezone": "America/New_York",
        "fold": "both"
    });
    let trigger = Trigger::Cron {
        expression: "30 1 * * *".into(),
        timezone: "America/New_York".into(),
        fold: Fold::Both,
    };
    assert_eq!(
        serde_json::from_value::<Trigger>(json.clone()).unwrap(),
        trigger
    );
    assert_eq!(serde_json::to_value(trigger).unwrap(), json);
    let json = serde_json::json!({"policy": "replay_limited", "limit": 16});
    let missed = Missed::ReplayLimited { limit: 16 };
    assert_eq!(
        serde_json::from_value::<Missed>(json.clone()).unwrap(),
        missed
    );
    assert_eq!(serde_json::to_value(missed).unwrap(), json);
}

#[test]
fn completion_schedule_is_a_workflow_wire_request() {
    let trigger = serde_json::json!({
        "kind": "work_unit_completed",
        "work_unit_id": "00000000-0000-0000-0000-000000000003"
    });
    let request: mcbtodo_protocol::workflow::WorkflowRequest =
        serde_json::from_value(serde_json::json!({
            "operation": "add_schedule",
            "id": "00000000-0000-0000-0000-000000000004",
            "revision": "a".repeat(64),
            "trigger": trigger,
            "missed": {"policy": "skip"},
            "overlap": "queue"
        }))
        .expect("WorkUnit completion trigger should be accepted on the wire");
    let mut bytes = Vec::new();
    wire::write(&mut bytes, &Request::Workflow(request.clone())).unwrap();
    assert_eq!(
        wire::read::<Request>(&mut bytes.as_slice()).unwrap(),
        Request::Workflow(request)
    );
}

#[test]
fn schedule_response_preserves_the_persisted_summary_shape() {
    use mcbtodo_protocol::workflow::{ScheduleSummary, WorkflowResponse};

    let stored = serde_json::json!({
        "id": "00000000-0000-0000-0000-000000000004",
        "revision": "a".repeat(64),
        "trigger": {"kind": "dependency", "upstream_revision": "b".repeat(64)},
        "missed": {"policy": "skip"},
        "overlap": "queue",
        "next_at": null,
        "enabled": true,
        "missed_occurrences": 0,
        "overlap_skipped": 0
    });
    let summary: ScheduleSummary = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(summary.cascade_skipped, 0);
    assert_eq!(serde_json::to_value(&summary).unwrap(), stored);
    let mut expected_response = stored;
    expected_response["type"] = "schedule".into();
    assert_eq!(
        serde_json::to_value(WorkflowResponse::Schedule(summary)).unwrap(),
        expected_response
    );
}

#[test]
fn uncertain_run_resolution_round_trips_over_the_versioned_wire() {
    use mcbtodo_protocol::{
        Request, Response,
        workflow::{ObservedOutcome, RunResolution, WorkflowRequest, WorkflowResponse},
    };
    use uuid::Uuid;

    let request = Request::Workflow(WorkflowRequest::ResolveUnknown {
        run_id: Uuid::nil(),
        outcome: ObservedOutcome::NotStarted,
        note: "Checked the external system.".into(),
    });
    let response = Response::Workflow(WorkflowResponse::Resolution(RunResolution {
        outcome: ObservedOutcome::NotStarted,
        note: "Checked the external system.".into(),
        recorded_at: chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
    }));

    let mut bytes = Vec::new();
    wire::write(&mut bytes, &request).unwrap();
    assert_eq!(
        wire::read::<Request>(&mut bytes.as_slice()).unwrap(),
        request
    );
    bytes.clear();
    wire::write(&mut bytes, &response).unwrap();
    assert_eq!(
        wire::read::<Response>(&mut bytes.as_slice()).unwrap(),
        response
    );
}

#[test]
fn daily_batch_and_single_keep_the_same_cursors_even_across_frames() {
    use mcbtodo_domain::WorkUnitStatus;
    use mcbtodo_protocol::{DailyPage, DailyResult, Response, WorkSummary};
    use uuid::Uuid;
    let item = WorkSummary {
        id: Uuid::nil(),
        title: "段".repeat(32000),
        status: WorkUnitStatus::Todo,
        project: "p".into(),
        task: "t".into(),
        deadline: None,
        blocked: false,
    };
    let single = DailyPage {
        version: Uuid::from_u128(12),
        timezone: "UTC".into(),
        total: 24,
        next_offset: Some(17),
        data: DailyResult::Show {
            item: item.clone(),
            revision: "rev".into(),
            blocks: vec![],
            prerequisites: vec![item],
            dependents: vec![],
        },
    };
    let batch = DailyPage {
        total: 5,
        next_offset: Some(4),
        data: DailyResult::Batch {
            pages: vec![single.clone(); 2],
        },
        ..single.clone()
    };
    for page in [single, batch] {
        let mut bytes = Vec::new();
        wire::write_daily(&mut bytes, Box::new(page.clone())).unwrap();
        assert!(bytes.len() > wire::MAX_FRAME_BYTES as usize);
        assert!(wire::read::<Request>(&mut bytes.as_slice()).is_err());
        assert!(wire::read_reply(&mut &bytes[..bytes.len() - 1]).is_err());
        assert_eq!(
            wire::read_reply(&mut bytes.as_slice()).unwrap(),
            Response::Daily(Box::new(page))
        );
    }
}

#[test]
fn reject_missing_and_wrong_contracts_before_body_decode() {
    for json in [
        r#"{"protocol_version":13,"body":{"command":"status"}}"#,
        r#"{"protocol_version":13,"workspace_contract":"segments-v2.plan-set-v1","body":{"command":"unknown"}}"#,
        r#"{"protocol_version":13,"workspace_contract":"different","body":null}"#,
    ] {
        let mut frame = (json.len() as u32).to_be_bytes().to_vec();
        frame.extend_from_slice(json.as_bytes());
        for err in [
            wire::read::<Request>(&mut frame.as_slice()).unwrap_err(),
            wire::read_reply(&mut frame.as_slice()).unwrap_err(),
        ] {
            assert!(matches!(err, ProtocolError::UnsupportedContract), "{err}");
        }
    }
}
