use super::*;
use crate::tui::desk::tests::{board, key as press, screen};
use crossterm::event::{Event, KeyCode::*};
use mcbtodo_client::desk::{Run, RunStatus};
use std::sync::Arc;

fn hour(start: i64, length: i64) -> TimeBlock {
    let start =
        "2026-12-19T01:00:00Z".parse::<DateTime<Utc>>().unwrap() + TimeDelta::minutes(start);
    TimeBlock {
        start,
        end: start + TimeDelta::minutes(length),
    }
}

fn week() -> Ui {
    let mut ui = board();
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    rows[0].item.block = Some(hour(0, 60));
    rows[0].item.execution.assignment.executor = Some(Performer::Person("林夏".into()));
    rows[1].item.block = Some(hour(30, 60));
    rows[1].item.execution.assignment.executor = Some(Performer::Agent("字幕".into()));
    ui.open(Page::Week);
    ui
}

#[test]
fn day_coverage_counts_triple_overlap_once_and_excludes_midnight() {
    let mut ui = week();
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    let mut extra = rows[0].clone();
    extra.item.id = Id::new_v4();
    extra.item.block = Some(hour(45, 15));
    extra.item.status = WorkItemStatus::Completed;
    rows.push(extra.clone());
    extra.item.id = Id::new_v4();
    extra.item.block = Some(hour(-600, 60)); // ends at Shanghai midnight
    rows.push(extra.clone());
    extra.item.id = Id::new_v4();
    extra.item.block = Some(hour(885, 60)); // only 15 minutes before midnight
    rows.push(extra);
    let d = ui.desk.view.date;
    let stats = totals(&ui.desk, d, d, hour(0, 0).start).all;
    assert_eq!(stats.covered, TimeDelta::minutes(105));
    assert_eq!(stats.parallel, TimeDelta::minutes(30));
    assert_eq!(stats.plan, TimeDelta::minutes(150));
    assert_eq!(stats.done, TimeDelta::minutes(30));
}

#[test]
fn reassignment_preserves_each_recorded_performer_and_clips_their_runs() {
    let mut ui = week();
    let by = Id::new_v4();
    let row = &mut Arc::make_mut(&mut ui.desk.view).rows[1];
    let mut run = Run {
        id: Id::new_v4(),
        executor: Performer::Me,
        planned: None,
        assignment: Default::default(),
        assigned_by: by,
        started: hour(-600, 1).start,
        started_by: by,
        ended: Some(hour(-510, 1).start),
        ended_by: Some(by),
        status: RunStatus::Returned,
        result: String::new(),
        feedback: String::new(),
        reviewed_by: None,
        reviewed_with: None,
        agent_delivery: None,
        review_assigned_by: None,
    };
    row.item.execution.runs.push(run.clone());
    run.id = Id::new_v4();
    run.started = hour(0, 0).start;
    run.status = RunStatus::Running;
    run.ended = None;
    row.item.execution.runs.push(run);
    let d = ui.desk.view.date;
    let summary = totals(&ui.desk, d, d, hour(20, 1).start);
    let old = &summary.actors[&Actor(Some(Performer::Member(by)))];
    assert_eq!(old.plan, TimeDelta::zero());
    assert_eq!(old.actual, TimeDelta::minutes(50));
    let new = &summary.actors[&Actor(Some(Performer::Agent("字幕".into())))];
    assert_eq!(new.plan, TimeDelta::hours(1));
    assert_eq!(new.actual, TimeDelta::zero());
}

#[test]
fn keyboard_details_and_search_filter_both_the_grid_and_selected_work() {
    let mut ui = week();
    let id = ui.desk.view.rows[1].item.id;
    press(&mut ui, Char('w'));
    let text = screen(&ui, 154, 34);
    assert!(
        text.contains("已排 1时30分")
            && text.contains("计划累计 2时00分")
            && text.contains("并行 30分"),
        "{text}"
    );
    press(&mut ui, Char('p'));
    assert!(screen(&ui, 154, 34).contains("并行安排"));
    press(&mut ui, Esc);
    press(&mut ui, Char('W'));
    press(&mut ui, Char('字'));
    let text = screen(&ui, 154, 34);
    assert!(text.contains("Agent 字幕"), "{text}");
    press(&mut ui, Enter);
    assert_eq!(ui.day_count, 1);
    assert_eq!(ui.focus(), Some(id));
    let filtered = screen(&ui, 154, 34);
    assert!(!filtered.contains("整理资料"), "{filtered}");
    press(&mut ui, F(7));
    assert_eq!(ui.day_count, 2);
    press(&mut ui, F(6));
    assert_eq!(ui.day_count, 1);
    press(&mut ui, Char('W'));
    screen(&ui, 154, 34);
    press(&mut ui, Enter);
    assert_eq!(ui.day_count, 2);
}

#[test]
fn clicking_a_visible_performer_applies_their_identity_only_to_the_week() {
    let mut ui = week();
    open(&mut ui, true);
    screen(&ui, 152, 36);
    let selected = Actor(Some(Performer::Person("林夏".into())));
    let (x, y) = ui
        .mouse
        .analytics
        .shown
        .borrow()
        .iter()
        .find_map(|(area, c)| (*c == Choice::Person(selected.clone())).then_some((area.x, area.y)))
        .unwrap();
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        ui.handle(Event::Mouse(MouseEvent {
            kind,
            column: x,
            row: y,
            modifiers: KeyModifiers::NONE,
        }));
        screen(&ui, 152, 36);
    }
    assert_eq!(ui.mouse.analytics.selected, Some(selected));
    assert_eq!(ui.items, [0]);
}

#[test]
fn performer_day_breakdown_opens_the_selected_day_under_the_same_filter() {
    let mut ui = week();
    press(&mut ui, Char('W'));
    press(&mut ui, Char('字'));
    screen(&ui, 150, 37);
    press(&mut ui, Right);
    let text = screen(&ui, 150, 37);
    assert!(
        text.contains("逐日计划与实际") && text.contains("12/19") && text.contains("计划 1时00分"),
        "{text}"
    );
    press(&mut ui, Enter);
    assert_eq!(ui.day_count, 1);
    assert_eq!(ui.focus(), Some(ui.desk.view.rows[1].item.id));
    assert!(screen(&ui, 150, 37).contains("当日安排"));
}

#[test]
fn account_search_uses_only_a_current_reply_and_forgets_names_on_close() {
    let mut ui = week();
    let id = Id::new_v4();
    Arc::make_mut(&mut ui.desk.view).rows[0]
        .item
        .execution
        .assignment
        .executor = Some(Performer::Member(id));
    let Action::Send(Submission::Calendar(mut reply)) = press(&mut ui, Char('W')) else {
        panic!()
    };
    reply.names.insert(id, "测试账号".into());
    ui.version += 1;
    receive(&mut ui, *reply);
    press(&mut ui, Char('测'));
    let text = screen(&ui, 150, 37);
    assert!(text.contains("测试账号"), "{text}");
    press(&mut ui, Esc);
    assert!(!ui.mouse.analytics.active());
    let Action::Send(Submission::Calendar(mut reply)) = press(&mut ui, Char('W')) else {
        panic!()
    };
    reply.names.insert(id, "不应显示".into());
    ui.desk.scope = Id::new_v4();
    receive(&mut ui, *reply);
    assert!(!ui.mouse.analytics.active());
    assert!(!screen(&ui, 150, 37).contains("不应显示"));
}

#[test]
fn project_drill_down_reaches_related_work_outside_the_selected_date() {
    let mut ui = week();
    let id = Id::new_v4();
    let day = ui.desk.view.date;
    ui.desk.scopes.push(Scope {
        id,
        home: Some(ui.desk.scope),
        rev: 1,
        name: "讨论会".into(),
        project: Some(Project {
            active: Some(DateSpan::new(day.pred_opt().unwrap(), day).unwrap()),
            due: Some(day),
        }),
    });
    let row = &mut Arc::make_mut(&mut ui.desk.view).rows[0];
    row.item.home = id;
    row.item.block = Some(hour(-1440, 45));
    let target = row.item.id;
    ui.rebuild(None);
    assert_eq!(ui.day_count, 1);
    press(&mut ui, Char('w'));
    let text = screen(&ui, 150, 37);
    assert!(
        text.contains("讨论会") && text.contains("当日截止"),
        "{text}"
    );
    press(&mut ui, End);
    screen(&ui, 150, 37);
    press(&mut ui, Enter);
    let text = screen(&ui, 150, 37);
    assert!(
        text.contains("项目明细") && text.contains("活动期") && text.contains("截止日"),
        "{text}"
    );
    press(&mut ui, Enter);
    assert_eq!(ui.page, Page::Items);
    assert_eq!(ui.focus(), Some(target));
    assert!(ui.inspect);
}

#[test]
fn additional_segments_contribute_once_to_load_and_overlap() {
    let mut ui = week();
    let extra = hour(95, 25);
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    rows[0].item.extra_blocks.push(extra);
    rows[1].item.extra_blocks.push(hour(100, 10));
    let d = ui.desk.view.date;
    let stats = totals(&ui.desk, d, d, hour(145, 1).start);
    assert_eq!(stats.all.plan, TimeDelta::minutes(155));
    assert_eq!(stats.all.covered, TimeDelta::minutes(115));
    assert_eq!(stats.all.parallel, TimeDelta::minutes(40));
    open(&mut ui, false);
    let (_, choices) = details(&ui, ui.mouse.analytics.panel.as_ref().unwrap());
    let selected = choices
        .iter()
        .find(|(c, _)| matches!(c, Choice::Appointment(_, slot) if *slot == extra))
        .unwrap()
        .0
        .clone();
    choose(&mut ui, selected);
    assert_eq!(segments::selected(&ui, ui.row().unwrap()), Some(extra));
}
