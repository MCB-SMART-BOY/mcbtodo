use super::*;
use crate::tui::desk::{
    Action, DeskAction, Submission, Update,
    tests::{board, key, screen},
};
use crossterm::event::{Event, KeyCode::*, KeyEvent, KeyModifiers};
use std::sync::Arc;

fn ctrl(ui: &mut Ui, key: crossterm::event::KeyCode) -> Action {
    ui.handle(Event::Key(KeyEvent::new(key, KeyModifiers::CONTROL)))
}

fn open_confirmation(ui: &mut Ui) {
    let mut desk = ui.desk.clone();
    desk.execute(DeskAction::Review).unwrap();
    ui.receive(Update {
        feedback: None,
        version: ui.version + 1,
        desk,
        reply: Some(Submission::Control(DeskAction::Review)),
        error: None,
    });
}

#[test]
fn board_and_cross_midnight_changes_use_their_own_times_and_reverse_for_withdrawal() {
    let mut ui = board();
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    let prior =
        mcbtodo_domain::edit::parse_block("2026-12-19T12:30", "14:00", ui.desk.zone).unwrap();
    rows[0].item.block = Some(interval(prior));
    rows[0].item.extra_blocks.push(interval(
        mcbtodo_domain::edit::parse_block("2026-12-19T16:15", "17:00", ui.desk.zone).unwrap(),
    ));
    rows[1].item.block = Some(interval(
        mcbtodo_domain::edit::parse_block("2026-12-20T00:15", "01:00", ui.desk.zone).unwrap(),
    ));
    rows[0].requires = vec![rows[1].item.id];
    let row = &mut ui.desk.plan.as_mut().unwrap().rows[0];
    row.edit = Edit::Schedule {
        target: row.id.to_string(),
        revision: None,
        replace: Some(prior),
        start: "2026-12-19T23:45".into(),
        end: "2026-12-20T00:45".into(),
        preview: false,
    };
    ctrl(&mut ui, Char('p'));
    let view = screen(&ui, 132, 31);
    assert!(
        view.contains("工作与依赖") && view.contains("前置 1"),
        "{view}"
    );
    key(&mut ui, Char('w'));
    let chart = screen(&ui, 145, 32);
    for label in [
        "日程对照",
        "12:30–14:00  原时段",
        "16:15–17:00  当前日程",
        "预计时段",
        "23:45–24:00",
        "00:00–00:45",
        "并行",
        "提交报告",
    ] {
        assert!(chart.contains(label), "{label} missing from {chart}");
    }
    key(&mut ui, Esc);
    ui.desk.plan.as_mut().unwrap().status = PlanStatus::Applied;
    open_confirmation(&mut ui);
    let preview = screen(&ui, 132, 26);
    assert!(
        preview.contains("− 2026-12-19 23:45") && preview.contains("+ 2026-12-19 12:30"),
        "{preview}"
    );
    assert!(!preview.contains("提交报告"));
    assert_eq!(ctrl(&mut ui, Char('y')), Action::Draw);
    key(&mut ui, Char('w'));
    let reversed = screen(&ui, 145, 32);
    assert!(
        reversed.contains("撤回") && reversed.contains("12:30–14:00  预计时段"),
        "{reversed}"
    );
    assert_eq!(ctrl(&mut ui, Enter), Action::Draw);
    assert_eq!(key(&mut ui, Esc), Action::Draw);
    assert_eq!(ctrl(&mut ui, Enter), Action::control(DeskAction::Confirm));
}

#[test]
fn comparison_distinguishes_repeated_hours_including_unscheduling() {
    let zone = chrono_tz::America::New_York;
    let remove = mcbtodo_domain::edit::parse_block(
        "2026-11-01T01:30:00-04:00",
        "2026-11-01T01:30:00-05:00",
        zone,
    )
    .unwrap();
    let id = Id::new_v4();
    let (old, new) = bounds(
        &Edit::Unschedule {
            target: id.to_string(),
            revision: None,
            remove,
        },
        zone,
    );
    assert_eq!(new, None);
    for width in [0, 90] {
        let mut rows = vec![];
        day(
            &mut rows,
            &[Slot {
                id,
                block: old.unwrap(),
                name: "夜班",
                kind: Kind::Proposed,
            }],
            "2026-11-01".parse().unwrap(),
            zone,
            width,
        );
        let view = rows.join("\n");
        assert!(
            view.contains("25 小时") && view.contains("01:30 -04:00–01:30 -05:00"),
            "{view}"
        );
    }
}

#[test]
fn failed_edit_keeps_input_for_copy_without_overwriting_a_changed_shared_plan() {
    let mut ui = board();
    ctrl(&mut ui, Char('p'));
    key(&mut ui, Char('e'));
    ui.handle(Event::Paste("2026-12-21".into()));
    let Action::Send(Submission::Control(change)) = key(&mut ui, Enter) else {
        panic!()
    };
    let mut desk = ui.desk.clone();
    desk.plan.as_mut().unwrap().proof = "updated".into();
    ui.receive(Update {
        version: 1,
        desk,
        feedback: None,
        reply: Some(Submission::Control(change)),
        error: Some(anyhow::anyhow!("其他窗口已修改")),
    });
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(ctrl(&mut ui, Char('y')), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("复制"));
    assert_eq!(ui.composer.as_ref().unwrap().text, "2026-12-21");
    key(&mut ui, Esc);
    assert!(ui.composer.is_none());
}

#[test]
fn contract_unresolved_edit_locks_its_own_plan_until_reread() {
    let mut ui = board();
    let id = ui.desk.plan.as_ref().unwrap().id;
    ctrl(&mut ui, Char('p'));
    key(&mut ui, Char('e'));
    ui.handle(Event::Paste("2026-12-21".into()));
    let Action::Send(change) = key(&mut ui, Enter) else {
        panic!()
    };
    ui.receive(Update {
        version: 1,
        desk: ui.desk.clone(),
        feedback: None,
        reply: Some(change),
        error: Some(mcbtodo_client::desk::UnconfirmedPlan { id: Some(id) }.into()),
    });
    for _ in 0..2 {
        assert_eq!(key(&mut ui, Enter), Action::Draw);
    }
    assert_eq!(ui.composer.as_ref().unwrap().text, "2026-12-21");
    key(&mut ui, Esc);
    assert_eq!(key(&mut ui, Char(' ')), Action::Draw);
    assert_eq!(key(&mut ui, Char('1')), Action::Draw);
    let mut other = board();
    other.plan_warning = ui.plan_warning;
    open_confirmation(&mut other);
    assert_eq!(
        key(&mut other, Char('y')),
        Action::control(DeskAction::Confirm)
    );
    ui.receive(Update {
        version: 2,
        desk: ui.desk.clone(),
        feedback: None,
        reply: Some(Submission::Control(DeskAction::Plan(id))),
        error: None,
    });
    assert!(ui.plan_warning.is_none());
    assert_eq!(
        key(&mut ui, Char(' ')),
        Action::control(DeskAction::Toggle(0))
    );
}

#[test]
fn contract_issue_location_survives_rewording() {
    let mut ui = board();
    ctrl(&mut ui, Char('p'));
    let plan = ui.desk.plan.as_mut().unwrap();
    plan.rows[0].after = "1：没有实际改动".into();
    plan.issues
        .push(mcbtodo_domain::planning::PlanIssueReason::NoChange.at(1));
    ui.detail = true;
    let rendered = screen(&ui, 110, 28);
    assert!(
        rendered.contains("第 1 项") && rendered.contains("调整或跳过"),
        "{rendered}"
    );
}

#[test]
fn contract_unknown_issue_cannot_submit_from_an_open_confirmation() {
    let mut ui = board();
    ctrl(&mut ui, Char('p'));
    open_confirmation(&mut ui);
    ui.desk
        .plan
        .as_mut()
        .unwrap()
        .issues
        .push(serde_json::from_str(r#"{"row":0,"reason":"future_reason"}"#).unwrap());
    let rendered = screen(&ui, 110, 28);
    assert!(
        rendered.contains("阻断项")
            && !rendered.contains("第 0 项")
            && !rendered.contains("确认提交"),
        "{rendered}"
    );
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    assert_eq!(ctrl(&mut ui, Enter), Action::Draw);
}

#[test]
fn contract_recheck_the_reviewed_rows_after_poll_before_either_confirm_key() {
    for change in [
        "identity",
        "source",
        "proof",
        "selection",
        "edit",
        "status",
        "labels only",
    ] {
        let mut ui = board();
        open_confirmation(&mut ui);
        let mut desk = ui.desk.clone();
        let plan = desk.plan.as_mut().unwrap();
        match change {
            "identity" => plan.id = Id::new_v4(),
            "source" => plan.source.push('!'),
            "proof" => plan.proof.push('!'),
            "selection" => plan.rows[1].selected = true,
            "edit" => plan.rows[0].edit = plan.rows[1].edit.clone(),
            "status" => plan.status = PlanStatus::Applied,
            _ => {
                plan.rows[0].before = "本地化展示".into();
                plan.conflicts.push(mcbtodo_domain::planning::PlanConflict {
                    row: Some(1),
                    work: Some(plan.rows[0].id),
                    hidden: false,
                    detail: "改写重叠提示 · 2 · no change".into(),
                })
            }
        }
        ui.receive(Update {
            version: 2,
            desk,
            feedback: None,
            reply: None,
            error: None,
        });
        let allow = change == "labels only";
        assert_eq!(screen(&ui, 110, 28).contains("确认提交"), allow, "{change}");
        for action in [key(&mut ui, Char('y')), ctrl(&mut ui, Enter)] {
            assert_eq!(
                action,
                if allow {
                    Action::control(DeskAction::Confirm)
                } else {
                    Action::Draw
                },
                "{change}"
            );
        }
    }
}

#[test]
fn contract_hidden_overlaps_hide_peers_and_invalid_locations_require_a_reread() {
    use mcbtodo_domain::planning::PlanConflict;
    let mut ui = board();
    ctrl(&mut ui, Char('p'));
    let plan = ui.desk.plan.as_mut().unwrap();
    for (row, work, hidden) in [
        (1, plan.rows[0].id, true),
        (1, plan.rows[1].id, false),
        (2, plan.rows[1].id, false),
        (usize::MAX, plan.rows[0].id, false),
    ] {
        plan.conflicts.push(PlanConflict {
            row: Some(row),
            work: Some(work),
            hidden,
            detail: "PRIVATE_PEER\n09:01".into(),
        });
    }
    for mode in [None, Some(Char('v')), Some(Char('w'))] {
        if let Some(mode) = mode {
            key(&mut ui, mode);
        }
        let frame = screen(&ui, 124, 42);
        assert!(
            frame.contains("第 1 项") && frame.contains("其他范围已占用"),
            "{frame}"
        );
        assert!(
            !frame.contains("PRIVATE") && !frame.contains("09:01") && !frame.contains("第 2 项")
        );
        if mode.is_some() {
            key(&mut ui, Esc);
        }
    }
    assert!(ui.desk.execute(DeskAction::Review).is_err());
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    // A correctly located hidden overlap is an advisory, not a blocker.
    ui.desk.plan.as_mut().unwrap().conflicts.truncate(1);
    open_confirmation(&mut ui);
    assert_eq!(
        key(&mut ui, Char('y')),
        Action::control(DeskAction::Confirm)
    );
}
