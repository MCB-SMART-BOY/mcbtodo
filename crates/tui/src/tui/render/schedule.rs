use crate::tui::markdown::pointer::Pointer;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::{Cell, List, ListItem, ListState, Paragraph, Row, Table},
};

use super::{content_panel, list, render_list};
use crate::tui::{
    View,
    calendar::{DateBarModel, DayAgendaModel, DayAgendaRow, MonthScopeModel},
    screen_model::{
        AgendaScreenModel, DayRow, DayScreenModel, MonthScreenModel, WeekRow, WeekScreenModel,
    },
    theme::Theme,
};

const WIDE_SPLIT_MIN_WIDTH: u16 = 76;
const WIDE_SPLIT_MIN_HEIGHT: u16 = 12;
pub(super) const SCOPE_RAIL_MIN_WIDTH: u16 = 108;

fn is_wide_calendar(area: Rect) -> bool {
    area.width >= WIDE_SPLIT_MIN_WIDTH && area.height >= WIDE_SPLIT_MIN_HEIGHT
}

fn split_date_bar(
    frame: &mut Frame<'_>,
    area: Rect,
    bar: Option<&DateBarModel>,
    theme: Theme,
) -> Rect {
    let Some(bar) = bar.filter(|_| is_wide_calendar(area)) else {
        return area;
    };
    let [bar_area, body] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
    draw_date_bar(frame, bar_area, bar, theme);
    body
}

fn draw_date_bar(frame: &mut Frame<'_>, area: Rect, bar: &DateBarModel, theme: Theme) {
    let mut left_spans = vec![Span::styled(
        format!(" {}", bar.selected_label),
        theme.title(),
    )];
    if bar.is_today {
        left_spans.push(Span::styled(" · Today", theme.accent()));
    } else {
        left_spans.push(Span::styled(
            format!(" · Today {}", bar.today_label),
            theme.muted(),
        ));
    }
    if let Some(range) = &bar.range_label {
        left_spans.push(Span::styled(format!(" · {range}"), theme.focus()));
    }

    let mut right_spans = vec![
        Span::styled(
            format!("[{}]", bar.today_hint),
            if bar.is_today {
                theme.accent()
            } else {
                theme.secondary()
            },
        ),
        Span::styled(" │ ", theme.muted()),
    ];
    if area.width >= 88
        && let Some(menu_hint) = &bar.menu_hint
    {
        right_spans.push(Span::styled(format!("{menu_hint} "), theme.muted()));
    }
    for (index, (view, label, key)) in [
        (View::Day, "Day", bar.day_key.as_str()),
        (View::Week, "Week", bar.week_key.as_str()),
        (View::Month, "Month", bar.month_key.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        if index > 0 {
            right_spans.push(Span::raw(" "));
        }
        if bar.active_view == view {
            right_spans.push(Span::styled(format!("[{label}({key})]"), theme.selected()));
        } else {
            right_spans.push(Span::styled(format!("{label}({key})"), theme.secondary()));
        }
    }
    if bar.active_view == View::Agenda {
        right_spans.push(Span::styled(" · ", theme.muted()));
        right_spans.push(Span::styled("[Agenda]", theme.selected()));
    }
    right_spans.push(Span::raw(" "));

    let right_line = Line::from(right_spans);
    let right_width = (right_line.width() as u16).min(area.width.saturating_sub(14));
    let [left_area, right_area] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(right_width)]).areas(area);
    frame.render_widget(Paragraph::new(Line::from(left_spans)), left_area);
    frame.render_widget(Paragraph::new(right_line).right_aligned(), right_area);
}

pub(super) fn month(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &MonthScreenModel,
    theme: Theme,
    pointer: Option<&Pointer>,
) {
    if area.width < 23 || usize::from(area.height) < model.weeks + 4 {
        let items = model
            .cells
            .iter()
            .flatten()
            .map(|cell| {
                let row = ListItem::new(cell.compact_label.as_str());
                if cell.in_selection && !cell.selected {
                    row.style(theme.selected_cell())
                } else if cell.today && !cell.selected {
                    row.style(theme.today_cell())
                } else {
                    row
                }
            })
            .collect();
        render_list(
            frame,
            area,
            items,
            model.focused_row,
            theme.panel(model.title.as_str()),
            theme,
        );
        return;
    }

    if is_wide_calendar(area) {
        let body = split_date_bar(frame, area, model.date_bar.as_ref(), theme);
        let (month_area, agenda_area) = split_month_workspace(frame, body, &model.scope, theme);
        draw_month_grid(frame, month_area, model, true, theme, pointer);
        draw_day_agenda_pane(frame, agenda_area, &model.day_agenda, false, true, theme);
        return;
    }

    draw_month_grid(frame, area, model, false, theme, pointer);
}

fn split_month_workspace(
    frame: &mut Frame<'_>,
    body: Rect,
    scope: &MonthScopeModel,
    theme: Theme,
) -> (Rect, Rect) {
    if body.width >= SCOPE_RAIL_MIN_WIDTH {
        let [scope_area, month_area, agenda_area] = Layout::horizontal([
            Constraint::Length(16),
            Constraint::Length(52),
            Constraint::Min(36),
        ])
        .areas(body);
        draw_scope_rail(frame, scope_area, scope, theme);
        (month_area, agenda_area)
    } else {
        let [month_area, agenda_area] =
            Layout::horizontal([Constraint::Percentage(56), Constraint::Percentage(44)])
                .areas(body);
        (month_area, agenda_area)
    }
}

fn draw_scope_rail(frame: &mut Frame<'_>, area: Rect, scope: &MonthScopeModel, theme: Theme) {
    let lines = vec![
        Line::styled(scope.month_label.as_str(), theme.accent()),
        Line::raw(""),
        Line::styled("Today", theme.muted()),
        Line::styled(scope.today_label.as_str(), theme.today_cell()),
        Line::raw(""),
        Line::styled("Selected", theme.muted()),
        Line::styled(scope.selected_label.as_str(), theme.title()),
        Line::raw(""),
        Line::styled("Summary", theme.accent()),
        Line::raw(format!("* Busy   {}", scope.busy_count)),
        Line::raw(format!("! Due    {}", scope.due_count)),
        Line::raw(format!("○ Tasks  {}", scope.untimed_count)),
        Line::raw(format!(". Active {}", scope.ongoing_count)),
        Line::raw(format!("Days     {}", scope.scheduled_days)),
        Line::raw(""),
        Line::styled("Markers", theme.accent()),
        Line::raw("[dd] Today"),
        Line::raw("> Selected"),
    ];
    frame.render_widget(Paragraph::new(lines).block(theme.panel(" Scope ")), area);
}

fn draw_month_grid(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &MonthScreenModel,
    focused_split: bool,
    theme: Theme,
    pointer: Option<&Pointer>,
) {
    let wide_cells = area.width >= 44;
    let compact = area.width < 50;
    let tall = area.width >= 44 && usize::from(area.height) > 3 + 2 * model.weeks;
    let rows = model.cells.as_chunks::<7>().0.iter().map(|week| {
        let cells = week.iter().map(|cell| {
            let Some(cell) = cell else {
                return Cell::default();
            };
            let style = if cell.selected && cell.today {
                theme.selected_today()
            } else if cell.selected {
                theme.selected()
            } else if cell.today {
                theme.today_cell()
            } else if cell.in_selection {
                theme.selected_cell()
            } else {
                Style::default()
            };
            let label = if wide_cells {
                cell.wide_grid_label()
            } else {
                cell.grid_label.clone()
            };
            let mut lines = vec![Line::from(label)];
            if tall {
                lines.push(Line::from(cell.wide_detail().into_owned()));
            }
            Cell::from(lines).style(style)
        });
        Row::new(cells).height(if tall { 2 } else { 1 })
    });
    let [grid, legend] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let headings = if compact {
        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
    } else {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    };
    let block = if focused_split {
        theme.focused_panel(format!(" ▶{} ", model.title.trim()))
    } else {
        theme.panel(model.title.as_str())
    };
    if let Some(p) = pointer {
        p.month(block.inner(grid), model, tall);
    }
    let table = Table::new(rows, [Constraint::Ratio(1, 7); 7])
        .column_spacing(0)
        .header(Row::new(headings).style(theme.title()))
        .block(block);
    frame.render_widget(table, grid);
    let legend_text = if legend.width >= 42 {
        "[dd] Today  > Sel  * Busy  ! Due  . Free"
    } else {
        "* Busy   ! Due   . Active / free"
    };
    frame.render_widget(Paragraph::new(legend_text), legend);
}

fn draw_day_agenda_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    agenda: &DayAgendaModel,
    focused: bool,
    show_selection: bool,
    theme: Theme,
) {
    let block = if focused {
        theme.focused_panel(format!(" ▶{} ", agenda.title.trim()))
    } else {
        theme.panel(agenda.title.as_str())
    };
    if agenda.rows.is_empty() {
        frame.render_widget(
            Paragraph::new("No entries for this date")
                .style(theme.muted())
                .block(content_panel(block, area)),
            area,
        );
        return;
    }
    let items: Vec<_> = agenda
        .rows
        .iter()
        .map(|row| match row {
            DayAgendaRow::Section(heading) => ListItem::new(*heading).style(theme.accent()),
            DayAgendaRow::Entry { label, busy, .. } => {
                let item = ListItem::new(label.as_str());
                if *busy {
                    item.style(theme.title())
                } else {
                    item
                }
            }
        })
        .collect();
    if show_selection && let Some(row) = agenda.focused_display_row {
        let mut list = List::new(items)
            .block(content_panel(block, area))
            .highlight_symbol("› ");
        list = list.highlight_style(if focused {
            theme.focus()
        } else {
            theme.title()
        });
        let mut state = ListState::default().with_selected(Some(row));
        frame.render_stateful_widget(list, area, &mut state);
    } else {
        let list = List::new(items).block(content_panel(block, area));
        frame.render_widget(list, area);
    }
}

pub(super) fn agenda(
    frame: &mut Frame<'_>,
    area: Rect,
    model: &AgendaScreenModel<'_>,
    theme: Theme,
) {
    if !is_wide_calendar(area) {
        if let Some(detail) = &model.detail {
            detail.viewport.draw_with_panel(
                frame,
                area,
                theme.panel(detail.title.as_str()),
                &detail.text,
            );
            return;
        }
        let items = model
            .labels
            .iter()
            .map(|label| ListItem::new(label.as_str()))
            .collect();
        list(
            frame,
            area,
            items,
            model.focused,
            "No entries for the selection",
            theme,
        );
        return;
    }

    let body = split_date_bar(frame, area, model.date_bar.as_ref(), theme);
    if let Some(month_pane) = &model.month_pane {
        let (month_area, right_area) = split_month_workspace(frame, body, &month_pane.scope, theme);
        draw_month_grid(frame, month_area, month_pane, false, theme, None);
        let day_agenda = model.day_agenda.as_ref().unwrap_or(&month_pane.day_agenda);
        if let Some(detail) = &model.detail {
            let [agenda_area, detail_area] =
                Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)])
                    .areas(right_area);
            draw_day_agenda_pane(frame, agenda_area, day_agenda, false, true, theme);
            detail.viewport.draw_with_panel(
                frame,
                detail_area,
                theme.focused_panel(format!(" ▶{} ", detail.title.trim())),
                &detail.text,
            );
        } else {
            draw_day_agenda_pane(frame, right_area, day_agenda, true, true, theme);
        }
        return;
    }

    if let Some(detail) = &model.detail {
        let [agenda_area, detail_area] =
            Layout::horizontal([Constraint::Percentage(54), Constraint::Percentage(46)])
                .areas(body);
        if let Some(day_agenda) = &model.day_agenda {
            draw_day_agenda_pane(frame, agenda_area, day_agenda, false, true, theme);
        } else {
            let items = model
                .labels
                .iter()
                .map(|label| ListItem::new(label.as_str()))
                .collect();
            list(
                frame,
                agenda_area,
                items,
                model.focused,
                "No entries for the selection",
                theme,
            );
        }
        detail.viewport.draw_with_panel(
            frame,
            detail_area,
            theme.focused_panel(format!(" ▶{} ", detail.title.trim())),
            &detail.text,
        );
        return;
    }

    if let Some(day_agenda) = &model.day_agenda {
        draw_day_agenda_pane(frame, body, day_agenda, true, true, theme);
        return;
    }

    let items = model
        .labels
        .iter()
        .map(|label| ListItem::new(label.as_str()))
        .collect();
    list(
        frame,
        body,
        items,
        model.focused,
        "No entries for the selection",
        theme,
    );
}

pub(super) fn day(frame: &mut Frame<'_>, area: Rect, model: &DayScreenModel, theme: Theme) {
    let area = split_date_bar(frame, area, model.date_bar.as_ref(), theme);
    let items = model
        .rows
        .iter()
        .map(|row| match row {
            DayRow::Section(title) => ListItem::new(*title).style(theme.accent()),
            DayRow::Entry(label) => ListItem::new(label.clone()),
        })
        .collect();
    list(
        frame,
        area,
        items,
        model.focused,
        "No entries for this day",
        theme,
    );
}

pub(super) fn week(
    frame: &mut Frame<'_>,
    area: Rect,
    week: &WeekScreenModel,
    theme: Theme,
    pointer: Option<&Pointer>,
) {
    let area = split_date_bar(frame, area, week.date_bar.as_ref(), theme);
    if area.width < 72 || area.height < 8 {
        let focus = week.compact_focus.as_deref();
        let [days, preview] = Layout::vertical([
            Constraint::Min(0),
            Constraint::Length(u16::from(area.height >= 4 && focus.is_some())),
        ])
        .areas(area);
        let items = week
            .compact_rows
            .iter()
            .enumerate()
            .map(|(index, label)| {
                let label = if preview.is_empty() && index == week.selected_day {
                    focus.unwrap_or(label)
                } else {
                    label
                };
                ListItem::new(label)
            })
            .collect();
        render_list(
            frame,
            days,
            items,
            week.selected_day,
            theme.panel(week.compact_title.as_str()),
            theme,
        );
        if let Some(focus) = focus.filter(|_| !preview.is_empty()) {
            frame.render_widget(Paragraph::new(focus), preview);
        }
        return;
    }

    let header = Row::new(
        std::iter::once(Cell::from("Local")).chain(week.headers.iter().map(|column| {
            let style = if column.selected {
                theme.selected()
            } else if column.in_selection {
                theme.selected_cell()
            } else {
                theme.title()
            };
            Cell::from(column.label.as_str()).style(style)
        })),
    );
    let [grid, preview] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let visible = usize::from(grid.height.saturating_sub(6));
    let offset = if pointer.is_some() {
        week.selected_hour
            .saturating_sub(visible / 2)
            .min(week.timed_rows.len().saturating_sub(visible))
    } else {
        (week.selected_hour + 1).saturating_sub(visible)
    };
    let rows = week
        .fixed_rows
        .iter()
        .map(|row| week_row(row, theme.title(), None, theme))
        .chain(
            week.timed_rows
                .iter()
                .enumerate()
                .skip(offset)
                .take(visible)
                .map(|(index, row)| {
                    let active = (index == week.selected_hour).then_some(week.selected_day);
                    week_row(row, Style::default(), active, theme)
                }),
        );
    if let Some(p) = pointer {
        p.week(theme.panel("").inner(grid), offset, week);
    }
    let table = Table::new(
        rows,
        std::iter::once(Constraint::Length(8)).chain([Constraint::Fill(1); 7]),
    )
    .column_spacing(1)
    .header(header)
    .block(
        theme
            .panel(week.title.as_str())
            .title_bottom(week.legend.as_str()),
    );
    frame.render_widget(table, grid);
    if let Some(label) = &week.preview {
        frame.render_widget(Paragraph::new(label.as_str()), preview);
    }
}

fn week_row(row: &WeekRow, label_style: Style, active: Option<usize>, theme: Theme) -> Row<'_> {
    let label = Cell::from(row.label.as_str()).style(label_style);
    Row::new(
        std::iter::once(label).chain(row.cells.iter().enumerate().map(|(index, label)| {
            let cell = Cell::from(label.as_str());
            if active == Some(index) {
                cell.style(theme.selected_cell())
            } else {
                cell
            }
        })),
    )
}
