//! The task center follows the current scope's execution records. The history
//! page is the independent undo/redo stack of this particular Desk window.
use super::{
    Block, Borders, Frame, Layout, Length, Line, Min, Padding, Paragraph, Rect, Span, Style, Theme,
    Ui, code, escaped, first_visible, wrapped_lines,
};
use mcbtodo_domain::workspace::{Run, RunStatus};
use ratatui::widgets::{List, ListState};

fn records(
    frame: &mut Frame<'_>,
    area: Rect,
    selected: usize,
    lines: impl Iterator<Item = Line<'static>>,
    theme: Theme,
) {
    let list = List::new(lines)
        .highlight_style(
            theme
                .selected()
                .remove_modifier(ratatui::style::Modifier::DIM),
        )
        .highlight_symbol("› ");
    let mut state = ListState::default().with_selected(Some(selected));
    frame.render_stateful_widget(list, area, &mut state);
}

pub(in crate::tui::desk) fn history(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let entries = ui.desk.history();
    let [bar, body] = Layout::vertical([Length(u16::from(area.height >= 3)), Min(1)]).areas(area);
    frame.render_widget(
        Line::from(vec![
            Span::styled(" 当前窗口 ", theme.title()),
            Span::styled(
                if bar.width < 34 {
                    format!(" {} 条", entries.len())
                } else {
                    format!(" {} 条  ·  仅当前范围", entries.len())
                },
                theme.muted(),
            ),
        ]),
        bar,
    );
    if entries.is_empty() {
        frame.render_widget(Span::styled(" 暂无操作记录", theme.muted()), body);
        return;
    }
    let start = first_visible(ui.history_index, entries.len(), body.height.into());
    let lines = entries
        .iter()
        .skip(start)
        .take(body.height.into())
        .map(|entry| {
            let mut spans = vec![
                Span::styled(format!("#{}  ", entry.seq), theme.muted()),
                if entry.undone {
                    Span::styled("已撤回  ", theme.warning())
                } else {
                    Span::styled("已提交  ", theme.accent())
                },
            ];
            if body.width >= 52 {
                if let Some(id) = entry.plan {
                    spans.push(Span::styled(
                        format!("计划 {}  ", code(id)),
                        theme.secondary(),
                    ));
                } else if let Some(id) = entry.item {
                    spans.push(Span::styled(
                        format!("工作 {}  ", code(id)),
                        theme.secondary(),
                    ));
                }
            }
            spans.push(Span::raw(escaped(&entry.label)));
            Line::from(spans)
        });
    records(
        frame,
        body,
        ui.history_index.saturating_sub(start),
        lines,
        theme,
    );
}

pub(super) fn phase(run: &Run, theme: Theme) -> Span<'static> {
    let (text, style) = match run.status {
        RunStatus::Running => ("执行中", theme.accent()),
        RunStatus::PendingReview => ("待复核", theme.warning()),
        RunStatus::Approved => ("已通过", Style::new().fg(theme.success)),
        RunStatus::Failed => ("执行失败", Style::new().fg(theme.error)),
        RunStatus::Returned => ("已退回", theme.warning()),
        RunStatus::Stopped => ("已停止", theme.muted()),
    };
    Span::styled(text, style)
}

pub(in crate::tui::desk) fn center(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    if ui.inspect {
        return run_detail(frame, area, ui, theme);
    }
    let [bar, body] = Layout::vertical([Length(u16::from(area.height >= 3)), Min(1)]).areas(area);
    frame.render_widget(
        Line::from(vec![
            Span::styled(" 当前范围 ", theme.title()),
            Span::styled(
                if bar.width < 36 {
                    format!(" {} 项", ui.items.len())
                } else {
                    format!(" {} 项  ·  按最近执行排序", ui.items.len())
                },
                theme.muted(),
            ),
        ]),
        bar,
    );
    if ui.items.is_empty() {
        frame.render_widget(Span::styled(" 暂无执行记录", theme.muted()), body);
        return;
    }
    let preview = if body.width >= 96 && body.height >= 9 {
        body.width / 5 * 2
    } else {
        0
    };
    let [list, details] = Layout::horizontal([Min(1), Length(preview)]).areas(body);
    if preview > 0 {
        let block = Block::new()
            .borders(Borders::LEFT)
            .border_style(Style::new().fg(theme.border))
            .padding(Padding::horizontal(1));
        let inner = block.inner(details);
        frame.render_widget(block, details);
        run_detail(frame, inner, ui, theme);
    }
    let start = first_visible(ui.item_index, ui.items.len(), list.height.into());
    let lines = ui
        .items
        .iter()
        .skip(start)
        .take(list.height.into())
        .map(|&index| {
            let row = &ui.desk.view.rows[index];
            let Some(run) = row.item.execution.runs.last() else {
                return Line::raw("暂无执行记录");
            };
            let mut spans = vec![phase(run, theme), Span::raw("  ")];
            if list.width >= 46 {
                let time = run.started.with_timezone(&ui.desk.zone);
                spans.push(Span::styled(
                    format!("{}  ", time.format("%m-%d %R")),
                    theme.muted(),
                ));
            }
            if list.width >= 56 {
                spans.push(Span::styled(
                    format!("{}  ", code(row.item.id)),
                    theme.muted(),
                ));
            }
            spans.push(Span::raw(escaped(&row.item.title)));
            Line::from(spans)
        });
    records(
        frame,
        list,
        ui.item_index.saturating_sub(start),
        lines,
        theme,
    );
}

fn run_detail(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let Some(row) = ui.row() else {
        frame.render_widget(Span::styled(" 暂无执行记录", theme.muted()), area);
        return;
    };
    let runs = &row.item.execution.runs;
    let index = if ui.inspect { ui.run_index } else { 0 };
    let number = runs
        .len()
        .checked_sub(index.saturating_add(1))
        .unwrap_or(runs.len());
    detail(frame, area, ui, theme, row, number);
}

pub(super) fn detail(
    frame: &mut Frame<'_>,
    area: Rect,
    ui: &Ui,
    theme: Theme,
    row: &super::Row,
    number: usize,
) {
    let runs = &row.item.execution.runs;
    let Some(run) = runs.get(number) else {
        frame.render_widget(Span::styled(" 执行记录已变化", theme.warning()), area);
        return;
    };
    let [bar, body, hint] = Layout::vertical([
        Length(u16::from(area.height >= 2)),
        Min(1),
        Length(u16::from(area.height >= 5)),
    ])
    .areas(area);
    frame.render_widget(
        Line::from(vec![
            phase(run, theme),
            Span::styled(format!("  {}/{}  ", number + 1, runs.len()), theme.muted()),
            Span::styled(escaped(&row.item.title), theme.title()),
        ]),
        bar,
    );
    let mut lines = Vec::new();
    let mut section = |content: &str, style: Style| {
        lines.extend(
            wrapped_lines(content, usize::from(body.width.max(1)))
                .map(|text| Line::styled(text, style)),
        );
    };
    // Resolve "Me" against this execution's original assignment, even when
    // today's work item has since been reassigned to somebody else.
    let actor = super::tasks::actor(ui, run);
    section(&format!("执行者  {actor}"), theme.secondary());
    let time = |t: chrono::DateTime<chrono::Utc>| {
        t.with_timezone(&ui.desk.zone)
            .format("%F %T %:z")
            .to_string()
    };
    section(&format!("开始  {}", time(run.started)), theme.secondary());
    if let Some(end) = run.ended {
        section(&format!("结束  {}", time(end)), theme.secondary());
    }
    if run.can_deliver(ui.desk.user_id()) && number + 1 == runs.len() && ui.desk.can_write_work() {
        section("R 共享已核对的成果 · 会话原文仍保留在本机", theme.accent());
    }
    for (label, content) in [("执行结果", &run.result), ("复核意见", &run.feedback)] {
        if content.is_empty() {
            continue;
        }
        section(label, theme.accent());
        for line in content.split('\n') {
            section(&escaped(line), theme.secondary());
        }
    }
    section(&format!("执行编号  {}", run.id), theme.muted());
    section(&format!("工作编号  {}", row.item.id), theme.muted());
    section(
        &format!("归属  {}", super::owner(ui, row)),
        theme.secondary(),
    );
    if let Some(block) = run.planned {
        section(
            &format!("执行时计划  {} 至 {}", time(block.start), time(block.end)),
            theme.secondary(),
        );
    } else {
        section("执行时计划  未安排", theme.muted());
    }
    section(&format!("发起账号  {}", run.started_by), theme.secondary());
    if let Some(user) = run.ended_by {
        section(&format!("结束登记  {user}"), theme.secondary());
    }
    if let Some(user) = run.reviewed_by {
        section(&format!("复核账号  {user}"), theme.secondary());
    }
    let height = usize::from(body.height);
    let start = if ui.inspect {
        ui.run_scroll.min(lines.len().saturating_sub(height))
    } else {
        0
    };
    ui.run_window.set((start, height));
    let location = if ui.inspect {
        format!(
            "第 {}–{} 行  /  共 {} 行",
            start + 1,
            (start + height).min(lines.len()),
            lines.len()
        )
    } else {
        "Enter 查看全部执行记录".into()
    };
    frame.render_widget(
        Paragraph::new(
            lines
                .into_iter()
                .skip(start)
                .take(height)
                .collect::<Vec<_>>(),
        ),
        body,
    );
    frame.render_widget(Span::styled(location, theme.muted()), hint);
}
