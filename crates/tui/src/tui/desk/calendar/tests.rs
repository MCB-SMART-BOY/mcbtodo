use super::*;
use crate::tui::desk::tests::board;
use ratatui::{Terminal, backend::TestBackend, style::Color};
use std::sync::Arc;

fn block(start: &str, end: &str) -> TimeBlock {
    TimeBlock {
        start: start.parse().unwrap(),
        end: end.parse().unwrap(),
    }
}

#[test]
fn day_list_and_cells_agree_on_local_midnight_deadlines_and_visibility() {
    let mut desk = board().desk;
    let view = Arc::make_mut(&mut desk.view);
    let date = view.date;
    let rows = &mut view.rows;
    // This block ends at local midnight. Only the deadline belongs to Saturday.
    rows[0].item.block = Some(block("2026-12-18T15:00:00Z", "2026-12-18T16:00:00Z"));
    rows[0].item.due = Some(date);
    // The second appointment spans midnight and is due the same day it ends.
    rows[1].item.block = Some(block("2026-12-18T15:30:00Z", "2026-12-18T16:15:00Z"));
    rows[1].item.due = Some(date);
    rows[1].item.status = WorkItemStatus::Completed;
    for status in [
        WorkItemStatus::Todo,
        WorkItemStatus::Cancelled,
        WorkItemStatus::Archived,
    ] {
        let mut hidden = rows[0].clone();
        hidden.item.id = Id::new_v4();
        hidden.item.inbox = status == WorkItemStatus::Todo;
        hidden.item.status = status;
        rows.push(hidden);
    }
    assert_eq!(day_indices(&desk), [1, 0]);
    assert!(!scheduled_today(&desk, &desk.view.rows[0]));
    assert!(scheduled_today(&desk, &desk.view.rows[1]));
    let pair = days(&desk, date.pred_opt().unwrap(), 2);
    assert_eq!(pair[0].entries.len(), 2);
    assert_eq!(pair[1].entries.len(), 2);
    assert!(pair[1].entries.iter().all(|entry| entry.due));
    assert!(pair[1].entries[1].slot.is_none());
    assert_eq!(
        pair[1].entries[0].slot.unwrap(),
        block("2026-12-18T16:00:00Z", "2026-12-18T16:15:00Z")
    );
}

#[test]
fn repeated_hour_and_spring_gap_use_elapsed_time() {
    let zone = chrono_tz::America::New_York;
    let fall = Day::new("2026-11-01".parse().unwrap(), zone);
    let event = block("2026-11-01T05:30:00Z", "2026-11-01T06:30:00Z");
    assert_eq!(clock(event.start, zone), "01:30¹");
    assert_eq!(clock(event.end, zone), "01:30²");
    assert_eq!(minutes(fall.bounds.unwrap().0, event), (90, 149));
    let spring = Day::new("2026-03-08".parse().unwrap(), zone);
    let event = block("2026-03-08T06:30:00Z", "2026-03-08T07:30:00Z");
    assert_eq!(clock(event.start, zone), "01:30");
    assert_eq!(clock(event.end, zone), "03:30");
    assert_eq!(minutes(spring.bounds.unwrap().0, event), (90, 149));
}

fn canvas(ui: &Ui, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let buffer = terminal
        .draw(|frame| {
            draw(frame, frame.area(), ui, Theme::workstation(true));
        })
        .unwrap()
        .buffer;
    let mut text = String::new();
    for y in 0..height {
        let mut x = 0;
        while x < width {
            let cell = &buffer[(x, y)];
            assert_eq!((cell.fg, cell.bg), (Color::Reset, Color::Reset));
            text.push_str(cell.symbol());
            x += Span::raw(cell.symbol()).width().max(1) as u16;
        }
        text.push('\n');
    }
    text
}

#[test]
fn folded_week_month_and_narrow_views_keep_selected_title_and_deadline() {
    let mut ui = board();
    let view = Arc::make_mut(&mut ui.desk.view);
    view.rows[0].item.block = Some(block("2026-12-19T01:00:00Z", "2026-12-19T01:30:00Z"));
    view.rows[0].item.due = Some(view.date);
    view.rows[1].item.block = Some(block("2026-12-19T01:00:00Z", "2026-12-19T02:00:00Z"));
    view.rows[1].item.title = "审阅 A".into();
    ui.items = day_indices(&ui.desk);
    ui.item_index = 1;
    ui.page = Page::Week;
    let week = canvas(&ui, 112, 18);
    assert!(week.contains("周六 19") && week.contains("截止"), "{week}");
    let nine = week.lines().find(|line| line.starts_with("09:00")).unwrap();
    assert!(nine.contains("›审阅 A") && nine.contains("+1"), "{week}");
    ui.page = Page::Month;
    let month = canvas(&ui, 112, 13);
    assert!(
        month.contains("›19!") && month.contains("›审阅 A"),
        "{month}"
    );
    assert!(month.contains("+1"), "{month}");
    for page in [Page::Week, Page::Month] {
        ui.page = page;
        for (width, height) in [(28, 6), (24, 5), (24, 1)] {
            let compact = canvas(&ui, width, height);
            assert!(
                compact.contains("›12/19") && compact.contains("›审阅 A"),
                "{compact}"
            );
        }
    }
}

#[test]
fn late_and_early_slots_fit_short_weeks_even_after_a_clock_change() {
    let mut desk = board().desk;
    desk.zone = chrono_tz::America::New_York;
    let view = Arc::make_mut(&mut desk.view);
    view.date = "2026-11-01".parse().unwrap();
    view.rows[0].item.block = Some(block("2026-11-01T04:00:00Z", "2026-11-01T04:10:00Z"));
    view.rows[1].item.block = Some(block("2026-11-02T04:58:00Z", "2026-11-02T05:00:00Z"));
    let columns = days(&desk, desk.view.date, 1);
    for height in 4..=100 {
        let (start, step) = scale(&columns, height);
        assert_eq!(start, 0);
        assert!(start + step * height >= 1500);
    }
}

#[test]
fn week_marks_both_local_occurrences_of_a_repeated_time() {
    let mut ui = board();
    ui.page = Page::Week;
    ui.desk.zone = chrono_tz::America::New_York;
    let view = Arc::make_mut(&mut ui.desk.view);
    view.date = "2026-11-01".parse().unwrap();
    view.rows[0].item.block = Some(block("2026-11-01T05:30:00Z", "2026-11-01T05:40:00Z"));
    view.rows[1].item.block = Some(block("2026-11-01T06:30:00Z", "2026-11-01T06:40:00Z"));
    let text = canvas(&ui, 140, 26);
    assert!(
        text.contains("01:30¹ ▏整理资料") && text.contains("01:30² ▏提交报告"),
        "{text}"
    );
}

#[test]
fn project_horizons_and_deadlines_do_not_create_work_rows() {
    use mcbtodo_domain::workspace::{Project, Scope};
    let mut ui = board();
    let date = ui.desk.view.date;
    ui.page = Page::Week;
    ui.desk.scopes.push(Scope {
        id: Id::new_v4(),
        home: Some(ui.desk.scope),
        rev: 1,
        name: "筹备".into(),
        project: Some(Project {
            active: Some(DateSpan::new(date.pred_opt().unwrap(), date).unwrap()),
            due: Some(date),
        }),
    });
    let mut unrelated = ui.desk.scopes[0].clone();
    unrelated.id = Id::new_v4();
    unrelated.home = Some(Id::new_v4());
    unrelated.name = "其他项目".into();
    ui.desk.scopes.push(unrelated);
    let week = canvas(&ui, 112, 20);
    assert!(
        week.contains("◇ 筹备") && week.contains("◇截止 筹备"),
        "{week}"
    );
    assert!(!week.contains("其他项目"));
    assert!(day_indices(&ui.desk).is_empty());
}

fn poster() -> Ui {
    let mut ui = board();
    ui.page = Page::Week;
    let view = Arc::make_mut(&mut ui.desk.view);
    view.rows[0].item.title = "制作主视觉海报".into();
    view.rows[0].item.block = Some(block("2026-12-19T01:00:00Z", "2026-12-19T03:30:00Z"));
    ui.items = day_indices(&ui.desk);
    ui
}

#[test]
fn week_cards_fill_every_cell_of_their_interval_but_leave_date_dividers_clear() {
    let mut ui = poster();
    let theme = Theme::workstation(false);
    let (width, height) = (76, 26);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let col = columns(Rect::new(6, 0, width - 6, height))[5];
    for (marker, fill) in [("›", theme.selection), ("▏", theme.surface_active)] {
        let buf = terminal
            .draw(|frame| draw(frame, frame.area(), &ui, theme))
            .unwrap()
            .buffer;
        let start = (1..height)
            .find(|&y| buf[(col.x + 1, y)].symbol() == marker)
            .unwrap();
        for y in start..start + 5 {
            assert_eq!(buf[(col.x, y)].bg, Color::Reset);
            assert_eq!(buf[(col.right(), y)].bg, Color::Reset);
            for x in col.x + 1..col.right() {
                assert_eq!(buf[(x, y)].bg, fill, "card cell {x},{y}");
            }
        }
        for y in [start - 1, start + 5] {
            assert_eq!(buf[(col.x + 1, y)].bg, Color::Reset);
        }
        ui.items.clear();
    }
}

#[test]
fn week_cards_wrap_chinese_in_monochrome_and_keep_the_local_clock() {
    let mut ui = poster();
    let text = canvas(&ui, 76, 26);
    for (time, expected) in [
        ("09:00", "›制作主视"),
        ("09:30", "│觉海报"),
        ("10:00", "│09:00"),
    ] {
        assert!(
            text.lines()
                .any(|line| line.starts_with(time) && line.contains(expected)),
            "{text}"
        );
    }
    // With just two rows available, a non-aligned start still needs
    // its own clock. An exactly aligned one can use both rows for text.
    let view = Arc::make_mut(&mut ui.desk.view);
    view.rows[0].item.block = Some(block("2026-12-19T01:10:00Z", "2026-12-19T02:00:00Z"));
    let text = canvas(&ui, 76, 26);
    assert!(text.contains("│09:10"), "{text}");
    Arc::make_mut(&mut ui.desk.view).rows[0].item.block =
        Some(block("2026-12-19T01:00:00Z", "2026-12-19T02:00:00Z"));
    let text = canvas(&ui, 76, 26);
    assert!(text.contains("│觉海报"), "{text}");
}

#[test]
fn a_new_short_appointment_interrupts_the_previous_title_and_shows_the_overlap() {
    let mut ui = poster();
    let view = Arc::make_mut(&mut ui.desk.view);
    view.rows[1].item.title = "联调".into();
    view.rows[1].item.status = WorkItemStatus::Completed;
    view.rows[1].item.block = Some(block("2026-12-19T01:35:00Z", "2026-12-19T01:45:00Z"));
    let text = canvas(&ui, 112, 26);
    let short = text.lines().find(|line| line.starts_with("09:30")).unwrap();
    assert!(
        short.contains("09:35 ✓联调") && short.contains("+1"),
        "{text}"
    );
    let after = text.lines().find(|line| line.starts_with("10:00")).unwrap();
    assert!(after.contains("›制作") && !after.contains("+1"), "{text}");
}

#[test]
fn all_segments_are_visible_but_the_item_and_deadline_are_not_duplicated() {
    let mut ui = board();
    let view = Arc::make_mut(&mut ui.desk.view);
    let today = view.date;
    let row = &mut view.rows[0];
    let yesterday = block("2026-12-18T15:00:00Z", "2026-12-18T16:00:00Z");
    let first = block("2026-12-19T01:00:00Z", "2026-12-19T02:00:00Z");
    let later = block("2026-12-19T08:00:00Z", "2026-12-19T09:00:00Z");
    row.item.block = Some(yesterday);
    row.item.extra_blocks = vec![later, first];
    row.item.due = Some(today);
    assert!(scheduled_today(&ui.desk, &ui.desk.view.rows[0]));
    assert_eq!(day_indices(&ui.desk), [0]);
    let pair = days(&ui.desk, today.pred_opt().unwrap(), 2);
    assert_eq!(pair[0].entries.len(), 1);
    assert_eq!(pair[1].entries.len(), 2);
    assert_eq!(pair[1].entries.iter().filter(|e| e.due).count(), 1);
    assert_eq!(pair[1].entries[0].original, Some(first));
    assert_eq!(pair[1].entries[1].original, Some(later));
    assert_eq!(segments::selected(&ui, &ui.desk.view.rows[0]), Some(first));
}
