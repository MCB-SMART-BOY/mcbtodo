//! Views over the same authorized rows used by the editor. The compact code
//! is only a visual cue. Neither navigation nor actions resolve it back to an ID.
use super::{Id, Page, Row, Theme, Ui, calendar};
use crate::tui::{daily::escaped, review::wrapped_lines};
use chrono::{Offset, TimeZone};
use mcbtodo_domain::{WorkItemStatus, workspace::Performer};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min},
        Layout, Rect,
    },
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Padding, Paragraph, Row as TableRow, Table, TableState},
};

pub(super) mod activity;
mod diagram;
pub(super) use diagram::graph;
mod records;
pub(super) mod tasks;
#[cfg(test)]
use records::center;
pub(super) use records::history;
#[cfg(test)]
mod tests;

pub(super) fn code(id: Id) -> String {
    format!("#{:04x}", id.as_u128() & 0xffff)
}

fn status(row: &Row, theme: Theme) -> (&'static str, &'static str, Style) {
    use WorkItemStatus::*;
    use mcbtodo_domain::workspace::RunStatus;
    match row.item.execution.runs.last().map(|run| run.status) {
        Some(RunStatus::Running) => return ("◐", "执行中", theme.accent()),
        Some(RunStatus::PendingReview) => return ("◷", "待复核", theme.warning()),
        _ => {}
    }
    match row.item.status {
        Todo if row.item.inbox => ("○", "收件箱", theme.secondary()),
        Todo if row.ready => ("○", "可开始", theme.accent()),
        Todo => ("!", "等待前置", theme.warning()),
        InProgress => ("◐", "进行中", theme.accent()),
        WaitingReview => ("◷", "待复核", theme.warning()),
        Completed => ("✓", "已完成", Style::new().fg(theme.success)),
        Cancelled => ("×", "已取消", theme.muted()),
        Archived => ("□", "已归档", theme.muted()),
    }
}

fn owner(ui: &Ui, row: &Row) -> String {
    ui.desk
        .scopes
        .iter()
        .find(|s| s.id == row.item.home)
        .map_or_else(|| "关联范围".into(), |s| escaped(&s.name))
}

fn executor(ui: &Ui, row: &Row) -> String {
    let execution = &row.item.execution;
    performer(
        ui,
        execution.assignment.executor.as_ref(),
        execution.assigned_by,
    )
}

fn performer(ui: &Ui, actor: Option<&Performer>, assigned_by: Option<Id>) -> String {
    let account = |id: Id| {
        if id == ui.desk.user_id() {
            "我".into()
        } else {
            format!("账号 #{:06x}", id.as_u128() & 0xffffff)
        }
    };
    match actor {
        // "Me" is relative to the person making the assignment.
        Some(Performer::Me) => assigned_by.map_or_else(|| "指派人".into(), account),
        Some(Performer::Member(id)) => account(*id),
        Some(Performer::Agent(name)) => format!("Agent {}", escaped(name)),
        Some(Performer::Person(name)) => format!("标签 {}", escaped(name)),
        None => "未指派".into(),
    }
}

fn slot(ui: &Ui, row: &Row) -> String {
    let day = ui.desk.view.date;
    if let Some(due) = row
        .item
        .due
        .filter(|date| row.item.status.is_active() && (*date <= day || row.item.block.is_none()))
    {
        return format!(
            "{} {}",
            if row.overdue { "逾期" } else { "截止" },
            due.format("%m-%d")
        );
    }
    let Some(block) = calendar::segments::selected(ui, row) else {
        return if row.item.status.is_active() {
            "待安排"
        } else {
            "—"
        }
        .into();
    };
    let start = block.start.with_timezone(&ui.desk.zone);
    let end = block.end.with_timezone(&ui.desk.zone);
    if start.date_naive() == day
        && end.date_naive() == day
        && start.offset().fix() == end.offset().fix()
    {
        format!("{}–{}", start.format("%R"), end.format("%R"))
    } else {
        start.format("%m-%d %R").to_string()
    }
}

// Keep the offset on repeated local hours, even if *both* ends land in the
// first copy. A date on the end indicates a block continuing past midnight.
fn schedule(ui: &Ui, row: &Row) -> String {
    let Some(block) = calendar::segments::selected(ui, row) else {
        return "未排期".into();
    };
    let zone = ui.desk.zone;
    let start = block.start.with_timezone(&zone);
    let end = block.end.with_timezone(&zone);
    let offsets = start.offset().fix() != end.offset().fix()
        || [start, end].iter().any(|at| {
            matches!(
                zone.from_local_datetime(&at.naive_local()),
                chrono::LocalResult::Ambiguous(..)
            )
        });
    let mut text = if row.item.extra_blocks.is_empty() {
        String::new()
    } else {
        let n = row
            .item
            .blocks()
            .position(|b| b == block)
            .unwrap_or_default()
            + 1;
        format!("第{n}/{}段  ", row.item.extra_blocks.len() + 1)
    };
    text.push_str(&start.format("%F %R").to_string());
    if offsets {
        text.push_str(&start.format(" %:z").to_string());
    }
    text.push('–');
    text.push_str(
        &end.format(if start.date_naive() == end.date_naive() {
            "%R"
        } else {
            "%F %R"
        })
        .to_string(),
    );
    if offsets {
        text.push_str(&end.format(" %:z").to_string());
    }
    text
}

fn first_visible(index: usize, total: usize, height: usize) -> usize {
    index
        .saturating_sub(height / 2)
        .min(total.saturating_sub(height))
}

pub(super) fn list(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let [bar, body] = Layout::vertical([Length(u16::from(area.height >= 3)), Min(1)]).areas(area);
    let mut title = vec![
        Span::styled(" 筛选 ", theme.muted()),
        Span::styled(format!(" {} ", ui.filter_name()), theme.accent()),
        Span::styled(
            format!(
                " {}/{} ",
                (ui.item_index + 1).min(ui.items.len()),
                ui.items.len()
            ),
            theme.muted(),
        ),
    ];
    if ui.sort != super::navigation::Sort::Original {
        title.push(Span::styled(
            format!(" {} ", ui.sort.label()),
            theme.secondary(),
        ));
    }
    ui.pointer.bind(
        bar,
        super::pointer::Hit::Key(crossterm::event::KeyCode::Tab),
    );
    if !ui.batch.ids.is_empty() {
        title.push(Span::styled(
            format!(" 已选 {} 项 ", ui.batch.ids.len()),
            theme.accent(),
        ));
    }
    if !ui.query.is_empty() {
        title.push(Span::styled(
            format!(" / {}", escaped(&ui.query)),
            theme.accent(),
        ));
    }
    if ui.item_filter == super::Filter::All && ui.batch.ids.is_empty() && ui.query.is_empty() {
        let text = ui.inbox.count(&ui.desk).map_or_else(
            || " I 读取收件 · B 整理".to_string(),
            |n| format!(" B 收件 {n} · I 刷新"),
        );
        title.push(Span::styled(text, theme.secondary()));
    }
    frame.render_widget(Line::from(title), bar);
    if ui.items.is_empty() {
        let tip = if !ui.query.is_empty() || !ui.desk.view.rows.is_empty() {
            " 没有匹配的工作"
        } else if ui.desk.can_write_work() {
            " 按 a 添加第一项工作"
        } else {
            " 当前范围暂无工作"
        };
        frame.render_widget(Span::styled(tip, theme.muted()), body);
        return;
    }

    // Leave the title the remaining width. Hide secondary fields before
    // sacrificing the selected title or status marker on a small terminal.
    let header = body.height >= 5 && body.width >= 40;
    let height = usize::from(body.height.saturating_sub(u16::from(header)));
    let start = first_visible(ui.item_index, ui.items.len(), height);
    let show_id = body.width >= 30;
    let show_slot = body.width >= 40;
    let show_status = body.width >= 50;
    let show_home = body.width >= 64;
    let show_executor = body.width >= 80;
    let mut columns = vec![(" ", Length(2))];
    if show_id {
        columns.push(("编号", Length(5)));
    }
    columns.push(("标题", Min(1)));
    if show_status {
        columns.push(("状态", Length(8)));
    }
    if show_home {
        columns.push(("归属", Length(if body.width >= 96 { 20 } else { 12 })));
    }
    if show_slot {
        columns.push(("排期 / 截止", Length(12)));
    }
    if show_executor {
        columns.push(("执行者", Length(16)));
    }

    for (r, &i) in body
        .rows()
        .skip(usize::from(header))
        .zip(ui.items.iter().skip(start).take(height))
    {
        ui.pointer.bind(
            r,
            super::pointer::Hit::Row(None, ui.desk.view.rows[i].item.id),
        );
    }
    let rows = ui.items.iter().skip(start).take(height).map(|&index| {
        let row = &ui.desk.view.rows[index];
        let (mark, label, style) = status(row, theme);
        let mut cells = vec![Cell::from(mark).style(style)];
        if show_id {
            cells.push(Cell::from(code(row.item.id)).style(theme.muted()));
        }
        let title = escaped(&row.item.title);
        cells.push(
            match ui.batch.ids.iter().position(|id| *id == row.item.id) {
                Some(order) => Cell::from(Line::from(vec![
                    Span::styled(format!("{}·", order + 1), theme.accent()),
                    Span::raw(title),
                ])),
                None => Cell::from(title),
            },
        );
        if show_status {
            cells.push(Cell::from(label).style(style));
        }
        if show_home {
            cells.push(Cell::from(owner(ui, row)).style(theme.secondary()));
        }
        if show_slot {
            cells.push(
                Cell::from(slot(ui, row)).style(if row.overdue || row.yesterday {
                    theme.warning()
                } else {
                    theme.secondary()
                }),
            );
        }
        if show_executor {
            cells.push(Cell::from(executor(ui, row)).style(theme.secondary()));
        }
        TableRow::new(cells)
    });
    let mut table = Table::new(rows, columns.iter().map(|(_, size)| *size))
        .highlight_symbol("› ")
        .row_highlight_style(theme.selected().remove_modifier(Modifier::DIM));
    if header {
        table = table
            .header(TableRow::new(columns.iter().map(|(label, _)| *label)).style(theme.muted()));
    }
    let mut state = TableState::default().with_selected(ui.item_index.saturating_sub(start));
    frame.render_stateful_widget(table, body, &mut state);
}

fn related(ui: &Ui, id: Id) -> Option<&Row> {
    ui.desk.view.rows.iter().find(|row| row.item.id == id)
}

fn relations(
    lines: &mut Vec<Line<'static>>,
    ui: &Ui,
    label: &str,
    ids: &[Id],
    limit: usize,
    theme: Theme,
) {
    lines.push(Line::styled(
        format!("{label}  {}", ids.len()),
        theme.title(),
    ));
    for &id in ids.iter().take(limit) {
        let Some(other) = related(ui, id) else {
            lines.push(Line::styled("  当前不可见", theme.muted()));
            continue;
        };
        let (mark, _, style) = status(other, theme);
        lines.push(Line::from(vec![
            Span::styled(format!("{mark}  "), style),
            Span::raw(escaped(&other.item.title)),
        ]));
    }
}

pub(super) fn inspect(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let body = if area.width >= 24 && area.height >= 5 {
        let block = Block::new()
            .borders(Borders::LEFT)
            .border_style(Style::new().fg(theme.border))
            .padding(Padding::horizontal(1));
        let body = block.inner(area);
        frame.render_widget(block, area);
        body
    } else {
        area
    };
    if body.is_empty() {
        return;
    }
    let Some(row) = (if ui.page == Page::Graph && !ui.inspect {
        super::canvas::target(ui).and_then(|id| related(ui, id))
    } else {
        ui.row()
    }) else {
        frame.render_widget(Span::styled("↑↓ 选择工作", theme.muted()), body);
        return;
    };
    let width = usize::from(body.width);
    let mut lines = Vec::new();
    let graph_preview = ui.page == Page::Graph && !ui.inspect;
    if body.height >= 5 {
        let (heading, key) = if graph_preview {
            ("详情", "F4 打开中心工作")
        } else if ui.inspect {
            ("工作详情", "Esc 返回")
        } else {
            ("工作详情", "F4")
        };
        lines.push(Line::from(vec![
            Span::styled(heading, theme.title()),
            Span::styled(format!("  {}  ", code(row.item.id)), theme.muted()),
            Span::styled(key, theme.accent()),
        ]));
    }
    let tall = body.height >= 16;
    if tall {
        lines.push(if ui.page == Page::Items && ui.inspect {
            Line::styled("M 原始依据与本机回复", theme.muted())
        } else {
            Line::default()
        });
    }
    let title_limit = if tall { 3 } else { 1 };
    lines.extend(
        wrapped_lines(&escaped(&row.item.title), width)
            .take(title_limit)
            .map(|text| Line::styled(text, theme.title())),
    );
    if tall {
        lines.push(Line::default());
    }
    let (mark, label, style) = status(row, theme);
    let carry = if row.yesterday { "  昨日未完" } else { "" };
    lines.push(Line::styled(format!("{mark}  {label}{carry}"), style));
    let timing = schedule(ui, row);
    if !tall && Line::raw(&timing).width() + 6 > width {
        lines.extend(
            wrapped_lines(&timing, width).map(|text| Line::styled(text, theme.secondary())),
        );
    } else {
        lines.extend(
            wrapped_lines(&format!("排期  {timing}"), width)
                .map(|text| Line::styled(text, theme.secondary())),
        );
    }
    if let Some(due) = row.item.due {
        lines.push(if row.overdue {
            Line::styled(format!("逾期  {due}"), theme.warning())
        } else {
            Line::styled(format!("截止  {due}"), theme.secondary())
        });
    }
    if let Some(count) = row.outside_blockers.filter(|&n| n > 0) {
        lines.push(Line::styled(
            format!("范围外受阻  {count} 项前置"),
            theme.warning(),
        ));
    }
    let mut actions = vec![];
    if !graph_preview
        && !row.item.extra_blocks.is_empty()
        && (!calendar::segments::can_schedule(&ui.desk) || !row.item.status.is_active())
    {
        actions.push(Line::styled(", . 切换时段", theme.secondary()));
    }
    if !graph_preview
        && calendar::segments::can_schedule(&ui.desk)
        && row.item.status.is_active()
        && !row.item.inbox
    {
        actions.push(Line::styled(
            if !row.item.extra_blocks.is_empty() {
                ", . 选段  t 移动  n 取消该段"
            } else if row.item.block.is_some() {
                "m 移动  n 取消安排"
            } else {
                "t 安排时间"
            },
            theme.accent(),
        ));
    }
    if !graph_preview && ui.desk.can_write_work() && row.item.status.is_active() && !row.item.inbox
    {
        actions.push(Line::styled(
            if row.ready {
                "e 改名  d 截止  x 完成"
            } else {
                "e 改名  d 截止"
            },
            theme.secondary(),
        ));
    }
    if ui.page != Page::Graph {
        actions.push(Line::styled("F9 关系图", theme.secondary()));
    }
    if !graph_preview && tall && row.item.home == ui.desk.scope && ui.desk.can_write_work() {
        actions.push(Line::styled("A 指派  R 执行/复核  b 运行", theme.accent()));
    }
    if !tall {
        lines.append(&mut actions);
    }
    lines.push(Line::styled(
        format!("归属  {}", owner(ui, row)),
        theme.secondary(),
    ));
    lines.push(Line::styled(
        format!("执行者  {}", executor(ui, row)),
        theme.secondary(),
    ));
    if ui.inspect {
        lines.extend(
            wrapped_lines(&row.item.id.to_string(), width)
                .map(|text| Line::styled(text, theme.muted())),
        );
    }
    if tall {
        lines.push(Line::default());
    }
    let available = usize::from(body.height).saturating_sub(lines.len() + actions.len() + 3);
    let before = row.requires.len().min(
        available
            .div_ceil(2)
            .max(available.saturating_sub(row.dependents.len())),
    );
    relations(&mut lines, ui, "前置工作", &row.requires, before, theme);
    relations(
        &mut lines,
        ui,
        "后续工作",
        &row.dependents,
        available - before,
        theme,
    );
    if tall {
        lines.push(Line::default());
    }
    lines.append(&mut actions);
    frame.render_widget(Paragraph::new(lines), body);
}
