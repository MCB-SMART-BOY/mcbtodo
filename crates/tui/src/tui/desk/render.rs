use super::{Id, PLAN, Theme, Ui};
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
    widgets::Paragraph,
};

const NAMES: [&str; 3] = ["待处理", "可执行", "时间轴"];
const HELP: &str = "Tab / ← → 切换分栏   ↑ ↓ 选择   Home / End 首尾\n\
a 添加   Enter 查看依赖   x 输入 /done，发送后直接完成当前工作\n\
t 安排或移动   d 截止   e 改名   /clear 清除截止日\n\
p 看计划   [ ] 切换计划   z 新起草   空格 勾选   e 调整\n\
v 查看完整差异   Enter 复核   y 确认   Esc 取消   u 复核撤回\n\
c / Ctrl+L 进入独立会话   Esc / Ctrl+B 返回   Ctrl+P 共享计划\n\
s 选择范围 · 在会话中按 Ctrl+S 切换范围   /scopes 列出范围\n\
PgUp / PgDown 翻阅会话   / 输入命令   /help 命令帮助\n\
r 重读   q 退出   Ctrl+C 强制退出\n\n\
时间示例   /time 2026-12-19T09:00 10:30\n\
调整第 2 行   /set 2 2026-12-19T09:30 11:00\n\
切换日期   /day 2026-12-20 或 /day today";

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
        return chat(frame, ui, theme);
    }
    let area = frame.area();
    let prompt = ui.composer.is_some();
    let feedback = ui.feedback.is_some() && !ui.desk.confirm && !ui.help && !ui.detail;
    let [head, body, input, hint] = Layout::vertical([
        Length(1),
        Min(1),
        Length(if area.height >= 15 && prompt {
            3
        } else if prompt || feedback && area.height >= 8 {
            1
        } else {
            0
        }),
        Length(1),
    ])
    .areas(area);
    let view = &ui.desk.view;
    let title = if area.width >= 51 {
        " mcb  今日工作台    c 会话   s 范围   "
    } else {
        "今日工作台 "
    };
    frame.render_widget(
        Line::from(vec![
            Span::styled(title, theme.accent()),
            Span::styled(
                scope_name(
                    ui,
                    ui.desk.scope,
                    area.width
                        .saturating_sub(if area.width >= 51 { 44 } else { 14 }),
                ),
                theme.title(),
            ),
            Span::styled(
                format!(
                    "   {}  {}   ·   #{}   ·   {} 份计划",
                    view.date,
                    ui.desk.zone,
                    view.cursor.seq,
                    ui.desk.plans.len()
                ),
                theme.muted(),
            ),
        ]),
        head,
    );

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
        for warning in p.issues.iter().chain(&p.conflicts) {
            rows.push(format!("! {}", escaped(warning)));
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
    } else {
        let wide = body.width >= 78 && body.height >= 12;
        let compact = body.height < 8;
        let (tasks, activity) = if compact {
            if ui.lane == PLAN {
                (Rect::ZERO, body)
            } else {
                (body, Rect::ZERO)
            }
        } else {
            let plan_height = if ui.desk.plan.is_none() {
                4
            } else {
                (4 + ui.len(PLAN) * 2).min(body.height as usize / 2) as u16
            };
            let [tasks, activity] = Layout::vertical([Min(4), Length(plan_height)]).areas(body);
            (tasks, activity)
        };
        if wide {
            for (lane, rect) in Layout::horizontal([Ratio(1, 3); 3])
                .split(tasks)
                .iter()
                .enumerate()
            {
                board(frame, *rect, ui, lane, theme);
            }
        } else if !tasks.is_empty() {
            board(
                frame,
                tasks,
                ui,
                if ui.lane < PLAN { ui.lane } else { 0 },
                theme,
            );
        }
        if !activity.is_empty() {
            plan(frame, activity, ui, theme);
        }
    }
    footer(frame, input, hint, ui, theme);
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

fn label(row: &Row, lane: usize, ui: &Ui) -> String {
    let mut label = String::new();
    if lane == 2
        && let Some(block) = row.item.block
    {
        let time = |t: chrono::DateTime<chrono::Utc>| {
            let at = t.with_timezone(&ui.desk.zone);
            at.format(if at.date_naive() == ui.desk.view.date {
                "%R"
            } else {
                "%m-%d %R"
            })
            .to_string()
        };
        label = format!("{}–{}  ", time(block.start), time(block.end));
    }
    label.push_str(&escaped(&row.item.title));
    if !row.ready {
        label.push_str(" · 受阻");
    }
    if row.yesterday {
        label.push_str(" · 昨日未完");
    }
    if let Some(due) = row.item.due {
        label.push_str(&format!(
            " · {}{}",
            if row.overdue { "逾期 " } else { "截止 " },
            due.format("%m-%d")
        ));
    }
    if lane == 0 && row.unscheduled && !row.yesterday {
        label.push_str(" · 未排期");
    }
    label
}

fn board(frame: &mut Frame<'_>, area: Rect, ui: &Ui, lane: usize, theme: Theme) {
    let active = ui.lane == lane;
    let count = ui.len(lane);
    let rect = pane(
        frame,
        area,
        &format!(" {} · {} ", NAMES[lane], count),
        active,
        theme,
    );
    if count == 0 {
        let tip = if ui.desk.view.cursor.seq == 0 && lane == 0 {
            "  按 a 添加第一项工作"
        } else {
            [
                "  已处理完 · a 添加工作",
                "  暂无可执行工作",
                "  时间还空着",
            ][lane]
        };
        frame.render_widget(Span::styled(tip, theme.muted()), rect);
        return;
    }
    let height = rect.height as usize;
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
        lines.push(Line::styled(
            format!("{marker}{}", label(row, lane, ui)),
            style,
        ));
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
            Paragraph::new("  从工作开始 · t 安排时间，d 设截止日\n  按 [ ] 查看已有计划")
                .style(theme.muted()),
            rect,
        );
        return;
    };
    let state = plan_status(plan.status);
    let warning = plan.issues.len() + plan.conflicts.len();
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
    for text in plan.issues.iter().chain(&plan.conflicts) {
        lines.push(Line::styled(
            format!(" ! {}", escaped(text)),
            theme.warning(),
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
        let draft = if ui.drafts.contains_key(&scope.id)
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
    frame.render_widget(
        Line::from(vec![
            Span::styled(" 会话 ", theme.selected()),
            Span::styled(
                format!(
                    " {}",
                    scope_name(ui, ui.desk.scope, area.width.saturating_sub(25))
                ),
                theme.title(),
            ),
            Span::styled(
                if ui.desk.agent_name() == "local" {
                    format!("  {} · 未连接模型", escaped(ui.desk.user_name()))
                } else {
                    format!(
                        "  {} · /ask → {}",
                        escaped(ui.desk.user_name()),
                        ui.desk.agent_name()
                    )
                },
                theme.accent(),
            ),
            Span::styled(
                "    Ctrl+B 工作台   Ctrl+P 共享计划   Ctrl+S 范围",
                theme.secondary(),
            ),
        ]),
        nav,
    );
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
        frame.render_widget(
            Paragraph::new(format!(
                " {}   {}   #{}   ·   {plans}\n 当前工作 · {target}",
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
    if ui.desk.messages.is_empty() {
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
                "  输入「下一步」查看建议，或用 /add 标题 新建工作。",
                theme.secondary(),
            ),
            Line::styled(
                "  普通文字仅保留在本次会话。/whoami 查看权限，/agent 查看输入方式。",
                theme.muted(),
            ),
        ]);
    }
    for msg in &ui.desk.messages {
        let (name, style) = if msg.user {
            ("我", theme.accent())
        } else {
            ("工作台", theme.title())
        };
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::styled(format!("  {name}"), style));
        for line in msg.text.lines() {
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
        .filter(|editor| super::Desk::shares_focus(&editor.text));
    let status = if ui.busy {
        "正在处理…"
    } else if ui.help || ui.detail {
        "Esc 返回 · ↑↓ 滚动"
    } else if ui.desk.confirm && undo(ui.desk.plan.as_ref()) {
        "y 确认整批撤回 · Esc 取消"
    } else if ui.desk.confirm {
        "y 确认提交 · Esc 取消"
    } else if ui.chat
        && ui
            .composer
            .as_ref()
            .is_none_or(|input| !input.contextual() && !input.text.starts_with("/add"))
    {
        if hint.width < 45 {
            "Enter 发送 · Esc 返回"
        } else {
            "Enter 发送 · Esc 工作台 · Ctrl+S 范围 · PgUp/PgDn 滚动 · Ctrl+U 清空"
        }
    } else if let Some(input) = &ui.composer {
        match input.text.split_whitespace().next() {
            Some("/add" | "/done") if ui.chat => "Enter 立即写入 · Esc 工作台 · Ctrl+U 清空",
            Some("/time" | "/due" | "/edit" | "/clear" | "/set" | "/toggle") if ui.chat => {
                "Enter 保存共享草稿 · Esc 工作台 · Ctrl+U 清空"
            }
            _ if ui.chat => "Enter 发送 · Esc 工作台 · Ctrl+U 清空",
            Some("/add" | "/done") => "Enter 立即写入 · Esc 取消",
            Some("/time" | "/due" | "/edit" | "/clear" | "/set") => "Enter 保存共享草稿 · Esc 取消",
            _ => "Enter 发送 · Esc 取消 · Ctrl+U 清空",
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
    } else if hint.width < 55 {
        "c 会话 · s 范围 · ? 帮助"
    } else {
        "Tab 切换 · p 计划 · a 添加 · x 完成 · t 排时段 · d 截止 · / 命令 · ? 帮助 · q 退出"
    };
    let note = ui.error.as_ref().or(ui.offline.as_ref());
    if let Some(error) = note {
        frame.render_widget(
            Span::styled(format!("! {}", escaped(error)), theme.warning()),
            hint,
        );
    } else if let Some(editor) = share {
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
            let title = match editor.text.split_whitespace().next() {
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
            };
            pane(frame, input, &title, true, theme)
        } else {
            input
        };
        let prefix = Line::raw(&editor.text[..editor.cursor])
            .width()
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
                Paragraph::new(editor.text.as_str()).scroll((0, start)),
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
