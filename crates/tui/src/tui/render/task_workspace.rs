//! Responsive normal, medium, and narrow (`28×6`) renderer for the multi-pane
//! Task & Project Workspace (`View::Tasks`).

use std::cell::Cell;

use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState, Paragraph, Wrap},
};

use super::content_panel;
use crate::tui::{
    task_workspace::{Pane, QueryState, RowScroll, WorkspaceProjection},
    theme::Theme,
};

const WIDE_MIN_WIDTH: u16 = 96;
const WIDE_MIN_HEIGHT: u16 = 12;
const MEDIUM_MIN_WIDTH: u16 = 60;
const MEDIUM_MIN_HEIGHT: u16 = 10;

pub(super) fn draw(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &WorkspaceProjection<'_>,
    theme: Theme,
) {
    if area.is_empty() {
        return;
    }
    let (bar_area, panes_area) = if area.height >= 8 && area.width >= 36 {
        let [bar, body] = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        (Some(bar), body)
    } else {
        (None, area)
    };
    if let Some(bar) = bar_area {
        draw_pane_strip(frame, bar, model, theme);
    }

    if panes_area.width >= WIDE_MIN_WIDTH && panes_area.height >= WIDE_MIN_HEIGHT {
        draw_wide(frame, panes_area, model, theme);
    } else if panes_area.width >= MEDIUM_MIN_WIDTH && panes_area.height >= MEDIUM_MIN_HEIGHT {
        draw_medium(frame, panes_area, model, theme);
    } else {
        draw_single_pane(frame, panes_area, model.active_pane, model, theme);
    }
}

fn draw_pane_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &WorkspaceProjection<'_>,
    theme: Theme,
) {
    let mut spans = Vec::new();
    for (index, pane) in [Pane::List, Pane::Tree, Pane::Board]
        .into_iter()
        .enumerate()
    {
        let active = model.active_pane == pane;
        let key = &model.pane_keys[index];
        let label = if active {
            format!(" ▶[{key}] {} ", pane.label())
        } else {
            format!(" [{key}] {} ", pane.label())
        };
        spans.push(Span::styled(
            label,
            if active {
                theme.selected()
            } else {
                theme.secondary()
            },
        ));
    }
    let insp_active = model.active_pane == Pane::Inspector;
    let key = &model.pane_keys[3];
    let insp_label = if insp_active {
        format!(" ▶[{key}] Inspector ")
    } else if model.inspector_open {
        format!(" [{key}] Inspector* ")
    } else {
        format!(" [{key}] Inspector ")
    };
    spans.push(Span::styled(
        insp_label,
        if insp_active {
            theme.selected()
        } else if model.inspector_open {
            theme.accent()
        } else {
            theme.muted()
        },
    ));
    let mut status = format!(" · {} ({}", model.query_label, model.total_items);
    if model.has_more {
        status.push('+');
    }
    status.push(')');
    spans.push(Span::styled(status, theme.muted()));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_wide(frame: &mut Frame<'_>, area: Rect, model: &WorkspaceProjection<'_>, theme: Theme) {
    if model.inspector_open {
        let [tree_area, center_area, inspector_area] = Layout::horizontal([
            Constraint::Percentage(24),
            Constraint::Percentage(44),
            Constraint::Percentage(32),
        ])
        .areas(area);
        draw_tree_pane(frame, tree_area, model, theme);
        if center_area.height >= 14 {
            let [list_area, board_area] =
                Layout::vertical([Constraint::Percentage(52), Constraint::Percentage(48)])
                    .areas(center_area);
            draw_list_pane(frame, list_area, model, theme);
            draw_board_pane(frame, board_area, model, theme);
        } else {
            let main_pane = match model.primary_pane {
                Pane::Board => Pane::Board,
                _ => Pane::List,
            };
            draw_single_pane(frame, center_area, main_pane, model, theme);
        }
        draw_inspector_pane(frame, inspector_area, model, theme);
    } else {
        let [tree_area, right_area] =
            Layout::horizontal([Constraint::Percentage(28), Constraint::Percentage(72)])
                .areas(area);
        draw_tree_pane(frame, tree_area, model, theme);
        if right_area.height >= 14 {
            let [list_area, board_area] =
                Layout::vertical([Constraint::Percentage(52), Constraint::Percentage(48)])
                    .areas(right_area);
            draw_list_pane(frame, list_area, model, theme);
            draw_board_pane(frame, board_area, model, theme);
        } else {
            let main_pane = match model.active_pane {
                Pane::Board => Pane::Board,
                _ => Pane::List,
            };
            draw_single_pane(frame, right_area, main_pane, model, theme);
        }
    }
}

fn draw_medium(frame: &mut Frame<'_>, area: Rect, model: &WorkspaceProjection<'_>, theme: Theme) {
    if model.inspector_open {
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)])
                .areas(area);
        draw_single_pane(frame, left, model.primary_pane, model, theme);
        draw_inspector_pane(frame, right, model, theme);
    } else {
        let [left, right] =
            Layout::horizontal([Constraint::Percentage(36), Constraint::Percentage(64)])
                .areas(area);
        draw_tree_pane(frame, left, model, theme);
        let right_pane = if model.active_pane == Pane::Board {
            Pane::Board
        } else {
            Pane::List
        };
        draw_single_pane(frame, right, right_pane, model, theme);
    }
}

fn draw_single_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    pane: Pane,
    model: &WorkspaceProjection<'_>,
    theme: Theme,
) {
    match pane {
        Pane::List => draw_list_pane(frame, area, model, theme),
        Pane::Tree => draw_tree_pane(frame, area, model, theme),
        Pane::Board => draw_board_pane(frame, area, model, theme),
        Pane::Inspector => draw_inspector_pane(frame, area, model, theme),
    }
}

fn pane_block<'a>(title: String, focused: bool, theme: Theme) -> Block<'a> {
    let prefix = if focused { " ▶ " } else { " " };
    let label = format!("{prefix}{title} ");
    if focused {
        Block::bordered()
            .border_style(theme.focus())
            .title(label)
            .title_style(theme.focus())
    } else {
        theme.panel(label)
    }
}

fn draw_state_message(
    frame: &mut Frame<'_>,
    area: Rect,
    block: Block<'_>,
    message: &str,
    error: bool,
    theme: Theme,
) {
    let style = if error {
        Style::new().fg(theme.error)
    } else {
        theme.muted()
    };
    frame.render_widget(
        Paragraph::new(message.replace(char::is_control, " "))
            .style(style)
            .block(content_panel(block, area))
            .wrap(Wrap { trim: true }),
        area,
    );
}

fn render_scrollable_list(
    frame: &mut Frame<'_>,
    area: Rect,
    items: Vec<ListItem<'_>>,
    selection: (usize, &Cell<RowScroll>),
    block: Block<'_>,
    focused: bool,
    theme: Theme,
) {
    if items.is_empty() {
        draw_state_message(frame, area, block, "Empty", false, theme);
        return;
    }
    let (selected, scroll) = selection;
    let block = content_panel(block, area);
    let inner = block.inner(area);
    let height = usize::from(inner.height).max(1);
    let selected = selected.min(items.len().saturating_sub(1));
    let mut position = scroll.get();
    let offset = position.visible_offset(selected, height);
    scroll.set(position);

    let mut state = ListState::default()
        .with_offset(offset)
        .with_selected(Some(selected));
    let highlight = if focused {
        theme.selected()
    } else {
        theme.secondary()
    };
    let symbol = if focused { "> " } else { "· " };
    frame.render_stateful_widget(
        List::new(items)
            .block(block)
            .highlight_style(highlight)
            .highlight_symbol(symbol),
        area,
        &mut state,
    );
}

fn draw_list_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &WorkspaceProjection<'_>,
    theme: Theme,
) {
    let focused = model.active_pane == Pane::List;
    let title = if area.width < 32 {
        format!("List · {}", model.query_label)
    } else {
        format!("List · {} ({})", model.query_label, model.total_items)
    };
    let block = pane_block(title, focused, theme);
    match &model.query_state {
        QueryState::Loading => {
            draw_state_message(frame, area, block, "Loading WorkItems…", false, theme);
        }
        QueryState::Error(error) => {
            draw_state_message(
                frame,
                area,
                block,
                &format!("Query failed · {error}"),
                true,
                theme,
            );
        }
        QueryState::Ready if model.list_rows.is_empty() => {
            draw_state_message(frame, area, block, "No matching WorkItems", false, theme);
        }
        QueryState::Ready => {
            let items = model
                .list_rows
                .iter()
                .map(|row| {
                    let line = Line::raw(row.label.as_str());
                    ListItem::new(if row.heading {
                        line.style(theme.accent())
                    } else {
                        line
                    })
                })
                .collect();
            render_scrollable_list(
                frame,
                area,
                items,
                (model.list_selected, model.list_scroll),
                block,
                focused,
                theme,
            );
        }
    }
}

fn draw_tree_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &WorkspaceProjection<'_>,
    theme: Theme,
) {
    let focused = model.active_pane == Pane::Tree;
    let title = if let Some(project) = &model.project_scope_title {
        format!("Tree · {project}")
    } else {
        "Tree".to_owned()
    };
    let block = pane_block(title, focused, theme);
    match &model.query_state {
        QueryState::Loading => {
            draw_state_message(
                frame,
                area,
                block,
                "Loading Projects & WorkItems…",
                false,
                theme,
            );
        }
        QueryState::Error(error) => {
            draw_state_message(
                frame,
                area,
                block,
                &format!("Query failed · {error}"),
                true,
                theme,
            );
        }
        QueryState::Ready if model.tree_rows.is_empty() => {
            draw_state_message(frame, area, block, "No Projects or WorkItems", false, theme);
        }
        QueryState::Ready => {
            let items = model
                .tree_rows
                .iter()
                .map(|row| {
                    let style = if row.is_project {
                        theme.title()
                    } else if row.blocked {
                        theme.warning()
                    } else {
                        Style::default()
                    };
                    ListItem::new(Line::styled(row.label.as_str(), style))
                })
                .collect();
            render_scrollable_list(
                frame,
                area,
                items,
                (model.tree_selected, model.tree_scroll),
                block,
                focused,
                theme,
            );
        }
    }
}

fn draw_board_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &WorkspaceProjection<'_>,
    theme: Theme,
) {
    let focused = model.active_pane == Pane::Board;
    let block = pane_block("Board".to_owned(), focused, theme);
    match &model.query_state {
        QueryState::Loading => {
            draw_state_message(frame, area, block, "Loading Board…", false, theme);
            return;
        }
        QueryState::Error(error) => {
            draw_state_message(
                frame,
                area,
                block,
                &format!("Query failed · {error}"),
                true,
                theme,
            );
            return;
        }
        QueryState::Ready if model.board_columns.is_empty() => {
            draw_state_message(frame, area, block, "No WorkItems", false, theme);
            return;
        }
        QueryState::Ready => {}
    }

    // Narrow fallback: display the active Kanban column full-width with column indicator.
    if area.width < 48 || area.height < 6 {
        let Some(active) = model.board_columns.get(model.board_active_column) else {
            return;
        };
        let title = format!(
            "Board · {} ({}) {}/{}",
            active.column.label(),
            active.cards.len(),
            model.board_active_column + 1,
            model.board_columns.len()
        );
        let col_block = pane_block(title, focused, theme);
        if active.cards.is_empty() {
            draw_state_message(
                frame,
                area,
                col_block,
                "No items in column · ←→ switch",
                false,
                theme,
            );
            return;
        }
        let scroll = Cell::new(active.scroll);
        let items = active
            .cards
            .iter()
            .map(|card| {
                let style = if card.blocked {
                    theme.warning()
                } else {
                    Style::default()
                };
                ListItem::new(Line::styled(card.label.as_str(), style))
            })
            .collect();
        render_scrollable_list(
            frame,
            area,
            items,
            (active.selected, &scroll),
            col_block,
            focused,
            theme,
        );
        model
            .board_scrolls
            .borrow_mut()
            .insert(active.column, scroll.get());
        return;
    }

    let outer = content_panel(block, area);
    let inner = outer.inner(area);
    frame.render_widget(outer, area);
    if inner.is_empty() {
        return;
    }
    let count = model.board_columns.len();
    let constraints: Vec<Constraint> = (0..count)
        .map(|_| Constraint::Ratio(1, count as u32))
        .collect();
    let areas = Layout::horizontal(constraints).split(inner);
    for (index, (col, &col_area)) in model.board_columns.iter().zip(areas.iter()).enumerate() {
        let active_col = index == model.board_active_column;
        let col_focused = focused && active_col;
        let heading = format!(
            "{}{} ({})",
            if active_col { "▪ " } else { "" },
            col.column.label(),
            col.cards.len()
        );
        let col_block = if col_focused {
            Block::bordered()
                .border_style(theme.focus())
                .title(heading)
                .title_style(theme.focus())
        } else if active_col {
            Block::bordered()
                .border_style(Style::new().fg(theme.accent))
                .title(heading)
                .title_style(theme.accent())
        } else {
            theme.panel(heading)
        };
        if col.cards.is_empty() {
            draw_state_message(frame, col_area, col_block, "—", false, theme);
            continue;
        }
        let scroll = Cell::new(col.scroll);
        let items = col
            .cards
            .iter()
            .map(|card| {
                let style = if card.blocked {
                    theme.warning()
                } else {
                    Style::default()
                };
                ListItem::new(Line::styled(card.label.as_str(), style))
            })
            .collect();
        render_scrollable_list(
            frame,
            col_area,
            items,
            (col.selected, &scroll),
            col_block,
            col_focused,
            theme,
        );
        model
            .board_scrolls
            .borrow_mut()
            .insert(col.column, scroll.get());
    }
}

fn draw_inspector_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &WorkspaceProjection<'_>,
    theme: Theme,
) {
    let focused = model.active_pane == Pane::Inspector;
    let title = if focused {
        format!(" ▶ {}", model.inspector_title.trim())
    } else {
        model.inspector_title.trim().to_owned()
    };
    model.inspector_viewport.draw(
        frame,
        area,
        &format!(" {title} "),
        &model.inspector_text,
        theme,
    );
}
