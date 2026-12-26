use super::*;
use crate::tui::desk::{
    Submission,
    tests::{board, key},
};
use crossterm::event::{Event, KeyCode::*};
use mcbtodo_client::desk::DeskAction;
use mcbtodo_domain::workspace::{Project, Scope};
use std::sync::Arc;

fn local(at: &str) -> DateTime<Utc> {
    mcbtodo_domain::edit::parse_start(&format!("2026-12-19T{at}"), chrono_tz::Asia::Shanghai)
        .unwrap()
        .to_utc()
}
fn block(start: &str, end: &str) -> TimeBlock {
    TimeBlock {
        start: local(start),
        end: local(end),
    }
}
fn find(desk: &Desk, minutes: u32) -> Vec<TimeBlock> {
    choices(
        Occupancy {
            editing: desk.view.rows[0].item.block,
            desk,
            directory: None,
        },
        &desk.view.rows[0],
        Some(local("09:00")),
        minutes,
        local("06:00"),
        Default::default(),
    )
    .unwrap()
}

#[test]
fn suggestions_respect_neighbors_but_not_the_targets_own_block_or_inactive_work() {
    let mut desk = board().desk;
    let rows = &mut Arc::make_mut(&mut desk.view).rows;
    rows[0].item.block = Some(block("10:00", "11:00"));
    rows[1].item.block = Some(block("09:15", "10:00"));
    let before = rows[1].item.id;
    rows[0].requires.push(before);
    let mut next = rows[1].clone();
    next.item.id = Id::new_v4();
    next.item.block = Some(block("12:00", "13:00"));
    rows[0].dependents.push(next.item.id);
    rows.push(next);
    let mut other = rows[1].clone();
    other.item.id = Id::new_v4();
    other.item.block = Some(block("10:30", "11:30"));
    rows.push(other);
    assert!(find(&desk, 60).is_empty());
    Arc::make_mut(&mut desk.view).rows[3].item.status = WorkItemStatus::Completed;
    assert_eq!(
        find(&desk, 60),
        [block("10:00", "11:00"), block("11:00", "12:00")]
    );
    let other = &mut Arc::make_mut(&mut desk.view).rows[3].item;
    other.status = WorkItemStatus::Todo;
    other.inbox = true;
    assert_eq!(find(&desk, 30).len(), 3);
}

#[test]
fn one_suggestion_per_later_date_never_crosses_a_work_or_project_deadline() {
    let mut desk = board().desk;
    let date = desk.view.date;
    Arc::make_mut(&mut desk.view).rows[1].item.block = Some(block("07:00", "23:00"));
    let later = find(&desk, 60);
    assert_eq!(later.len(), 3);
    for (i, entry) in later.iter().enumerate() {
        assert_eq!(entry.start, local("07:00") + TimeDelta::days(i as i64 + 1));
    }
    Arc::make_mut(&mut desk.view).rows[0].item.due = date.succ_opt();
    assert_eq!(find(&desk, 60).len(), 1);
    desk.scopes.push(Scope {
        id: desk.scope,
        home: None,
        rev: 1,
        name: "演示".into(),
        project: Some(Project {
            active: None,
            due: Some(date),
        }),
    });
    assert!(find(&desk, 60).is_empty());
}

#[test]
fn a_long_busy_range_stops_at_31_days_and_rounds_now_to_the_next_quarter_hour() {
    let mut desk = board().desk;
    let later = TimeBlock {
        start: local("07:00"),
        end: local("07:00") + TimeDelta::days(31),
    };
    Arc::make_mut(&mut desk.view).rows[1].item.block = Some(later);
    let picks = find(&desk, 90);
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].start, later.end);
    let mut later = later;
    later.end += TimeDelta::days(1);
    Arc::make_mut(&mut desk.view).rows[1].item.block = Some(later);
    assert!(find(&desk, 15).is_empty());
    Arc::make_mut(&mut desk.view).rows[1].item.block = None;
    let picks = choices(
        Occupancy {
            editing: None,
            desk: &desk,
            directory: None,
        },
        &desk.view.rows[0],
        None,
        30,
        local("09:01"),
        Default::default(),
    )
    .unwrap();
    assert_eq!(picks[0], block("09:15", "09:45"));
}

#[test]
fn choosing_and_changing_duration_only_populate_the_form_until_enter() {
    let mut ui = board();
    let date = Utc::now()
        .with_timezone(&ui.desk.zone)
        .date_naive()
        .checked_add_days(Days::new(3))
        .unwrap();
    Arc::make_mut(&mut ui.desk.view).date = date;
    key(&mut ui, Char('t'));
    for (code, expected) in [
        (Down, "07:00 08:00"),
        (Down, "08:00 09:00"),
        (Up, "07:00 08:00"),
        (Left, "07:00 07:30"),
        (Left, "07:00 07:15"),
        (Right, "07:00 07:30"),
        (Right, "07:00 08:00"),
        (Right, "07:00 08:30"),
    ] {
        assert_eq!(key(&mut ui, code), Action::Draw);
        assert_eq!(ui.composer.as_ref().unwrap().text, expected);
        assert!(free_hint(&ui).contains("建议空档"));
    }
    assert_eq!(
        key(&mut ui, Enter),
        Action::Send(Submission::Control(DeskAction::Schedule {
            start: "07:00".into(),
            end: "08:30".into()
        }))
    );
}

#[test]
fn no_suggestion_preserves_manual_time_and_allows_out_of_hours() {
    let mut ui = board();
    let today = Utc::now().with_timezone(&ui.desk.zone).date_naive();
    Arc::make_mut(&mut ui.desk.view).rows[0].item.due = today.pred_opt();
    key(&mut ui, Char('t'));
    ui.handle(Event::Paste("04:30 05:30".into()));
    assert!(free_hint(&ui).contains("以外"));
    assert_eq!(key(&mut ui, Down), Action::Draw);
    assert_eq!(ui.composer.as_ref().unwrap().text, "04:30 05:30");
    assert!(free_hint(&ui).contains("已保留输入"));
    assert!(matches!(
        key(&mut ui, Enter),
        Action::Send(Submission::Control(DeskAction::Schedule { .. }))
    ));
}

#[test]
fn workspace_hours_drive_suggestions_and_may_end_exactly_at_midnight() {
    let desk = board().desk;
    let hours = settings::Hours {
        start: 22 * 60 + 15,
        end: 1440,
    };
    let options = choices(
        Occupancy {
            editing: None,
            desk: &desk,
            directory: None,
        },
        &desk.view.rows[0],
        None,
        30,
        local("06:00"),
        hours,
    )
    .unwrap();
    assert_eq!(options[0], block("22:15", "22:45"));
    assert_eq!(options[2], block("23:15", "23:45"));
    let options = choices(
        Occupancy {
            editing: None,
            desk: &desk,
            directory: None,
        },
        &desk.view.rows[0],
        Some(local("23:30")),
        30,
        local("06:00"),
        hours,
    )
    .unwrap();
    assert_eq!(options[0].end, local("00:00") + TimeDelta::days(1));
    assert!(hours.contains(options[0], desk.zone));
}

#[test]
fn overnight_and_week_shortcuts_update_only_the_draft() {
    let mut ui = board();
    ui.open(Page::Week);
    key(&mut ui, Char('t'));
    ui.handle(Event::Paste("23:30 00:30".into()));
    key(&mut ui, F(2));
    let read = |ui: &Ui| typed(&ui.desk, &ui.composer.as_ref().unwrap().text);
    let expected = |days| {
        (
            Some(local("23:30") + TimeDelta::days(days)),
            Some(local("00:30") + TimeDelta::days(days + 1)),
        )
    };
    assert_eq!(read(&ui), expected(0));
    key(&mut ui, PageDown);
    assert_eq!(read(&ui), expected(7));
    ui.handle(Event::Key(KeyEvent::new(PageUp, KeyModifiers::SHIFT)));
    assert_eq!(read(&ui), expected(6));
    assert!(ui.row().unwrap().item.block.is_none());
    key(&mut ui, Esc);
    key(&mut ui, Char('d'));
    key(&mut ui, PageUp);
    assert_eq!(ui.composer.as_ref().unwrap().text, "2026-12-12");
    assert!(ui.row().unwrap().item.due.is_none());
}

#[test]
fn original_overnight_editor_and_elapsed_carry_only_change_the_reference_day_on_request() {
    let mut ui = board();
    let original = TimeBlock {
        start: local("23:30") - TimeDelta::days(2),
        end: local("00:30") - TimeDelta::days(1),
    };
    let row = &mut Arc::make_mut(&mut ui.desk.view).rows[0];
    row.item.block = Some(original);
    row.unscheduled = true;
    ui.open(Page::Items);
    for (code, delta) in [('t', TimeDelta::zero()), ('M', TimeDelta::days(2))] {
        key(&mut ui, Char(code));
        let text = &ui.composer.as_ref().unwrap().text;
        assert_eq!(
            typed(&ui.desk, text),
            (Some(original.start + delta), Some(original.end + delta))
        );
        key(&mut ui, Esc);
        assert_eq!(ui.row().unwrap().item.block, Some(original));
    }
}

#[test]
fn new_schedule_keeps_its_default_within_the_working_day_even_at_midnight() {
    let ui = board();
    let desk = &ui.desk;
    let day = desk.view.date;
    assert_eq!(
        initial(desk, settings::Hours::default(), day).unwrap(),
        block("09:00", "10:00")
    );
    assert_eq!(
        initial(
            desk,
            settings::Hours {
                start: 1410,
                end: 1440
            },
            day
        )
        .unwrap(),
        TimeBlock {
            start: local("23:30"),
            end: local("00:00") + TimeDelta::days(1)
        }
    );
}

#[test]
fn owner_inventory_counts_another_projects_time_without_adding_rows_to_the_board() {
    use mcbtodo_domain::workspace::Relation;
    let desk = board().desk;
    let row = &desk.view.rows[0];
    let mut other = row.item.clone();
    other.id = Id::new_v4();
    other.home = Id::new_v4();
    other.block = Some(block("09:00", "10:00"));
    let mut inventory = Environment {
        cursor: desk.view.cursor.clone(),
        date: desk.view.date,
        scopes: desk.scopes.clone(),
        items: vec![row.item.clone(), other.clone()],
        resources: vec![],
        members: vec![],
        relations: vec![],
        labels: Default::default(),
        today: Default::default(),
        editable: true,
    };
    let picks = |env: &Environment| {
        choices(
            Occupancy {
                editing: None,
                desk: &desk,
                directory: Some(env),
            },
            row,
            Some(local("09:00")),
            60,
            local("06:00"),
            Default::default(),
        )
        .unwrap()
    };
    assert_eq!(find(&desk, 60)[0], block("09:00", "10:00"));
    assert_eq!(picks(&inventory)[0], block("10:00", "11:00"));
    inventory.items[1].block = Some(block("12:00", "13:00"));
    inventory.relations.push(Relation {
        id: Id::new_v4(),
        home: desk.scope,
        rev: 1,
        kind: RelationKind::Requires,
        binding: None,
        source: row.item.id,
        target: other.id,
    });
    assert_eq!(picks(&inventory)[0], block("13:00", "14:00"));
    assert!(!desk.view.rows.iter().any(|v| v.item.id == other.id));
}

#[test]
fn suggestions_avoid_sibling_segments_and_wait_for_the_last_prerequisite_interval() {
    let mut desk = board().desk;
    let rows = &mut Arc::make_mut(&mut desk.view).rows;
    rows[0].item.block = Some(block("09:00", "10:00"));
    rows[0].item.extra_blocks = vec![block("11:00", "12:00")];
    rows[1].item.block = Some(block("07:00", "08:00"));
    rows[1].item.extra_blocks = vec![block("10:00", "11:00")];
    assert_eq!(
        find(&desk, 60)[..2],
        [block("09:00", "10:00"), block("12:00", "13:00")]
    );
    let before = desk.view.rows[1].item.id;
    Arc::make_mut(&mut desk.view).rows[0].requires.push(before);
    assert_eq!(find(&desk, 60)[0], block("12:00", "13:00"));
}

#[test]
fn append_keeps_all_existing_intervals_busy_in_suggestions() {
    let mut ui = board();
    let item = &mut Arc::make_mut(&mut ui.desk.view).rows[0].item;
    item.block = Some(block("09:00", "10:00"));
    item.extra_blocks = vec![block("10:00", "11:00")];
    key(&mut ui, F(8));
    ui.edit(Field::Append);
    let slots = choices(
        Occupancy::of(&ui),
        ui.row().unwrap(),
        Some(local("09:00")),
        60,
        local("06:00"),
        Default::default(),
    )
    .unwrap();
    assert_eq!(slots[0], block("11:00", "12:00"));
}
