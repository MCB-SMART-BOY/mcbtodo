use super::{ErrorCode, Id, Request, Response, query, query_input, text};
use mcbtodo_protocol::{DoneBatchReceipt, DoneItem, DoneReceipt, MAX_DONE_TARGETS, Unlocked};

fn receipt() -> DoneBatchReceipt {
    DoneBatchReceipt {
        items: vec![
            DoneItem {
                id: Id::from_u128(1),
                title: "Review notes".into(),
                revision: "a".repeat(64),
                event_id: Some(Id::from_u128(11)),
            },
            DoneItem {
                id: Id::from_u128(2),
                title: "Prepare\nnotes".into(),
                revision: "b".repeat(64),
                event_id: None,
            },
        ],
        unlocked: vec![Unlocked {
            id: Id::from_u128(3),
            title: "Submit\u{1b}[31m notes".into(),
        }],
        projection_warning: None,
    }
}

#[test]
fn done_stdin_submits_one_write_and_reports_the_final_unlocks_once() {
    let (a, b, c) = (Id::from_u128(1), Id::from_u128(2), Id::from_u128(3));
    let input = format!("\r\nReview notes\r\n{b}\n  \n{a}\nReview notes");
    for format in ["--ids", "--plain", "--json"] {
        let (out, requests) = query_input(
            &["done", "--stdin", format, "--no-input"],
            input.as_bytes(),
            [Response::DoneBatch(Box::new(receipt()))],
        );
        assert_eq!(
            requests,
            [Request::DoneBatch {
                targets: vec![
                    "Review notes".into(),
                    b.to_string(),
                    a.to_string(),
                    "Review notes".into()
                ],
            }]
        );
        let body = text(out);
        match format {
            "--json" => {
                let json: serde_json::Value = serde_json::from_str(&body).unwrap();
                assert_eq!(json["schema"], "mcb.done_batch/v1");
                assert_eq!(
                    json["items"],
                    serde_json::to_value(receipt().items).unwrap()
                );
                assert_eq!(
                    json["unlocked"],
                    serde_json::to_value(receipt().unlocked).unwrap()
                );
                assert_eq!(json["projection_warning"], serde_json::Value::Null);
            }
            "--ids" => assert_eq!(body, format!("{c}\n")),
            _ => {
                assert!(body.contains("Completed  Review notes"));
                assert!(body.contains("Already completed  Prepare notes"));
                assert_eq!(body.matches("Newly unlocked (1)").count(), 1);
                assert!(body.contains("Submit [31m notes"));
            }
        }
    }
}

#[test]
fn done_stdin_never_splits_or_submits_an_invalid_input_prefix() {
    for data in [
        "ok\n".repeat(MAX_DONE_TARGETS + 1).into_bytes(),
        format!("ok\n{}", "\"".repeat(32768)).into_bytes(),
        format!("ok\n{}", "x".repeat(65500)).into_bytes(),
        vec![b'o', b'k', b'\n', 0xff],
    ] {
        let (out, calls) = query_input(&["done", "--stdin", "--ids"], &data, []);
        assert!(calls.is_empty() && out.stdout.is_empty());
        assert_eq!(out.status.code(), Some(2), "{out:?}");
    }
    let (out, calls) = query_input(&["done", "--stdin", "--json"], b"  \t\n\r\n", []);
    assert!(calls.is_empty() && text(out).is_empty());
}

#[test]
fn done_stdin_supports_the_target_limit_and_multiframe_receipts() {
    let mut batch = receipt();
    batch.items = (1..=MAX_DONE_TARGETS as u128)
        .map(|n| DoneItem {
            id: Id::from_u128(n),
            title: format!("Item {n}"),
            revision: "e".repeat(64),
            event_id: Some(Id::from_u128(10_000 + n)),
        })
        .collect();
    batch.unlocked.clear();
    let input = batch
        .items
        .iter()
        .map(|it| format!("{}\n", it.id))
        .collect::<String>();
    let (out, calls) = query_input(
        &["done", "--stdin", "--json"],
        input.as_bytes(),
        [Response::DoneBatch(Box::new(batch))],
    );
    assert_eq!(calls.len(), 1);
    let value: serde_json::Value = serde_json::from_str(&text(out)).unwrap();
    assert_eq!(value["items"].as_array().unwrap().len(), MAX_DONE_TARGETS);
}

#[test]
fn done_stdin_no_op_and_committed_projection_failure_have_distinct_outcomes() {
    let targets = format!("Review notes\n{}", Id::from_u128(2));
    let mut batch = receipt();
    batch.projection_warning = Some(mcbtodo_domain::ProjectionWarning::RefreshFailed);
    let (out, _) = query_input(
        &["done", "--stdin", "--ids"],
        targets.as_bytes(),
        [Response::DoneBatch(Box::new(batch.clone()))],
    );
    assert!(out.status.success());
    assert_eq!(out.stdout, format!("{}\n", Id::from_u128(3)).as_bytes());
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("batch complete")
    );

    batch.items[0].event_id = None;
    batch.unlocked.clear();
    batch.projection_warning = None;
    let (out, _) = query_input(
        &["done", "--stdin", "--ids"],
        targets.as_bytes(),
        [Response::DoneBatch(Box::new(batch))],
    );
    assert!(text(out).is_empty());
}

#[test]
fn done_stdin_no_partial_ids_or_retries_on_error_or_inconsistent_receipt() {
    let targets = format!("Review notes\n{}", Id::from_u128(2));
    let mut missing = receipt();
    missing.items.pop();
    let mut transient = receipt();
    transient.unlocked[0].id = Id::from_u128(2);
    let mut no_change = receipt();
    no_change.items[0].event_id = None;
    let mut repeated_event = receipt();
    repeated_event.items[1].event_id = repeated_event.items[0].event_id;
    for (reply, exit) in [
        (
            Response::Error {
                code: ErrorCode::Rejected,
                message: "Incomplete prerequisite".into(),
            },
            4,
        ),
        (
            Response::Error {
                code: ErrorCode::OutcomeUnknown,
                message: "Lost intent".into(),
            },
            7,
        ),
        (Response::DoneBatch(Box::new(missing)), 7),
        (Response::DoneBatch(Box::new(transient)), 7),
        (Response::DoneBatch(Box::new(no_change)), 7),
        (Response::DoneBatch(Box::new(repeated_event)), 7),
        (done(true, 1), 7),
    ] {
        let (out, calls) = query_input(&["done", "--stdin", "--ids"], targets.as_bytes(), [reply]);
        assert!(out.stdout.is_empty());
        assert_eq!(out.status.code(), Some(exit));
        assert_eq!(calls.len(), 1);
    }
}

fn done(completed: bool, count: u128) -> Response {
    Response::Done(Box::new(DoneReceipt {
        id: Id::from_u128(1),
        title: "Review notes".into(),
        revision: "b".repeat(64),
        completed,
        event_id: completed.then(|| Id::from_u128(2)),
        unlocked: (3..3 + count)
            .map(|i| Unlocked {
                id: Id::from_u128(i),
                title: format!("提交\n记录\u{1b}[31m {i}"),
            })
            .collect(),
        projection_warning: None,
    }))
}

#[test]
fn done_submits_the_reviewed_revision_once_and_returns_a_flat_receipt() {
    let id = Id::from_u128(1).to_string();
    let revision = "a".repeat(64);
    let (out, requests) = query(
        &["--no-input", "done", &id, "--revision", &revision, "--json"],
        [done(true, 1)],
    );
    assert_eq!(
        requests,
        [Request::Done {
            target: id.clone(),
            revision: Some(revision)
        }]
    );
    let result: serde_json::Value = serde_json::from_str(&text(out)).unwrap();
    assert_eq!(result["schema"], "mcb.done/v1");
    assert_eq!(result["id"], id);
    assert_eq!(result["completed"], true);
    assert_eq!(result["revision"], "b".repeat(64));
    assert_eq!(result["event_id"], Id::from_u128(2).to_string());
    assert_eq!(result["projection_warning"], serde_json::Value::Null);
    assert_eq!(result["unlocked"][0]["id"], Id::from_u128(3).to_string());
    assert_eq!(result["unlocked"][0]["title"], "提交\n记录\u{1b}[31m 3");
}

#[test]
fn done_titles_are_resolved_in_the_same_submission_and_text_is_terminal_safe() {
    let (out, requests) = query(&["done", "Review notes"], [done(true, 1)]);
    assert_eq!(
        requests,
        [Request::Done {
            target: "Review notes".into(),
            revision: None
        }]
    );
    let body = text(out);
    assert!(body.contains("Completed  Review notes"));
    assert!(body.contains("Newly unlocked (1)"));
    assert!(body.contains("提交 记录 [31m 3"));
    assert!(body.contains(&Id::from_u128(3).to_string()));

    let (out, _) = query(&["done", "Review notes", "--plain"], [done(false, 0)]);
    assert!(text(out).contains("Already completed"));
    let (out, _) = query(&["done", "Review notes", "--ids"], [done(false, 0)]);
    assert!(text(out).is_empty());
}

#[test]
fn done_ids_are_exactly_the_newly_unlocked_ids_even_across_many_frames() {
    let (out, _) = query(
        &["done", "Review notes", "--ids", "--no-input"],
        [done(true, 2048)],
    );
    let ids = (3..2051)
        .map(|i| format!("{}\n", Id::from_u128(i)))
        .collect::<String>();
    assert_eq!(text(out), ids);
}

#[test]
fn failed_projection_refresh_preserves_the_commit_and_keeps_ids_clean() {
    let mut reply = done(true, 1);
    if let Response::Done(receipt) = &mut reply {
        receipt.projection_warning = Some(mcbtodo_domain::ProjectionWarning::RefreshFailed);
    }
    let (out, _) = query(&["done", "Review notes", "--ids"], [reply]);
    assert!(out.status.success());
    assert_eq!(out.stdout, format!("{}\n", Id::from_u128(3)).as_bytes());
    assert!(
        String::from_utf8(out.stderr)
            .unwrap()
            .contains("is complete")
    );
}

#[test]
fn inconsistent_receipts_cannot_feed_downstream_commands() {
    let target = Id::from_u128(1).to_string();
    let other = Id::from_u128(7).to_string();
    let mut missing_event = done(true, 1);
    if let Response::Done(receipt) = &mut missing_event {
        receipt.event_id = None;
    }
    for (id, reply) in [
        (&other, done(true, 1)),
        (&target, missing_event),
        (&target, done(false, 1)),
    ] {
        let (output, _) = query(&["done", id, "--ids"], [reply]);
        assert_eq!(output.status.code(), Some(7));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn failed_or_interrupted_submissions_never_retry_or_emit_partial_ids() {
    let error = |code| Response::Error {
        code,
        message: "Cannot confirm\u{1b}[31m".into(),
    };
    for (reply, exit) in [
        (error(ErrorCode::Conflict), 3),
        (error(ErrorCode::StaleRevision), 4),
        (error(ErrorCode::Rejected), 4),
        (error(ErrorCode::OutcomeUnknown), 7),
        (
            Response::Inbox {
                items: vec![],
                more: false,
            },
            7,
        ),
    ] {
        let (output, requests) = query(&["done", "Review notes", "--ids"], [reply]);
        assert_eq!(requests.len(), 1);
        assert_eq!(output.status.code(), Some(exit));
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.contains(&0x1b));
        if exit == 7 {
            let message = String::from_utf8(output.stderr).unwrap();
            assert!(message.contains("outcome_unknown") && message.contains("mcbtodo show"));
        }
    }
}
