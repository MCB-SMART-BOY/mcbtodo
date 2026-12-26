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
    ui.desk.confirm = true;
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
