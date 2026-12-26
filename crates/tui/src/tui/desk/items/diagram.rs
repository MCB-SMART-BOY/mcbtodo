//! Directed edges run from prerequisites to the selected work, then to its
//! dependents. Both layouts use the row order the keyboard follows.
use super::{
    Frame, Line, Rect, Row, Span, Style, Theme, Ui, code, escaped, first_visible, related, slot,
    status,
};
use crate::tui::desk::{canvas, library, pointer::Hit};
use ratatui::{
    layout::{
        Constraint::{Fill, Length, Min},
        Layout,
    },
    widgets::{Block, BorderType, Paragraph},
};

pub(in crate::tui::desk) fn graph(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let Some(row) = ui.row() else {
        frame.render_widget(Span::styled(" 关系图  ·  F8 选择工作", theme.muted()), area);
        return;
    };
    if canvas::draw(frame, area, ui, theme) {
        return;
    }
    if area.width >= 60 && area.height >= 6 {
        diagram(frame, area, ui, row, theme);
    } else {
        compact(frame, area, ui, row, theme);
    }
}

fn direction(ui: &Ui, row: &Row, successors: bool, theme: Theme) -> Span<'static> {
    let (title, count) = if successors {
        ("后续", row.dependents.len())
    } else {
        ("前置", row.requires.len())
    };
    if ui.successors == successors {
        let at = (ui.neighbor + 1).min(count);
        Span::styled(format!(" {title} {at}/{count} "), theme.selected())
    } else {
        Span::styled(format!(" {title} {count} "), theme.secondary())
    }
}

fn compact(frame: &mut Frame<'_>, area: Rect, ui: &Ui, row: &Row, theme: Theme) {
    let mut lines = vec![Line::styled(
        format!(
            "◆ {}{}",
            library::badge(ui, row.item.id),
            escaped(&row.item.title)
        ),
        theme.title(),
    )];
    let ids = if ui.successors {
        &row.dependents
    } else {
        &row.requires
    };
    if area.height >= 3 {
        lines.push(Line::from(vec![
            direction(ui, row, false, theme),
            direction(ui, row, true, theme),
        ]));
    }
    let outside = row.outside_blockers.unwrap_or_default();
    if outside != 0 && (ids.is_empty() || area.height >= 4) {
        lines.push(Line::styled(
            format!("范围外前置未完成 {outside}"),
            theme.warning(),
        ));
    }
    let count = usize::from(area.height).saturating_sub(lines.len());
    let start = first_visible(ui.neighbor, ids.len(), count);
    if ids.is_empty() {
        lines.push(Line::styled(
            if ui.successors {
                "暂无后续"
            } else {
                "暂无可见前置"
            },
            theme.muted(),
        ));
    }
    for (index, &id) in ids.iter().enumerate().skip(start).take(count) {
        ui.pointer.bind(
            Rect::new(area.x, area.y + lines.len() as u16, area.width, 1),
            Hit::Node(id),
        );
        let selected = ui.neighbor == index;
        let marker = if selected { "›" } else { " " };
        let arrow = if ui.successors { "→" } else { "←" };
        let label = related(ui, id).map_or_else(
            || "当前不可见".into(),
            |other| {
                format!(
                    "{} {}{}",
                    status(other, theme).0,
                    library::badge(ui, other.item.id),
                    escaped(&other.item.title)
                )
            },
        );
        lines.push(Line::styled(
            format!("{marker}{arrow} {label}"),
            if selected {
                theme.selected()
            } else {
                theme.secondary()
            },
        ));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

const CARD: u16 = 4;
const STEP: u16 = CARD + 1;

fn diagram(frame: &mut Frame<'_>, area: Rect, ui: &Ui, row: &Row, theme: Theme) {
    let [bar, graph] = Layout::vertical([Length(1), Min(1)]).areas(area);
    let mut title = vec![
        direction(ui, row, false, theme),
        Span::raw("  →  "),
        Span::styled("当前", theme.accent()),
        Span::raw("  →  "),
        direction(ui, row, true, theme),
    ];
    if let Some(n) = row.outside_blockers.filter(|n| *n > 0) {
        title.push(Span::styled(format!("  范围外受阻 {n}"), theme.warning()));
    }
    frame.render_widget(Line::from(title), bar);
    let [before, links_in, center, links_out, after] =
        Layout::horizontal([Fill(1), Length(3), Fill(1), Length(3), Fill(1)]).areas(graph);
    // Use one rounding rule for all columns to keep single links horizontal.
    let origin = Rect::new(
        center.x,
        center.y + (center.height - CARD) / 2,
        center.width,
        CARD,
    );
    node(frame, origin, ui, Some(row), "当前 ", theme);
    for (successors, side, gutter, ids) in [
        (false, before, links_in, &row.requires),
        (true, after, links_out, &row.dependents),
    ] {
        if ids.is_empty() {
            let text = if successors {
                "暂无后续"
            } else {
                "暂无可见前置"
            };
            frame.render_widget(
                Line::styled(text, theme.muted()).centered(),
                side.centered_vertically(Length(1)),
            );
            continue;
        }
        let capacity = usize::from(side.height.saturating_add(1) / STEP);
        let current = (successors == ui.successors).then_some(ui.neighbor);
        let start = first_visible(current.unwrap_or(0), ids.len(), capacity);
        let count = ids.len().min(capacity) as u16;
        let top = side.y + (side.height + 1 - count * STEP) / 2;
        for (index, &id) in ids.iter().enumerate().skip(start).take(capacity) {
            let y = top + (index - start) as u16 * STEP;
            let card = Rect::new(side.x, y, side.width, CARD);
            let (src, dst) = if successors {
                (row.item.id, id)
            } else {
                (id, row.item.id)
            };
            ui.pointer.bind(
                Rect::new(gutter.x, y + 1, gutter.width, 1),
                Hit::Edge(src, dst),
            );
            let label = if current == Some(index) { "›" } else { "" };
            node(frame, card, ui, related(ui, id), label, theme);
        }
        let first = top + 1;
        let last = first + (count - 1) * STEP;
        connect(frame, gutter, first, last, origin.y + 1, successors, theme);
    }
}

fn node(frame: &mut Frame<'_>, area: Rect, ui: &Ui, row: Option<&Row>, marker: &str, theme: Theme) {
    let active = !marker.is_empty();
    let style = if active {
        theme.accent()
    } else {
        Style::new().fg(theme.border)
    };
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(style);
    let Some(row) = row else {
        frame.render_widget(
            Paragraph::new(format!("{marker}当前不可见")).block(block),
            area,
        );
        return;
    };
    let (mark, _, state) = status(row, theme);
    ui.pointer.bind(area, Hit::Node(row.item.id));
    let title = format!(" {marker}{} ", code(row.item.id));
    block = block.title(Span::styled(
        title,
        if active {
            theme.accent()
        } else {
            theme.muted()
        },
    ));
    let text = vec![
        Line::styled(
            format!(
                "{}{}",
                library::badge(ui, row.item.id),
                escaped(&row.item.title)
            ),
            if marker == "›" {
                theme.selected()
            } else {
                theme.title()
            },
        ),
        Line::from(vec![
            Span::styled(format!("{mark} "), state),
            Span::styled(slot(ui, row), theme.secondary()),
        ]),
    ];
    frame.render_widget(Paragraph::new(text).block(block), area);
}

// The middle column of the gutter joins the cards. Place arrowheads only
// where a dependency enters its destination.
fn connect(
    frame: &mut Frame<'_>,
    gutter: Rect,
    first: u16,
    last: u16,
    center: u16,
    successors: bool,
    theme: Theme,
) {
    for y in first..=last {
        let card = (y - first).is_multiple_of(STEP);
        let (left, right) = if successors {
            (y == center, card)
        } else {
            (card, y == center)
        };
        let symbol = match (left, right, y > first, y < last) {
            (true, true, false, false) => '─',
            (true, true, _, _) => '┼',
            (true, false, false, _) => '┐',
            (true, false, _, false) => '┘',
            (true, false, _, _) => '┤',
            (false, true, false, _) => '┌',
            (false, true, _, false) => '└',
            (false, true, _, _) => '├',
            _ => '│',
        };
        let text = format!(
            "{}{}{}",
            if left { '─' } else { ' ' },
            symbol,
            if right { '→' } else { ' ' }
        );
        frame.render_widget(
            Span::styled(text, theme.muted()),
            Rect::new(gutter.x, y, gutter.width, 1),
        );
    }
}
