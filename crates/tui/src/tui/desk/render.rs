use super::{AgentApproval, Field, Id, PENDING, PLAN, READY, TIMELINE, Theme, Ui};
use crate::tui::{daily::escaped, review::wrapped_lines};
use mcbtodo_domain::{
    planning::{DayPlan, PlanStatus},
    workspace::service::Row,
};
use ratatui::{
    Frame,
    layout::{
        Constraint::{Length, Min, Ratio},
        Layout, Rect,
    },
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

const NAMES: [&str; 3] = ["待处理", "可执行", "时间轴"];
const HELP: &str = "1 待处理 · 2 可执行 · 3 时间轴 · p 共享计划
Tab 切换视图 · ← → 清单和时间轴 · ↑ ↓ 选择 · Home / End 首尾
PgUp / PgDn 前一天、后一天 · g 回到今天 · F4 查看工作
a 添加 · e 改名 · x 完成 · u 撤回本次会话最近操作，整批先复核
t 安排 · m 移动 · n 取消安排 · d 截止日（输入 - 清除）
输入 09:00 10:30 安排在所选日期，也可输入 2026-12-19T09:00 10:30
单项直接保存，同一时段可并行。Enter 查看依赖
z 新起草 · [ ] 切换计划 · 空格 勾选 · e 调整 · v 完整差异
计划内 Enter 复核 · y 确认 · Esc 取消 · u 复核整批撤回
c / Ctrl+L 进入独立会话 · Esc / Ctrl+B 返回 · Ctrl+P 共享计划
会话中 F2 选择输入方式 · /ask 提问 · /ask --focus 分享所选工作
s 选择范围 · 在会话中按 Ctrl+S 切换范围 · PgUp / PgDn 翻阅会话
工具申请 y 仅允许一次 · n 拒绝 · Esc 停止回复 · Ctrl+R 取回未完成的问题
/ 输入命令 · /help 查看命令 · F5 重新连接 · q 退出 · Ctrl+C 强制退出";

fn scope_name(ui: &Ui, id: Id, width: u16) -> String {
    let path = escaped(&ui.desk.scope_path(id));
    if Line::raw(&path).width() <= usize::from(width) {
        return path;
    }
    ui.desk
        .scopes
        .iter()
        .find(|scope| scope.id == id)
        .map_or(path, |scope| escaped(&scope.name))
}

pub(super) fn draw(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    if let Some(id) = ui.picker {
        return pick_scope(frame, ui, id, theme);
    }
    if ui.chat {
        chat(frame, ui, theme);
    } else {
        workbench(frame, ui, theme);
    }
    if let Some(request) = &ui.approval {
        approval(frame, ui, request, theme);
    } else if let Some((choices, current)) = &ui.agents {
        let area = frame.area();
        let height = u16::try_from(choices.len())
            .unwrap_or(u16::MAX)
            .saturating_add(4);
        let popup = area.centered(Length(area.width.min(52)), Length(area.height.min(height)));
        frame.render_widget(Clear, popup);
        let body = pane(frame, popup, " 选择输入方式 ", true, theme);
        let [list, hint] = Layout::vertical([Min(1), Length(1)]).areas(body);
        let start = (current + 1).saturating_sub(usize::from(list.height));
        for (row, (index, name)) in list.rows().zip(choices.iter().enumerate().skip(start)) {
            let active = name == ui.desk.agent_name();
            let label = if name == "local" {
                "仅本地输入"
            } else {
                name
            };
            let (marker, style) = if *current == index {
                ("›", theme.selected())
            } else {
                (" ", theme.title())
            };
            let status = if active { " · 当前" } else { "" };
            frame.render_widget(
                Span::styled(format!("{marker} {label}{status}"), style),
                row,
            );
        }
        let keys = if hint.width < 30 {
            "Enter 选 · Esc 返回"
        } else {
            "↑↓ 选择 · Enter 切换 · Esc 返回"
        };
        frame.render_widget(Span::styled(keys, theme.secondary()), hint);
    }
}

fn workbench(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let area = frame.area();
    let prompt = ui.composer.is_some();
    let feedback = ui.feedback.is_some() && !ui.desk.confirm && !ui.help && !ui.detail;
    let [head, body, input, hint] = Layout::vertical([
        Length(1),
        Min(1),
        Length(if area.height >= 15 && prompt {
            3
        } else if prompt || feedback && area.height >= 5 {
            1
        } else {
            0
        }),
        Length(1),
    ])
    .areas(area);
    let view = &ui.desk.view;
    let mut title = vec![
        Span::styled(
            if area.width < 40 {
                " 日期 "
            } else {
                " 今日工作台   "
            },
            theme.accent(),
        ),
        Span::styled(view.date.to_string(), theme.title()),
    ];
    if area.width >= 40 {
        title.push(Span::styled(
            format!(
                "   {}   ",
                scope_name(ui, ui.desk.scope, area.width.saturating_sub(50))
            ),
            theme.secondary(),
        ));
        title.push(Span::styled("c 会话   s 范围", theme.muted()));
    }
    if area.width >= 82 {
        title.push(Span::styled(
            format!("    {}    PgUp/PgDn 切日   g 今天", ui.desk.zone),
            theme.muted(),
        ));
    }
    frame.render_widget(Line::from(title), head);

    if ui.help {
        ui.viewport.draw(frame, body, " 工作台快捷键 ", HELP, theme);
    } else if (ui.desk.confirm || ui.detail)
        && let Some(p) = &ui.desk.plan
    {
        let undo = ui.desk.confirm && p.status == PlanStatus::Applied;
        let label = if ui.detail {
            "已选"
        } else if undo {
            "撤回"
        } else {
            "提交"
        };
        let mut rows = vec![format!(
            "{label} {} 项 · {} · {}",
            p.summary().selected,
            escaped(&p.source),
            p.id
        )];
        for warning in &p.issues {
            rows.push(format!("! {}", escaped(warning)));
        }
        for edge in mcbtodo_client::creation_graph(p) {
            rows.push(format!("本批前置  {edge}"));
        }
        for (i, r) in p
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| ui.detail || r.selected)
        {
            let (from, to) = if undo {
                (&r.after, &r.before)
            } else {
                (&r.before, &r.after)
            };
            rows.push(format!(
                "\n{}. {}{} · {}\n  − {}\n  + {}",
                i + 1,
                if r.selected { "" } else { "[跳过] " },
                escaped(&r.title),
                r.id,
                escaped(from),
                escaped(to)
            ));
        }
        for notice in &p.conflicts {
            rows.push(format!("同时段  {}", escaped(notice)));
        }
        ui.viewport.draw(
            frame,
            body,
            if ui.detail {
                " 完整计划 · ↑↓ 滚动 "
            } else {
                " 复核选中项 · ↑↓ 滚动 "
            },
            &rows.join("\n"),
            theme,
        );
    } else if ui.lane == PLAN {
        plan(frame, body, ui, theme);
    } else if ui.inspect {
        inspect(frame, body, ui, theme);
    } else {
        let [tabs, work] =
            Layout::vertical([Length(u16::from(body.height >= 5)), Min(1)]).areas(body);
        let mut items = Vec::new();
        for (lane, name) in NAMES.iter().enumerate() {
            let text = if tabs.width < 45 {
                format!(" {}{name}", lane + 1)
            } else {
                format!(" {} {name} {}  ", lane + 1, ui.len(lane))
            };
            items.push(Span::styled(
                text,
                if lane == ui.lane {
                    theme.selected()
                } else {
                    theme.muted()
                },
            ));
        }
        let state = ui
            .desk
            .plan
            .as_ref()
            .map_or("计划", |p| plan_status(p.status));
        items.push(Span::styled(format!(" p {state}"), theme.secondary()));
        frame.render_widget(Line::from(items), tabs);
        if work.width >= 68 && work.height >= 5 {
            let [columns, details] =
                Layout::horizontal([Min(1), Length(if work.width >= 105 { 32 } else { 0 })])
                    .areas(work);
            let [list, times] = Layout::horizontal([Ratio(1, 2); 2]).areas(columns);
            board(frame, list, ui, ui.filter, theme);
            board(frame, times, ui, TIMELINE, theme);
            if !details.is_empty() {
                inspect(frame, details, ui, theme);
            }
        } else {
            board(frame, work, ui, ui.lane, theme);
        }
    }
    footer(frame, input, hint, ui, theme);
}

fn approval(frame: &mut Frame<'_>, ui: &Ui, request: &AgentApproval, theme: Theme) {
    const CHOICES: &str = "y 允许一次    n 拒绝    Esc 停止";
    let area = frame.area();
    let title = format!("{}  ·  {}", ui.desk.agent_name(), escaped(&request.name));
    let detail = request
        .detail
        .split('\n')
        .map(escaped)
        .collect::<Vec<_>>()
        .join("\n");
    let width = area.width.min(96);
    let inner = usize::from(width.saturating_sub(2));
    let rows = wrapped_lines(&detail, inner.max(1)).collect::<Vec<_>>();
    // Never offer approval on the basis of a clipped command or tool name.
    let complete = Line::raw(&title).width().max(Line::raw(CHOICES).width()) <= inner
        && rows.len() + 6 <= usize::from(area.height);
    ui.visible.set(Some((request.id, complete)));
    if !complete {
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled("工具请求未完整显示", theme.warning()),
                Line::raw("请放大终端后核对"),
                Line::styled("n 拒绝 · Esc 停止", theme.accent()),
            ]),
            area,
        );
        return;
    }
    let popup = area.centered(Length(width), Length(rows.len() as u16 + 6));
    frame.render_widget(Clear, popup);
    let body = pane(frame, popup, " 允许这次工具调用？ ", true, theme);
    let mut lines = vec![Line::styled(title, theme.title()), Line::default()];
    lines.extend(rows.into_iter().map(Line::raw));
    lines.push(Line::default());
    lines.push(Line::styled(CHOICES, theme.accent()));
    frame.render_widget(Paragraph::new(lines), body);
}

fn pane(frame: &mut Frame<'_>, area: Rect, title: &str, active: bool, theme: Theme) -> Rect {
    if area.height < 3 {
        let [header, body] = Layout::vertical([Length(1), Min(1)]).areas(area);
        if area.height > 1 {
            frame.render_widget(Span::styled(title, theme.accent()), header);
            return body;
        }
        return area;
    }
    let block = if active {
        theme.focused_panel(title)
    } else {
        theme.panel(title)
    };
    let inner = block.inner(area);
    frame.render_widget(block, area);
    inner
}

fn times(row: &Row, ui: &Ui) -> Option<String> {
    let block = row
        .item
        .blocks_on(ui.desk.view.date, ui.desk.zone)
        .min_by_key(|b| b.start)
        .or(row.item.block)?;
    let local = |t: chrono::DateTime<chrono::Utc>| t.with_timezone(&ui.desk.zone);
    let (start, end) = (local(block.start), local(block.end));
    let fmt = |same| if same { "%R" } else { "%m-%d %R" };
    let count = if row.item.extra_blocks.is_empty() {
        String::new()
    } else {
        format!(" · 共{}段", 1 + row.item.extra_blocks.len())
    };
    Some(format!(
        "{}–{}{count}",
        start.format(fmt(start.date_naive() == ui.desk.view.date)),
        end.format(fmt(end.date_naive() == start.date_naive()))
    ))
}

fn flags(row: &Row, show_time: bool, ui: &Ui) -> String {
    let mut parts = vec![];
    if row.yesterday {
        parts.push("昨日未完".into());
    }
    if !row.ready {
        parts.push("受阻".into());
    }
    if let Some(due) = row.item.due {
        parts.push(format!(
            "{} {}",
            if row.overdue { "逾期" } else { "截止" },
            due.format("%m-%d")
        ));
    }
    if show_time {
        parts.push(times(row, ui).unwrap_or_else(|| "未排期".into()));
    }
    parts.join(" · ")
}

fn inspect(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let rect = pane(
        frame,
        area,
        if ui.inspect {
            " 工作详情 · Esc 返回 "
        } else {
            " 工作详情 · F4 "
        },
        ui.inspect,
        theme,
    );
    let Some(row) = ui.row() else {
        frame.render_widget(Span::styled("  ↑↓ 选择工作", theme.muted()), rect);
        return;
    };
    let mut lines: Vec<_> =
        wrapped_lines(&escaped(&row.item.title), usize::from(rect.width.max(1)))
            .map(|l| Line::styled(l, theme.title()))
            .collect();
    lines.push(Line::default());
    lines.push(if row.ready {
        Line::styled("可执行", theme.accent())
    } else {
        Line::styled("受阻 · Enter 查看依赖", theme.warning())
    });
    if row.yesterday {
        lines.push(Line::styled("昨日未完", theme.warning()));
    }
    lines.push(Line::styled(
        times(row, ui).map_or_else(|| "未排期".into(), |t| format!("安排  {t}")),
        theme.secondary(),
    ));
    if let Some(date) = row.item.due {
        lines.push(Line::styled(
            format!("{}  {date}", if row.overdue { "逾期" } else { "截止" }),
            if row.overdue {
                theme.warning()
            } else {
                theme.secondary()
            },
        ));
    }
    if ui.desk.can_write_work() {
        lines.push(Line::default());
        lines.push(Line::styled(
            if !row.item.extra_blocks.is_empty() {
                "m 移动首段   其他时段用 move --from"
            } else if row.item.block.is_some() {
                "m 移动   n 取消安排"
            } else {
                "t 安排时间"
            },
            theme.accent(),
        ));
        lines.push(Line::styled("e 改名   d 截止日", theme.muted()));
        if row.ready {
            lines.push(Line::styled("x 完成", theme.muted()));
        }
    }
    if row.ready {
        lines.push(Line::styled("Enter 查看依赖", theme.muted()));
    }
    frame.render_widget(Paragraph::new(lines), rect);
}

fn board(frame: &mut Frame<'_>, area: Rect, ui: &Ui, lane: usize, theme: Theme) {
    let active = ui.lane == lane;
    let count = ui.len(lane);
    let rect = pane(frame, area, &format!(" {} ", NAMES[lane]), active, theme);
    if count == 0 {
        let tip = match lane {
            PENDING if !ui.desk.can_write_work() => " 暂无待处理工作",
            PENDING if ui.desk.view.cursor.seq == 0 => " 按 a 添加第一项工作",
            PENDING if ui.len(READY) > 0 => " 按 2 查看可执行工作",
            PENDING => " 已处理完 · a 添加工作",
            READY => " 暂无可执行工作",
            _ => " 当天没有安排",
        };
        frame.render_widget(Span::styled(tip, theme.muted()), rect);
        return;
    }
    let expanded = rect.height >= 4;
    let height = usize::from(rect.height) / if expanded { 2 } else { 1 };
    let start = ui.selected[lane]
        .saturating_sub(height / 2)
        .min(count.saturating_sub(height));
    let mut lines = vec![];
    for &index in ui.groups[lane].iter().skip(start).take(height) {
        let row = &ui.desk.view.rows[index];
        let focused = Some(row.item.id) == ui.focus();
        let (marker, style) = match (active, focused) {
            (true, true) => ("› ", theme.selected()),
            (_, true) => ("↔ ", theme.accent()),
            _ if row.overdue => ("! ", theme.warning()),
            _ => ("  ", Default::default()),
        };
        let title = escaped(&row.item.title);
        let note = flags(row, lane != TIMELINE, ui);
        let (primary, secondary) = if lane == TIMELINE {
            let time = times(row, ui).unwrap_or_default();
            (
                time,
                if note.is_empty() {
                    title
                } else {
                    format!("{title} · {note}")
                },
            )
        } else {
            (title, note)
        };
        let label = if expanded {
            format!("{marker}{primary}")
        } else {
            format!("{marker}{primary}  {secondary}")
        };
        lines.push(Line::styled(label, style));
        if expanded {
            lines.push(Line::styled(
                format!("  {secondary}"),
                if row.overdue || row.yesterday || !row.ready {
                    theme.warning()
                } else if lane == TIMELINE {
                    theme.title()
                } else {
                    theme.muted()
                },
            ));
        }
    }
    frame.render_widget(Paragraph::new(lines), rect);
}

fn plan_status(status: PlanStatus) -> &'static str {
    match status {
        PlanStatus::Draft => "草稿",
        PlanStatus::Applied => "已提交",
        PlanStatus::Undone => "已撤回",
    }
}

fn plan(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let Some(plan) = &ui.desk.plan else {
        let rect = pane(frame, area, " 共享计划 ", ui.lane == PLAN, theme);
        frame.render_widget(
            Paragraph::new(
                "  按 z 起草多项变更，在会话内用 /time、/due 添加。\n  按 [ ] 查看已有计划",
            )
            .style(theme.muted()),
            rect,
        );
        return;
    };
    let state = plan_status(plan.status);
    let warning = plan.issues.len();
    let title = format!(
        " 共享计划 · {state} {}/{}{} · {} ",
        plan.summary().selected,
        plan.rows.len(),
        if warning == 0 {
            String::new()
        } else {
            format!(" !{warning}")
        },
        escaped(&plan.source)
    );
    let rect = pane(frame, area, &title, ui.lane == PLAN, theme);
    let mut lines = vec![];
    let mut anchor = 0;
    for (i, row) in plan.rows.iter().enumerate() {
        let active = i == ui.selected[PLAN] && ui.lane == PLAN;
        if active {
            anchor = lines.len();
        }
        let marker = if row.selected { "[x]" } else { "[ ]" };
        let style = if active {
            theme.selected()
        } else if row.selected {
            theme.title()
        } else {
            theme.muted()
        };
        lines.push(Line::styled(
            format!(
                "{}{marker} {}  {}",
                if active { "›" } else { " " },
                i + 1,
                escaped(&row.title)
            ),
            style,
        ));
        lines.push(Line::styled(
            format!("     {} → {}", escaped(&row.before), escaped(&row.after)),
            if row.selected {
                theme.secondary()
            } else {
                theme.muted()
            },
        ));
    }
    for text in &plan.issues {
        lines.push(Line::styled(
            format!(" ! {}", escaped(text)),
            theme.warning(),
        ));
    }
    for notice in &plan.conflicts {
        lines.push(Line::styled(
            format!(" 同时段  {}", escaped(notice)),
            theme.secondary(),
        ));
    }
    let start = anchor
        .saturating_sub((rect.height as usize / 2).saturating_sub(1))
        .min(lines.len().saturating_sub(rect.height as usize));
    frame.render_widget(Paragraph::new(lines).scroll((start as u16, 0)), rect);
}

fn pick_scope(frame: &mut Frame<'_>, ui: &Ui, id: Id, theme: Theme) {
    let [head, area, hint] = Layout::vertical([Length(1), Min(1), Length(1)]).areas(frame.area());
    frame.render_widget(
        Span::styled(
            if head.width < 34 {
                " 选择范围 "
            } else {
                " 选择范围 · 每个范围有独立会话 "
            },
            theme.accent(),
        ),
        head,
    );
    let height = area.height as usize;
    let scopes = &ui.desk.scopes;
    let start = ui
        .scope_index(id)
        .saturating_sub(height / 2)
        .min(scopes.len().saturating_sub(height));
    let mut lines = vec![];
    for (i, scope) in scopes.iter().enumerate().skip(start).take(height) {
        let active = scope.id == id;
        let marker = if active { "›" } else { " " };
        let current = if scope.id == ui.desk.scope {
            " · 当前"
        } else {
            ""
        };
        let draft = if ui.drafts.keys().any(|(id, _)| *id == scope.id)
            || (scope.id == ui.desk.scope
                && ui.composer.as_ref().is_some_and(|i| !i.text.is_empty()))
        {
            " · 未发送"
        } else {
            ""
        };
        let path = scope_name(ui, scope.id, area.width.saturating_sub(18));
        lines.push(Line::from(vec![
            Span::styled(
                format!("{marker} {}  {path}{current}{draft}", i + 1),
                if active {
                    theme.selected()
                } else {
                    theme.title()
                },
            ),
            if area.width >= 64
                && scopes
                    .iter()
                    .any(|other| other.id != scope.id && other.name == scope.name)
            {
                Span::styled(format!("   {}", scope.id), theme.muted())
            } else {
                Span::default()
            },
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
    let hint_text = if let Some(error) = &ui.error {
        escaped(error)
    } else if ui.busy {
        "正在切换…".into()
    } else if hint.width < 39 {
        "Enter 打开 · Esc 返回".into()
    } else {
        "↑↓ 选择 · Enter 打开会话 · Esc 返回".into()
    };
    frame.render_widget(Span::styled(hint_text, theme.secondary()), hint);
}

fn chat(frame: &mut Frame<'_>, ui: &Ui, theme: Theme) {
    let area = frame.area();
    let large = area.height >= 11;
    let [nav, context, rect, input, hint] = Layout::vertical([
        Length(1),
        Length(if large { 2 } else { 0 }),
        Min(1),
        Length(if large { 3 } else { 1 }),
        Length(1),
    ])
    .areas(area);
    let mut header = Line::from(vec![
        Span::styled(" 会话 ", theme.selected()),
        Span::styled(
            format!(
                " {}",
                scope_name(ui, ui.desk.scope, area.width.saturating_sub(25))
            ),
            theme.title(),
        ),
        Span::styled(
            if area.width < 51 {
                format!("  F2 · {}", ui.desk.agent_name())
            } else if ui.desk.agent_name() == "local" {
                format!(
                    "  {} · 未连接模型 · F2 选择 Agent",
                    escaped(ui.desk.user_name())
                )
            } else {
                format!(
                    "  {} · /ask → {} · F2 切换",
                    escaped(ui.desk.user_name()),
                    ui.desk.agent_name()
                )
            },
            theme.accent(),
        ),
    ]);
    for key in ["   Ctrl+B 工作台", "   Ctrl+P 共享计划", "   Ctrl+S 范围"] {
        if header.width() + Line::raw(key).width() > usize::from(nav.width) {
            break;
        }
        header.push_span(Span::styled(key, theme.secondary()));
    }
    frame.render_widget(header, nav);
    if large {
        let target = ui
            .composer
            .as_ref()
            .and_then(|input| input.target.as_deref())
            .unwrap_or("未选中工作");
        let plans = ui.desk.plan.as_ref().map_or_else(
            || "无计划".to_owned(),
            |p| {
                format!(
                    "{} · {} · 已选 {}/{}",
                    escaped(&p.source),
                    plan_status(p.status),
                    p.summary().selected,
                    p.rows.len()
                )
            },
        );
        let thread = ui
            .desk
            .conversations()
            .first()
            .map(|c| escaped(&c.title))
            .unwrap_or_default();
        frame.render_widget(
            Paragraph::new(format!(
                " {}   {}   #{}   ·   {plans}\n 当前工作 · {target}    对话 · {thread}",
                ui.desk.view.date, ui.desk.zone, ui.desk.view.cursor.seq
            ))
            .style(theme.muted()),
            context,
        );
    }
    ui.transcript.draw(frame, rect, ui, theme);
    footer(frame, input, hint, ui, theme);
}

// Typing and scrolling reuse the wrapped transcript. The workbench handoff
// increments version on every new response, including a switch of scope.
#[derive(Default)]
pub(super) struct Transcript {
    cache: std::cell::RefCell<TranscriptLines>,
}

#[derive(Default)]
struct TranscriptLines {
    key: Option<(u64, u16)>,
    max: usize,
    lines: Vec<Line<'static>>,
}

impl Transcript {
    pub(super) fn max_scroll(&self) -> usize {
        self.cache.borrow().max
    }
    fn draw(&self, frame: &mut Frame<'_>, rect: Rect, ui: &Ui, theme: Theme) {
        let mut cache = self.cache.borrow_mut();
        let key = (ui.version, rect.width);
        if cache.key != Some(key) {
            cache.lines = history(ui, rect.width, theme);
            cache.key = Some(key);
        }
        cache.max = cache.lines.len().saturating_sub(rect.height as usize);
        let start = cache.max.saturating_sub(ui.chat_scroll);
        for (row, line) in rect.rows().zip(&cache.lines[start..]) {
            frame.render_widget(line, row);
        }
    }
}

fn history(ui: &Ui, width: u16, theme: Theme) -> Vec<Line<'static>> {
    let mut lines = vec![];
    if let Some(warning) = ui.desk.conversation_warning() {
        lines.push(Line::styled(format!("  {warning}"), theme.warning()));
    }
    if ui.desk.messages.is_empty() && ui.progress.is_none() {
        if width < 48 {
            return vec![
                Line::styled("  输入「下一步」", theme.title()),
                Line::styled("  /help 查看命令", theme.muted()),
            ];
        }
        lines.push(Line::default());
        lines.extend([
            Line::styled("  今天打算从哪件事开始？", theme.title()),
            Line::styled(
                "  输入「今天」查看所选日的安排和截止，「下一步」查看可执行工作。",
                theme.secondary(),
            ),
            Line::styled(
                "  对话保存在本机。/sessions 列表，/switch 序号 切换，/agent 查看输入方式。",
                theme.muted(),
            ),
        ]);
    }
    for msg in ui.desk.messages.iter().chain(&ui.progress) {
        let (name, style) = if msg.user {
            ("我", theme.accent())
        } else if let Some(actor) = &msg.actor {
            (actor.as_str(), theme.title())
        } else {
            ("工作台", theme.title())
        };
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::styled(format!("  {}", escaped(name)), style));
        for tool in &msg.tools {
            let (state, ink) = match tool.status.as_str() {
                "pending" => ("待批准", theme.warning()),
                "running" => ("运行中", theme.accent()),
                "completed" => ("已完成", theme.secondary()),
                "denied" => ("已拒绝", theme.warning()),
                "cancelled" => ("已取消", theme.muted()),
                "failed" => ("失败", theme.warning()),
                _ => ("未知", theme.muted()),
            };
            let summary = format!(
                "{state} · {}  {}",
                escaped(&tool.name),
                escaped(&tool.detail)
            );
            for text in wrapped_lines(&summary, width.saturating_sub(6).max(1) as usize) {
                lines.push(Line::styled(format!("  ⋮ {text}"), ink));
            }
        }
        let body = msg
            .actor
            .as_ref()
            .and_then(|actor| msg.text.strip_prefix(&format!("{actor} · ")))
            .unwrap_or(&msg.text);
        for line in body.lines() {
            for text in wrapped_lines(&escaped(line), width.saturating_sub(6).max(1) as usize) {
                lines.push(Line::from(vec![
                    Span::styled("  │ ", style),
                    Span::raw(text),
                ]));
            }
        }
    }
    lines
}

fn undo(plan: Option<&DayPlan>) -> bool {
    plan.is_some_and(|p| p.status == PlanStatus::Applied)
}

fn footer(frame: &mut Frame<'_>, input: Rect, hint: Rect, ui: &Ui, theme: Theme) {
    let share = ui
        .composer
        .as_ref()
        .filter(|editor| editor.field.is_none() && super::Desk::shares_focus(&editor.text));
    let asking = ui.busy
        && ui
            .composer
            .as_ref()
            .is_some_and(|c| c.field.is_none() && c.text.split_whitespace().next() == Some("/ask"));
    let status = if asking {
        "正在回复 · Esc 停止"
    } else if ui.busy {
        "正在处理…"
    } else if ui.help || ui.detail {
        "Esc 返回 · ↑↓ 滚动"
    } else if ui.desk.confirm && undo(ui.desk.plan.as_ref()) {
        "y 确认整批撤回 · Esc 取消"
    } else if ui.desk.confirm {
        "y 确认提交 · Esc 取消"
    } else if let Some(input) = &ui.composer {
        let command = input.text.split_whitespace().next();
        match input.field {
            Some(Field::Time) => "HH:MM HH:MM · Enter 安排 · 可并行安排 · Esc 取消",
            Some(Field::Due) => "YYYY-MM-DD · - 清除 · Enter 保存 · Esc 取消",
            Some(Field::Rename) => "Enter 改名 · Esc 取消",
            Some(Field::Add) => "Enter 添加 · Esc 取消",
            Some(Field::Plan(_)) => "Enter 保存共享草稿 · Esc 返回",
            None => match command {
                Some("/add" | "/done" | "/quick" | "/undo") if !ui.desk.can_write_work() => {
                    "缺少 write 权限 · /whoami 查看权限"
                }
                Some("/set" | "/toggle") => "Enter 保存共享草稿 · Esc 返回",
                Some("/time" | "/due" | "/edit" | "/clear" | "/unschedule")
                    if ui.desk.drafting() || !ui.desk.can_write_work() =>
                {
                    "Enter 保存共享草稿 · Esc 返回"
                }
                Some(
                    "/time" | "/due" | "/edit" | "/clear" | "/unschedule" | "/add" | "/done"
                    | "/quick" | "/undo",
                ) => "Enter 立即写入 · 可并行安排 · Esc 返回",
                None if ui.chat && ui.desk.retry_prompt().is_some() => {
                    "Ctrl+R 取回问题 · F2 选择 Agent"
                }
                Some("/ask") if ui.chat && ui.desk.agent_name() == "local" => {
                    "F2 选择 Agent 后再发送"
                }
                _ if ui.chat && hint.width < 45 => "F2 选 Agent · Esc 返回",
                _ if ui.chat && ui.desk.drafting() => {
                    "起草中 · /review 复核 · /cancel 停止起草 · Esc 工作台"
                }
                _ if ui.chat => {
                    "Enter 发送 · Ctrl+N 新对话 · /sessions 列表 · Ctrl+S 范围 · Esc 工作台"
                }
                _ => "Enter 发送 · Esc 取消 · Ctrl+U 清空",
            },
        }
    } else if ui.lane == PLAN && hint.width < 45 {
        "v 详情 · Enter 复核 · ?"
    } else if ui.lane == PLAN {
        match ui.desk.plan.as_ref().map(|p| p.status) {
            Some(PlanStatus::Applied) => "u 复核撤回 · v 完整差异 · [ ] 切换 · z 新起草 · Esc 返回",
            Some(PlanStatus::Draft) => {
                "空格 勾选 · e 调整 · v 详情 · Enter 复核 · [ ] 切换 · z 新起草 · Esc 返回"
            }
            _ => "[ ] 切换 · z 新起草 · Esc 返回",
        }
    } else if !ui.desk.can_write_work() {
        "无 write 权限 · Enter 查看依赖 · c 会话 · p 计划 · ? 帮助 · q 退出"
    } else if hint.width < 38 {
        if ui.desk.can_undo() {
            "a加 t排 x完 u撤 ?"
        } else {
            "a加 t排 x完 ?帮助"
        }
    } else if hint.width < 72 {
        if ui.desk.can_undo() {
            "a 添加 e 改名 t 排期 x 完成 u 撤回 ?"
        } else {
            "a 添加 e 改名 t 排期 x 完成 ? 帮助"
        }
    } else if ui.desk.can_undo() {
        "a 添加  e 改名  t 排期  m 移动  n 取消安排  x 完成  u 撤回  ? 帮助  q 退出"
    } else {
        "a 添加   e 改名   t 排期   d 截止   x 完成   F4 详情   ? 帮助   q 退出"
    };
    if let Some(error) = ui.offline.as_ref().or(ui.error.as_ref()) {
        let prefix = if ui.offline.is_some() {
            "离线 · F5 重连 · "
        } else {
            "! "
        };
        frame.render_widget(
            Span::styled(format!("{prefix}{}", escaped(error)), theme.warning()),
            hint,
        );
    } else if let Some(pending) = ui.desk.pending_write() {
        frame.render_widget(
            Span::styled(
                format!("核对中 · {} · /write-status 查看", pending.id()),
                theme.warning(),
            ),
            hint,
        );
    } else if ui.desk.write_needs_refresh() {
        frame.render_widget(Span::styled("已保存 · 视图待更新", theme.warning()), hint);
    } else if let Some(editor) = share.filter(|_| !ui.busy && ui.desk.agent_name() != "local") {
        frame.render_widget(
            Span::styled(
                format!(
                    "分享给 {} · {} · 日期与安排，可生成共享草稿",
                    ui.desk.agent_name(),
                    editor.target.as_deref().unwrap_or("未选中工作")
                ),
                theme.warning(),
            ),
            hint,
        );
    } else {
        frame.render_widget(
            Span::styled(
                status,
                if ui.desk.confirm {
                    theme.warning()
                } else {
                    theme.muted()
                },
            ),
            hint,
        );
    }
    if let Some(editor) = &ui.composer {
        let area = if input.height >= 3 {
            let target = editor.target.as_deref().unwrap_or("未选中工作");
            let title = match editor.field {
                Some(Field::Add) => " 新工作 ".into(),
                Some(Field::Plan(_)) => " 编辑 ".into(),
                Some(Field::Rename) => format!(" 改名 · {target} "),
                Some(Field::Due) => format!(" 截止日期 · {target} "),
                Some(Field::Time) => format!(" 安排时间 · {} · {target} ", editor.date),
                None => match editor.text.split_whitespace().next() {
                    Some("/ask") if share.is_some() => " 分享所选工作和日期 ".into(),
                    Some("/ask") => format!(" 仅发送这条问题 · {} ", ui.desk.agent_name()),
                    Some("/done" | "/due" | "/edit" | "/time" | "/clear" | "/why") => {
                        match (&editor.target, editor.focus) {
                            (Some(target), Some(id)) => format!(" {target} · {id} "),
                            _ => " 请先选择工作 ".into(),
                        }
                    }
                    _ if ui.chat => " 输入消息或 / 命令 ".into(),
                    _ => " 编辑 ".into(),
                },
            };
            pane(frame, input, &title, true, theme)
        } else {
            input
        };
        let label = match editor.field {
            Some(Field::Plan(row)) => format!("/set {} ", row + 1),
            _ => String::new(),
        };
        let prefix = (label.len() + Line::raw(&editor.text[..editor.cursor]).width())
            .min(u16::MAX as usize) as u16;
        let start = prefix.saturating_sub(area.width.saturating_sub(1));
        if ui.chat && editor.text.is_empty() {
            frame.render_widget(
                Span::styled(
                    if area.width < 34 {
                        "  输入消息或 / 命令"
                    } else {
                        "  试试「下一步」、/why 或 /help"
                    },
                    theme.muted(),
                ),
                area,
            );
        } else {
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::raw(label),
                    Span::raw(editor.text.as_str()),
                ]))
                .style(if editor.replace {
                    theme.selected()
                } else {
                    Default::default()
                })
                .scroll((0, start)),
                area,
            );
        }
        if !area.is_empty() {
            frame.set_cursor_position((area.x + prefix - start, area.y));
        }
    } else if let Some(text) = &ui.feedback {
        frame.render_widget(Span::styled(escaped(text), theme.accent()), input);
    }
}
