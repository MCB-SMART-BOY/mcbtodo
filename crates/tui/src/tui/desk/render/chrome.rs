//! Desktop landmarks at terminal widths. Keep status, editor and confirmation
//! visible before allocating space to any secondary navigation.
use super::*;
use crate::tui::desk::pointer::Hit;
use crate::tui::desk::{Page, calendar, inbox, items, library};
use crossterm::event::KeyCode::{Char, F};
use ratatui::{
    style::Style,
    widgets::{Block, Borders},
};

pub(super) fn shell(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) -> Rect {
    let area = frame.area();
    let width = if !ui.collapsed && area.width >= 98 && area.height >= 18 {
        if area.width >= 128 { 22 } else { 18 }
    } else {
        0
    };
    let [rail, main] = Layout::horizontal([Length(width), Min(1)]).areas(area);
    if width > 0 {
        sidebar(frame, rail, ui, theme);
    }
    main
}

fn sidebar(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let block = Block::new()
        .style(Style::new().bg(theme.surface))
        .borders(Borders::RIGHT)
        .border_style(Style::new().fg(theme.border));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let plan = ui.lane == PLAN;
    let active = |page| !ui.chat && !plan && ui.page == page;
    let at = |i: usize| Rect::new(inner.x, inner.y + i as u16, inner.width, 1);
    ui.pointer.bind(at(0), Hit::Key(Char('J')));
    for (i, key) in [Char('B'), Char('0'), F(6), F(8), Char('J'), F(9), Char('L')]
        .into_iter()
        .enumerate()
    {
        ui.pointer.bind(at(i + 2), Hit::Key(key));
    }
    let mut rows = vec![Line::styled("  ◩  mcbtodo", theme.title()), Line::default()];
    let link = |key: &str, name: &str, selected: bool| {
        let mark = if selected { "›" } else { " " };
        let label = format!("{mark} {key:<3} {name}");
        let pad = (inner.width as usize).saturating_sub(Line::raw(&label).width());
        Line::styled(
            format!("{label}{}", " ".repeat(pad)),
            if selected {
                theme.selected()
            } else {
                theme.secondary()
            },
        )
    };
    let count = ui
        .inbox
        .count(&ui.desk)
        .map_or_else(String::new, |n| format!(" {n}"));
    rows.push(link("B", &format!("收件箱{count}"), active(Page::Inbox)));
    rows.push(link("0", "今日", active(Page::Today)));
    rows.push(link(
        "F6",
        "日程",
        active(Page::Week) || active(Page::Month),
    ));
    rows.push(link("F8", "工作项", active(Page::Items)));
    rows.push(link("J", "手账", active(Page::Journal)));
    rows.push(link("F9", "关系图", active(Page::Graph)));
    rows.push(link("L", "目录与集合", active(Page::Library)));
    if area.height >= 22 {
        rows.push(Line::default());
        ui.pointer.bind(at(rows.len()), Hit::Key(Char('s')));
        rows.push(Line::styled("  s   工作范围", theme.muted()));
        let limit = usize::from(area.height).saturating_sub(20);
        let start = ui
            .scope_index(ui.desk.scope)
            .saturating_sub(limit / 2)
            .min(ui.desk.scopes.len().saturating_sub(limit));
        for scope in ui.desk.scopes.iter().skip(start).take(limit) {
            ui.pointer.bind(at(rows.len()), Hit::Scope(scope.id));
            let (mark, style) = if scope.id == ui.desk.scope {
                ("●", theme.accent())
            } else {
                ("·", theme.muted())
            };
            let indent = if scope.home.is_some() { "  " } else { "" };
            rows.push(Line::styled(
                format!("  {indent}{mark} {}", escaped(&scope.name)),
                style,
            ));
        }
    }
    rows.resize(usize::from(area.height).saturating_sub(7), Line::default());
    let base = rows.len();
    for (i, hit) in [
        Hit::Plan,
        Hit::Key(Char('c')),
        Hit::Key(Char('T')),
        Hit::Key(Char('H')),
    ]
    .into_iter()
    .enumerate()
    {
        ui.pointer.bind(at(base + i), hit);
    }
    ui.pointer.bind(at(base + 5), Hit::Key(F(2)));
    ui.pointer.link(at(base + 6), 0, 10, Hit::Key(F(2)));
    ui.pointer.link(at(base + 6), 10, 11, Hit::Key(F(3)));
    rows.extend([
        link("p", "计划审阅", !ui.chat && plan),
        link("c", "会话", ui.chat),
        link("T", "任务中心", active(Page::Center)),
        link("H", "操作历史", active(Page::History)),
        Line::styled(
            "─".repeat(inner.width as usize),
            Style::new().fg(theme.border),
        ),
        Line::styled(format!("  {}", escaped(ui.desk.user_name())), theme.title()),
        Line::styled(
            if ui.desk.is_owner() {
                "  F2 库主  F3 设置"
            } else {
                "  F2 成员  F3 设置"
            },
            theme.muted(),
        ),
    ]);
    frame.render_widget(Paragraph::new(rows), inner);
}

pub(super) fn header(frame: &mut Frame<'_>, rect: Rect, ui: &Ui, theme: Theme) {
    let name = if ui.lane == PLAN {
        "计划审阅"
    } else {
        ui.page.label()
    };
    let mut line = Line::from(vec![
        Span::styled(format!(" {name} "), theme.accent()),
        Span::styled(ui.desk.view.date.to_string(), theme.title()),
    ]);
    if ui.windows.1 > 1 {
        ui.pointer.link(
            rect,
            line.width(),
            Line::raw(format!("  窗口 {}/{}", ui.windows.0, ui.windows.1)).width(),
            Hit::Next,
        );
        line.push_span(Span::styled(
            format!("  窗口 {}/{}", ui.windows.0, ui.windows.1),
            theme.accent(),
        ));
    }
    if rect.width >= 40 {
        let path = scope_name(ui, ui.desk.scope, rect.width.saturating_sub(54));
        if !path.is_empty() {
            ui.pointer.link(
                rect,
                line.width(),
                Line::raw(format!("   {path}")).width(),
                Hit::Key(Char('s')),
            );
            line.push_span(Span::styled(format!("   {path}"), theme.secondary()));
        }
    }
    for (tag, hit) in [
        (
            if items::activity::alert(ui) {
                "   ! Y 核对"
            } else {
                "   Y 活动"
            },
            Hit::Key(Char('Y')),
        ),
        ("   Ctrl+K 查找", Hit::Search),
        ("   : 命令", Hit::Key(Char(':'))),
        ("   s 范围", Hit::Key(Char('s'))),
        ("   c 会话", Hit::Key(Char('c'))),
        ("   Ctrl+B 侧栏", Hit::Rail),
        ("   F4 详情", Hit::Key(F(4))),
    ] {
        if line.width() + Line::raw(tag).width() > usize::from(rect.width) {
            break;
        }
        ui.pointer
            .link(rect, line.width(), Line::raw(tag).width(), hit);
        line.push_span(Span::styled(tag, theme.muted()));
    }
    let zone = format!("{}  ", ui.desk.zone);
    if line.width() + zone.len() + 3 <= rect.width as usize {
        line.push_span(Span::styled(
            format!("{zone:>w$}", w = rect.width as usize - line.width()),
            theme.muted(),
        ));
    }
    frame.render_widget(line, rect);
}

fn tabs(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) -> Rect {
    if area.height < 9 || area.width < 35 || ui.inspect {
        return area;
    }
    let [bar, content] = Layout::vertical([Length(1), Min(1)]).areas(area);
    let mut line = Line::default();
    for (page, key, name) in [
        (Page::Today, "0", "今日"),
        (Page::Week, "F6", "周"),
        (Page::Month, "F7", "月"),
        (Page::Items, "F8", "工作项"),
        (Page::Graph, "F9", "关系图"),
    ] {
        let label = if area.width < 53 {
            format!(" {name} ")
        } else {
            format!(" {key} {name} ")
        };
        let code = match page {
            Page::Today => Char('0'),
            Page::Week => F(6),
            Page::Month => F(7),
            Page::Items => F(8),
            _ => F(9),
        };
        ui.pointer
            .link(bar, line.width(), Line::raw(&label).width(), Hit::Key(code));
        line.push_span(Span::styled(
            label,
            if ui.page == page {
                theme.selected()
            } else {
                theme.secondary()
            },
        ));
    }
    if bar.width >= 73 && ui.desk.can_write_work() {
        ui.pointer.link(
            bar,
            line.width(),
            Line::raw("    + 新建工作  a").width(),
            Hit::Key(Char('a')),
        );
        line.push_span(Span::styled("    + 新建工作  a", theme.accent()));
    }
    frame.render_widget(line, bar);
    content
}

pub(super) fn page(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    match ui.page {
        Page::Journal | Page::Library => return library::draw(frame, area, ui, theme),
        Page::Inbox => return inbox::draw(frame, area, ui, theme),
        Page::Center => return items::tasks::draw(frame, area, ui, theme),
        Page::History => return items::history(frame, area, ui, theme),
        _ => {}
    }
    let area = tabs(frame, area, ui, theme);
    if ui.inspect {
        return items::inspect(frame, area, ui, theme);
    }
    let enough = area.width >= if ui.page == Page::Graph { 116 } else { 100 } && area.height >= 9;
    ui.wide.set(enough);
    let width = if enough && !ui.hide_details {
        ui.pointer.width.map_or_else(
            || (area.width / 4).clamp(34, 40),
            |w| w.clamp(28, area.width.saturating_sub(62)),
        )
    } else {
        0
    };
    let [work, details] = Layout::horizontal([Min(1), Length(width)]).areas(area);
    match ui.page {
        Page::Week | Page::Month => schedule(frame, work, ui, theme),
        Page::Graph => items::graph(frame, work, ui, theme),
        Page::Items => items::list(frame, work, ui, theme),
        Page::Today => today(frame, work, ui, theme),
        _ => unreachable!(),
    }
    if !details.is_empty() {
        items::inspect(frame, details, ui, theme);
        ui.pointer.bind(
            Rect::new(details.x, details.y, details.width, 1),
            Hit::Key(F(4)),
        );
        ui.pointer.bind(
            Rect::new(details.x, details.y, 1, details.height),
            Hit::Divider(details.right()),
        );
    }
}

fn schedule(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let visible = if area.height < 8 {
        1
    } else {
        (area.height / 5).clamp(2, 6)
    };
    let [grid, list] = Layout::vertical([Min(1), Length(visible)]).areas(area);
    calendar::draw(frame, grid, ui, theme);
    let start = calendar::list(ui, list);
    if ui.items.is_empty() {
        frame.render_widget(
            Span::styled(
                if ui.desk.can_write_work() {
                    " 当日没有安排 · a 新建工作"
                } else {
                    " 当日没有安排"
                },
                theme.muted(),
            ),
            list,
        );
        return;
    }
    for (line, (i, &index)) in list.rows().zip(ui.items.iter().enumerate().skip(start)) {
        let row = &ui.desk.view.rows[index];
        let due = row.item.due == Some(ui.desk.view.date);
        let when = if i >= ui.day_count {
            "待安排".into()
        } else if calendar::scheduled_today(&ui.desk, row) {
            let mut time = times(row, ui).unwrap_or_default();
            if due {
                time.push_str(" · 截止");
            }
            time
        } else {
            "今日截止".into()
        };
        let symbol = if ui.batch.ids.contains(&row.item.id) {
            "▣"
        } else if !row.item.status.is_active() {
            "✓"
        } else if row.ready {
            "○"
        } else {
            "!"
        };
        let active = i == ui.item_index;
        let cursor = if active { "›" } else { " " };
        let title = escaped(&row.item.title);
        let text = if line.width < 38 {
            format!("{cursor}{symbol} {title}  {when}")
        } else {
            format!("{cursor} {when}  {symbol}{title}")
        };
        let style = if active {
            theme.selected()
        } else if row.overdue {
            theme.warning()
        } else {
            theme.secondary()
        };
        frame.render_widget(Span::styled(text, style), line);
    }
}
