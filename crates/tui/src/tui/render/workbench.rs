use super::{Constraint, Frame, Layout, Line, ListItem, Paragraph, Rect, Theme, draw_prompt, list};
use crate::tui::workbench::{Screen, View};

pub(super) fn draw(frame: &mut Frame<'_>, area: Rect, model: &Screen<'_>, theme: Theme) {
    match &model.view {
        View::Board(board) => {
            let wide = area.width >= 84 && area.height >= 4;
            let areas = if wide {
                Layout::horizontal([
                    Constraint::Percentage(32),
                    Constraint::Percentage(28),
                    Constraint::Fill(1),
                ])
                .areas(area)
            } else if area.height >= 12 {
                Layout::vertical([Constraint::Ratio(1, 3); 3]).areas(area)
            } else {
                let mut areas = [Rect::default(); 3];
                areas[board.current] = area;
                areas
            };
            for (col, area) in areas.into_iter().enumerate() {
                if area.is_empty() {
                    continue;
                }
                let count = board.len(col);
                let active = col == board.current;
                let counter = if active && count > 0 {
                    format!("{}/{count}", board.focus(col) + 1)
                } else {
                    count.to_string()
                };
                let body = if area.height >= 3 {
                    let mut block = theme.panel(format!(" {} · {counter} ", board.labels[col]));
                    if active {
                        block = block.border_style(theme.focus());
                    }
                    let inner = block.inner(area);
                    frame.render_widget(block, area);
                    inner
                } else {
                    area
                };
                if count == 0 {
                    let empty = ["All caught up", "Nothing ready", "No events"][col];
                    frame.render_widget(Paragraph::new(empty).style(theme.muted()), body);
                    continue;
                }
                let details = col != 2 && body.height >= 4;
                let capacity = usize::from(body.height) / if details { 2 } else { 1 };
                let mut lines = vec![];
                for (focused, linked, title, detail) in board.visible(col, capacity) {
                    let (mark, style) = if focused {
                        ("›", theme.selected())
                    } else if linked {
                        ("↔", theme.accent())
                    } else {
                        (" ", theme.secondary())
                    };
                    lines.push(Line::styled(format!("{mark} {title}"), style));
                    if details {
                        lines.push(Line::styled(format!("  {detail}"), theme.muted()));
                    }
                }
                frame.render_widget(Paragraph::new(lines), body);
            }
        }
        View::List { rows, selected } => list(
            frame,
            area,
            rows.iter().map(|s| ListItem::new(s.as_str())).collect(),
            *selected,
            "No plans · Esc then s to start",
            theme,
        ),
        View::Review {
            rows,
            selected,
            title,
            text,
            input,
            viewport,
        } => {
            let [area, prompt] = Layout::vertical([
                Constraint::Min(0),
                Constraint::Length(u16::from(input.is_some())),
            ])
            .areas(area);
            let detail = if !rows.is_empty() && area.width >= 75 && area.height >= 5 {
                let [side, detail] =
                    Layout::horizontal([Constraint::Percentage(36), Constraint::Fill(1)])
                        .areas(area);
                list(
                    frame,
                    side,
                    rows.iter().map(|s| ListItem::new(s.as_str())).collect(),
                    *selected,
                    "",
                    theme,
                );
                detail
            } else {
                area
            };
            viewport.draw(
                frame,
                detail,
                if detail.height >= 5 { title } else { "" },
                text,
                theme,
            );
            if let Some(value) = input {
                draw_prompt(frame, prompt, &format!("› {value}▏"));
            }
        }
    }
}
