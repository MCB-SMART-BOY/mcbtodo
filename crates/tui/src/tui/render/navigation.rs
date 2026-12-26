//! Markdown's desktop destinations, expressed through its own command line.
//! Panels which own input (including plan review) keep the entire terminal.
use super::{
    Constraint, Content, Frame, Layout, Line, Rect, ScreenModel, Span, Style, Theme, WorkflowPanel,
    schedule,
};
use crate::tui::markdown::pointer::Destination;
use crate::tui::{View, registry::CommandId};
use crossterm::event::{KeyCode, KeyModifiers};
use ratatui::widgets::{Block, Borders, Paragraph};

const SCHEDULE: &[(View, &str)] = &[
    (View::Inbox, "收件箱"),
    (View::Agenda, "日程"),
    (View::Day, "日视图"),
    (View::Week, "周历"),
    (View::Month, "月历"),
    (View::Timeline, "时间轴"),
];
const WORK: &[(View, &str)] = &[
    (View::Tasks, "工作项"),
    (View::Projects, "项目"),
    (View::Outline, "大纲"),
    (View::Graph, "关系图"),
    (View::Workflow, "工作流"),
];

pub(super) fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &ScreenModel<'_>,
    theme: Theme,
) -> Rect {
    let Some(nav) = &model.chrome.navigation else {
        return area;
    };
    if area.height < 22
        || matches!(&model.content, Content::Workflow(view) if matches!(view.panel,WorkflowPanel::Trace{..}))
    {
        return area;
    }
    // Reserve room for the longest command and a custom prompt. The month
    // summary and three-pane workspace must still fit beside the new rail.
    let mut prompt = nav.prompt.clone();
    if prompt.chars().count() > 1 {
        prompt.push(' ');
    }
    let width = 19 + Line::raw(&prompt).width() as u16;
    if area.width.saturating_sub(width) < schedule::SCOPE_RAIL_MIN_WIDTH {
        return area;
    }
    let [rail, main] =
        Layout::horizontal([Constraint::Length(width), Constraint::Min(1)]).areas(area);
    let block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(Style::new().fg(theme.border))
        .style(Style::new().bg(theme.surface));
    let inner = block.inner(rail);
    frame.render_widget(block, rail);
    let entry = |label: &str, alias: &str, selected: bool| {
        let mark = if selected { "›" } else { " " };
        let left = format!("{mark} {label}");
        let right = format!("{prompt}{alias}");
        let gap = usize::from(inner.width)
            .saturating_sub(Line::raw(&left).width() + Line::raw(&right).width());
        Line::from(vec![
            Span::styled(
                format!("{left}{}", " ".repeat(gap)),
                if selected {
                    theme.selected()
                } else {
                    theme.secondary()
                },
            ),
            Span::styled(
                right,
                if selected {
                    theme.selected()
                } else {
                    theme.muted()
                },
            ),
        ])
    };
    let action = |label, id: CommandId| {
        entry(
            label,
            id.primary_alias().expect("command-line destination"),
            false,
        )
    };
    let mut lines = vec![
        Line::styled("  ◩  mcbtodo", theme.title()),
        Line::styled("  Markdown", theme.accent()),
        Line::default(),
    ];
    let bind = |index: usize, target: Destination| {
        if let Some(p) = &model.chrome.pointer
            && let Some(row) = inner.rows().nth(index)
        {
            p.add(row, target);
        }
    };
    if nav.connected {
        bind(lines.len(), Destination::Command(CommandId::Workbench));
        lines.push(action("工作台", CommandId::Workbench));
    }
    for group in [SCHEDULE, WORK] {
        for &(view, label) in group {
            bind(lines.len(), Destination::View(view));
            lines.push(entry(label, view.saved_name(), nav.view == view));
        }
        lines.push(Line::default());
    }
    if nav.connected {
        bind(lines.len(), Destination::Command(CommandId::DailyReview));
        lines.push(action("继续工作", CommandId::DailyReview));
        bind(lines.len(), Destination::Command(CommandId::Plans));
        lines.push(action("计划", CommandId::Plans));
        if inner.height >= 24 {
            for (label, key) in [("提醒收件", 'r'), ("本机专注", 't')] {
                bind(
                    lines.len(),
                    Destination::Key(KeyCode::Char(key), KeyModifiers::CONTROL),
                );
                lines.push(Line::styled(
                    format!("  {label}  Ctrl+{}", key.to_ascii_uppercase()),
                    theme.secondary(),
                ));
            }
        }
    }
    lines.resize(usize::from(inner.height) - 3, Line::default());
    bind(lines.len() + 1, Destination::Command(CommandId::Settings));
    bind(lines.len() + 2, Destination::Command(CommandId::Help));
    lines.extend([
        Line::styled(
            "─".repeat(inner.width.into()),
            Style::new().fg(theme.border),
        ),
        action("设置", CommandId::Settings),
        action("帮助", CommandId::Help),
    ]);
    frame.render_widget(Paragraph::new(lines), inner);
    main
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{State, calendar_tests::screen, keymap::Keymap, tests::fixture};

    #[test]
    fn wide_month_keeps_the_scope_agenda_and_only_shows_reachable_destinations() {
        let vault = fixture();
        let mut state = State::new("2026-11-25".parse().unwrap());
        state.view = View::Month;
        let wide = screen(&state, &vault, 128, 30);
        for label in [
            "Markdown",
            "› 月历",
            ":month",
            ":inbox",
            ":tasks",
            ":graph",
            "Scope",
            "Agenda",
        ] {
            assert!(wide.contains(label), "{label}\n{wide}");
        }
        assert!(
            !wide.contains(":workbench") && !wide.contains(":review") && !wide.contains(":plan")
        );
        for (width, height) in [(127, 30), (100, 30), (128, 21), (24, 5)] {
            assert!(!screen(&state, &vault, width, height).contains("Markdown"));
        }
    }

    #[test]
    fn typing_each_visible_command_moves_the_monochrome_marker() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use ratatui::{
            Terminal,
            backend::TestBackend,
            style::{Color, Modifier},
        };
        let vault = fixture();
        let mut state = State::new("2026-11-25".parse().unwrap());
        let mut terminal = Terminal::new(TestBackend::new(128, 24)).unwrap();
        for &(view, label) in SCHEDULE.iter().chain(WORK) {
            let cmd = format!(":{}", view.saved_name());
            assert!(screen(&state, &vault, 128, 24).contains(&cmd), "{cmd}");
            for key in cmd.chars().map(KeyCode::Char).chain([KeyCode::Enter]) {
                state.handle(KeyEvent::new(key, KeyModifiers::NONE), &vault);
            }
            assert_eq!(state.view, view);
            let model = crate::tui::session::present(&state, &vault);
            let buf = terminal
                .draw(|frame| super::super::draw(frame, &model, Theme::workstation(true)))
                .unwrap()
                .buffer;
            let y = (0..24)
                .find(|&y| buf[(0, y)].symbol() == "›")
                .expect("active view");
            let row = (2..10)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
                .replace(' ', "");
            assert!(row.starts_with(label), "{cmd}: {row}");
            assert!(buf[(0, y)].modifier.contains(Modifier::REVERSED));
            assert!(
                buf.content
                    .iter()
                    .all(|c| c.fg == Color::Reset && c.bg == Color::Reset)
            );
        }
    }

    #[test]
    fn wide_navigation_follows_the_effective_prompt_and_stays_out_of_modals() {
        use crate::tui::{Overlay, review::ReviewViewport};
        let vault = fixture();
        let mut state = State::new("2026-11-25".parse().unwrap());
        state.view = View::Inbox;
        state.workspace_zone = Some(chrono_tz::UTC);
        state.keymap = Keymap::from_test_config("[keys.normal]\n'令' = 'command.open'\n");
        let text = screen(&state, &vault, 140, 24);
        for label in [
            "› 收件箱",
            "令inbox",
            "令workbench",
            "令review",
            "令plan",
            "令settings",
        ] {
            assert!(text.contains(label), "{label}\n{text}");
        }
        assert!(!text.contains(":inbox"));
        state.overlay = Overlay::Help(ReviewViewport::default());
        let help = screen(&state, &vault, 140, 24);
        assert!(
            help.contains("Help") && !help.contains("› 收件箱"),
            "{help}"
        );
    }
}
