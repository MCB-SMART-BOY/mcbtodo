use super::*;
use mcbtodo_domain::{
    Edit,
    planning::{DayPlan, PlanRequest, PlanResponse, PlanRow, PlanStatus},
};

fn sample() -> DayPlan {
    let row = |n| {
        let id = Id::from_u128(n);
        PlanRow {
            id,
            title: format!("Block {n}"),
            selected: true,
            edit: Edit::Schedule {
                target: id.to_string(),
                revision: Some("a".repeat(64)),
                start: "2026-12-19T09:00".into(),
                end: "10:00".into(),
                replace: None,
                preview: false,
            },
            before: "Unscheduled".into(),
            after: "09:00".into(),
        }
    };
    DayPlan {
        basis: None,
        id: Id::from_u128(7),
        source: "MCP".into(),
        status: PlanStatus::Draft,
        proof: "f".repeat(64),
        rows: vec![row(1), row(2)],
        conflicts: vec![mcbtodo_domain::planning::PlanConflict {
            row: Some(1),
            work: Some(Id::from_u128(1)),
            hidden: false,
            detail: "Meeting".into(),
        }],
        issues: vec![],
    }
}
fn response(plan: DayPlan) -> Response {
    Response::Planning(PlanResponse::Plan(Box::new(plan)))
}

#[test]
fn short_draft_keeps_repeated_blocks_and_deadlines() {
    let (out, requests) = query(
        &[
            "plan",
            "draft",
            "--schedule",
            "One",
            "2026-12-19T09:00",
            "10:00",
            "--schedule",
            "Two",
            "2026-12-19T11:00",
            "12:00",
            "--due",
            "One",
            "2026-12-22",
            "--ids",
        ],
        [response(sample())],
    );
    assert_eq!(text(out), format!("{}\n", sample().id));
    let Request::Planning {
        action: PlanRequest::Draft { edits, .. },
    } = &requests[0]
    else {
        panic!()
    };
    assert!(
        matches!(&edits[..],[Edit::Schedule{target:a,..},Edit::Schedule{target:b,..},Edit::Due{target:c,date:Some(_),..}] if a=="One"&&b=="Two"&&c==a)
    );
}

#[test]
fn draft_is_one_unpublished_request_after_full_input_validation() {
    let args = &["plan", "draft", "--stdin", "--json"];
    let good=br#"[{"action":"schedule","target":"Draft","start":"2026-12-19T09:00","end":"10:00"},{"action":"clear_due","target":"Review"}]"#;
    let (out, requests) = query_input(args, good, [response(sample())]);
    let json: serde_json::Value = serde_json::from_str(&text(out)).unwrap();
    assert_eq!(json["proof"], "f".repeat(64));
    assert!(
        matches!(&requests[..],[Request::Planning{action:PlanRequest::Draft{source,edits}}] if source=="CLI" && edits.len()==2)
    );
    for bad in [
        &good[..good.len() - 1],
        b"[]",
        br#"[{"action":"done","target":"Draft"}]"#,
    ] {
        let (out, requests) = query_input(args, bad, []);
        assert!(requests.is_empty());
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn partial_selection_and_retiming_require_the_same_reviewed_version() {
    let plan = sample();
    let id = plan.id.to_string();
    let args = &[
        "plan",
        "revise",
        &id,
        "--only",
        "2",
        "--time",
        "2",
        "2026-12-19T13:30",
        "14:00",
        "--proof",
        &plan.proof,
    ];
    let (out, requests) = query(args, [response(plan.clone()), response(plan.clone())]);
    text(out);
    let Request::Planning {
        action: PlanRequest::Revise { id, proof, rows },
    } = &requests[1]
    else {
        panic!()
    };
    assert_eq!(*id, plan.id);
    assert_eq!(*proof, plan.proof);
    assert!(!rows[0].selected && rows[1].selected);
    assert!(
        matches!(&rows[1].edit,Edit::Schedule{start,end,revision:Some(token),..} if start=="2026-12-19T13:30" && end=="14:00" && token==&"a".repeat(64))
    );
    let (out, requests) = query(
        args,
        [response(DayPlan {
            proof: "b".repeat(64),
            ..plan.clone()
        })],
    );
    assert_eq!(out.status.code(), Some(4));
    assert!(matches!(
        &requests[..],
        [Request::Planning {
            action: PlanRequest::Show { .. }
        }]
    ));
}

#[test]
fn applied_plan_reverses_preview_and_never_suggests_stale_undo() {
    let mut plan = sample();
    plan.status = PlanStatus::Applied;
    plan.rows[0].selected = false;
    let id = plan.id.to_string();
    let args = &["plan", "show", &id];
    let (out, _) = query(args, [response(plan.clone())]);
    let preview = text(out);
    assert!(
        preview.contains("Time block  09:00 → Unscheduled")
            && preview.contains("mcbtodo plan undo")
    );
    assert!(!preview.contains("Block 1"));
    plan.issues
        .push(mcbtodo_domain::planning::PlanIssueReason::RevisionChanged.into());
    let (out, _) = query(args, [response(plan)]);
    assert!(!text(out).contains("mcbtodo plan undo"));
}
