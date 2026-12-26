use super::*;
use crate::tui::desk::tests::{board, key, screen};
use crossterm::event::KeyCode::*;
use mcbtodo_domain::workspace::TimeBlock;
use std::sync::Arc;

fn ctrl(ui: &mut Ui, key: char) -> Action {
    ui.handle(Event::Key(KeyEvent::new(Char(key), KeyModifiers::CONTROL)))
}

#[test]
fn narrow_schedule_preserves_work_identity_and_graph_has_a_complete_hint() {
    let mut ui = board();
    let view = Arc::make_mut(&mut ui.desk.view);
    view.rows[0].item.title = "制作主视觉海报".into();
    view.rows[0].item.due = Some(view.date);
    view.rows[0].item.block = Some(TimeBlock {
        start: "2026-12-19T03:00:00Z".parse().unwrap(),
        end: "2026-12-19T05:00:00Z".parse().unwrap(),
    });
    key(&mut ui, F(6));
    for (w, h) in [(24, 5), (28, 6)] {
        let text = screen(&ui, w, h);
        assert!(
            text.contains("制作主视觉海报") && text.contains("F4详情"),
            "{text}"
        );
    }
    key(&mut ui, F(9));
    assert!(screen(&ui, 24, 5).contains("Enter跟随"));
}

fn search(ui: &mut Ui, query: &str) {
    key(ui, F(8));
    key(ui, Char('/'));
    ui.handle(Event::Paste(query.to_owned()));
    key(ui, Enter);
}

#[test]
fn explicit_destinations_reveal_the_work_hidden_by_an_old_filter() {
    let mut ui = board();
    let second = ui.desk.view.rows[1].item.id;
    search(&mut ui, "整理");
    let first = ui.focus();
    key(&mut ui, F(6));
    key(&mut ui, Down);
    assert_eq!(ui.focus(), Some(second));
    key(&mut ui, F(8));
    assert!(ui.query.is_empty());
    assert_eq!(ui.focus(), Some(second));
    ctrl(&mut ui, 'o');
    ctrl(&mut ui, 'o');
    assert_eq!(ui.query, "整理");
    assert_eq!(ui.focus(), first);

    let mut desk = ui.desk.clone();
    let view = Arc::make_mut(&mut desk.view);
    view.cursor.seq += 1;
    let mut created = view.rows[0].clone();
    created.item.id = Id::new_v4();
    created.item.title = "新增工作".into();
    desk.focus = Some(created.item.id);
    view.rows.push(created);
    ui.receive(Update {
        desk,
        version: 1,
        reply: Some(Submission::Control(DeskAction::Add("新增工作".into()))),
        error: None,
        feedback: None,
    });
    assert_eq!(ui.row().unwrap().item.title, "新增工作");
    assert!(ui.query.is_empty());
}

#[test]
fn picker_tracks_the_hovered_work_through_a_reordered_poll() {
    let mut ui = board();
    let id = ui.desk.view.rows[1].item.id;
    key(&mut ui, Char(' '));
    key(&mut ui, Char(' '));
    key(&mut ui, Down);
    let mut desk = ui.desk.clone();
    let view = Arc::make_mut(&mut desk.view);
    view.cursor.seq += 1;
    view.rows.reverse();
    ui.receive(Update {
        desk,
        version: 1,
        reply: None,
        error: None,
        feedback: None,
    });
    key(&mut ui, Enter);
    assert_eq!(ui.focus(), Some(id));
    assert_eq!(ui.page, Page::Items);
}

#[test]
fn failed_cross_week_navigation_keeps_filter_date_and_history() {
    let mut ui = board();
    Arc::make_mut(&mut ui.desk.view).rows[1].item.block = Some(TimeBlock {
        start: "2026-12-28T19:00:00Z".parse().unwrap(),
        end: "2026-12-28T20:00:00Z".parse().unwrap(),
    });
    search(&mut ui, "提交");
    let origin = ui.visit();
    let back = ui.back.len();
    let command = DeskAction::Day(Some("2026-12-29".parse().unwrap()));
    assert_eq!(key(&mut ui, F(6)), Action::control(command.clone()));
    ui.receive(Update {
        desk: ui.desk.clone(),
        version: 1,
        reply: Some(Submission::Control(command)),
        error: Some(anyhow::anyhow!("重试")),
        feedback: None,
    });
    assert!(ui.visit() == origin);
    assert_eq!(ui.back.len(), back);
    assert!(ui.restoring.is_none());
    ui.receive(Update {
        desk: ui.desk.clone(),
        version: 2,
        reply: Some(Submission::Reconnect),
        error: None,
        feedback: None,
    });
    assert!(ui.visit() == origin);
}

#[test]
fn graph_follow_and_center_edits_use_separate_targets() {
    let mut ui = board();
    let first = ui.desk.view.rows[0].item.id;
    let second = ui.desk.view.rows[1].item.id;
    Arc::make_mut(&mut ui.desk.view).rows[0]
        .requires
        .push(second);
    key(&mut ui, Char('g'));
    key(&mut ui, Char('d'));
    assert!(ui.composer.is_none());
    assert_eq!(ui.relative(), Some(second));
    for code in [Char('x'), Char('n'), Char('e')] {
        assert_eq!(key(&mut ui, code), Action::Draw);
        assert!(ui.composer.is_none());
    }
    key(&mut ui, F(4));
    assert!(screen(&ui, 58, 14).contains("整理资料"));
    key(&mut ui, Enter);
    assert_eq!(ui.focus(), Some(first));
    key(&mut ui, Enter);
    assert_eq!(ui.focus(), Some(second));
    ctrl(&mut ui, 'o');
    assert_eq!(ui.focus(), Some(first));
    ctrl(&mut ui, 'i');
    assert_eq!(ui.focus(), Some(second));
}

#[test]
fn a_deadline_cannot_silently_cancel_another_days_appointment() {
    let mut ui = board();
    let view = Arc::make_mut(&mut ui.desk.view);
    view.rows[0].item.due = Some(view.date);
    view.rows[0].item.block = Some(TimeBlock {
        start: "2026-12-29T01:00:00Z".parse().unwrap(),
        end: "2026-12-29T02:00:00Z".parse().unwrap(),
    });
    key(&mut ui, F(7));
    assert_eq!(key(&mut ui, Char('n')), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("其他日期"));
    key(&mut ui, Enter);
    assert_eq!(
        key(&mut ui, Char('n')),
        Action::control(DeskAction::Unschedule)
    );
    key(&mut ui, Char('e'));
    assert_eq!(ctrl(&mut ui, 'z'), Action::Draw);
    assert!(ui.composer.is_some());
}

#[test]
fn parameterized_commands_keep_the_editor_and_bind_to_the_current_work() {
    let mut ui = board();
    for (text, command) in [
        ("add 整理稿", DeskAction::Add("整理稿".into())),
        ("rename 校对稿", DeskAction::Rename("校对稿".into())),
    ] {
        key(&mut ui, Char(':'));
        ui.handle(Event::Paste(text.into()));
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert_eq!(key(&mut ui, Enter), Action::control(command));
        key(&mut ui, Esc);
    }
    key(&mut ui, Char(':'));
    ui.handle(Event::Paste("date +2d".into()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Day(Some("2026-12-21".parse().unwrap())))
    );
}
#[test]
fn morning_review_keeps_both_overdue_and_unscheduled_items() {
    let mut ui = board();
    let rows = &mut std::sync::Arc::make_mut(&mut ui.desk.view).rows;
    rows[0].unscheduled = false;
    rows[0].overdue = true;
    key(&mut ui, F(8));
    key(&mut ui, BackTab);
    assert_eq!(ui.item_filter, Filter::Morning);
    assert_eq!(ui.items.len(), 2);
    std::sync::Arc::make_mut(&mut ui.desk.view).rows[0].overdue = false;
    ui.rebuild(None);
    assert_eq!(ui.items, vec![1]);
}
#[test]
fn sorting_and_filtering_preserve_the_same_visible_id() {
    let mut ui = board();
    Arc::make_mut(&mut ui.desk.view).rows[1].item.due = Some("2026-12-21".parse().unwrap());
    key(&mut ui, F(8));
    let first = ui.focus();
    key(&mut ui, Char('S'));
    assert_eq!(ui.item_index, 1);
    assert_eq!(ui.focus(), first);
    key(&mut ui, Tab);
    assert_eq!(ui.focus(), first);
    assert!(screen(&ui, 120, 24).contains("未完成"));
}

#[test]
fn plan_row_shortcuts_keep_schedule_comparison_read_only() {
    let mut ui = board();
    key(&mut ui, Char('p'));
    assert_eq!(
        key(&mut ui, Char('2')),
        Action::control(DeskAction::Toggle(1))
    );
    assert_eq!(key(&mut ui, Char('w')), Action::Draw);
    let text = screen(&ui, 110, 20);
    assert!(
        text.contains("日程对照") && text.contains("整理资料") && !text.contains("提交报告"),
        "{text}"
    );
    key(&mut ui, Esc);
    key(&mut ui, Char('o'));
    assert_eq!(ui.page, Page::Items);
    assert_eq!(ui.focus(), Some(ui.desk.view.rows[1].item.id));
}
