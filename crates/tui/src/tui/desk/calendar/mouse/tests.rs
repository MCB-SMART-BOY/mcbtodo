use super::*;
use crate::tui::desk::tests::{board, key as press, screen};
use chrono::TimeDelta;
use crossterm::event::{
    Event,
    KeyCode::{Enter, Esc, Right},
    MouseButton::Left as Primary,
    MouseEventKind::*,
};
use mcbtodo_client::desk::DeskAction;
use std::sync::Arc;

fn block(start: &str, end: &str) -> TimeBlock {
    TimeBlock {
        start: start.parse().unwrap(),
        end: end.parse().unwrap(),
    }
}

fn fixture(page: Page) -> Ui {
    let mut ui = board();
    let view = Arc::make_mut(&mut ui.desk.view);
    view.rows[0].item.block = Some(block("2026-12-19T01:15:00Z", "2026-12-19T02:45:00Z"));
    ui.open(page);
    paint(&ui);
    ui
}

fn paint(ui: &Ui) -> String {
    screen(ui, 160, 42)
}

fn point(ui: &Ui, find: impl Fn(Target) -> bool) -> Position {
    let map = ui.mouse.map.borrow();
    let (rect, _) = map
        .cells
        .iter()
        .find(|(_, t)| find(*t))
        .expect("target was not drawn");
    Position::new(rect.x, rect.y)
}

fn slot(ui: &Ui, at: &str) -> Position {
    let at: DateTime<Utc> = at.parse().unwrap();
    point(ui, |cell| cell.instant() == Some(at))
}

fn send(ui: &mut Ui, kind: MouseEventKind, pos: Position, shift: bool) -> Action {
    ui.handle(Event::Mouse(MouseEvent {
        column: pos.x,
        row: pos.y,
        kind,
        modifiers: if shift {
            KeyModifiers::SHIFT
        } else {
            KeyModifiers::NONE
        },
    }))
}

fn drag(ui: &mut Ui, from: Position, to: Position, shift: bool) {
    assert_eq!(drop_at(ui, from, to, shift), Action::Draw);
}

fn drop_at(ui: &mut Ui, from: Position, to: Position, shift: bool) -> Action {
    assert_eq!(send(ui, Down(Primary), from, shift), Action::Draw);
    paint(ui);
    assert_eq!(send(ui, Drag(Primary), to, shift), Action::Draw);
    paint(ui);
    send(ui, Up(Primary), to, shift)
}

fn confirm(ui: &mut Ui) -> Box<Placement> {
    let review = paint(ui);
    assert!(review.contains("日程复核"), "{review}");
    let Action::Send(Submission::Placement(request)) = press(ui, Enter) else {
        panic!("{:?}", ui.error)
    };
    assert!(!ui.mouse.active());
    request
}

#[test]
fn regular_drop_preserves_the_grabbed_offset_and_rejects_a_stale_submission() {
    let mut ui = fixture(Page::Week);
    let from = slot(&ui, "2026-12-19T02:00:00Z");
    let to = slot(&ui, "2026-12-18T04:00:00Z");
    let Action::Send(Submission::Placement(request)) = drop_at(&mut ui, from, to, false) else {
        panic!("expected direct drop")
    };
    assert_eq!(
        request.block,
        block("2026-12-18T03:15:00Z", "2026-12-18T04:45:00Z")
    );
    assert_eq!(ui.desk.view.rows[0].item.block, request.old);
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    assert!(
        request
            .run(&mut ui.desk)
            .unwrap_err()
            .to_string()
            .contains("已变化")
    );
}

#[test]
fn dragging_a_pending_row_binds_its_uuid_even_if_another_item_has_focus() {
    let mut ui = fixture(Page::Week);
    let id = ui.desk.view.rows[1].item.id;
    assert_ne!(ui.focus(), Some(id));
    let from = point(&ui, |cell| cell == Target::List(id));
    let to = slot(&ui, "2026-12-19T02:00:00Z");
    send(&mut ui, Down(Primary), from, false);
    send(&mut ui, Drag(Primary), to, false);
    let shown = hint(&ui).unwrap();
    assert!(
        shown.contains("并行安排") && shown.contains("松开保存"),
        "{shown}"
    );
    let Action::Send(Submission::Placement(request)) = send(&mut ui, Up(Primary), to, false) else {
        panic!("parallel work should not force a separate timing review");
    };
    assert_eq!(request.row(&ui.desk).unwrap().item.id, id);
    assert_eq!(request.old, None);
    assert_eq!(
        request.block,
        block("2026-12-19T02:00:00Z", "2026-12-19T03:00:00Z")
    );
}

#[test]
fn resize_keeps_the_start_and_adjusting_a_preview_requires_a_fresh_frame() {
    let mut ui = fixture(Page::Week);
    let from = slot(&ui, "2026-12-19T02:00:00Z");
    let to = slot(&ui, "2026-12-19T03:00:00Z");
    drag(&mut ui, from, to, true);
    assert!(paint(&ui).contains("调整时长"));
    assert_eq!(press(&mut ui, Right), Action::Draw);
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    let request = confirm(&mut ui);
    assert_eq!(
        request.block,
        block("2026-12-19T01:15:00Z", "2026-12-19T04:00:00Z")
    );
}

#[test]
fn month_carry_over_uses_the_grabbed_date_and_reports_dependency_and_deadline_risks() {
    let mut ui = fixture(Page::Month);
    let view = Arc::make_mut(&mut ui.desk.view);
    view.rows[0].item.block = Some(block("2026-12-18T15:45:00Z", "2026-12-18T16:30:00Z"));
    view.rows[0].item.due = Some(view.date);
    let id = view.rows[0].item.id;
    let prior = view.rows[1].item.id;
    view.rows[0].requires.push(prior);
    view.rows[1].item.block = Some(block("2026-12-19T15:00:00Z", "2026-12-19T16:00:00Z"));
    ui.rebuild(Some(id));
    paint(&ui);
    let date = ui.desk.view.date;
    let from = point(
        &ui,
        |cell| matches!(cell, Target::Card(d, item, _) if date == d && id == item),
    );
    let to = point(&ui, |cell| cell == Target::Date(date.succ_opt().unwrap()));
    drag(&mut ui, from, to, false);
    let text = paint(&ui);
    assert!(
        text.contains("超过工作截止") && text.contains("前置未结束"),
        "{text}"
    );
    let request = confirm(&mut ui);
    assert_eq!(
        request.block,
        block("2026-12-19T15:45:00Z", "2026-12-19T16:30:00Z")
    );
}

#[test]
fn release_outside_the_grid_cancel_resize_and_stale_board_never_dispatch() {
    let mut ui = fixture(Page::Week);
    let from = slot(&ui, "2026-12-19T02:00:00Z");
    let to = slot(&ui, "2026-12-19T04:00:00Z");
    drag(&mut ui, from, Position::new(0, 0), false);
    assert!(!ui.mouse.active());
    send(&mut ui, Down(Primary), from, false);
    send(&mut ui, Drag(Primary), to, false);
    assert!(paint(&ui).contains("松开保存"));
    assert_eq!(press(&mut ui, Esc), Action::Draw);
    assert_eq!(send(&mut ui, Up(Primary), to, false), Action::Draw);
    assert!(!ui.mouse.active());
    paint(&ui);
    send(&mut ui, Down(Primary), from, false);
    ui.handle(Event::Resize(80, 18));
    assert_eq!(send(&mut ui, Up(Primary), to, false), Action::Draw);
    assert!(!ui.mouse.active());
    paint(&ui);
    drag(&mut ui, from, to, true);
    paint(&ui);
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    assert!(!ui.mouse.active());
}

#[test]
fn clicking_another_days_card_waits_for_that_day_before_selecting_by_id() {
    let mut ui = fixture(Page::Week);
    let view = Arc::make_mut(&mut ui.desk.view);
    let other = view.date.pred_opt().unwrap();
    let id = view.rows[1].item.id;
    view.rows[1].item.block = Some(block("2026-12-18T01:00:00Z", "2026-12-18T02:00:00Z"));
    ui.rebuild(None);
    paint(&ui);
    let point = slot(&ui, "2026-12-18T01:00:00Z");
    send(&mut ui, Down(Primary), point, false);
    assert_eq!(
        send(&mut ui, Up(Primary), point, false),
        Action::control(DeskAction::Day(Some(other)))
    );
    assert_ne!(ui.focus(), Some(id));
    Arc::make_mut(&mut ui.desk.view).date = other;
    ui.rebuild(None);
    day_reply(&mut ui, true);
    assert_eq!(ui.focus(), Some(id));
}

#[test]
fn week_slots_distinguish_repeated_hours_but_month_drops_never_guess_an_offset() {
    let mut ui = fixture(Page::Week);
    ui.desk.zone = chrono_tz::America::New_York;
    let day: NaiveDate = "2026-11-01".parse().unwrap();
    let source = day.pred_opt().unwrap();
    let id = ui.desk.view.rows[0].item.id;
    let view = Arc::make_mut(&mut ui.desk.view);
    view.date = day;
    view.rows[0].item.block = Some(block("2026-10-31T05:30:00Z", "2026-10-31T05:45:00Z"));
    assert!(
        Placement::propose(
            &ui,
            Target::Card(source, id, ui.desk.view.rows[0].item.block),
            Target::Date(day),
            false
        )
        .is_err()
    );
    let first: DateTime<Utc> = "2026-11-01T05:30:00Z".parse().unwrap();
    let second = first + TimeDelta::hours(1);
    let request = Placement::propose(
        &ui,
        Target::List(id),
        Target::Slot(day, second, None),
        false,
    )
    .unwrap();
    assert_eq!(request.block.start, second);
    assert_eq!(request.block.end, second + TimeDelta::minutes(15));
}

#[test]
fn an_empty_cell_offers_creation_then_a_separate_slot_with_no_automatic_second_write() {
    let mut ui = fixture(Page::Week);
    let cell = slot(&ui, "2026-12-19T06:00:00Z");
    send(&mut ui, Down(Primary), cell, false);
    send(&mut ui, Up(Primary), cell, false);
    let Some(Field::AddAt(slot)) = ui.composer.as_ref().unwrap().field else {
        panic!()
    };
    assert_eq!(slot, block("2026-12-19T06:00:00Z", "2026-12-19T07:00:00Z"));
    ui.handle(Event::Paste("安排字幕".into()));
    let Action::Send(reply) = press(&mut ui, Enter) else {
        panic!()
    };
    assert_eq!(
        reply,
        Submission::Control(DeskAction::Add("安排字幕".into()))
    );
    let next = Update {
        desk: ui.desk.clone(),
        version: 1,
        reply: Some(reply),
        error: None,
        feedback: None,
    };
    assert!(created_slot(&ui, &next).is_none());
    ui.composer = None;
    let id = ui.desk.view.rows[1].item.id;
    offer_created(&mut ui, (id, slot));
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    let request = confirm(&mut ui);
    assert_eq!(request.row(&ui.desk).unwrap().item.id, id);
    assert_eq!(request.block, slot);
}

#[test]
fn a_visible_end_grip_supports_terminals_that_consume_shift_drag() {
    let mut ui = fixture(Page::Week);
    let from = point(&ui, |t| matches!(t, Target::End(..)));
    let to = slot(&ui, "2026-12-19T03:00:00Z");
    drag(&mut ui, from, to, false);
    let request = confirm(&mut ui);
    let previous = request.old.unwrap();
    assert_eq!(request.block.start, previous.start);
    assert!(request.block.end > previous.end);
}

#[cfg(target_os = "linux")]
#[test]
fn empty_slot_create_then_review_and_move_persist_the_same_sqlite_work() -> anyhow::Result<()> {
    use crate::tui::desk::{Request, serve};
    use mcbtodo_application::workspace::{Resident, Workspace};
    use mcbtodo_platform::WorkspacePaths;
    use mcbtodo_protocol::workspace::{read_authorized, secret, write_result};
    use std::{io::ErrorKind, os::unix::net::UnixListener, sync::mpsc, thread, time::Duration};

    // The real SDK reads the current login from HOME; isolate the whole
    // process, as well as the workspace and socket, from the user account.
    const ISOLATED: &str = "MCBTODO_TEST_CALENDAR_HOME";
    if std::env::var_os(ISOLATED).is_none() {
        let home = tempfile::tempdir()?;
        let module = module_path!().split_once("::").unwrap().1;
        let test = format!(
            "{module}::empty_slot_create_then_review_and_move_persist_the_same_sqlite_work"
        );
        let status = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", &test])
            .env_clear()
            .env(ISOLATED, home.path())
            .env("HOME", home.path())
            .status()?;
        anyhow::ensure!(status.success(), "calendar child failed");
        return Ok(());
    }
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    paths.prepare_state()?;
    let root = paths.vault_root();
    let mut resident = Resident::new(Workspace::create(&root, "日程测试")?, 8)?;
    let start = resident.status()?.head;
    let key = secret();
    paths.write_state_file(&paths.socket_path().with_extension("owner"), key.as_bytes())?;
    let listener = UnixListener::bind(paths.socket_path())?;
    listener.set_nonblocking(true)?;
    let (stop, stopped) = mpsc::channel::<()>();
    let server = thread::spawn(move || -> anyhow::Result<()> {
        while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
            let mut stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            stream.set_read_timeout(Some(Duration::from_secs(3)))?;
            let (caller, command) =
                read_authorized(&mut stream, &root, (start.root, start.epoch), &key)?;
            let reply = resident.handle_as(caller, command)?;
            write_result(&mut stream, Ok(reply))?;
        }
        Ok(())
    });

    let date = "2026-12-19".parse()?;
    let open = || Desk::open(&paths, paths.vault_root(), chrono_tz::UTC, Some(date));
    let desk = open()?;
    let mut ui = Ui::new(desk.clone());
    let (send_request, input) = mpsc::channel();
    let (output, updates) = mpsc::channel();
    let service = thread::spawn(move || serve(desk, input, output));
    let submit = |ui: &mut Ui, action: Option<Action>| -> anyhow::Result<()> {
        let Action::Send(body) = action.unwrap_or_else(|| press(ui, Enter)) else {
            anyhow::bail!("expected calendar submission: {:?}", ui.error)
        };
        send_request
            .send(Request {
                version: ui.version,
                transcript: false,
                focus: ui.focus(),
                body,
            })
            .unwrap();
        ui.busy = true;
        ui.receive(updates.recv_timeout(Duration::from_secs(10))?);
        anyhow::ensure!(ui.error.is_none(), "{:?}", ui.error);
        Ok(())
    };
    ui.open(Page::Week);
    paint(&ui);
    let from = slot(&ui, "2026-12-19T09:00:00Z");
    send(&mut ui, Down(Primary), from, false);
    send(&mut ui, Up(Primary), from, false);
    ui.handle(Event::Paste("校对字幕".into()));
    submit(&mut ui, None)?;
    assert!(paint(&ui).contains("日程复核"));
    let created = open()?;
    let id = created.view.rows[0].item.id;
    assert!(created.view.rows[0].item.block.is_none());
    submit(&mut ui, None)?;
    assert_eq!(
        open()?.view.rows[0].item.block,
        Some(block("2026-12-19T09:00:00Z", "2026-12-19T10:00:00Z"))
    );
    paint(&ui);
    let from = slot(&ui, "2026-12-19T09:00:00Z");
    let to = slot(&ui, "2026-12-19T11:00:00Z");
    let release = drop_at(&mut ui, from, to, false);
    submit(&mut ui, Some(release))?;
    let after = open()?;
    assert_eq!(after.view.rows.len(), 1);
    assert_eq!(after.view.rows[0].item.id, id);
    assert_eq!(
        after.view.rows[0].item.block,
        Some(block("2026-12-19T11:00:00Z", "2026-12-19T12:00:00Z"))
    );
    drop(send_request);
    service.join().unwrap();

    // Reopen with two intervals and start a real shared proposal. The
    // second interval must be named explicitly, with no direct write.
    let mut desk = after;
    desk.focus = Some(id);
    let original = desk.view.rows[0].item.block.unwrap();
    let second = block("2026-12-19T14:00:00Z", "2026-12-19T15:00:00Z");
    desk.set_segments(id, &desk.view.cursor.clone(), vec![original, second])?;
    desk.execute(DeskAction::NewPlan)?;
    let mut ui = Ui::new(desk);
    ui.open(Page::Items);
    press(&mut ui, KeyCode::Char(':'));
    ui.handle(Event::Paste("append 16:00 16:30".into()));
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    assert!(ui.error.take().unwrap().contains("草拟"));
    assert!(ui.composer.is_none());
    press(&mut ui, KeyCode::Char('.'));
    press(&mut ui, KeyCode::Char('t'));
    ui.handle(Event::Paste("16:00 16:30".into()));
    let Action::Send(Submission::Segment(change)) = press(&mut ui, Enter) else {
        anyhow::bail!("expected segment edit: {:?}", ui.error);
    };
    change.run(&mut ui.desk)?;
    let plan = ui.desk.plan.as_ref().unwrap();
    assert_eq!(plan.rows.len(), 1);
    assert!(matches!(
        &plan.rows[0].edit,
        mcbtodo_domain::Edit::Schedule { replace: Some(previous), .. }
            if previous.start_utc() == second.start && previous.end_utc() == second.end
    ));
    assert_eq!(
        open()?.view.rows[0].item.blocks().collect::<Vec<_>>(),
        [original, second]
    );
    assert!(
        change.run(&mut ui.desk).is_err(),
        "reusing observed state modified the new draft"
    );
    drop(stop);
    server.join().unwrap()?;
    Ok(())
}

#[test]
fn scroll_keeps_the_date_and_rebinds_the_same_cell_to_the_new_wall_clock() {
    let mut ui = fixture(Page::Week);
    let pos = slot(&ui, "2026-12-19T02:00:00Z");
    let at = |ui: &Ui| ui.mouse.map.borrow().at(pos).unwrap().1.instant().unwrap();
    let initial = at(&ui);
    let date = ui.desk.view.date;
    assert_eq!(send(&mut ui, ScrollDown, pos, false), Action::Draw);
    paint(&ui);
    assert_eq!(at(&ui), initial + TimeDelta::hours(1));
    assert_eq!(ui.desk.view.date, date);
    assert_eq!(press(&mut ui, KeyCode::Char('[')), Action::Draw);
    paint(&ui);
    assert_eq!(at(&ui), initial);
    assert_eq!(send(&mut ui, ScrollUp, pos, false), Action::Draw);
    paint(&ui);
    assert_eq!(at(&ui), initial - TimeDelta::hours(1));
    assert_eq!(press(&mut ui, KeyCode::Char(']')), Action::Draw);
    paint(&ui);
    assert_eq!(at(&ui), initial);
}

#[test]
fn week_moves_in_half_hours_but_resize_preserves_minutes() {
    let ui = fixture(Page::Week);
    let row = &ui.desk.view.rows[0];
    let id = row.item.id;
    let original = row.item.block.unwrap();
    let source = Target::Slot(ui.desk.view.date, original.start, Some((id, original)));
    for delta in [-20, 20] {
        let target = Target::Slot(
            ui.desk.view.date,
            original.start + TimeDelta::minutes(delta),
            None,
        );
        let moved = Placement::propose(&ui, source, target, false).unwrap();
        assert_eq!(
            moved.block.start,
            original.start + TimeDelta::minutes(delta.signum() * 30)
        );
        assert_eq!(
            moved.block.end,
            original.end + TimeDelta::minutes(delta.signum() * 30)
        );
        let resized = Placement::propose(&ui, source, target, true).unwrap();
        assert_eq!(resized.block.start, original.start);
        assert_eq!(resized.block.end, original.end + TimeDelta::minutes(delta));
    }
}

#[test]
fn scrolling_a_drag_preserves_source_but_requires_the_new_layout_to_stay_current() {
    let mut ui = fixture(Page::Week);
    let from = slot(&ui, "2026-12-19T02:00:00Z");
    let origin = ui.mouse.timeline.get().unwrap().minute(0);
    let edge = ui
        .mouse
        .map
        .borrow()
        .cells
        .iter()
        .filter(|(_, t)| t.instant().is_some())
        .max_by_key(|(cell, _)| cell.y)
        .map(|(cell, _)| Position::new(cell.x, cell.y))
        .unwrap();
    send(&mut ui, Down(Primary), from, false);
    send(&mut ui, Drag(Primary), edge, false);
    paint(&ui);
    assert!(ui.mouse.timeline.get().unwrap().minute(0) > origin);
    let drag = ui.mouse.gesture.as_ref().unwrap();
    assert_eq!(drag.source.id(), Some(ui.desk.view.rows[0].item.id));
    assert!(drag.hover.is_none() && drag.current(&ui));
    screen(&ui, 145, 38);
    assert_eq!(send(&mut ui, Up(Primary), edge, false), Action::Draw);
    assert_eq!(ui.error.as_deref(), Some(STALE));
}

#[test]
fn list_selection_and_batch_are_available_directly_on_both_calendars() {
    for page in [Page::Week, Page::Month] {
        let mut ui = fixture(page);
        let first = ui.desk.view.rows[0].item.id;
        let second = ui.desk.view.rows[1].item.id;
        let from = point(&ui, |t| t == Target::List(first));
        ui.handle(Event::Mouse(MouseEvent {
            kind: Down(Primary),
            column: from.x,
            row: from.y,
            modifiers: KeyModifiers::CONTROL,
        }));
        assert_eq!(ui.batch.ids, [first]);
        assert!(paint(&ui).contains("▣"));
        let to = point(&ui, |t| t == Target::List(second));
        send(&mut ui, Down(Primary), to, true);
        assert_eq!(ui.batch.ids, [first, second]);
        assert_eq!(press(&mut ui, Enter), Action::Draw);
        assert!(ui.batch.editing());
    }
}

#[test]
fn today_and_calendar_can_reveal_all_pending_work_without_inbox_entries() {
    for page in [Page::Today, Page::Week, Page::Month] {
        let mut ui = board();
        let date = ui.desk.view.date;
        let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
        rows[0].item.due = Some(date);
        rows[1].item.inbox = true;
        ui.open(page);
        press(&mut ui, KeyCode::Char('P'));
        assert_eq!(ui.page, Page::Items);
        assert_eq!(ui.item_filter, Filter::Unscheduled);
        assert_eq!(ui.items, [0]);
    }
}

#[test]
fn dragging_a_later_card_binds_the_whole_original_interval_and_rejects_overlap() {
    let mut ui = fixture(Page::Week);
    let second = block("2026-12-19T05:00:00Z", "2026-12-19T06:00:00Z");
    Arc::make_mut(&mut ui.desk.view).rows[0].item.extra_blocks = vec![second];
    ui.rebuild(None);
    paint(&ui);
    let from = slot(&ui, "2026-12-19T05:00:00Z");
    let collides = slot(&ui, "2026-12-19T02:00:00Z");
    assert_eq!(drop_at(&mut ui, from, collides, false), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("重叠"));
    paint(&ui);
    let to = slot(&ui, "2026-12-19T07:00:00Z");
    let Action::Send(Submission::Placement(request)) = drop_at(&mut ui, from, to, false) else {
        panic!("{:?}", ui.error)
    };
    assert_eq!(request.old, Some(second));
    assert_eq!(
        request.block,
        block("2026-12-19T07:00:00Z", "2026-12-19T08:00:00Z")
    );
    Arc::make_mut(&mut ui.desk.view).rows[0]
        .item
        .extra_blocks
        .clear();
    assert!(
        request
            .run(&mut ui.desk)
            .unwrap_err()
            .to_string()
            .contains("原排期")
    );
}

#[test]
fn typed_segment_cannot_retarget_another_card_or_an_updated_board() {
    let mut ui = fixture(Page::Week);
    let second = block("2026-12-19T05:00:00Z", "2026-12-19T06:00:00Z");
    Arc::make_mut(&mut ui.desk.view).rows[0].item.extra_blocks = vec![second];
    ui.rebuild(None);
    let view = paint(&ui);
    assert!(view.contains("第1/2段"), "{view}");
    let from = slot(&ui, "2026-12-19T05:00:00Z");
    send(&mut ui, Down(Primary), from, false);
    send(&mut ui, Up(Primary), from, false);
    assert_eq!(segments::selected(&ui, ui.row().unwrap()), Some(second));
    press(&mut ui, KeyCode::Char('t'));
    assert_eq!(ui.composer.as_ref().unwrap().text, "13:00 14:00");
    ui.handle(Event::Paste("15:00 16:00".into()));
    let Action::Send(Submission::Segment(request)) = press(&mut ui, Enter) else {
        panic!("{:?}", ui.error)
    };
    let mut other = ui.desk.clone();
    other.focus = Some(other.view.rows[1].item.id);
    assert!(request.run(&mut other).is_err());
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    assert!(request.run(&mut ui.desk).is_err());
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("已变化"));
    assert_eq!(ui.composer.as_ref().unwrap().text, "15:00 16:00");
}
