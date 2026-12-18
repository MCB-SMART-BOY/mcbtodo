use super::*;
use mcbtodo_domain::{Edit, EditReceipt, InboxSummary, edit::parse_block};

fn receipt() -> EditReceipt {
    EditReceipt {
        id: Id::from_u128(42),
        title: "Review".into(),
        revision: "a".repeat(64),
        date: None,
        undo: None,
        before: None,
        after: None,
        conflicts: vec![],
        preview: false,
        changed: true,
        projection_updated: true,
    }
}

fn edited(value: EditReceipt) -> Response {
    Response::Edited(Box::new(value))
}

#[test]
fn add_is_one_edit_and_preserves_all_prerequisites() {
    let (output, requests) = query(
        &[
            "add", "Review", "--to", "Plan", "--after", "Draft", "--after", "Build", "--ids",
        ],
        [edited(receipt())],
    );
    assert_eq!(text(output), format!("{}\n", receipt().id));
    assert_eq!(
        requests,
        [Request::Edit {
            edit: Edit::Add {
                title: "Review".into(),
                to: Some("Plan".into()),
                after: vec!["Draft".into(), "Build".into()],
            }
        }]
    );
}

#[test]
fn inbox_options_do_not_turn_a_subcommand_into_a_capture() {
    for command in [
        vec!["inbox", "--ids", "file", "Review"],
        vec!["inbox", "--no-input", "file", "Review", "--ids"],
    ] {
        let (output, requests) = query(&command, [edited(receipt())]);
        assert_eq!(text(output), format!("{}\n", receipt().id));
        assert!(matches!(
            requests[0],
            Request::Edit {
                edit: Edit::File { .. }
            }
        ));
    }
    let (_, requests) = query(&["inbox", "--", "file"], [edited(receipt())]);
    assert!(
        matches!(&requests[0], Request::Edit { edit: Edit::Capture { title } } if title == "file")
    );
}

#[test]
fn inbox_lists_only_unfiled_entries_and_files_a_capture_by_revision() {
    let (output, requests) = query(&["inbox", "Review", "--json"], [edited(receipt())]);
    let json: serde_json::Value = serde_json::from_str(&text(output)).unwrap();
    assert_eq!(json["schema"], "mcb.edit/v1");
    assert_eq!(
        requests,
        [Request::Edit {
            edit: Edit::Capture {
                title: "Review".into()
            }
        }]
    );
    let pending = InboxSummary {
        id: receipt().id,
        title: "Review".into(),
        captured_at: "2026-12-18T09:00:00Z".parse().unwrap(),
        project_id: None,
        tags: vec![],
        revision: receipt().revision,
    };
    let assigned = InboxSummary {
        id: Id::from_u128(43),
        project_id: Some(Id::from_u128(44)),
        ..pending.clone()
    };
    let (output, requests) = query(
        &["inbox", "--json"],
        [Response::Inbox {
            items: vec![assigned, pending.clone()],
            more: false,
        }],
    );
    assert_eq!(requests, [Request::Inbox]);
    let listed: serde_json::Value = serde_json::from_str(&text(output)).unwrap();
    assert_eq!(
        listed,
        serde_json::json!({"schema": "mcb.inbox/v1", "items": [pending]})
    );
    let target = pending.id.to_string();
    let filed = EditReceipt {
        id: Id::from_u128(45),
        ..receipt()
    };
    let (output, requests) = query(
        &[
            "inbox",
            "file",
            &target,
            "--revision",
            &pending.revision,
            "--ids",
        ],
        [edited(filed.clone())],
    );
    assert_eq!(text(output), format!("{}\n", filed.id));
    assert_eq!(
        requests,
        [Request::Edit {
            edit: Edit::File {
                target,
                revision: Some(pending.revision)
            }
        }]
    );
}

#[test]
fn due_and_schedule_submit_different_intents() {
    for (arg, date) in [
        ("2026-12-19", Some("2026-12-19".parse().unwrap())),
        ("--clear", None),
    ] {
        let (out, requests) = query(
            &["due", "Review", arg, "--plain"],
            [edited(EditReceipt { date, ..receipt() })],
        );
        assert!(text(out).contains(if date.is_some() { arg } else { "cleared" }));
        assert_eq!(
            requests,
            [Request::Edit {
                edit: Edit::Due {
                    target: "Review".into(),
                    revision: None,
                    date
                }
            }]
        );
    }
    let start = "2026-12-18 08:00";
    let end = "09:00";
    let after = Some(parse_block(start, end, chrono_tz::Asia::Shanghai).unwrap());
    let conflicts = [(3, "00:05"), (4, "00:15")]
        .into_iter()
        .map(|(id, start)| {
            let when =
                parse_block(&format!("2026-12-18T{start}"), "00:30", chrono_tz::UTC).unwrap();
            CalendarEntry::time_block(
                Id::from_u128(id),
                "Team sync\u{1b}[31m",
                when,
                Availability::Busy,
            )
            .into()
        })
        .collect();
    let (out, requests) = query(
        &["schedule", "Review", start, end, "--preview"],
        [edited(EditReceipt {
            after,
            preview: true,
            changed: false,
            conflicts,
            ..receipt()
        })],
    );
    let body = text(out);
    assert!(body.contains("Preview") && body.contains("Team sync"));
    assert!(body.contains("08:05 +08:00") && body.contains("08:15 +08:00"));
    for id in [3, 4] {
        assert!(body.contains(&Id::from_u128(id).to_string()));
    }
    assert_eq!(
        requests,
        [Request::Edit {
            edit: Edit::Schedule {
                target: "Review".into(),
                revision: None,
                start: start.into(),
                end: end.into(),
                replace: None,
                preview: true,
            }
        }]
    );
}

#[test]
fn unrelated_edit_cannot_return_a_calendar_conflict_or_feed_an_id_pipeline() {
    let conflict =
        CalendarEntry::task_occurrence(Id::from_u128(2), "Other", "2026-12-18".parse().unwrap());
    let (out, requests) = query(
        &["add", "Review", "--ids"],
        [edited(EditReceipt {
            conflicts: vec![conflict.into()],
            ..receipt()
        })],
    );
    assert_eq!(out.status.code(), Some(7));
    assert!(out.stdout.is_empty());
    assert_eq!(requests.len(), 1);
}

fn show(starts: &[&str], total: u32, next_offset: Option<u32>) -> Response {
    page(
        total,
        next_offset,
        DailyResult::Show {
            item: WorkSummary {
                title: receipt().title,
                ..row(42)
            },
            revision: receipt().revision,
            blocks: starts
                .iter()
                .map(|start| TimeBlock {
                    when: parse_block(start, "18:00", chrono_tz::UTC).unwrap(),
                    availability: Availability::Busy,
                })
                .collect(),
            prerequisites: vec![],
            dependents: vec![],
        },
    )
}

#[test]
fn move_pins_the_selected_id_revision_and_exact_span_across_show_pages() {
    let old = "2026-12-18T11:00";
    let start = "2026-12-19T19:00";
    let before = Some(parse_block(old, "18:00", chrono_tz::UTC).unwrap());
    let after = Some(parse_block(start, "20:00", chrono_tz::UTC).unwrap());
    let (out, requests) = query(
        &[
            "move",
            "Review",
            start,
            "20:00",
            "--from",
            "2026-12-18T19:00:00+08:00",
            "--json",
        ],
        [
            show(&["2026-12-17T11:00"], 2, Some(1)),
            show(&[old], 2, None),
            edited(EditReceipt {
                before,
                after,
                ..receipt()
            }),
        ],
    );
    let json: serde_json::Value = serde_json::from_str(&text(out)).unwrap();
    assert_eq!(json["before"], serde_json::json!(before));
    assert!(
        matches!(requests[1], Request::Daily { version: Some(v), offset: 1, .. } if v == Id::from_u128(7))
    );
    assert_eq!(
        requests[2],
        Request::Edit {
            edit: Edit::Schedule {
                target: receipt().id.to_string(),
                revision: Some(receipt().revision),
                start: start.into(),
                end: "20:00".into(),
                replace: before,
                preview: false,
            }
        }
    );
}

#[test]
fn move_rejects_stale_missing_ambiguous_or_invalid_selection_before_edit() {
    let first = "2026-12-17T09:00";
    let second = "2026-12-18T09:00";
    let revision = "b".repeat(64);
    for (extra, reply, code) in [
        (vec![], show(&[], 0, None), 3),
        (vec![], show(&[first, second], 2, None), 3),
        (vec!["--from", first], show(&[second], 1, None), 3),
        (vec!["--from", first], show(&[first, first], 2, None), 3),
        (vec!["--from", "bad"], show(&[first], 1, None), 2),
        (vec!["--revision", &revision], show(&[first], 1, None), 4),
    ] {
        let mut args = vec!["move", "Review", "2026-12-19T10:00", "11:00"];
        args.extend(extra);
        let (out, requests) = query(&args, [reply]);
        assert_eq!(out.status.code(), Some(code), "{args:?}");
        assert!(out.stdout.is_empty());
        assert_eq!(requests.len(), 1);
    }
}

#[test]
fn edit_errors_preserve_daily_exit_codes_and_never_retry() {
    for (code, exit) in [
        (ErrorCode::InvalidRequest, 2),
        (ErrorCode::Conflict, 3),
        (ErrorCode::StaleRevision, 4),
        (ErrorCode::PermissionDenied, 5),
        (ErrorCode::ServiceUnavailable, 6),
        (ErrorCode::OutcomeUnknown, 7),
    ] {
        let (out, requests) = query(
            &["add", "Review", "--ids"],
            [Response::Error {
                code,
                message: "issue".into(),
            }],
        );
        assert_eq!(out.status.code(), Some(exit));
        assert!(out.stdout.is_empty());
        assert_eq!(requests.len(), 1);
    }
}

#[test]
fn interrupted_preview_cannot_emit_an_id_or_claim_an_unknown_write() {
    let args = ["schedule", "Review", "2026-12-18T11:00", "12:00", "--ids"];
    let (out, requests) = query(
        &[args.as_slice(), &["--preview"]].concat(),
        [Response::Error {
            code: ErrorCode::OutcomeUnknown,
            message: "incomplete reply".into(),
        }],
    );
    assert!(out.stdout.is_empty());
    assert_eq!(out.status.code(), Some(6));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("outcome_unknown"));
    assert_eq!(requests.len(), 1);
    for reply in [
        Response::Error {
            code: ErrorCode::Internal,
            message: "lost reply".into(),
        },
        edited(EditReceipt {
            preview: true,
            changed: false,
            ..receipt()
        }),
    ] {
        let (out, requests) = query(&args, [reply]);
        assert!(out.stdout.is_empty());
        assert_eq!(out.status.code(), Some(7));
        assert_eq!(requests.len(), 1);
    }
}

#[test]
fn move_stops_at_the_first_dependency_and_rejects_a_changed_page() {
    let old = "2026-12-18T12:00";
    let args = ["move", "Review", "2026-12-18T10:00", "11:00"];
    let Response::Daily(mut first) = show(&[old], 1000, Some(2)) else {
        unreachable!()
    };
    let DailyResult::Show { dependents, .. } = &mut first.data else {
        unreachable!()
    };
    dependents.push(row(50));
    let before = Some(parse_block(old, "18:00", chrono_tz::UTC).unwrap());
    let after = Some(parse_block(args[2], args[3], chrono_tz::UTC).unwrap());
    let (out, requests) = query(
        &args,
        [
            Response::Daily(first),
            edited(EditReceipt {
                before,
                after,
                ..receipt()
            }),
        ],
    );
    assert!(text(out).contains("Moved"));
    assert!(matches!(requests[0], Request::Daily { limit: 2, .. }));
    assert!(
        matches!(&requests[1], Request::Edit { edit: Edit::Schedule { replace, .. } } if *replace == before)
    );

    let Response::Daily(mut changed) = show(&["2026-12-18T13:00"], 2, None) else {
        unreachable!()
    };
    changed.timezone = "America/New_York".into();
    let args = [&args[..], &["--from", old]].concat();
    let (out, requests) = query(&args, [show(&[old], 2, Some(1)), Response::Daily(changed)]);
    assert_eq!(out.status.code(), Some(6));
    assert!(out.stdout.is_empty());
    assert_eq!(requests.len(), 2);
}

#[test]
fn move_until_requires_from_and_matches_both_original_endpoints() {
    let args = ["move", "Review", "2026-12-19T14:00", "15:00", "--until"];
    let mut missing_start = args.to_vec();
    missing_start.push("17:00");
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(
        invoke(SHORT, tmp.path(), &missing_start).status.code(),
        Some(2)
    );

    let old = "2026-12-18T10:00";
    let before = parse_block(old, "17:00", chrono_tz::UTC).unwrap();
    let after = parse_block(args[2], args[3], chrono_tz::UTC).unwrap();
    for until in ["17:00", "2026-12-18T12:00:00-05:00"] {
        let Response::Daily(mut second) = show(&[old], 2, None) else {
            unreachable!()
        };
        let DailyResult::Show { blocks, .. } = &mut second.data else {
            unreachable!()
        };
        blocks[0].when = before;
        let (out, requests) = query(
            &[&args[..], &[until, "--from", old]].concat(),
            [
                show(&[old], 2, Some(1)),
                Response::Daily(second),
                edited(EditReceipt {
                    before: Some(before),
                    after: Some(after),
                    ..receipt()
                }),
            ],
        );
        assert!(text(out).contains("Moved"));
        assert!(
            matches!(&requests[2], Request::Edit { edit: Edit::Schedule { replace, .. } } if *replace == Some(before))
        );
    }
    for (until, code) in [("10:00", 2), ("17:00", 3), ("18:00", 3)] {
        let (out, requests) = query(
            &[&args[..], &[until, "--from", old]].concat(),
            [show(&[old, old], 2, None)],
        );
        assert_eq!(out.status.code(), Some(code));
        assert!(out.stdout.is_empty());
        assert_eq!(requests.len(), 1);
    }
}
