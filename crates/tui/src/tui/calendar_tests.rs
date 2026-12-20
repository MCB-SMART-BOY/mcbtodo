#[cfg(target_os = "linux")]
use std::time::Duration;

use super::{tests::fixture, *};
use ratatui::backend::TestBackend;

fn press(state: &mut State, vault: &Workspace, keys: &str) {
    for key in keys.chars() {
        let code = match key {
            '\n' => KeyCode::Enter,
            '\t' => KeyCode::Tab,
            '\x1b' => KeyCode::Esc,
            ch => KeyCode::Char(ch),
        };
        state.handle(KeyEvent::new(code, KeyModifiers::NONE), vault);
    }
}

pub(super) fn screen(state: &State, vault: &Workspace, width: u16, height: u16) -> String {
    projected_screen(&session::present(state, vault), width, height)
}

pub(super) fn projected_screen(
    model: &screen_model::ScreenModel<'_>,
    width: u16,
    height: u16,
) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let frame = terminal
        .draw(|frame| render::draw(frame, model, theme::Theme::default()))
        .unwrap();
    (0..height)
        .map(|y| {
            let mut line = String::new();
            let mut x = 0;
            while x < width {
                let symbol = frame.buffer[(x, y)].symbol();
                line.push_str(symbol);
                x += ratatui::text::Span::raw(symbol).width().max(1) as u16;
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(target_os = "linux")]
pub(super) fn wait_for_calendar(state: &mut State, vault: &mut Workspace) {
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    state.sync_calendar_demand(vault);
    while std::time::Instant::now() < deadline {
        if state.poll_calendar(vault) {
            return;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    panic!("calendar reply did not arrive");
}

#[cfg(target_os = "linux")]
#[test]
fn daemon_calendar_uses_the_same_rows_for_render_selection_and_refresh() -> Result<()> {
    use std::{os::unix::net::UnixListener, thread};

    use mcbtodo_domain::time::DateSpan;
    use mcbtodo_protocol::{Request, wire};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_path_buf());
    paths.initialize()?;
    let root = paths.vault_root();
    let vault = Workspace::load(&root, chrono_tz::UTC)?;
    let start = "2026-11-24".parse()?;
    let through = "2026-11-25".parse()?;
    let occurrence = |date, title: &str| -> Result<CalendarItem> {
        Ok(CalendarItem {
            id: "40000000-0000-4000-8000-000000000001".parse()?,
            title: title.into(),
            kind: CalendarKind::Event,
            occurrence_key: None,
            busy: true,
            occurrence: Occurrence::Span(Span::DateSpan(DateSpan::new(date, date)?)),
        })
    };
    let first = occurrence(start, "Earlier occurrence")?;
    let second = occurrence(through, "Second occurrence")?;
    let second_focus = calendar_focus(&second);
    let listener = UnixListener::bind(paths.socket_path())?;
    let peer = thread::spawn(move || -> Result<()> {
        for items in [vec![first.clone(), second.clone()], vec![second, first]] {
            let (mut stream, _) = listener.accept()?;
            stream.set_read_timeout(Some(Duration::from_secs(1)))?;
            assert!(matches!(
                wire::read(&mut stream)?,
                Request::CalendarStream { start: from, through: to, timezone }
                    if from == start && to == through && timezone == "UTC"
            ));
            wire::write_calendar(&mut stream, items)?;
        }
        Ok(())
    });
    let mut state = State::new(through);
    let mut vault = Workspace::daemon(vault.timezone(), paths);
    state.anchor = Some(start);
    state.switch(View::Agenda, &vault);
    wait_for_calendar(&mut state, &mut vault);
    assert!(screen(&state, &vault, 80, 16).contains("Earlier occurrence"));
    press(&mut state, &vault, "j");
    assert_eq!(state.selected_focus(&vault), Some(second_focus));
    assert!(screen(&state, &vault, 40, 6).contains("Second occurrence"));

    state.reload(&root, &mut vault);
    wait_for_calendar(&mut state, &mut vault);
    assert_eq!(state.row, 0);
    assert_eq!(state.selected_focus(&vault), Some(second_focus));
    peer.join().expect("test calendar peer panicked")?;

    state.reload(&root, &mut vault);
    wait_for_calendar(&mut state, &mut vault);
    assert!(screen(&state, &vault, 80, 16).contains("Start mcbtodo serve"));
    assert_eq!(state.selected_focus(&vault), None);
    press(&mut state, &vault, "hl");
    assert_eq!(state.day, through);
    Ok(())
}

#[test]
fn extended_calendar_windows_are_clipped_to_the_display_years() -> Result<()> {
    let last = "9999-12-31".parse()?;
    for view in [View::Month, View::Week, View::Timeline] {
        let window = calendar::window(view, last, (last, last));
        assert_eq!(window.through(), last, "{view:?}");
        assert!(window.start() < last, "{view:?}");
    }
    let first = "0001-01-01".parse()?;
    assert_eq!(
        calendar::window(View::Week, first, (first, first)).start(),
        first
    );
    Ok(())
}

#[test]
fn month_shows_the_same_cross_month_recurring_event_as_day() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("calendar")).unwrap();
    std::fs::write(
        root.path().join("calendar/review.md"),
        "\
---
schema: mcbtodo.calendar-event/v1
id: 00000000-0000-4000-8000-000000000001
when: {kind: date_span, start: '2026-11-29', through: '2026-12-01'}
availability: busy
recurrence:
  start: '2026-11-29'
  through: '2026-11-29'
  frequency: weekly
  dst: {gap: skip, fold: earlier}
---

# 月度回顾
",
    )
    .unwrap();
    let vault = Workspace::load(root.path(), chrono_tz::Asia::Shanghai).unwrap();
    let mut state = State::new("2026-12-01".parse().unwrap());
    let compact = screen(&state, &vault, 24, 5);
    assert!(compact.contains("Tue 01*"), "{compact}");

    press(&mut state, &vault, ":view day\n");
    assert_eq!(state.view, View::Day);
    assert!(screen(&state, &vault, 42, 12).contains("月度回顾"));
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("review.md")
    );
}

#[test]
fn day_and_agenda_preserve_the_timed_occurrence_during_the_repeated_hour() {
    let root = tempfile::tempdir().unwrap();
    let calendar = root.path().join("calendar");
    std::fs::create_dir(&calendar).unwrap();
    let path = calendar.join("review.md");
    std::fs::write(
        &path,
        r#"---
schema: mcbtodo.calendar-event/v1
id: 00000000-0000-4000-8000-000000000001
when:
  kind: date_time_span
  start: '2026-10-25T01:50:00-04:00'
  end: '2026-10-25T02:10:00-04:00'
  timezone: America/New_York
recurrence:
  start: '2026-10-25'
  frequency: weekly
  dst: {gap: skip, fold: earlier}
---
# 回顾 Review
"#,
    )
    .unwrap();
    let zone = chrono_tz::America::New_York;
    let mut vault = Workspace::load(root.path(), zone).unwrap();
    let day = "2026-11-01".parse().unwrap();
    let mut state = State::new(day);
    press(&mut state, &vault, ":view day\n");
    let selected = state.selected_focus(&vault).unwrap();
    let screen = screen(&state, &vault, 48, 8);
    assert!(
        screen.contains("01:50 -04:00–01:10 -05:00  回顾 Review"),
        "{screen}"
    );

    press(&mut state, &vault, " ua");
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.selected_focus(&vault), Some(selected));
    let next = Vault::load(root.path(), zone).unwrap();
    state.install_vault(&mut vault, next);
    press(&mut state, &vault, " ud");
    assert_eq!(state.view, View::Day);
    assert_eq!(state.selected_focus(&vault), Some(selected));
    assert_eq!(
        state.source(&vault).unwrap().as_deref(),
        Some(path.as_path())
    );
}

#[test]
fn dense_recurring_event_reports_projection_limit_and_navigation_can_recover() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("calendar")).unwrap();
    std::fs::write(
        root.path().join("calendar/review.md"),
        "\
---
schema: mcbtodo.calendar-event/v1
id: 00000000-0000-4000-8000-000000000001
when: {kind: date_span, start: '2020-01-01', through: '2024-01-01'}
recurrence:
  start: '2020-01-01'
  through: '2024-01-01'
  frequency: daily
  dst: {gap: skip, fold: earlier}
---

# Dense recurrence
",
    )
    .unwrap();
    let vault = Workspace::load(root.path(), chrono_tz::Asia::Shanghai).unwrap();
    let mut state = State::new("2024-01-01".parse().unwrap());
    let compact = screen(&state, &vault, 24, 5);
    assert!(compact.contains("Calendar error"), "{compact}");
    assert!(compact.contains("too many occurrences"), "{compact}");
    for view in [
        View::Month,
        View::Week,
        View::Day,
        View::Agenda,
        View::Timeline,
    ] {
        state.switch(view, &vault);
        let text = screen(&state, &vault, 80, 12);
        assert!(text.contains("Calendar error"), "{text}");
        assert!(text.contains("1024"), "{text}");
        assert!(state.selected_document(&vault).is_none());
    }
    press(&mut state, &vault, ":date 2019-01-01\n");
    assert!(!screen(&state, &vault, 80, 12).contains("Calendar error"));
}

#[test]
fn command_mode_navigates_views_and_searches_the_outline() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());

    press(&mut state, &vault, ":view graph\n");
    assert!(state.view == View::Graph);

    press(&mut state, &vault, ":search 地址转换\n");
    assert!(matches!(state.overlay, Overlay::Picker { .. }));
    let text = screen(&state, &vault, 72, 18);
    assert!(text.contains("实现地址转换"), "{text}");
    press(&mut state, &vault, "\n");
    assert!(state.view == View::Outline);
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("translation.md")
    );

    press(&mut state, &vault, ":workflow\n");
    assert!(state.view == View::Workflow);
}

#[test]
fn short_document_picker_keeps_match_and_actions_visible() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, ":search 地址转换\n");
    let text = screen(&state, &vault, 28, 5);
    let rows: Vec<_> = text.lines().collect();
    assert!(rows[1].contains("/地址转换▏"), "{text}");
    assert!(
        rows[2].contains("›") && rows[2].contains("实现地址转换"),
        "{text}"
    );
    assert!(
        rows[4].contains("Enter open") && rows[4].contains("Esc"),
        "{text}"
    );
    press(&mut state, &vault, "\n");
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("translation.md")
    );
}

#[test]
fn narrow_outline_keeps_the_blocked_indicator_visible_before_a_long_title() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, ":search 地址转换\n\n");
    assert_eq!(state.view, View::Outline);
    let model = session::present(&state, &vault);
    let mut terminal = Terminal::new(TestBackend::new(23, 5)).unwrap();
    let monochrome = theme::Theme::with_palette(mcbtodo_platform::TuiTheme::Monochrome);
    let frame = terminal
        .draw(|frame| render::draw(frame, &model, monochrome))
        .unwrap();
    assert_eq!(frame.buffer[(1, 2)].symbol(), "›");
    assert_eq!(frame.buffer[(7, 2)].symbol(), "!");
    assert_eq!(frame.buffer[(9, 2)].symbol(), "实");
    assert_eq!(frame.buffer[(11, 2)].symbol(), "现");
    assert_eq!(frame.buffer[(22, 2)].symbol(), "│");
    let legend: String = (0..23).map(|x| frame.buffer[(x, 3)].symbol()).collect();
    assert!(legend.contains("! Blocked"), "{legend}");
    assert!(
        frame.buffer[(7, 2)]
            .modifier
            .contains(ratatui::style::Modifier::BOLD)
    );
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("translation.md")
    );
}

#[test]
fn views_menu_covers_calendar_and_planning_views_without_losing_date_cursor() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    let date = state.day;

    for (key, expected) in [
        ('m', "Month"),
        ('w', "Week"),
        ('d', "Day"),
        ('a', "Agenda"),
        ('l', "Outline"),
        ('g', "Graph"),
        ('t', "Timeline"),
        ('i', "Inbox"),
        ('f', "Workflow"),
    ] {
        press(&mut state, &vault, &format!(" u{key}"));
        assert_eq!(state.view.label(), expected);
        assert_eq!(state.day, date, "switching to {expected} changed the date");
    }
}

#[test]
fn timeline_view_can_be_opened_and_renders_calendar_occurrences() {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("projects/planning");
    let calendar_dir = dir.path().join("calendar");
    std::fs::create_dir_all(&project_dir).unwrap();
    std::fs::create_dir_all(&calendar_dir).unwrap();
    std::fs::write(
        project_dir.join("project.md"),
        r#"---
schema: mcbtodo.project/v1
id: 10000000-0000-4000-8000-000000000001
deadline:
  kind: date
  value: 2026-11-27
---
# Plan
"#,
    )
    .unwrap();
    std::fs::write(
        calendar_dir.join("university.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000001
when:
  kind: date_span
  start: 2026-11-25
  through: 2026-11-25
availability: busy
---
# 校园活动
"#,
    )
    .unwrap();
    std::fs::write(
        calendar_dir.join("review.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000002
when:
  kind: date_time_span
  start: "2026-11-25T14:00:00+09:00"
  end: "2026-11-25T16:00:00+09:00"
  timezone: Asia/Tokyo
availability: free
---
# 远程讨论
"#,
    )
    .unwrap();
    let vault = Workspace::load(dir.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let mut state = State::new("2026-11-25".parse().unwrap());

    press(&mut state, &vault, ":view timeline\n");

    assert_eq!(state.view.label(), "Timeline");
    press(&mut state, &vault, " ut");
    assert_eq!(state.view.label(), "Timeline");
    let text = screen(&state, &vault, 100, 24);
    assert!(text.contains("远程讨论"), "{text}");
    assert!(text.contains("校园活动"), "{text}");
    assert!(text.contains("!! deadline"), "{text}");

    let remote = state
        .calendar_entries(&vault, View::Timeline)
        .unwrap()
        .iter()
        .position(|entry| entry.title == "远程讨论")
        .unwrap();
    press(&mut state, &vault, &"j".repeat(remote));
    let compact = screen(&state, &vault, 30, 6);
    assert!(compact.contains("Plan · 2026-11-25"), "{compact}");
    assert!(compact.contains("› >>  E 远程讨论"), "{compact}");
    assert!(
        compact
            .lines()
            .all(|line| ratatui::text::Span::raw(line).width() == 30),
        "{compact}"
    );
    assert!(
        compact
            .lines()
            .last()
            .unwrap()
            .contains("hl date  jk plan  ?")
    );
    let source = state.source(&vault).unwrap();

    press(&mut state, &vault, "l");
    assert_eq!(state.day.to_string(), "2026-11-26");
    let compact = screen(&state, &vault, 30, 6);
    assert!(compact.contains("Plan · 2026-11-26"), "{compact}");
    assert!(compact.contains("› --  E 远程讨论"), "{compact}");
    assert_eq!(state.source(&vault).unwrap(), source);
    press(&mut state, &vault, "j");
    assert!(state.source(&vault).unwrap().is_some());
}

#[test]
fn agenda_focus_preserves_the_selected_recurring_occurrence_across_views_and_reload() {
    let dir = tempfile::tempdir().unwrap();
    let calendar = dir.path().join("calendar");
    std::fs::create_dir_all(&calendar).unwrap();
    std::fs::write(
        calendar.join("daily.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000001
when:
  kind: date_span
  start: 2026-11-24
  through: 2026-11-24
availability: busy
recurrence:
  start: "2026-11-24"
  through: "2026-11-26"
  frequency: daily
  interval: 1
  dst: {gap: skip, fold: earlier}
---
# Daily review
"#,
    )
    .unwrap();
    let mut vault = Workspace::load(dir.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let mut state = State::new("2026-11-24".parse().unwrap());
    state.anchor = Some(state.day);
    state.day = "2026-11-26".parse().unwrap();
    state.switch(View::Agenda, &vault);

    let target_day = "2026-11-26".parse().unwrap();
    state.row = state
        .agenda(&vault)
        .unwrap()
        .iter()
        .position(|entry| {
            entry.id.to_string() == "40000000-0000-4000-8000-000000000001"
                && entry.occurrence.on_day(target_day, vault.timezone())
        })
        .unwrap();
    let selected = state.selected_focus(&vault).unwrap();

    state.switch(View::Day, &vault);
    assert_eq!(state.day, target_day);
    assert_eq!(state.selected_focus(&vault), Some(selected));
    assert_eq!(
        state.selected_document(&vault),
        Some("40000000-0000-4000-8000-000000000001".parse().unwrap())
    );

    let next = Vault::load(dir.path(), vault.timezone()).unwrap();
    state.install_vault(&mut vault, next);
    assert_eq!(state.selected_focus(&vault), Some(selected));

    state.switch(View::Agenda, &vault);
    assert_eq!(state.selected_focus(&vault), Some(selected));
}

#[test]
fn recurring_occurrence_focus_survives_round_trips_through_calendar_and_outline_views() {
    let dir = tempfile::tempdir().unwrap();
    let calendar = dir.path().join("calendar");
    std::fs::create_dir_all(&calendar).unwrap();
    std::fs::write(
        calendar.join("daily.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000001
when:
  kind: date_span
  start: 2026-11-24
  through: 2026-11-24
availability: busy
recurrence:
  start: "2026-11-24"
  through: "2026-11-26"
  frequency: daily
  interval: 1
  dst: {gap: skip, fold: earlier}
---
# Daily review
"#,
    )
    .unwrap();
    let vault = Workspace::load(dir.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let target_day = "2026-11-26".parse().unwrap();
    let mut state = State::new(target_day);
    state.anchor = Some(target_day);
    state.switch(View::Agenda, &vault);
    state.row = state
        .agenda(&vault)
        .unwrap()
        .iter()
        .position(|entry| {
            entry.id.to_string() == "40000000-0000-4000-8000-000000000001"
                && entry.occurrence.on_day(target_day, vault.timezone())
        })
        .unwrap();
    let selected = state.selected_focus(&vault).unwrap();

    for (key, expected_view) in [
        ('m', View::Month),
        ('w', View::Week),
        ('d', View::Day),
        ('l', View::Outline),
    ] {
        press(&mut state, &vault, &format!(" u{key}"));
        assert_eq!(state.view, expected_view);
        if expected_view == View::Day {
            assert_eq!(state.selected_focus(&vault), Some(selected));
        } else if expected_view == View::Outline {
            assert_eq!(state.document_id, Some(selected.document_id()));
        }

        press(&mut state, &vault, " ua");
        assert_eq!(state.view, View::Agenda);
        assert_eq!(state.selected_focus(&vault), Some(selected));
    }
}

#[test]
fn calendar_views_preserve_recurring_focus_across_every_direct_transition() {
    let dir = tempfile::tempdir().unwrap();
    let calendar = dir.path().join("calendar");
    std::fs::create_dir_all(&calendar).unwrap();
    std::fs::write(
        calendar.join("daily.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000001
when:
  kind: date_span
  start: 2026-11-24
  through: 2026-11-24
availability: busy
recurrence:
  start: "2026-11-24"
  through: "2026-11-26"
  frequency: daily
  interval: 1
  dst: {gap: skip, fold: earlier}
---
# Daily review
"#,
    )
    .unwrap();
    let vault = Workspace::load(dir.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let target_day = "2026-11-26".parse().unwrap();
    let range_start = "2026-11-24".parse().unwrap();
    let transitions = [
        (View::Month, 'm'),
        (View::Week, 'w'),
        (View::Day, 'd'),
        (View::Agenda, 'a'),
    ];

    for (source, source_key) in transitions {
        for (target, target_key) in transitions {
            let mut state = State::new(target_day);
            state.anchor = Some(range_start);
            press(&mut state, &vault, " ua");
            state.row = state
                .agenda(&vault)
                .unwrap()
                .iter()
                .position(|entry| {
                    entry.id.to_string() == "40000000-0000-4000-8000-000000000001"
                        && entry.occurrence.on_day(target_day, vault.timezone())
                })
                .unwrap();
            let selected = state.selected_focus(&vault).unwrap();

            if source != View::Agenda {
                press(&mut state, &vault, &format!(" u{source_key}"));
            }
            assert_eq!(state.view, source);

            if target != source {
                press(&mut state, &vault, &format!(" u{target_key}"));
            }
            assert_eq!(state.view, target, "{source:?} -> {target:?}");
            assert_eq!(state.day, target_day, "{source:?} -> {target:?}");
            assert_eq!(
                state.selected_range(),
                (range_start, target_day),
                "{source:?} -> {target:?}"
            );
            if matches!(target, View::Day | View::Agenda) {
                assert_eq!(
                    state.selected_focus(&vault),
                    Some(selected),
                    "{source:?} -> {target:?}"
                );
            }

            if target != View::Agenda {
                press(&mut state, &vault, " ua");
            }
            assert_eq!(
                state.view,
                View::Agenda,
                "{source:?} -> {target:?} -> Agenda"
            );
            assert_eq!(
                state.selected_focus(&vault),
                Some(selected),
                "{source:?} -> {target:?} -> Agenda"
            );
        }
    }
}

#[test]
fn recurring_occurrence_focus_survives_month_and_week_intermediates_for_multiday_agenda() {
    let dir = tempfile::tempdir().unwrap();
    let calendar = dir.path().join("calendar");
    std::fs::create_dir_all(&calendar).unwrap();
    std::fs::write(
        calendar.join("daily.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000001
when:
  kind: date_span
  start: 2026-11-24
  through: 2026-11-24
availability: busy
recurrence:
  start: "2026-11-24"
  through: "2026-11-26"
  frequency: daily
  interval: 1
  dst: {gap: skip, fold: earlier}
---
# Daily review
"#,
    )
    .unwrap();
    let vault = Workspace::load(dir.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let mut state = State::new("2026-11-24".parse().unwrap());
    state.anchor = Some(state.day);
    state.day = "2026-11-26".parse().unwrap();
    state.switch(View::Agenda, &vault);
    state.row = state
        .agenda(&vault)
        .unwrap()
        .iter()
        .position(|entry| {
            entry.id.to_string() == "40000000-0000-4000-8000-000000000001"
                && entry.occurrence.on_day(state.day, vault.timezone())
        })
        .unwrap();
    let selected = state.selected_focus(&vault).unwrap();

    for intermediate in [View::Month, View::Week] {
        state.switch(intermediate, &vault);
        state.switch(View::Agenda, &vault);
        assert_eq!(state.selected_focus(&vault), Some(selected));
    }
}

#[test]
fn agenda_focus_preserves_a_multiday_all_day_occurrence_from_a_continuation_day() {
    let dir = tempfile::tempdir().unwrap();
    let calendar = dir.path().join("calendar");
    std::fs::create_dir_all(&calendar).unwrap();
    std::fs::write(
        calendar.join("conference.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000001
when:
  kind: date_span
  start: 2026-11-24
  through: 2026-11-26
availability: busy
---
# Multi-day conference
"#,
    )
    .unwrap();
    let mut vault = Workspace::load(dir.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let target_day = "2026-11-25".parse().unwrap();
    let mut state = State::new(target_day);
    state.anchor = Some(target_day);
    state.switch(View::Agenda, &vault);

    state.row = state
        .agenda(&vault)
        .unwrap()
        .iter()
        .position(|entry| {
            entry.id.to_string() == "40000000-0000-4000-8000-000000000001"
                && entry.occurrence.on_day(target_day, vault.timezone())
        })
        .unwrap();
    let selected = state.selected_focus(&vault).unwrap();

    state.switch(View::Day, &vault);
    assert_eq!(state.day, target_day);
    assert_eq!(state.selected_focus(&vault), Some(selected));

    let next = Vault::load(dir.path(), vault.timezone()).unwrap();
    state.install_vault(&mut vault, next);
    assert_eq!(state.selected_focus(&vault), Some(selected));
}

#[test]
fn command_mode_dispatches_timer_and_proposal_actions() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());

    state.handle(
        KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
        &vault,
    );
    for character in "timer start".chars() {
        state.handle(
            KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
            &vault,
        );
    }
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &vault),
        Action::Timer(TimerOperation::Start { work_unit_id: None })
    );

    assert_eq!(
        state.handle(
            KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE),
            &vault
        ),
        Action::Continue
    );
    for character in "proposals".chars() {
        state.handle(
            KeyEvent::new(KeyCode::Char(character), KeyModifiers::NONE),
            &vault,
        );
    }
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &vault),
        Action::Proposals(proposal_review::Request::List)
    );
    assert!(matches!(state.overlay, Overlay::Proposals));
}

#[test]
fn week_and_day_keep_the_date_cursor_and_inclusive_anchor() {
    let vault = fixture();
    let mut state = State::new("2026-11-22".parse().unwrap());
    press(&mut state, &vault, "v ul uwl");
    assert_eq!(state.view.label(), "Week");
    assert_eq!(state.day.to_string(), "2026-11-23");
    let text = screen(&state, &vault, 84, 24);
    assert!(text.contains("Mon 23") && text.contains("Sun 29"), "{text}");
    state.handle(KeyEvent::new(KeyCode::PageUp, KeyModifiers::NONE), &vault);
    assert_eq!(state.day.to_string(), "2026-11-16");
    state.handle(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE), &vault);
    press(&mut state, &vault, "\n");
    assert_eq!(state.view.label(), "Day");
    press(&mut state, &vault, "ll\n");
    assert_eq!(state.view.label(), "Agenda");
    let (start, end) = state.selected_range();
    assert_eq!(start.to_string(), "2026-11-22");
    assert_eq!(end.to_string(), "2026-11-25");
}

#[test]
fn day_displays_separate_sections_with_display_zone_times() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, " ud");
    let text = screen(&state, &vault, 80, 24);
    for label in [
        "All-day",
        "校园活动",
        "Timed",
        "13:00–15:00",
        "free",
        "Deadlines",
        "Ongoing",
    ] {
        assert!(text.contains(label), "missing {label}\n{text}");
    }
    assert!(!text.contains("00:00"), "{text}");
}

#[test]
fn day_rows_allow_editing_the_focused_entry_and_keep_document_focus_across_views() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, " udjj");
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("mapping.md")
    );
    press(&mut state, &vault, " ul um ud");
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("mapping.md")
    );
}

#[test]
fn narrow_week_keeps_weekdays_and_semantic_counts_visible() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, " uw");
    let text = screen(&state, &vault, 42, 18);
    assert!(text.contains("Mon 23") && text.contains("Sun 29"), "{text}");
    let wednesday = text.lines().find(|line| line.contains("Wed 25")).unwrap();
    assert!(
        wednesday.contains("1 all") && wednesday.contains("1 timed") && wednesday.contains("1 due"),
        "{text}"
    );
    assert!(text.contains("Wed 25  远程讨论"), "{text}");
}

#[test]
fn week_positions_timed_events_under_display_day_and_hour() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, " uw");
    let text = screen(&state, &vault, 84, 24);
    let header = text.lines().find(|line| line.contains("Wed 25")).unwrap();
    let y = text.lines().find(|line| line.contains("·13:00")).unwrap();
    assert_eq!(
        header.chars().position(|ch| ch == '>'),
        y.chars().position(|ch| ch == '·'),
        "{text}"
    );
    assert!(y.starts_with("│> 13:00"), "{text}");
}

#[test]
fn week_hour_cursor_previews_and_opens_the_focused_entry() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, " uwj");
    let text = screen(&state, &vault, 80, 24);
    assert!(text.contains("13:00–15:00  远程讨论"), "{text}");
    press(&mut state, &vault, "\n");
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("review.md")
    );
}

#[test]
fn compact_week_keeps_the_focused_hour_and_occurrence_visible() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, " uwj");

    let model = session::present(&state, &vault);
    let mut terminal = Terminal::new(TestBackend::new(24, 5)).unwrap();
    let monochrome = theme::Theme::with_palette(mcbtodo_platform::TuiTheme::Monochrome);
    let frame = terminal
        .draw(|frame| render::draw(frame, &model, monochrome))
        .unwrap();
    let heading: String = (0..24).map(|x| frame.buffer[(x, 1)].symbol()).collect();
    assert!(heading.contains("13:00"), "{heading}");
    assert_eq!(frame.buffer[(1, 2)].symbol(), "›");
    let date: String = (3..9).map(|x| frame.buffer[(x, 2)].symbol()).collect();
    assert_eq!(date, "Wed 25");
    for (x, character) in [(11, "远"), (13, "程"), (15, "讨"), (17, "论")] {
        assert_eq!(frame.buffer[(x, 2)].symbol(), character);
    }
    assert_eq!(frame.buffer[(23, 2)].symbol(), "│");
    let footer: String = (0..24).map(|x| frame.buffer[(x, 4)].symbol()).collect();
    assert!(footer.contains("Enter day"), "{footer}");

    press(&mut state, &vault, "\n");
    assert_eq!(state.view, View::Day);
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("review.md")
    );
}

#[test]
fn week_continuation_hour_opens_the_same_multiday_occurrence_in_day_view() {
    let dir = tempfile::tempdir().unwrap();
    let calendar_dir = dir.path().join("calendar");
    std::fs::create_dir(&calendar_dir).unwrap();
    std::fs::write(
        calendar_dir.join("overnight.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000001
when:
  kind: date_time_span
  start: "2026-11-24T22:00:00+08:00"
  end: "2026-11-26T02:00:00+08:00"
  timezone: Asia/Shanghai
availability: busy
---
# Overnight maintenance
"#,
    )
    .unwrap();
    let vault = Workspace::load(dir.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let mut state = State::new("2026-11-25".parse().unwrap());

    press(&mut state, &vault, " uw");
    let selected = state
        .week(&vault)
        .unwrap()
        .focused_timed(state.day, state.week_hour, vault.timezone())
        .map(calendar_focus);
    let text = screen(&state, &vault, 84, 24);
    assert!(text.contains("← cont."), "{text}");
    assert!(text.contains("Overnight maintenance"), "{text}");
    assert!(matches!(
        selected,
        Some(FocusIdentity::Calendar {
            id,
            kind: CalendarKind::Event,
            occurrence: Occurrence::Span(Span::DateTimeSpan(_)),
        }) if id.to_string() == "40000000-0000-4000-8000-000000000001"
    ));

    press(&mut state, &vault, "\n");

    assert_eq!(state.view, View::Day);
    let focused = state.selected_focus(&vault).unwrap();
    assert!(matches!(
        focused,
        FocusIdentity::Calendar {
            id,
            kind: CalendarKind::Event,
            occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
        } if id.to_string() == "40000000-0000-4000-8000-000000000001"
            && span.start().to_rfc3339() == "2026-11-24T22:00:00+08:00"
            && span.end().to_rfc3339() == "2026-11-26T02:00:00+08:00"
    ));
}

#[test]
fn day_preserves_dst_offsets_and_excludes_the_midnight_end_date() {
    let dir = tempfile::tempdir().unwrap();
    let calendar_dir = dir.path().join("calendar");
    std::fs::create_dir(&calendar_dir).unwrap();
    std::fs::write(
        calendar_dir.join("night.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000001
when:
  kind: date_time_span
  start: "2026-11-01T01:15:00-04:00"
  end: "2026-11-02T00:00:00-05:00"
  timezone: America/New_York
availability: busy
---
# Overnight
"#,
    )
    .unwrap();
    let vault = Workspace::load(dir.path(), "America/New_York".parse().unwrap()).unwrap();
    let mut state = State::new("2026-11-01".parse().unwrap());
    press(&mut state, &vault, " ud");
    let text = screen(&state, &vault, 84, 20);
    assert!(
        text.contains("01:15 -04:00–2026-11-02 00:00 -05:00"),
        "{text}"
    );
    press(&mut state, &vault, "l");
    let text = screen(&state, &vault, 84, 20);
    assert!(!text.contains("Overnight"), "{text}");
}

#[test]
fn graph_locates_outline_focus_and_follows_outgoing_and_incoming_edges() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    let mapping_id = Id::parse_str("30000000-0000-4000-8000-000000000002").unwrap();
    state.view = View::Outline;
    state.row = mcbtodo_application::project_outline(vault.local())
        .iter()
        .position(|item| item.id == mapping_id)
        .unwrap();
    press(&mut state, &vault, "g");
    assert_eq!(state.view.label(), "Graph");
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("mapping.md")
    );
    let text = screen(&state, &vault, 52, 22);
    for label in [
        "阅读 Sv39 规范",
        "实现地址转换",
        "[blocked]",
        "Prerequisites",
        "Dependents",
    ] {
        assert!(text.contains(label), "missing {label}\n{text}");
    }
    press(&mut state, &vault, "vlx");
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("translation.md")
    );
    let text = screen(&state, &vault, 52, 22);
    assert!(text.contains("2 nodes"), "{text}");
    press(&mut state, &vault, "h ul");
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("mapping.md")
    );
}

#[test]
fn graph_projection_cache_refreshes_with_the_validated_vault_snapshot() {
    let (home, mut vault) = writable_project();
    let translation: Id = "30000000-0000-4000-8000-000000000003".parse().unwrap();
    let mut state = State::new("2026-11-25".parse().unwrap());
    state.switch(View::Graph, &vault);

    assert_eq!(
        state
            .graph_nodes(&vault)
            .unwrap()
            .iter()
            .find(|node| node.id == translation)
            .unwrap()
            .prerequisites
            .len(),
        1
    );

    let path = vault.local().source(translation).unwrap().to_owned();
    let contents = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        contents.replace(
            "depends_on: [30000000-0000-4000-8000-000000000002]",
            "depends_on: []",
        ),
    )
    .unwrap();
    let next = Vault::load(home.path(), vault.timezone()).unwrap();
    state.install_vault(&mut vault, next);

    assert!(
        state
            .graph_nodes(&vault)
            .unwrap()
            .iter()
            .find(|node| node.id == translation)
            .unwrap()
            .prerequisites
            .is_empty()
    );
}

#[test]
fn narrow_graph_keeps_the_selected_node_in_the_visible_window() {
    let (home, _) = writable_project();
    let units = home.path().join("projects/rust-os/units");
    for index in 100..132 {
        let title = if index == 131 {
            "Tail unit"
        } else if index == 100 {
            "Head unit"
        } else {
            "Middle unit"
        };
        std::fs::write(
            units.join(format!("unit-{index}.md")),
            format!(
                "---\nschema: mcbtodo.work-unit/v1\nid: 30000000-0000-4000-8000-{index:012}\nproject_id: 10000000-0000-4000-8000-000000000001\nparent_task_id: 20000000-0000-4000-8000-000000000001\nstatus: todo\n---\n\n# {title}\n"
            ),
        )
        .unwrap();
    }
    let vault = Workspace::load(home.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let mut state = State::new("2026-11-25".parse().unwrap());
    state.switch(View::Graph, &vault);
    let selected_row = state
        .graph_nodes(&vault)
        .unwrap()
        .iter()
        .position(|node| node.title == "Tail unit")
        .unwrap();
    state.row = selected_row;

    let text = screen(&state, &vault, 42, 14);

    assert!(text.contains("Tail unit"), "{text}");
    assert!(!text.contains("Head unit"), "{text}");
}

#[test]
fn short_graph_shows_edge_actions_and_keeps_the_target_visible() {
    let vault = fixture();
    let source: Id = "30000000-0000-4000-8000-000000000001".parse().unwrap();
    let target: Id = "30000000-0000-4000-8000-000000000003".parse().unwrap();
    let mut state = State::new("2026-11-25".parse().unwrap());
    state.switch(View::Graph, &vault);
    let ids = state.row_ids(&vault);
    state.row = ids.iter().position(|id| *id == source).unwrap();
    press(&mut state, &vault, "x");
    state.row = ids.iter().position(|id| *id == target).unwrap();

    let text = screen(&state, &vault, 30, 6);
    let lines: Vec<_> = text.lines().collect();
    assert!(lines[0].contains("SELECT · 1 nodes"), "{text}");
    assert!(
        lines[1..5].iter().any(|line| line.contains("实现地址转换")),
        "{text}"
    );
    assert_eq!(lines[5].trim(), "a add  d remove  Esc clear", "{text}");

    press(&mut state, &vault, "\x1b");
    let text = screen(&state, &vault, 30, 6);
    assert!(text.lines().last().unwrap().contains("nodes"), "{text}");
    assert!(!text.contains("Esc clear"), "{text}");
}

#[test]
fn graph_shortcut_uses_the_highlighted_work_unit_and_keeps_the_date_range() {
    let vault = fixture();
    let mapping: Id = "30000000-0000-4000-8000-000000000002".parse().unwrap();
    let previously_focused = "30000000-0000-4000-8000-000000000001".parse().unwrap();
    for view_key in ['d', 'a', 'l'] {
        let mut state = State::new("2026-11-24".parse().unwrap());
        press(&mut state, &vault, &format!("vl u{view_key}"));
        let row = state
            .row_ids(&vault)
            .iter()
            .position(|&id| id == mapping)
            .unwrap();
        press(&mut state, &vault, &"j".repeat(row));
        // A prior view can leave a remembered ID different from the visible row.
        state.document_id = Some(previously_focused);
        let dates = state.selected_range();
        let day = state.day;
        assert!(screen(&state, &vault, 38, 18).contains("g Graph"));

        press(&mut state, &vault, "g");
        assert!(state.view == View::Graph);
        assert_eq!(state.selected_document(&vault), Some(mapping));
        assert_eq!(state.day, day);
        assert_eq!(state.selected_range(), dates);
    }
}

#[test]
fn graph_shortcut_explains_why_a_calendar_event_cannot_open_graph() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    press(&mut state, &vault, " ud");
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("university.md")
    );
    let selected = state.selected_document(&vault);
    press(&mut state, &vault, "g");
    assert!(state.view == View::Day);
    assert_eq!(state.selected_document(&vault), selected);
    assert!(screen(&state, &vault, 38, 18).contains("Select a WorkUnit"));
}

#[test]
fn graph_dependency_edit_previews_then_confirms_or_cancels() {
    let vault = fixture();
    let read_spec: Id = "30000000-0000-4000-8000-000000000001".parse().unwrap();
    let mapping: Id = "30000000-0000-4000-8000-000000000002".parse().unwrap();
    let translation: Id = "30000000-0000-4000-8000-000000000003".parse().unwrap();
    let mut state = State::new("2026-11-25".parse().unwrap());
    state.switch(View::Graph, &vault);
    state.row = state
        .row_ids(&vault)
        .iter()
        .position(|&id| id == read_spec)
        .unwrap();
    state.handle(
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
        &vault,
    );
    state.row = state
        .row_ids(&vault)
        .iter()
        .position(|&id| id == translation)
        .unwrap();
    assert_eq!(
        state.handle(
            KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
            &vault
        ),
        Action::Continue
    );
    let preview = screen(&state, &vault, 72, 18);
    press(&mut state, &vault, "\x1b:graph add-dependency\n");
    assert_eq!(screen(&state, &vault, 72, 18), preview);
    assert!(preview.contains("Review dependency changes"), "{preview}");
    assert!(
        preview.contains("阅读 Sv39 规范 → 实现地址转换"),
        "{preview}"
    );
    let narrow = screen(&state, &vault, 28, 6);
    assert!(narrow.contains("Target:"), "{narrow}");
    state.handle(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), &vault);
    let end = screen(&state, &vault, 28, 6);
    let impact: String = end
        .lines()
        .skip(2)
        .take(2)
        .map(|line| {
            line.strip_prefix('│')
                .unwrap()
                .strip_suffix('│')
                .unwrap()
                .trim_end()
        })
        .collect();
    assert_eq!(impact, "No WorkUnit blocking status changes", "{end}");
    assert!(end.contains("y apply  Esc cancel"), "{end}");
    state.handle(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE), &vault);
    assert_eq!(screen(&state, &vault, 28, 6), narrow);
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert!(matches!(state.overlay, Overlay::None));
    assert!(
        !vault
            .local()
            .work_unit(translation)
            .unwrap()
            .data
            .depends_on
            .contains(&read_spec)
    );

    state.row = state
        .row_ids(&vault)
        .iter()
        .position(|&id| id == mapping)
        .unwrap();
    state.handle(
        KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
        &vault,
    );
    state.row = state
        .row_ids(&vault)
        .iter()
        .position(|&id| id == translation)
        .unwrap();
    state.handle(
        KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
        &vault,
    );
    let preview = screen(&state, &vault, 72, 18);
    assert!(preview.contains("Unblocked: 实现地址转换"), "{preview}");
    let Action::SetGraphDependencies(edit) = state.handle(
        KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
        &vault,
    ) else {
        panic!("expected confirmed dependency edit");
    };
    assert_eq!(edit.target, translation);
    assert!(edit.prerequisites.is_empty());
    assert_eq!(
        edit.revision,
        vault.local().revision(translation).unwrap().digest()
    );
}

fn writable_project() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    let vault = copy_project(dir.path());
    (dir, vault)
}

fn copy_project(root: &Path) -> Workspace {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/vault/projects/rust-os");
    let target = root.join("projects/rust-os");
    for relative in [
        "project.md",
        "tasks/memory.md",
        "units/mapping.md",
        "units/read-spec.md",
        "units/translation.md",
    ] {
        let path = target.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(source.join(relative), path).unwrap();
    }
    Workspace::load(root, chrono_tz::Asia::Shanghai).unwrap()
}

fn submit_time_block(state: &mut State, vault: &Workspace) -> time_block::Submission {
    match state.handle(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), vault) {
        Action::CreateTimeBlock(block) => block,
        action => panic!("expected a time block submission, got {action:?}"),
    }
}

#[test]
fn short_time_block_form_keeps_active_field_and_escape_visible() {
    let vault = fixture();
    let mut state = State::new("2026-11-20".parse().unwrap());
    press(&mut state, &vault, " tb映射");
    let picker = screen(&state, &vault, 28, 5);
    let rows: Vec<_> = picker.lines().collect();
    assert!(
        rows[1..4].iter().any(|row| row.contains("Sv39 页表映射")),
        "{picker}"
    );
    assert!(
        rows[4].contains("Enter") && rows[4].contains("Esc"),
        "{picker}"
    );

    press(&mut state, &vault, "\n13:30\n15:00");
    let editor = screen(&state, &vault, 28, 5);
    let rows: Vec<_> = editor.lines().collect();
    assert!(
        rows[1..4]
            .iter()
            .any(|row| row.contains("End") && row.contains("15:00▏")),
        "{editor}"
    );
    assert!(
        rows[4].contains("Enter save") && rows[4].contains("Esc"),
        "{editor}"
    );

    press(&mut state, &vault, "\x1b\x1b");
    assert!(matches!(state.overlay, Overlay::None));
}

#[test]
fn time_block_command_and_both_menus_open_the_same_picker() {
    let vault = fixture();
    let day = "2026-11-20".parse().unwrap();
    let open = |keys| {
        let mut state = State::new(day);
        press(&mut state, &vault, keys);
        assert!(matches!(state.overlay, Overlay::TimeBlock(_)), "{keys:?}");
        screen(&state, &vault, 80, 14)
    };
    let typed = open(":time-block\n");
    assert_eq!(open(":create time-block\n"), typed);
    assert_eq!(open(" cb"), typed);
    assert_eq!(open(" tb"), typed);
}

#[test]
fn month_menu_creates_work_unit_time_block_on_the_selected_date() {
    let (dir, mut vault) = writable_project();
    let mut state = State::new("2026-11-19".parse().unwrap());
    press(&mut state, &vault, "l t");
    assert!(screen(&state, &vault, 80, 24).contains("b add time block"));
    press(&mut state, &vault, "b映射");
    let text = screen(&state, &vault, 42, 14);
    assert!(text.contains("Time block · 2026-11-20"), "{text}");
    assert!(text.contains("实现 Sv39 页表映射"), "{text}");
    assert!(!text.contains("阅读 Sv39"), "{text}");

    press(&mut state, &vault, "\n13:30\n12:30\n");
    let text = screen(&state, &vault, 80, 24);
    assert!(text.contains("Enter save"), "{text}");
    assert_eq!(
        state.message,
        mcbtodo_domain::time::TimeError::TimeOrder.to_string()
    );
    assert!(text.contains("13:30") && text.contains("12:30"), "{text}");
    for _ in 0..5 {
        state.handle(
            KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
            &vault,
        );
    }
    press(&mut state, &vault, "15:00");
    let block = submit_time_block(&mut state, &vault);
    let (id, when) = (block.unit, block.when);
    assert!(!vault.local().calendar().iter().any(|entry| {
        entry.id == id && matches!(entry.occurrence, Occurrence::Span(Span::DateTimeSpan(span)) if span == when)
    }));
    let paths = WorkspacePaths::from_home(dir.path().to_owned());
    state.create_time_block(dir.path(), &mut vault, &paths, block);
    let text = screen(&state, &vault, 80, 24);
    assert!(text.contains("Day  2026-11-20"), "{text}");
    assert!(text.contains("Time block saved"), "{text}");
    assert!(text.contains("13:30–15:00  实现 Sv39 页表映射"), "{text}");
    assert_eq!(state.day_entries(&vault).unwrap()[state.row].id, id);

    let persisted = Vault::load(dir.path(), vault.timezone()).unwrap();
    assert!(persisted.calendar().iter().any(|entry| {
        entry.id == id
            && entry.busy
            && matches!(entry.occurrence, Occurrence::Span(Span::DateTimeSpan(span)) if span == when)
    }));
}

#[test]
#[cfg(target_os = "linux")]
fn default_time_block_leaves_the_work_unit_unchanged_when_the_daemon_is_absent() {
    let home = tempfile::tempdir().unwrap();
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize().unwrap();
    let root = paths.vault_root();
    let mut vault = copy_project(&root);
    let mut state = State::new("2026-11-20".parse().unwrap());
    press(&mut state, &vault, " tb映射\n13:30\n15:00");
    let block = submit_time_block(&mut state, &vault);
    let path = vault.local().source(block.unit).unwrap().to_owned();
    let original = std::fs::read(&path).unwrap();

    state.create_time_block(&root, &mut vault, &paths, block);

    assert!(state.message.contains("Start mcbtodo serve"));
    assert!(matches!(state.overlay, Overlay::TimeBlock(_)));
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[cfg(target_os = "linux")]
#[test]
fn offline_time_block_picker_does_not_offer_locally_loaded_work_units() {
    let (dir, vault) = writable_project();
    let paths = WorkspacePaths::from_home(dir.path().to_owned());
    paths.initialize().unwrap();
    let mut state = State::new("2026-11-20".parse().unwrap());
    let vault = Workspace::daemon(vault.timezone(), paths);

    press(&mut state, &vault, " tb");

    assert!(matches!(state.overlay, Overlay::None));
    assert!(state.message.contains("Cannot load WorkUnits"));
    assert!(state.message.contains("Start mcbtodo serve"));
    let text = screen(&state, &vault, 100, 20);
    assert!(text.contains("Cannot load WorkUnits"), "{text}");
}

#[cfg(target_os = "linux")]
#[test]
fn time_block_retains_the_daemon_candidate_and_reviewed_revision_across_reload() -> Result<()> {
    use std::{os::unix::net::UnixListener, thread};

    use mcbtodo_protocol::{ErrorCode, Request, Response, wire};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let root = paths.vault_root();
    let vault = Workspace::load(&root, chrono_tz::Asia::Shanghai)?;
    let reviewed = copy_project(&root);
    let unit = "30000000-0000-4000-8000-000000000002".parse()?;
    assert!(vault.local().work_unit(unit).is_none());
    let original_revision = reviewed.local().revision(unit).unwrap().digest();
    let path = reviewed.local().source(unit).unwrap();
    let rows = mcbtodo_application::project_outline(reviewed.local());
    let listener = UnixListener::bind(paths.socket_path())?;
    let peer = thread::spawn(move || -> Result<Request> {
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        assert!(matches!(wire::read(&mut stream)?, Request::Outline { .. }));
        wire::write_outline(&mut stream, rows)?;

        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        let request = wire::read(&mut stream)?;
        wire::write(
            &mut stream,
            &Response::Error {
                code: ErrorCode::StaleRevision,
                message: "WorkUnit has changed".into(),
            },
        )?;
        Ok(request)
    });
    let mut state = State::new("2026-11-20".parse()?);
    let mut vault = Workspace::daemon(vault.timezone(), paths.clone());
    press(&mut state, &vault, ":time-block\n映射");
    let picker = screen(&state, &vault, 80, 14);
    assert!(picker.contains("实现 Sv39 页表映射"), "{picker}");
    press(&mut state, &vault, "\n13:30\n15:00");

    let edited = format!("{}\nConcurrent edit.\n", std::fs::read_to_string(path)?);
    std::fs::write(path, &edited)?;
    let current = Vault::load(&root, chrono_tz::Asia::Shanghai)?;
    assert_ne!(current.revision(unit).unwrap().digest(), original_revision);
    assert!(state.refresh_external(&root, &mut vault));
    assert!(matches!(vault, Workspace::Daemon { .. }));

    let block = submit_time_block(&mut state, &vault);
    assert_eq!(block.unit, unit);
    let when = block.when;
    state.create_time_block(&root, &mut vault, &paths, block);
    assert_eq!(
        peer.join().unwrap()?,
        Request::CreateTimeBlock {
            work_unit_id: unit,
            work_unit_revision: original_revision,
            start: when.start(),
            end: when.end(),
        }
    );
    assert_eq!(std::fs::read_to_string(path)?, edited);
    let editor = screen(&state, &vault, 80, 14);
    assert!(editor.contains("WorkUnit changed"), "{editor}");
    assert!(
        editor.contains("13:30") && editor.contains("15:00"),
        "{editor}"
    );
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn default_time_block_response_loss_reports_the_interval_without_replaying() {
    use super::creation_tests::disconnect_after_request;
    use mcbtodo_protocol::Request;

    let home = tempfile::tempdir().unwrap();
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize().unwrap();
    let root = paths.vault_root();
    let mut vault = copy_project(&root);
    let mut state = State::new("2026-11-20".parse().unwrap());
    press(&mut state, &vault, " tb映射\n13:30\n15:00");
    let block = submit_time_block(&mut state, &vault);
    let (unit, when, observed) = (block.unit, block.when, block.revision.clone());
    let path = vault.local().source(unit).unwrap().to_owned();
    let original = std::fs::read(&path).unwrap();

    let sent = disconnect_after_request(&paths, || {
        state.create_time_block(&root, &mut vault, &paths, block);
    });

    assert_eq!(
        sent,
        Request::CreateTimeBlock {
            work_unit_id: unit,
            work_unit_revision: observed,
            start: when.start(),
            end: when.end(),
        }
    );
    assert!(matches!(state.overlay, Overlay::None));
    assert!(state.message.contains("outcome unknown"));
    assert!(state.message.contains(&unit.to_string()));
    assert!(state.message.contains("13:30–15:00"));
    assert_eq!(std::fs::read(path).unwrap(), original);
}

#[test]
fn a_stale_time_block_write_keeps_the_form_and_preserves_concurrent_edits() {
    let (dir, mut vault) = writable_project();
    let mut state = State::new("2026-11-20".parse().unwrap());
    press(&mut state, &vault, " tb映射\n13:30\n15:00");
    let block = submit_time_block(&mut state, &vault);
    let path = vault.local().source(block.unit).unwrap().to_owned();
    let edited = format!(
        "{}\nConcurrent edit.\n",
        std::fs::read_to_string(&path).unwrap()
    );
    std::fs::write(&path, &edited).unwrap();
    let paths = WorkspacePaths::from_home(dir.path().to_owned());
    state.create_time_block(dir.path(), &mut vault, &paths, block);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
    let text = screen(&state, &vault, 80, 24);
    assert!(text.contains("WorkUnit changed"), "{text}");
    assert!(text.contains("13:30") && text.contains("15:00"), "{text}");
    press(&mut state, &vault, "\x1b\x1b");
    assert!(matches!(state.overlay, Overlay::None));
    assert!(state.view == View::Month);
}

#[test]
fn time_block_confirmation_keeps_the_revision_chosen_before_auto_reload() {
    let (dir, mut vault) = writable_project();
    let mut state = State::new("2026-11-20".parse().unwrap());
    press(&mut state, &vault, " tb映射\n13:30\n15:00");

    let path = dir.path().join("projects/rust-os/units/mapping.md");
    let edited = format!(
        "{}\nConcurrent edit.\n",
        std::fs::read_to_string(&path).unwrap()
    );
    std::fs::write(&path, &edited).unwrap();
    assert!(state.refresh_external(dir.path(), &mut vault));

    let block = submit_time_block(&mut state, &vault);
    let paths = WorkspacePaths::from_home(dir.path().to_owned());
    state.create_time_block(dir.path(), &mut vault, &paths, block);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
    let text = screen(&state, &vault, 80, 24);
    assert!(text.contains("WorkUnit changed"), "{text}");
    assert!(text.contains("13:30") && text.contains("15:00"), "{text}");
}

#[cfg(target_os = "linux")]
#[test]
fn graph_opens_the_selected_daemon_work_unit_absent_from_local_snapshot() -> Result<()> {
    use std::{os::unix::net::UnixListener, thread};

    use mcbtodo_protocol::wire;
    use serde_json::{Value, json};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
    let listener = UnixListener::bind(paths.socket_path())?;
    let first = Id::from_u128(21);
    let second = Id::from_u128(22);
    let peer = thread::spawn(move || -> Result<()> {
        let (mut stream, _) = listener.accept()?;
        assert_eq!(wire::read::<Value>(&mut stream)?["command"], "outline");
        wire::write(
            &mut stream,
            &json!({
                "result": "outline", "more": false, "items": [{
                    "id": second, "depth": 2, "title": "Remote dependent",
                    "source_path": "projects/example/units/remote.md", "project_id": null,
                    "task_id": null, "blocked": true, "revision": "revision"
                }]
            }),
        )?;
        let (mut stream, _) = listener.accept()?;
        assert_eq!(
            wire::read::<Value>(&mut stream)?["command"],
            "work_unit_graph"
        );
        wire::write(
            &mut stream,
            &json!({
                "result": "work_unit_graph", "more": false, "items": [
                    {"id": first, "title": "Remote prerequisite", "status": "todo", "blocked": false,
                     "prerequisites": [], "dependents": [second]},
                    {"id": second, "title": "Remote dependent", "status": "todo", "blocked": true,
                     "prerequisites": [first], "dependents": []}
                ]
            }),
        )?;
        let (mut stream, _) = listener.accept()?;
        let request: Value = wire::read(&mut stream)?;
        assert_eq!(request["command"], "preview_work_unit_dependency_change");
        assert_eq!(request["target"], second.to_string());
        assert_eq!(request["sources"], json!([first]));
        assert_eq!(request["operation"], "remove");
        wire::write(
            &mut stream,
            &json!({
                "result": "work_unit_dependency_preview",
                "target": second, "prerequisites": [], "added": [], "removed": [first],
                "newly_blocked": [], "unblocked": [second], "revision": "server revision",
                "titles": { (first.to_string()): "Reviewed prerequisite",
                            (second.to_string()): "Reviewed dependent" }
            }),
        )?;
        let (mut stream, _) = listener.accept()?;
        let request: Value = wire::read(&mut stream)?;
        assert_eq!(request["command"], "set_work_unit_dependencies");
        assert_eq!(request["target"], second.to_string());
        assert_eq!(request["prerequisites"], json!([]));
        assert_eq!(request["revision"], "server revision");
        wire::write(
            &mut stream,
            &json!({"result": "error", "code": "stale_revision", "message": "WorkUnit changed"}),
        )?;
        Ok(())
    });
    let mut state = State::new("2026-11-25".parse()?);
    state.view = View::Outline;
    let mut vault = Workspace::daemon(vault.timezone(), paths.clone());
    press(&mut state, &vault, "g");
    assert_eq!(state.view.label(), "Graph", "{}", state.message);
    assert_eq!(state.selected_document(&vault), Some(second));
    assert!(screen(&state, &vault, 80, 22).contains("Remote prerequisite"));
    press(&mut state, &vault, "h");
    assert_eq!(state.selected_document(&vault), Some(first));
    press(&mut state, &vault, "xl");
    assert_eq!(state.selected_document(&vault), Some(second));
    press(&mut state, &vault, ":graph remove-dependency\n");
    assert!(screen(&state, &vault, 80, 22).contains("Reviewed prerequisite → Reviewed dependent"));
    let Action::SetGraphDependencies(edit) = state.handle(
        KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
        &vault,
    ) else {
        panic!("expected the reviewed dependency edit");
    };
    state.set_graph_dependencies(&paths.vault_root(), &mut vault, edit);
    assert!(
        state.message.contains("WorkUnit changed"),
        "{}",
        state.message
    );
    peer.join().unwrap()?;
    Ok(())
}

#[test]
fn month_enter_to_agenda_returns_to_month_with_date_and_visible_hint() {
    let vault = fixture();
    let start_day = "2026-11-24".parse().unwrap();
    let selected_day = "2026-11-25".parse().unwrap();
    let mut state = State::new(start_day);

    press(&mut state, &vault, "l");
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, selected_day);
    let month_before = screen(&state, &vault, 84, 16);
    assert!(!month_before.contains("Esc Month"), "{month_before}");

    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.day, selected_day);

    let wide = screen(&state, &vault, 84, 16);
    assert!(
        wide.lines().last().unwrap().contains("Esc Month"),
        "expected visible Esc Month hint in wide Agenda footer:\n{wide}"
    );
    let compact = screen(&state, &vault, 34, 8);
    assert!(
        compact.lines().last().unwrap().contains("Esc Month"),
        "expected visible Esc Month hint in compact Agenda footer:\n{compact}"
    );
    let narrow = screen(&state, &vault, 24, 6);
    let narrow_footer = narrow.lines().last().unwrap();
    assert!(
        narrow_footer.contains("Esc Month") && narrow_footer.contains("g Graph"),
        "expected Esc Month and Graph shortcut in narrow Agenda footer:\n{narrow}"
    );

    // Move inside Agenda (including peeking at the next day), then Esc must return to Month on selected_day.
    press(&mut state, &vault, "jl");
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.day.to_string(), "2026-11-26");

    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, selected_day);
    let month_after = screen(&state, &vault, 84, 16);
    assert!(month_after.contains("Month  2026-11-25"), "{month_after}");
    assert!(!month_after.contains("Esc Month"), "{month_after}");

    // Another Esc at the root Month view must never exit.
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, selected_day);
}

#[test]
fn week_enter_day_enter_agenda_returns_layer_by_layer_preserving_date_and_focus() {
    let (dir, _) = writable_project();
    let calendar_dir = dir.path().join("calendar");
    std::fs::create_dir_all(&calendar_dir).unwrap();
    std::fs::write(
        calendar_dir.join("morning.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000021
when:
  kind: date_time_span
  start: "2026-11-25T09:00:00+08:00"
  end: "2026-11-25T10:00:00+08:00"
  timezone: Asia/Shanghai
availability: busy
---
# Morning standup
"#,
    )
    .unwrap();
    std::fs::write(
        calendar_dir.join("review.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000022
when:
  kind: date_time_span
  start: "2026-11-25T14:00:00+08:00"
  end: "2026-11-25T15:30:00+08:00"
  timezone: Asia/Shanghai
availability: free
---
# Afternoon review
"#,
    )
    .unwrap();
    let vault = Workspace::load(dir.path(), "Asia/Shanghai".parse().unwrap()).unwrap();
    let target_day = "2026-11-25".parse().unwrap();
    let mut state = State::new(target_day);

    press(&mut state, &vault, " uwj");
    assert_eq!(state.view, View::Week);
    assert_eq!(state.day, target_day);
    let week_hour = state.week_hour;
    assert_eq!(week_hour, 1);

    // Week -> Enter -> Day
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Day);
    assert_eq!(state.day, target_day);
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("review.md")
    );
    let day_wide = screen(&state, &vault, 84, 16);
    assert!(
        day_wide.lines().last().unwrap().contains("Esc Week"),
        "expected Esc Week hint in drilled-down Day footer:\n{day_wide}"
    );
    let day_narrow = screen(&state, &vault, 24, 6);
    assert!(
        day_narrow.lines().last().unwrap().contains("Esc Week"),
        "expected Esc Week hint in narrow Day footer:\n{day_narrow}"
    );

    // Move focus inside Day, then Day -> Enter -> Agenda
    press(&mut state, &vault, "j");
    let day_row = state.row;
    let day_focus = state.selected_focus(&vault).unwrap();
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("mapping.md")
    );

    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.day, target_day);
    let agenda_wide = screen(&state, &vault, 84, 16);
    assert!(
        agenda_wide.lines().last().unwrap().contains("Esc Day"),
        "expected Esc Day hint in drilled-down Agenda footer:\n{agenda_wide}"
    );
    let agenda_narrow = screen(&state, &vault, 24, 6);
    assert!(
        agenda_narrow.lines().last().unwrap().contains("Esc Day"),
        "expected Esc Day hint in narrow Agenda footer:\n{agenda_narrow}"
    );

    // Move selection in Agenda before stepping back.
    press(&mut state, &vault, "k");

    // First Esc: Agenda -> Day, preserving Day date and row focus.
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Day);
    assert_eq!(state.day, target_day);
    assert_eq!(state.row, day_row);
    assert_eq!(state.selected_focus(&vault), Some(day_focus));
    assert!(
        screen(&state, &vault, 84, 16)
            .lines()
            .last()
            .unwrap()
            .contains("Esc Week")
    );

    // Second Esc: Day -> Week, preserving Week date and hour focus.
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Week);
    assert_eq!(state.day, target_day);
    assert_eq!(state.week_hour, week_hour);
    assert!(
        !screen(&state, &vault, 84, 16)
            .lines()
            .last()
            .unwrap()
            .contains("Esc ")
    );

    // Third Esc at Week must be a harmless no-op and never quit.
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Week);
    assert_eq!(state.day, target_day);
    assert_eq!(state.week_hour, week_hour);
}

#[test]
fn week_enter_after_prior_agenda_visit_does_not_drift_to_stale_day() {
    let vault = fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());

    // Visit Agenda on 2026-11-25, return to Month, then switch to Week and move to 2026-11-26.
    press(&mut state, &vault, "\n\x1b uwl");
    assert_eq!(state.view, View::Week);
    assert_eq!(state.day.to_string(), "2026-11-26");

    press(&mut state, &vault, "\n");
    assert_eq!(state.view, View::Day);
    assert_eq!(state.day.to_string(), "2026-11-26");

    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Week);
    assert_eq!(state.day.to_string(), "2026-11-26");
}

#[test]
fn direct_agenda_esc_resets_row_without_switching_views_or_exiting_and_hides_back_hint() {
    let vault = fixture();
    let day = "2026-11-25".parse().unwrap();

    for entry_keys in [" ua", ":view agenda\n"] {
        let mut state = State::new(day);
        press(&mut state, &vault, entry_keys);
        assert_eq!(state.view, View::Agenda, "{entry_keys:?}");
        let wide = screen(&state, &vault, 84, 16);
        let footer = wide.lines().last().unwrap();
        assert!(!footer.contains("Esc "), "{entry_keys:?}\n{wide}");

        press(&mut state, &vault, "j");
        assert!(state.row > 0, "{entry_keys:?}");
        assert_eq!(
            state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
            Action::Continue
        );
        assert_eq!(state.view, View::Agenda, "{entry_keys:?}");
        assert_eq!(state.row, 0, "{entry_keys:?}");

        assert_eq!(
            state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
            Action::Continue
        );
        assert_eq!(state.view, View::Agenda, "{entry_keys:?}");
        assert_eq!(state.day, day, "{entry_keys:?}");
    }
}

#[test]
fn date_range_selection_esc_clears_anchor_before_returning_to_origin_view() {
    let vault = fixture();
    let range_start = "2026-11-24".parse().unwrap();
    let range_end = "2026-11-25".parse().unwrap();
    let mut state = State::new(range_start);

    press(&mut state, &vault, "vl\n");
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.selected_range(), (range_start, range_end));
    assert_eq!(state.anchor, Some(range_start));
    let selecting = screen(&state, &vault, 84, 16);
    assert!(
        selecting.lines().last().unwrap().contains("Esc clear"),
        "expected Esc clear while range selection is active:\n{selecting}"
    );

    press(&mut state, &vault, "j");
    assert!(state.row > 0);

    // First Esc clears the date-range anchor and stays in Agenda.
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.anchor, None);
    assert_eq!(state.row, 0);
    assert_eq!(state.selected_range(), (range_end, range_end));
    let cleared = screen(&state, &vault, 84, 16);
    assert!(
        cleared.lines().last().unwrap().contains("Esc Month"),
        "expected Esc Month after clearing range selection:\n{cleared}"
    );

    // Second Esc returns to Month on the selected day.
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, range_end);
    assert_eq!(state.anchor, None);
}

#[test]
fn overlays_manual_view_switches_and_custom_keymaps_preserve_esc_precedence_and_clear_stale_back_stack()
 {
    let vault = fixture();
    let start_day = "2026-11-24".parse().unwrap();
    let selected_day = "2026-11-25".parse().unwrap();
    let mut state = State::new(start_day);
    state.keymap = keymap::Keymap::from_test_config(
        "[keys.normal]\n'M' = 'menu.space'\n'!' = 'help.open'\n\
            ';' = 'command.open'\n'H' = 'navigation.left'\n'J' = 'navigation.down'\n\
            'K' = 'navigation.up'\n'L' = 'navigation.right'\n'S' = 'mode.select'\n\
            'E' = 'document.edit'\n[keys.normal.views]\n'2' = 'view.week'\n'4' = 'view.agenda'\n'3' = 'view.day'\n[keys.normal.workflow]\n\
            'h' = 'navigation.left'\n'l' = 'navigation.right'\n",
    );

    // Move with custom key and drill down Month -> Agenda.
    press(&mut state, &vault, "L\n");
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.day, selected_day);
    let agenda = screen(&state, &vault, 92, 16);
    let footer = agenda.lines().last().unwrap();
    assert!(
        footer.contains("Esc Month")
            && footer.contains("HL date")
            && footer.contains("JK entry")
            && footer.contains("E edit")
            && footer.contains("M menu"),
        "expected drilled-down Agenda footer to combine Esc Month with custom keymap:\n{agenda}"
    );

    // Overlays opened from a drilled-down view consume Esc first without popping the back stack.
    press(&mut state, &vault, "M");
    assert!(matches!(state.overlay, Overlay::Space(_)));
    press(&mut state, &vault, "\x1b");
    assert!(matches!(state.overlay, Overlay::None));
    assert_eq!(state.view, View::Agenda);

    press(&mut state, &vault, ";");
    assert!(matches!(state.overlay, Overlay::Command { .. }));
    press(&mut state, &vault, "\x1b");
    assert!(matches!(state.overlay, Overlay::None));
    assert_eq!(state.view, View::Agenda);

    press(&mut state, &vault, "!");
    assert!(matches!(state.overlay, Overlay::Help(_)));
    let help = screen(&state, &vault, 96, 36);
    assert!(help.contains("Esc clears selection"), "{help}");
    assert!(help.contains("Esc returns to previous view"), "{help}");
    press(&mut state, &vault, "\x1b");
    assert!(matches!(state.overlay, Overlay::None));
    assert_eq!(state.view, View::Agenda);

    // Custom select key sets anchor; Esc clears anchor first, then second Esc returns to Month.
    press(&mut state, &vault, "S");
    assert_eq!(state.anchor, Some(selected_day));
    press(&mut state, &vault, "\x1b");
    assert_eq!(state.anchor, None);
    assert_eq!(state.view, View::Agenda);
    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, selected_day);

    // Manual view switch via custom menu clears the drill-down return stack.
    press(&mut state, &vault, "\nMu2");
    assert_eq!(state.view, View::Week);
    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Week);

    // Manual :view command from a drilled-down Day clears the return stack and removes the back hint.
    press(&mut state, &vault, "\n");
    assert_eq!(state.view, View::Day);
    press(&mut state, &vault, ";view agenda\n");
    assert_eq!(state.view, View::Agenda);
    assert!(
        !screen(&state, &vault, 92, 16)
            .lines()
            .last()
            .unwrap()
            .contains("Esc ")
    );
    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Agenda);

    // Jumping to Graph from a drilled-down Day clears the return stack.
    press(&mut state, &vault, "Mu2\n");
    assert_eq!(state.view, View::Day);
    let mapping: Id = "30000000-0000-4000-8000-000000000002".parse().unwrap();
    let row = state
        .row_ids(&vault)
        .iter()
        .position(|&id| id == mapping)
        .unwrap();
    state.row = row;
    press(&mut state, &vault, "g");
    assert_eq!(state.view, View::Graph);
    press(&mut state, &vault, "Mu3");
    assert_eq!(state.view, View::Day);
    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Day);
}

fn calendar_pane_fixture() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    let project_dir = dir.path().join("projects/phase3");
    let tasks_dir = project_dir.join("tasks");
    let calendar_dir = dir.path().join("calendar");
    std::fs::create_dir_all(&tasks_dir).unwrap();
    std::fs::create_dir_all(&calendar_dir).unwrap();
    std::fs::write(
        project_dir.join("project.md"),
        r#"---
schema: mcbtodo.project/v1
id: 10000000-0000-4000-8000-000000000058
status: active
active_period:
  kind: date_span
  start: 2026-11-20
  through: 2026-12-15
deadline:
  kind: date
  value: 2026-11-29
---
# 日历工作区 Phase 3
"#,
    )
    .unwrap();
    let template_id: Id = "20000000-0000-4000-8000-000000000099".parse().unwrap();
    let occurrence_date: NaiveDate = "2026-11-29".parse().unwrap();
    let occurrence_id = mcbtodo_domain::TaskOccurrence {
        template_id,
        date: occurrence_date,
    }
    .id();
    std::fs::write(
        tasks_dir.join("daily-template.md"),
        format!(
            r#"---
schema: mcbtodo.task/v1
id: {template_id}
project_id: 10000000-0000-4000-8000-000000000058
status: todo
recurrence:
  start: "2026-11-29"
  through: "2026-11-29"
  frequency: daily
  interval: 1
  dst:
    gap: skip
    fold: earlier
---
# 每日核对模板
"#
        ),
    )
    .unwrap();
    std::fs::write(
        tasks_dir.join("daily-check.md"),
        format!(
            r#"---
schema: mcbtodo.task/v1
id: {occurrence_id}
project_id: 10000000-0000-4000-8000-000000000058
status: todo
occurrence:
  template_id: {template_id}
  date: "2026-11-29"
---
# 核对未定时任务 Checklist
"#
        ),
    )
    .unwrap();
    std::fs::write(
        calendar_dir.join("standup.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000058
when:
  kind: date_time_span
  start: "2026-11-29T09:30:00+08:00"
  end: "2026-11-29T10:30:00+08:00"
  timezone: Asia/Shanghai
availability: busy
---
# 今日站会 Standup
"#,
    )
    .unwrap();
    std::fs::write(
        calendar_dir.join("cross-month.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000059
when:
  kind: date_span
  start: 2026-11-29
  through: 2026-12-01
availability: busy
---
# 跨月里程碑 Review
"#,
    )
    .unwrap();
    std::fs::write(
        calendar_dir.join("dec-sync.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000060
when:
  kind: date_time_span
  start: "2026-12-01T14:00:00+08:00"
  end: "2026-12-01T15:30:00+08:00"
  timezone: Asia/Shanghai
availability: busy
---
# 架构评审 Sync
"#,
    )
    .unwrap();
    std::fs::write(
        calendar_dir.join("nov-busy.md"),
        r#"---
schema: mcbtodo.calendar-event/v1
id: 40000000-0000-4000-8000-000000000061
when:
  kind: date_span
  start: 2026-11-25
  through: 2026-11-25
availability: busy
---
# 校园活动 Campus
"#,
    )
    .unwrap();
    let vault = Workspace::load(dir.path(), chrono_tz::Asia::Shanghai).unwrap();
    (dir, vault)
}

fn render_buffer(
    state: &State,
    vault: &Workspace,
    width: u16,
    height: u16,
    palette: TuiTheme,
) -> ratatui::buffer::Buffer {
    let model = session::present(state, vault);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| render::draw(frame, &model, theme::Theme::with_palette(palette)))
        .unwrap()
        .buffer
        .clone()
}

fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
    (0..buffer.area.height)
        .map(|y| {
            let mut line = String::new();
            let mut x = 0;
            while x < buffer.area.width {
                let symbol = buffer[(x, y)].symbol();
                line.push_str(symbol);
                x += ratatui::text::Span::raw(symbol).width().max(1) as u16;
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn month_home_wide_renders_date_bar_calendar_and_grouped_day_agenda_at_100x30_and_110x52() {
    let (_dir, vault) = calendar_pane_fixture();
    let today: NaiveDate = "2026-11-29".parse().unwrap();
    let mut state = State::new(today);
    state.today = today;

    let wide_100 = screen(&state, &vault, 100, 30);
    assert!(wide_100.contains("2026-11-29 Sun"), "{wide_100}");
    assert!(wide_100.contains("[t Today]"), "{wide_100}");
    assert!(
        wide_100.contains("Day(d)")
            && wide_100.contains("Week(w)")
            && wide_100.contains("[Month(m)]"),
        "{wide_100}"
    );
    assert!(wide_100.contains("▶2026-11"), "{wide_100}");
    assert!(wide_100.contains(">[29*]"), "{wide_100}");
    assert!(wide_100.contains("Agenda · 2026-11-29 Sun"), "{wide_100}");
    // Timed, All-day, untimed tasks & deadlines, and ongoing active periods are clearly separated.
    assert!(wide_100.contains("Timed"), "{wide_100}");
    assert!(
        wide_100.contains("09:30–10:30  今日站会 Standup"),
        "{wide_100}"
    );
    assert!(wide_100.contains("All-day"), "{wide_100}");
    assert!(wide_100.contains("跨月里程碑 Review"), "{wide_100}");
    assert!(wide_100.contains("Tasks & Due"), "{wide_100}");
    assert!(wide_100.contains("[task] 核对未定时任务"), "{wide_100}");
    assert!(wide_100.contains("[due] 日历工作区 Phase 3"), "{wide_100}");
    assert!(wide_100.contains("Ongoing"), "{wide_100}");
    assert!(
        wide_100.contains("[active] 日历工作区 Phase 3"),
        "{wide_100}"
    );

    // 110x52 adds the optional Scope rail alongside Month and Day Agenda.
    let wide_110 = screen(&state, &vault, 110, 52);
    assert!(wide_110.contains("Scope"), "{wide_110}");
    assert!(wide_110.contains("Summary"), "{wide_110}");
    assert!(wide_110.contains("Agenda · 2026-11-29 Sun"), "{wide_110}");

    // Move to 2026-11-25 and switch Day / Week / Month within 3 keys preserving selected date.
    press(&mut state, &vault, "hhhh");
    let target: NaiveDate = "2026-11-25".parse().unwrap();
    assert_eq!(state.day, target);
    let moved = screen(&state, &vault, 100, 30);
    assert!(moved.contains("校园活动 Campus"), "{moved}");
    assert!(moved.contains(">25*"), "{moved}");
    assert!(moved.contains("[29*]"), "{moved}");

    press(&mut state, &vault, " ud");
    assert_eq!(state.view, View::Day);
    assert_eq!(state.day, target);
    let day_screen = screen(&state, &vault, 100, 30);
    assert!(day_screen.contains("[Day(d)]"), "{day_screen}");
    assert!(day_screen.contains("2026-11-25 Wed"), "{day_screen}");

    press(&mut state, &vault, " uw");
    assert_eq!(state.view, View::Week);
    assert_eq!(state.day, target);
    let week_screen = screen(&state, &vault, 100, 30);
    assert!(week_screen.contains("[Week(w)]"), "{week_screen}");
    assert!(week_screen.contains("2026-11-25 Wed"), "{week_screen}");

    press(&mut state, &vault, " um");
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, target);
    let back_month = screen(&state, &vault, 100, 30);
    assert!(back_month.contains("[Month(m)]"), "{back_month}");
    assert!(back_month.contains("2026-11-25 Wed"), "{back_month}");

    // `t` jumps to today via the shared Command::Today path.
    press(&mut state, &vault, "t");
    assert_eq!(
        state.day,
        chrono::Utc::now()
            .with_timezone(&vault.timezone())
            .date_naive()
    );
}

#[test]
fn week_day_agenda_detail_and_range_selection_preserve_esc_precedence() {
    let (_dir, vault) = calendar_pane_fixture();
    let dec1: NaiveDate = "2026-12-01".parse().unwrap();
    let mut state = State::new(dec1);
    state.today = "2026-11-29".parse().unwrap();

    // Week -> Enter -> Day -> Enter -> Agenda -> j -> Enter -> Detail -> Esc x3 -> Week.
    press(&mut state, &vault, " uw\n\nj\n");
    assert_eq!(state.view, View::Agenda);
    assert!(state.calendar_detail.is_some());
    assert_eq!(
        state.selected_document(&vault).unwrap().to_string(),
        "40000000-0000-4000-8000-000000000059"
    );
    assert!(
        state
            .source(&vault)
            .unwrap()
            .unwrap()
            .ends_with("cross-month.md")
    );
    let detail = screen(&state, &vault, 100, 30);
    assert!(detail.contains("跨月里程碑 Review"), "{detail}");
    assert!(
        detail.lines().last().unwrap().contains("Esc Agenda"),
        "{detail}"
    );

    press(&mut state, &vault, "\x1b");
    assert!(state.calendar_detail.is_none());
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.row, 1);

    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Day);
    assert_eq!(state.day, dec1);

    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Week);
    assert_eq!(state.day, dec1);

    // Date-range selection inside Month -> Agenda -> Detail: Esc closes Detail -> clears anchor -> returns to Month.
    let mut range_state = State::new("2026-11-30".parse().unwrap());
    range_state.today = "2026-11-29".parse().unwrap();
    press(&mut range_state, &vault, "vl\n\n");
    assert_eq!(range_state.view, View::Agenda);
    assert!(range_state.calendar_detail.is_some());
    assert_eq!(range_state.anchor, Some("2026-11-30".parse().unwrap()));

    // First Esc closes Detail, keeping range anchor intact.
    press(&mut range_state, &vault, "\x1b");
    assert!(range_state.calendar_detail.is_none());
    assert_eq!(range_state.anchor, Some("2026-11-30".parse().unwrap()));
    assert_eq!(range_state.view, View::Agenda);

    // Second Esc clears range anchor, staying in Agenda.
    press(&mut range_state, &vault, "\x1b");
    assert_eq!(range_state.anchor, None);
    assert_eq!(range_state.view, View::Agenda);

    // Third Esc returns to Month on 2026-12-01.
    press(&mut range_state, &vault, "\x1b");
    assert_eq!(range_state.view, View::Month);
    assert_eq!(range_state.day, dec1);
}

#[test]
fn month_distinguishes_today_selected_and_scheduled_in_monochrome_high_contrast_and_default() {
    use ratatui::style::{Color, Modifier};

    let (_dir, vault) = calendar_pane_fixture();
    let today: NaiveDate = "2026-11-29".parse().unwrap();

    // Case 1: Today + Selected + Scheduled all coincide on 2026-11-29.
    let mut state = State::new(today);
    state.today = today;
    for palette in [
        TuiTheme::Default,
        TuiTheme::HighContrast,
        TuiTheme::Monochrome,
    ] {
        let buffer = render_buffer(&state, &vault, 100, 30, palette);
        let text = buffer_text(&buffer);
        assert!(text.contains(">[29*]"), "{palette:?}\n{text}");
        assert!(text.contains(" 25*"), "{palette:?}\n{text}");
        assert!(text.contains(" 10 "), "{palette:?}\n{text}");
        assert!(
            text.contains("2026-11-29 Sun · Today"),
            "{palette:?}\n{text}"
        );
        if palette == TuiTheme::Monochrome {
            assert!(
                buffer
                    .content
                    .iter()
                    .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset),
                "NO_COLOR monochrome must not emit foreground or background colors"
            );
            // Locate the coinciding cell `>[29*]` and verify REVERSED + BOLD + UNDERLINED.
            let found = (0..buffer.area.height).any(|y| {
                (0..buffer.area.width.saturating_sub(5)).any(|x| {
                    let slice: String = (0..6).map(|dx| buffer[(x + dx, y)].symbol()).collect();
                    slice == ">[29*]"
                        && buffer[(x, y)].modifier.contains(Modifier::REVERSED)
                        && buffer[(x, y)].modifier.contains(Modifier::BOLD)
                        && buffer[(x, y)].modifier.contains(Modifier::UNDERLINED)
                })
            });
            assert!(
                found,
                "coinciding today+selected+scheduled cell must carry REVERSED|BOLD|UNDERLINED in monochrome:\n{text}"
            );
        }
    }

    // Case 2: Move selection to 2026-11-25 so Selected+Scheduled (>25*) is separate from Today+Scheduled ([29*]).
    press(&mut state, &vault, "hhhh");
    let mono = render_buffer(&state, &vault, 100, 30, TuiTheme::Monochrome);
    let mono_text = buffer_text(&mono);
    assert!(mono_text.contains(">25*"), "{mono_text}");
    assert!(mono_text.contains("[29*]"), "{mono_text}");
    assert!(mono_text.contains(" 26."), "{mono_text}");
    assert!(mono_text.contains(" 10 "), "{mono_text}");

    // Case 3: Compact 28x6 monochrome also keeps Today ([T]), Selected (›), and Scheduled (*) distinct.
    state.set_day(today);
    let narrow = render_buffer(&state, &vault, 28, 6, TuiTheme::Monochrome);
    let narrow_text = buffer_text(&narrow);
    assert!(narrow_text.contains("Sun 29* [T]"), "{narrow_text}");
    assert!(
        narrow
            .content
            .iter()
            .all(|cell| cell.fg == Color::Reset && cell.bg == Color::Reset)
    );
}

#[test]
fn cross_month_agenda_detail_menu_resize_reopen_and_layered_esc_return() {
    let (_dir, vault) = calendar_pane_fixture();
    let mut state = State::new("2026-11-30".parse().unwrap());
    state.today = "2026-11-29".parse().unwrap();

    // Cross month boundary from 2026-11-30 -> 2026-12-01.
    press(&mut state, &vault, "l");
    let dec1: NaiveDate = "2026-12-01".parse().unwrap();
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, dec1);
    let month_110 = screen(&state, &vault, 110, 52);
    assert!(month_110.contains("2026-12-01 Tue"), "{month_110}");
    assert!(month_110.contains("架构评审 Sync"), "{month_110}");
    assert!(month_110.contains("跨月里程碑 Review"), "{month_110}");

    // Enter Agenda, move to the 2nd item (cross-month event), open Detail.
    press(&mut state, &vault, "\nj");
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.day, dec1);
    assert_eq!(state.row, 1);
    let expected_focus = state.selected_focus(&vault).unwrap();
    let expected_id = expected_focus.document_id();
    assert_eq!(
        expected_id.to_string(),
        "40000000-0000-4000-8000-000000000059"
    );

    press(&mut state, &vault, "\n");
    assert!(state.calendar_detail.is_some());
    let detail_110 = screen(&state, &vault, 110, 52);
    assert!(detail_110.contains("▶Detail · 2026-12-01"), "{detail_110}");
    assert!(detail_110.contains("跨月里程碑 Review"), "{detail_110}");
    assert!(
        detail_110.contains("2026-11-29 → 2026-12-01"),
        "{detail_110}"
    );
    assert!(
        detail_110.contains("40000000-0000-4000-8000-000000000059"),
        "{detail_110}"
    );
    assert!(
        detail_110.lines().last().unwrap().contains("Esc Agenda"),
        "{detail_110}"
    );

    // Open and close Space menu, Command prompt, and Help: Detail must remain open on the exact item.
    for open_key in [" ", ":", "?"] {
        press(&mut state, &vault, open_key);
        assert!(!matches!(state.overlay, Overlay::None));
        press(&mut state, &vault, "\x1b");
        assert!(matches!(state.overlay, Overlay::None));
        assert!(state.calendar_detail.is_some());
        assert_eq!(state.day, dec1);
        assert_eq!(state.selected_document(&vault), Some(expected_id));
    }

    // Dynamic resize: 110x52 -> 28x6 -> 110x52 preserves date, identity, focus, scroll, and back stack.
    let detail_28 = screen(&state, &vault, 28, 6);
    assert!(detail_28.contains("Detail  2026-12-01"), "{detail_28}");
    assert!(detail_28.contains("跨月里程碑"), "{detail_28}");
    assert!(
        detail_28.lines().last().unwrap().contains("Esc Agenda"),
        "{detail_28}"
    );
    // Scroll down in narrow Detail to verify UUID is reachable and borders stay aligned.
    state.handle(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), &vault);
    let scrolled_28 = buffer_text(&render_buffer(&state, &vault, 28, 6, TuiTheme::Monochrome));
    assert!(scrolled_28.contains("Esc -> Agenda"), "{scrolled_28}");
    assert!(
        scrolled_28
            .lines()
            .all(|line| ratatui::text::Span::raw(line).width() == 28),
        "{scrolled_28}"
    );
    state.handle(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE), &vault);

    let detail_restored_110 = screen(&state, &vault, 110, 52);
    assert!(
        detail_restored_110.contains("跨月里程碑 Review"),
        "{detail_restored_110}"
    );
    assert!(
        detail_restored_110.contains("40000000-0000-4000-8000-000000000059"),
        "{detail_restored_110}"
    );

    // Esc closes Detail -> Agenda keeps 2nd item focused.
    press(&mut state, &vault, "\x1b");
    assert!(state.calendar_detail.is_none());
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.day, dec1);
    assert_eq!(state.row, 1);
    assert_eq!(state.selected_focus(&vault), Some(expected_focus));

    // Reopening Detail preserves date, identity, focus, and back target.
    press(&mut state, &vault, "\n");
    assert!(state.calendar_detail.is_some());
    assert_eq!(state.day, dec1);
    assert_eq!(state.selected_document(&vault), Some(expected_id));
    assert_eq!(state.calendar_back_view(), Some(View::Month));

    // Layered Esc return: Detail -> Agenda -> Month -> root no-op -> q exits.
    press(&mut state, &vault, "\x1b");
    assert!(state.calendar_detail.is_none());
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.row, 1);
    assert_eq!(state.selected_focus(&vault), Some(expected_focus));

    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, dec1);
    assert_eq!(state.calendar_back_view(), None);
    assert_eq!(state.calendar_focus, Some(expected_focus));
    let restored_month = screen(&state, &vault, 110, 52);
    assert!(
        restored_month.contains("› * 跨月里程碑 Review"),
        "{restored_month}"
    );
    for open in ["\t", "\n"] {
        press(&mut state, &vault, open);
        assert_eq!(state.view, View::Agenda);
        assert_eq!(state.day, dec1);
        assert_eq!(state.selected_focus(&vault), Some(expected_focus));
        assert_eq!(state.calendar_back_view(), Some(View::Month));
        press(&mut state, &vault, "\x1b");
    }

    // Extra Esc at root Month is a no-op; q quits cleanly.
    assert_eq!(
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault),
        Action::Continue
    );
    assert_eq!(state.view, View::Month);
    assert_eq!(
        state.handle(
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
            &vault
        ),
        Action::Quit
    );
}

#[test]
fn calendar_view_switch_uses_the_date_even_when_range_agenda_focus_is_on_another_day() {
    let (_dir, vault) = calendar_pane_fixture();
    let mut state = State::new("2026-11-29".parse().unwrap());
    press(&mut state, &vault, "vll\n");
    assert_eq!(state.view, View::Agenda);
    let dec1: NaiveDate = "2026-12-01".parse().unwrap();
    let earlier_row = state
        .agenda(&vault)
        .unwrap()
        .iter()
        .position(|entry| !entry.on_day(dec1, vault.timezone()))
        .unwrap();
    state.row = earlier_row;
    for (keys, view) in [
        (" ud", View::Day),
        (" uw", View::Week),
        (" um", View::Month),
    ] {
        press(&mut state, &vault, keys);
        assert_eq!((state.view, state.day), (view, dec1));
    }
}

#[test]
fn narrow_28x6_pure_keyboard_drilldown_and_custom_keymap_return_hints() {
    let (_dir, vault) = calendar_pane_fixture();
    let mut state = State::new("2026-11-30".parse().unwrap());
    state.today = "2026-11-29".parse().unwrap();
    state.keymap = keymap::Keymap::from_test_config(
        "[keys.normal]\n'H' = 'navigation.left'\n'J' = 'navigation.down'\n\
            'K' = 'navigation.up'\n'L' = 'navigation.right'\n'!' = 'help.open'\n\
            [keys.normal.workflow]\n'h' = 'navigation.left'\n'l' = 'navigation.right'\n",
    );

    press(&mut state, &vault, "L");
    assert_eq!(state.day.to_string(), "2026-12-01");
    let month_28 = buffer_text(&render_buffer(&state, &vault, 28, 6, TuiTheme::Monochrome));
    assert!(month_28.contains("Tue 01*"), "{month_28}");
    assert!(!month_28.contains("Esc "), "{month_28}");

    press(&mut state, &vault, "\nJ");
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.row, 1);
    let agenda_28 = buffer_text(&render_buffer(&state, &vault, 28, 6, TuiTheme::Monochrome));
    let agenda_footer = agenda_28.lines().last().unwrap();
    assert!(
        agenda_footer.contains("Esc Month") && agenda_footer.contains('!'),
        "{agenda_28}"
    );

    press(&mut state, &vault, "\n");
    assert!(state.calendar_detail.is_some());
    let detail_28 = buffer_text(&render_buffer(&state, &vault, 28, 6, TuiTheme::Monochrome));
    let detail_footer = detail_28.lines().last().unwrap();
    assert!(
        detail_footer.contains("Esc Agenda")
            && detail_footer.contains("JK scroll")
            && detail_footer.contains('!'),
        "{detail_28}"
    );

    press(&mut state, &vault, "\x1b\x1b\x1b");
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day.to_string(), "2026-12-01");
    assert_eq!(
        state.handle(
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
            &vault
        ),
        Action::Quit
    );
}

#[cfg(target_os = "linux")]
#[test]
fn daemon_month_to_agenda_and_detail_reuses_month_projection_without_extra_ipc() -> Result<()> {
    use std::{os::unix::net::UnixListener, thread};

    use mcbtodo_domain::time::{DateSpan, DateTimeSpan};
    use mcbtodo_protocol::{Request, wire};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_path_buf());
    paths.initialize()?;
    let timezone = chrono_tz::Asia::Shanghai;
    let first_id: Id = "40000000-0000-4000-8000-000000000071".parse()?;
    let second_id: Id = "40000000-0000-4000-8000-000000000072".parse()?;
    let items = vec![
        CalendarItem {
            occurrence_key: None,
            id: first_id,
            title: "架构评审 Sync".into(),
            kind: CalendarKind::Event,
            busy: true,
            occurrence: Occurrence::Span(Span::DateTimeSpan(DateTimeSpan::new(
                "2026-12-01T14:00:00+08:00".parse()?,
                "2026-12-01T15:00:00+08:00".parse()?,
                timezone,
            )?)),
        },
        CalendarItem {
            occurrence_key: None,
            id: second_id,
            title: "跨月里程碑 Review".into(),
            kind: CalendarKind::Event,
            busy: true,
            occurrence: Occurrence::Span(Span::DateSpan(DateSpan::new(
                "2026-11-29".parse()?,
                "2026-12-01".parse()?,
            )?)),
        },
    ];
    let listener = UnixListener::bind(paths.socket_path())?;
    let peer = thread::spawn(move || -> Result<()> {
        // Expect exactly ONE Month CalendarStream request for the entire Month -> Agenda -> Detail -> Esc -> Esc flow.
        let (mut stream, _) = listener.accept()?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        assert!(matches!(
            wire::read(&mut stream)?,
            Request::CalendarStream { start, through, .. }
                if start == "2026-12-01".parse::<NaiveDate>()?
                    && through == "2026-12-31".parse::<NaiveDate>()?
        ));
        wire::write_calendar(&mut stream, items)?;
        Ok(())
    });

    let mut vault = Workspace::daemon(timezone, paths);
    let mut state = State::new("2026-12-01".parse()?);
    state.today = "2026-11-29".parse()?;
    wait_for_calendar(&mut state, &mut vault);

    let month_100 = screen(&state, &vault, 100, 30);
    assert!(month_100.contains("架构评审 Sync"), "{month_100}");
    assert!(month_100.contains("跨月里程碑 Review"), "{month_100}");

    press(&mut state, &vault, "\nj\n");
    assert!(state.calendar_detail.is_some());
    let detail_110 = screen(&state, &vault, 110, 52);
    assert!(detail_110.contains(&second_id.to_string()), "{detail_110}");
    let detail_28 = screen(&state, &vault, 28, 6);
    assert!(detail_28.contains("跨月里程碑"), "{detail_28}");

    press(&mut state, &vault, "\x1b\x1b");
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day.to_string(), "2026-12-01");
    peer.join().expect("daemon peer panicked")?;
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn async_calendar_keeps_input_non_blocking_discards_late_month_and_preserves_esc_and_writes()
-> Result<()> {
    verify_rapid_navigation(false)
}

#[cfg(target_os = "linux")]
#[test]
fn shared_views_discard_a_late_month_without_overwriting_the_agenda_or_outline() -> Result<()> {
    verify_rapid_navigation(true)
}

#[cfg(target_os = "linux")]
fn verify_rapid_navigation(shared: bool) -> Result<()> {
    use std::{
        os::unix::net::UnixListener,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc,
        },
        thread,
        time::Instant,
    };

    use mcbtodo_domain::time::DateSpan;
    use mcbtodo_protocol::{Request, wire};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_path_buf());
    paths.initialize()?;
    let jan_start: NaiveDate = "2027-01-01".parse()?;
    let jan_end: NaiveDate = "2027-01-31".parse()?;
    let feb_start: NaiveDate = "2027-02-01".parse()?;
    let feb_end: NaiveDate = "2027-02-28".parse()?;

    let make_event = |id: u128, date: NaiveDate, title: &str| -> Result<CalendarItem> {
        Ok(CalendarItem {
            occurrence_key: None,
            id: Id::from_u128(id),
            title: title.into(),
            kind: CalendarKind::Event,
            busy: true,
            occurrence: Occurrence::Span(Span::DateSpan(DateSpan::new(date, date)?)),
        })
    };
    let jan_item = make_event(1, jan_end, "January anchor")?;
    let feb_item = make_event(2, feb_start, "Stale February month item")?;
    let agenda_item = make_event(6, feb_start, "Fixture Focus Anchor 0006")?;
    let agenda_focus = calendar_focus(&agenda_item);
    let feb_item_after_esc = make_event(7, feb_start, "Fresh February month item")?;

    let listener = UnixListener::bind(paths.socket_path())?;
    let (feb_held_tx, feb_held_rx) = mpsc::channel();
    let (release_feb_tx, release_feb_rx) = mpsc::channel();
    let release_feb_rx = Arc::new(std::sync::Mutex::new(release_feb_rx));
    let done = Arc::new(AtomicBool::new(false));
    let done_server = Arc::clone(&done);
    let peer = thread::spawn(move || -> Result<()> {
        let mut feb_count = 0usize;
        let reply =
            move |stream: &mut std::os::unix::net::UnixStream, item: CalendarItem| -> Result<()> {
                if shared {
                    let mut outline = mcbtodo_application::project_outline(fixture().local());
                    outline[0].title = item.title.clone();
                    wire::write_views(
                        stream,
                        None,
                        Id::new_v4(),
                        mcbtodo_protocol::view_rows(
                            vec![],
                            outline.into_iter().enumerate().collect(),
                            Some(vec![item]),
                        ),
                    )?;
                } else {
                    wire::write_calendar(stream, vec![item])?;
                }
                Ok(())
            };
        let mut workers = Vec::new();
        listener.set_nonblocking(true)?;
        let deadline = Instant::now() + Duration::from_secs(6);
        while !done_server.load(Ordering::Acquire) && Instant::now() < deadline {
            let mut stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(err) => return Err(err.into()),
            };
            stream.set_nonblocking(false)?;
            stream.set_read_timeout(Some(Duration::from_secs(2)))?;
            let req: Request = wire::read(&mut stream)?;
            let req = match req {
                Request::Views {
                    timezone,
                    start,
                    through,
                    base: None,
                } if shared => Request::CalendarStream {
                    start,
                    through,
                    timezone,
                },
                Request::CalendarStream { .. } if !shared => req,
                other => anyhow::bail!("unexpected request: {other:?}"),
            };
            match req {
                Request::CalendarStream {
                    start,
                    through,
                    timezone,
                } if start == jan_start && through == jan_end && timezone == "Asia/Shanghai" => {
                    reply(&mut stream, jan_item.clone())?;
                }
                Request::CalendarStream {
                    start,
                    through,
                    timezone,
                } if start == feb_start && through == feb_end && timezone == "Asia/Shanghai" => {
                    feb_count += 1;
                    if feb_count == 1 {
                        let tx = feb_held_tx.clone();
                        let rx = Arc::clone(&release_feb_rx);
                        let item = feb_item.clone();
                        workers.push(thread::spawn(move || {
                            let _ = tx.send(());
                            let _ = rx.lock().unwrap().recv_timeout(Duration::from_secs(4));
                            let _ = reply(&mut stream, item);
                        }));
                    } else {
                        let _ = reply(&mut stream, feb_item_after_esc.clone());
                    }
                }
                Request::CalendarStream {
                    start,
                    through,
                    timezone,
                } if start == feb_start && through == feb_start && timezone == "Asia/Shanghai" => {
                    reply(&mut stream, agenda_item.clone())?;
                }
                other => anyhow::bail!("unexpected request: {other:?}"),
            }
        }
        for handle in workers {
            let _ = handle.join();
        }
        Ok(())
    });

    let mut state = State::new(jan_end);
    let mut vault = if shared {
        session::open_workspace(
            &paths.vault_root(),
            chrono_tz::Asia::Shanghai,
            &mut state,
            &paths,
        )?
        .0
    } else {
        Workspace::daemon(chrono_tz::Asia::Shanghai, paths)
    };

    // 1. Startup triggers async January read without blocking first frame.
    state.sync_calendar_demand(&mut vault);
    let loading_jan = screen(&state, &vault, 84, 16);
    assert!(loading_jan.contains("Month  2027-01-31"), "{loading_jan}");
    assert!(loading_jan.contains("Loading Month"), "{loading_jan}");
    assert!(!loading_jan.contains("2027-01 "), "{loading_jan}");
    wait_for_calendar(&mut state, &mut vault);
    let loaded_jan = screen(&state, &vault, 84, 16);
    assert!(loaded_jan.contains("2027-01"), "{loaded_jan}");
    assert!(loaded_jan.contains("31*"), "{loaded_jan}");

    // 2. Cross month to Feb: never label January's data as February while loading!
    press(&mut state, &vault, "l");
    assert_eq!(state.day, feb_start);
    state.sync_calendar_demand(&mut vault);
    let loading_feb = screen(&state, &vault, 84, 16);
    assert!(loading_feb.contains("Month  2027-02-01"), "{loading_feb}");
    assert!(loading_feb.contains("Loading Month"), "{loading_feb}");
    assert!(!loading_feb.contains("31*"), "{loading_feb}");
    feb_held_rx.recv_timeout(Duration::from_secs(2))?;

    // 3. While February Month reply is STILL HELD, press Enter to open Agenda.
    press(&mut state, &vault, "\n");
    assert_eq!(state.view, View::Agenda);
    assert_eq!(state.day, feb_start);
    state.sync_calendar_demand(&mut vault);

    // Narrow 28x6 loading frame shows navigation state + Esc Month hint without stale rows.
    let narrow_loading = screen(&state, &vault, 28, 6);
    assert!(
        narrow_loading.contains("Agenda  2027-02-01"),
        "{narrow_loading}"
    );
    assert!(
        narrow_loading.contains("Loading Agenda"),
        "{narrow_loading}"
    );
    assert!(narrow_loading.contains("Esc Month"), "{narrow_loading}");

    // Safe action/write checks while Agenda is still loading: never act on stale rows!
    assert_eq!(
        state.execute(Command::EditDeadline, &vault),
        Action::Continue
    );
    assert!(state.message.contains("loading"), "{}", state.message);
    assert!(state.source(&vault).is_err());

    // Agenda response arrives while February Month is STILL HELD!
    wait_for_calendar(&mut state, &mut vault);
    let loaded_agenda = screen(&state, &vault, 84, 16);
    assert!(
        loaded_agenda.contains("Agenda  2027-02-01"),
        "{loaded_agenda}"
    );
    assert!(
        loaded_agenda.contains("Fixture Focus Anchor 0006"),
        "{loaded_agenda}"
    );
    assert_eq!(state.selected_focus(&vault), Some(agenda_focus));

    // Release the old February reply and give it time to settle; Agenda must stay intact.
    let _ = release_feb_tx.send(());
    thread::sleep(Duration::from_millis(60));
    state.poll_calendar(&mut vault);
    let after_release = screen(&state, &vault, 84, 16);
    assert!(
        after_release.contains("Fixture Focus Anchor 0006"),
        "{after_release}"
    );
    assert!(!after_release.contains("Stale February"), "{after_release}");

    if shared {
        assert_eq!(vault.outline()?[0].title, "Fixture Focus Anchor 0006");
    }

    // 4. Esc returns to Month on 2027-02-01 cleanly and loads fresh February grid.
    press(&mut state, &vault, "\x1b");
    assert_eq!(state.view, View::Month);
    assert_eq!(state.day, feb_start);
    state.sync_calendar_demand(&mut vault);
    wait_for_calendar(&mut state, &mut vault);
    let loaded_feb = screen(&state, &vault, 84, 16);
    assert!(loaded_feb.contains("Month  2027-02-01"), "{loaded_feb}");
    assert!(loaded_feb.contains("2027-02"), "{loaded_feb}");
    assert!(loaded_feb.contains("1*"), "{loaded_feb}");

    done.store(true, Ordering::Release);
    peer.join().expect("async test peer panicked")?;
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn async_calendar_recovers_from_connection_error_and_reconciles_focus_after_invalidation()
-> Result<()> {
    use std::{os::unix::net::UnixListener, thread};

    use mcbtodo_domain::time::DateSpan;
    use mcbtodo_protocol::{Request, wire};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_path_buf());
    paths.initialize()?;
    let root = paths.vault_root();
    let day: NaiveDate = "2027-02-01".parse()?;
    let first = CalendarItem {
        occurrence_key: None,
        id: Id::from_u128(101),
        title: "First item".into(),
        kind: CalendarKind::Event,
        busy: true,
        occurrence: Occurrence::Span(Span::DateSpan(DateSpan::new(day, day)?)),
    };
    let second = CalendarItem {
        occurrence_key: None,
        id: Id::from_u128(102),
        title: "Second item".into(),
        kind: CalendarKind::Event,
        busy: true,
        occurrence: Occurrence::Span(Span::DateSpan(DateSpan::new(day, day)?)),
    };
    let second_focus = calendar_focus(&second);

    let mut vault = Workspace::daemon(chrono_tz::UTC, paths.clone());
    let mut state = State::new(day);
    state.view = View::Agenda;

    // 1. Daemon socket absent -> connection error rendered cleanly.
    state.sync_calendar_demand(&mut vault);
    wait_for_calendar(&mut state, &mut vault);
    let err_screen = screen(&state, &vault, 84, 16);
    assert!(err_screen.contains("Calendar error"), "{err_screen}");
    assert!(err_screen.contains("mcbtodo serve"), "{err_screen}");

    // 2. Start daemon socket, press reload (`r`), verify recovery and focus reconciliation across reorder.
    let listener = UnixListener::bind(paths.socket_path())?;
    let peer = thread::spawn(move || -> Result<()> {
        for rows in [vec![first.clone(), second.clone()], vec![second, first]] {
            let (mut stream, _) = listener.accept()?;
            stream.set_read_timeout(Some(Duration::from_secs(2)))?;
            assert!(matches!(
                wire::read::<Request>(&mut stream)?,
                Request::CalendarStream { .. }
            ));
            wire::write_calendar(&mut stream, rows)?;
        }
        Ok(())
    });

    state.reload(&root, &mut vault);
    state.sync_calendar_demand(&mut vault);
    wait_for_calendar(&mut state, &mut vault);
    let recovered = screen(&state, &vault, 84, 16);
    assert!(recovered.contains("First item"), "{recovered}");
    assert!(recovered.contains("Second item"), "{recovered}");

    press(&mut state, &vault, "j");
    assert_eq!(state.row, 1);
    assert_eq!(state.selected_focus(&vault), Some(second_focus));

    // External Vault invalidation reorders rows; async reload reconciles focus back to `second`.
    state.refresh_daemon_views(&mut vault);
    state.sync_calendar_demand(&mut vault);
    wait_for_calendar(&mut state, &mut vault);
    assert_eq!(state.row, 0);
    assert_eq!(state.selected_focus(&vault), Some(second_focus));

    peer.join().expect("recovery test peer panicked")?;
    Ok(())
}
