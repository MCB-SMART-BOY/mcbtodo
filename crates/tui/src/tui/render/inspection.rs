use super::{Constraint, Frame, Layout, Line, Paragraph, Rect, Span, Theme, Wrap};
use crate::tui::screen_model::Inspection;

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, model: &Inspection<'_>, theme: Theme) {
    if let Some(notice) = &model.notice {
        frame.render_widget(
            Paragraph::new(notice.as_str())
                .style(theme.warning())
                .wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let unmet = model.blockers;
    let reason = match unmet {
        0 => Span::styled("No blockers", theme.secondary()),
        1 => Span::styled("1 blocker", theme.warning()),
        n => Span::styled(format!("{n} blockers"), theme.warning()),
    };
    let current = Line::styled(model.current.as_str(), theme.title());
    if area.width >= 90 && area.height >= 7 {
        let [left, center, right] = Layout::horizontal([Constraint::Ratio(1, 3); 3]).areas(area);
        let block = theme.panel(" Current ");
        let content = vec![
            current,
            Line::styled(model.status, theme.accent()),
            Line::from(reason),
            Line::default(),
            Line::styled(model.context.as_str(), theme.muted()),
        ];
        frame.render_widget(
            Paragraph::new(content)
                .block(block)
                .wrap(Wrap { trim: true }),
            center,
        );
        draw_side(frame, left, model, 0, theme);
        draw_side(frame, right, model, 1, theme);
    } else {
        let height = if area.height >= 7 {
            3
        } else if area.height >= 3 {
            2
        } else {
            1
        };
        let [summary, rows] =
            Layout::vertical([Constraint::Length(height), Constraint::Min(0)]).areas(area);
        let counts = format!(
            "  ← {}  → {}",
            model.sides[0].count(),
            model.sides[1].count()
        );
        let content = vec![
            current,
            Line::from(vec![reason, Span::styled(counts, theme.secondary())]),
            Line::styled(
                format!("{} · {}", model.status, model.context),
                theme.muted(),
            ),
        ];
        frame.render_widget(Paragraph::new(content), summary);
        draw_side(frame, rows, model, model.active, theme);
    }
}

fn draw_side(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &Inspection<'_>,
    index: usize,
    theme: Theme,
) {
    let side = &model.sides[index];
    let direction = if index == 0 { "←" } else { "→" };
    let count = side.count();
    let position = match side.selected {
        Some(row) if count > 0 => format!("{}/{count}", row + 1),
        _ => count.to_string(),
    };
    let body = if area.height >= 3 {
        let mut block = theme.panel(format!(" {direction} {} · {position} ", side.label));
        if side.selected.is_some() {
            block = block.border_style(theme.focus());
        }
        let inner = block.inner(area);
        frame.render_widget(block, area);
        inner
    } else {
        area
    };
    if count == 0 {
        frame.render_widget(
            Paragraph::new(format!("No {}", side.label.to_lowercase())).style(theme.muted()),
            body,
        );
        return;
    }
    let show_state = body.height >= 2;
    let mut lines = Vec::new();
    for row in side.visible(usize::from(body.height) / if show_state { 2 } else { 1 }) {
        let marker = if row.focused { "›" } else { " " };
        let blocking = index == 0 && row.unmet;
        let symbol = if blocking {
            "!"
        } else if !row.unmet {
            "✓"
        } else {
            "·"
        };
        let style = if row.focused {
            theme.selected()
        } else if blocking {
            theme.warning()
        } else {
            theme.secondary()
        };
        let prefix = if area.height < 3 { direction } else { marker };
        lines.push(Line::styled(
            format!("{prefix} {symbol} {}", row.title),
            style,
        ));
        if show_state {
            lines.push(Line::styled(format!("    {}", row.state), theme.muted()));
        }
    }
    frame.render_widget(Paragraph::new(lines), body);
}
