mod chrome;
mod compare;
use super::{AgentApproval, Field, Id, PENDING, PLAN, READY, TIMELINE, Theme, Ui};
use super::{Page, calendar, items, library, palette};
pub(super) use crate::tui::clipboard::copy_text;
use crate::tui::{
    daily::escaped,
    review::{conflict, issue, wrapped_lines},
};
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

pub(super) fn copy_plan(ui: &mut Ui) -> super::Action {
    if let Some(c) = &ui.composer
        && matches!(c.field, Some(Field::Plan(_)))
    {
        ui.error = Some(match copy_text(&c.text) {
            Ok(()) => "已请求终端复制，请核对剪贴板。Esc 返回".into(),
            Err(e) => e.to_string(),
        });
    }
    super::Action::Draw
}

const NAMES: [&str; 3] = ["待处理", "可执行", "时间轴"];
pub(super) const HELP: &str = "0 今日工作台 · F6 周历 · F7 月历 · F8 工作项 · F9 关系图
B 收件箱 · J 手账 · L 目录与集合 · T 任务中心 · H 操作历史 · Y 活动与回执
空格 / : 命令面板 · 连按两次空格搜索工作 · Ctrl+K 全局查找 · Ctrl+B 收放侧栏
F2 账号、团队与授权 · F3 本机设置 · Ctrl+S 目录 · s 范围
设置中 Ctrl+F 搜索 · i 授权来源 · 0 连接 · Y 数据与恢复 · ? 快捷键
Y 活动与回执 · r 核对 · 1–3 进入待核对执行 · Ctrl+Y 复制请求编号
Ctrl+N 新窗口 · O 另开工作区 · Ctrl+←/→ 切换 · Alt+数字 定位窗口 · Ctrl+W 关闭
C 切换深浅色（真彩色终端） · F5 重新连接
工作项 / 筛选 · Tab 换组 · S 排序 · v 多选 · % 全选 · m 整体改期 · Enter 连续排期
A 指派 · R 记录与复核 · b 运行 · T 任务中心内 Tab 切换后台任务
周历拖动改期 · Shift+拖动改时长 · w 当日安排 · W 执行者 · Enter 核对
多段排期用 , . 选择原时段 · t 改期 · n 取消所选时段
周月历 ← → 选日 · h/l 翻周或月 · ↑↓ 选工作 · Tab 切换当日和待安排
P 全部待安排 · v 多选 · 连续排期中 Tab 选行 · Shift+↑↓ 调序 · F2 前置优先
g d 前置 · g r 后续 · 关系图 ← → 方向 · ↑↓ 选择 · Enter 跟随
关系图 V 分层 · +/- 缩放 · 拖动平移 · i 清单 · A 全部 · z 原文 · Z 集合
Ctrl+O 后退 · Ctrl+I 前进（也可用 Alt+←/→） · F4 详情
Ctrl+Z 撤销 · U / Ctrl+Y 重做 · 使用输入框时不改动工作
收件箱 Enter 详情 · u 导入 · F 来源 · a 收集 · f 转工作 · t 转工作并排期
详情 R 回复 · + 补充依据 · D 带到会话 · w 相关工作 · Ctrl+Y 复制草稿
手账 1–4 日周月年 · Tab 换页 · i 新记录 · e 编辑 · Ctrl+S 保存 · x 提取
文档 # 大纲 · g 引用图 · y 选段 · w 工作 · * 固定标签 · { } 历史
目录 6 集合矩阵 · 7 边界 · + 收录 · - 移出 · M 移动 · 关系图 G 对照
1 待处理 · 2 可执行 · 3 时间轴 · p 共享计划
Tab 切换视图 · ← → 清单和时间轴 · ↑ ↓ 选择 · Home / End 首尾
今日 PgUp / PgDn 前一天、后一天 · gg / Ctrl+G 回到今天 · F4 查看工作
a 添加 · e 改名 · x 完成 · u 撤回本次会话最近操作，整批先复核
t 安排 · m 移动 · n 取消安排 · d 截止日（输入 - 清除）
输入 09:00 10:30 安排在所选日期，也可输入 2026-12-19T09:00 10:30
单项直接保存，同一时段可并行。Enter 查看依赖
z 新起草 · [ ] 切换计划 · 空格 勾选 · e 调整 · v 完整差异
计划内 Enter 复核 · w 对照原日程 · y 确认 · Esc 取消 · u 复核整批撤回
c / Ctrl+L 进入独立会话 · Esc 回原页 · Ctrl+B 回今日 · Ctrl+P 共享计划
会话中 F8 连接设置 · F2 选择输入方式或打开本人终端 · F6 模型
收到回复后手动发送下一条草稿 · F1 核对发送内容 · F4 分条查看与复制
F9 材料 · F10 本轮技能 · F11 Vault 权限 · F12 附当前工作 · Ctrl+X 移除全部
Ctrl+T 计时提问 · Ctrl+G 另开后台执行 · Ctrl+S 选择范围
s 选择范围 · 在会话中按 Ctrl+S 切换范围 · PgUp / PgDn 翻阅会话
工具申请 y 仅允许一次 · n 拒绝 · Esc 停止回复 · Ctrl+R 取回未完成的问题
今日 / 输入命令 · /help 查看命令 · F5 重新连接 · q 关闭当前窗口 · Ctrl+C 停止回复或关闭";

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
    ui.pointer.begin();
    frame.render_widget(
        ratatui::widgets::Block::new().style(
            ratatui::style::Style::new()
                .bg(theme.background)
                .fg(theme.text_primary),
        ),
        frame.area(),
    );
    if let Some(message) = &ui.closing {
        frame.render_widget(
            Paragraph::new(message.as_str())
                .block(theme.focused_panel(" 关闭当前窗口 "))
                .wrap(ratatui::widgets::Wrap { trim: false }),
            frame.area(),
        );
        return;
    }
    if let Some(id) = ui.picker {
        return pick_scope(frame, ui, id, theme);
    }
    if ui.search.is_some() {
        return super::search::draw(frame, ui, theme);
    }
    if ui.chats.open() {
        return super::chats::draw(frame, ui, theme);
    }
    if ui.preferences.open() {
        return super::preferences::draw(frame, ui, theme);
    }
    if calendar::setting_open(ui) {
        return calendar::setting_draw(frame, ui, theme);
    }
    if ui.connections.open() {
        return super::connections::draw(frame, ui, theme);
    }
    if ui.attachments.open() {
        return super::attachments::draw(frame, ui, theme);
    }
    if ui.activity.is_some() {
        return items::activity::draw(frame, ui, theme);
    }
    if ui.inbox.editing() {
        return super::inbox::draw(frame, frame.area(), ui, theme);
    }
    if ui.accounts.show {
        return super::accounts::draw(frame, frame.area(), ui, theme);
    }
    let area = chrome::shell(frame, ui, theme);
    if ui.chat {
        chat(frame, area, ui, theme);
    } else {
        workbench(frame, area, ui, theme);
    }
    if let Some(picker) = &ui.palette {
        palette::draw(frame, ui, picker, theme);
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
        for (row, (index, program)) in list.rows().zip(choices.iter().enumerate().skip(start)) {
            let name = &program.name;
            let active = name == ui.desk.agent_name() && program.protocol != "tui";
            let label = match program.protocol.as_str() {
                "" => "仅本地输入".to_owned(),
                "tui" => format!("终端 · {name}"),
                protocol => format!("{name} · {protocol}"),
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
        let keys = if choices[*current].protocol == "tui" {
            if hint.width < 34 {
                "Enter 打开本人终端"
            } else {
                "Enter 以本人身份运行 · 不附工作 · Esc 返回"
            }
        } else if hint.width < 30 {
            "Enter 选 · Esc 返回"
        } else {
            "↑↓ 选择 · Enter 切换 · Esc 返回"
        };
        frame.render_widget(Span::styled(keys, theme.secondary()), hint);
    }
}

fn workbench(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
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
    chrome::header(frame, head, ui, theme);
    if ui.batch.editing() {
        super::batch::draw(frame, body, ui, theme);
    } else if ui.library.editing() && !ui.page.resource() {
        library::draw(frame, body, ui, theme);
    } else if items::tasks::editing(ui) {
        items::tasks::draw(frame, body, ui, theme);
    } else if ui.help {
        ui.viewport.draw(frame, body, " 工作台快捷键 ", HELP, theme);
    } else if ui.detail
        && ui.comparing
        && let Some(p) = &ui.desk.plan
    {
        compare::draw(frame, body, ui, p, theme);
    } else if (ui.desk.confirm || ui.detail)
        && let Some(p) = &ui.desk.plan
    {
        compare::details(frame, body, ui, p, theme);
    } else if ui.lane == PLAN {
        plan(frame, body, ui, theme);
    } else {
        chrome::page(frame, body, ui, theme);
    }
    footer(frame, input, hint, ui, theme);
}

fn today(frame: &mut Frame<'_>, body: Rect, ui: &Ui, theme: Theme) {
    let [tabs, work] = Layout::vertical([Length(u16::from(body.height >= 5)), Min(1)]).areas(body);
    let mut items = Vec::new();
    let mut x = 0;
    for (lane, name) in NAMES.iter().enumerate() {
        let text = if tabs.width < 45 {
            format!(" {}{name}", lane + 1)
        } else {
            format!(" {} {name} {}  ", lane + 1, ui.len(lane))
        };
        let len = Line::raw(&text).width();
        ui.pointer.link(
            tabs,
            x,
            len,
            super::pointer::Hit::Key(crossterm::event::KeyCode::Char((b'1' + lane as u8) as char)),
        );
        x += len;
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
    ui.pointer.link(
        tabs,
        x,
        Line::raw(format!(" p {state}")).width(),
        super::pointer::Hit::Plan,
    );
    frame.render_widget(Line::from(items), tabs);
    if work.width >= 60 && work.height >= 5 {
        let [list, _, times] = Layout::horizontal([Ratio(1, 2), Length(1), Min(1)]).areas(work);
        board(frame, list, ui, ui.filter, theme);
        board(frame, times, ui, TIMELINE, theme);
    } else {
        board(frame, work, ui, ui.lane, theme);
    }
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
        if inner >= Line::raw(CHOICES).width() && area.height >= 10 {
            let [details, keys] = Layout::vertical([Min(1), Length(1)]).areas(area);
            ui.approval_pages.draw(
                frame,
                details,
                " 工具申请 · 核对完整参数 ",
                &format!("{title}\n{detail}"),
                theme,
            );
            let seen = ui.approval_pages.at_end();
            ui.visible.set(Some((request.id, seen)));
            frame.render_widget(
                Span::styled(
                    if seen {
                        CHOICES
                    } else {
                        "PgDn 继续核对 · n 拒绝 · Esc 停止"
                    },
                    theme.warning(),
                ),
                keys,
            );
            return;
        }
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
    let block = calendar::segments::selected(ui, row)?;
    let local = |t: chrono::DateTime<chrono::Utc>| t.with_timezone(&ui.desk.zone);
    let (start, end) = (local(block.start), local(block.end));
    let fmt = |same| if same { "%R" } else { "%m-%d %R" };
    let count = if row.item.extra_blocks.is_empty() {
        String::new()
    } else {
        let index = row
            .item
            .blocks()
            .position(|b| b == block)
            .unwrap_or_default();
        format!(
            " · 第{}段 / 共{}段",
            index + 1,
            1 + row.item.extra_blocks.len()
        )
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

fn board(frame: &mut Frame<'_>, area: Rect, ui: &Ui, lane: usize, theme: Theme) {
    let active = ui.lane == lane;
    let count = ui.len(lane);
    let rect = if area.height >= 5 && area.width >= 28 {
        use ratatui::widgets::{Block, Borders};
        let [heading, rows] = Layout::vertical([Length(1), Min(1)]).areas(area);
        let position = if count == 0 {
            "0".to_owned()
        } else {
            format!("{}/{}", ui.selected[lane] + 1, count)
        };
        let label = if lane == TIMELINE {
            format!(" {}   {}", NAMES[lane], ui.desk.view.date)
        } else {
            format!(" {}   {position}", NAMES[lane])
        };
        let style = if active {
            theme.accent()
        } else {
            theme.secondary()
        };
        frame.render_widget(
            Block::new()
                .borders(Borders::TOP)
                .border_style(ratatui::style::Style::new().fg(theme.border))
                .title(Span::styled(label + " ", style)),
            heading,
        );
        rows
    } else {
        area
    };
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
        let cells = Rect::new(
            rect.x,
            rect.y + lines.len() as u16,
            rect.width,
            if expanded { 2 } else { 1 },
        );
        ui.pointer
            .bind(cells, super::pointer::Hit::Row(Some(lane), row.item.id));
        let focused = Some(row.item.id) == ui.focus();
        let (marker, style) = match (active, focused) {
            (true, true) => ("› ", theme.selected()),
            (_, true) => ("↔ ", theme.accent()),
            _ if row.overdue => ("! ", theme.warning()),
            _ if !row.ready => ("! ", theme.secondary()),
            _ => ("○ ", theme.secondary()),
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
        let mut label = if expanded {
            format!("{marker}{primary}")
        } else if lane == TIMELINE && rect.width < 35 {
            format!("{marker}{secondary}  {primary}")
        } else {
            format!("{marker}{primary}  {secondary}")
        };
        if active && focused {
            label.push_str(
                &" ".repeat((rect.width as usize).saturating_sub(Line::raw(&label).width())),
            );
        }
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
    let area = compare::sidebar(frame, area, ui, plan, theme);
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
    for &item in &plan.issues {
        lines.push(Line::styled(
            format!(" ! {}", issue(plan, item)),
            theme.warning(),
        ));
    }
    for notice in &plan.conflicts {
        lines.push(Line::styled(
            format!(" 同时段  {}", conflict(plan, notice)),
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
        let draft = if ui
            .drafts
            .keys()
            .any(|(user, id, _)| *user == ui.desk.user_id() && *id == scope.id)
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

fn chat(frame: &mut Frame<'_>, area: Rect, ui: &Ui, theme: Theme) {
    let large = area.height >= 11;
    let lines = ui
        .composer
        .as_ref()
        .map_or(1, |c| c.text.split('\n').count().min(5) as u16);
    let [nav, context, rect, input, hint] = Layout::vertical([
        Length(1),
        Length(if large && ui.preferences.show_context() {
            2
        } else {
            0
        }),
        Min(1),
        Length(if large {
            2 + lines.min(area.height / 4)
        } else {
            1
        }),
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
                    "  {} · 发送至 {} · F2 切换",
                    escaped(ui.desk.user_name()),
                    ui.desk.agent_name()
                )
            },
            theme.accent(),
        ),
    ]);
    if let Some((model, _)) = ui.desk.active_model() {
        header.push_span(Span::styled(
            format!(" · {}", escaped(model)),
            theme.accent(),
        ));
    }
    for key in [
        "   F1 发送预览",
        "   F9 材料",
        "   F10 技能",
        "   F11 Vault 权限",
        "   F12 附工作",
        "   F8 连接",
        "   F3 会话列表",
        "   F4 原始记录",
        "   F6 模型",
        "   Ctrl+B 工作台",
        "   Ctrl+P 共享计划",
        "   Ctrl+S 范围",
    ] {
        if header.width() + Line::raw(key).width() > usize::from(nav.width) {
            break;
        }
        header.push_span(Span::styled(key, theme.secondary()));
    }
    let summary = ui.attachments.summary();
    if !summary.is_empty() {
        header = Line::from(vec![
            Span::styled(
                format!(" {}  ", escaped(ui.desk.agent_name())),
                theme.title(),
            ),
            Span::styled(summary, theme.accent()),
        ]);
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
    key: Option<(u64, u16, bool, bool)>,
    max: usize,
    lines: Vec<Line<'static>>,
}

impl Transcript {
    pub(super) fn max_scroll(&self) -> usize {
        self.cache.borrow().max
    }
    fn draw(&self, frame: &mut Frame<'_>, rect: Rect, ui: &Ui, theme: Theme) {
        let mut cache = self.cache.borrow_mut();
        let key = (
            ui.version,
            rect.width,
            ui.preferences.expand_tools(),
            ui.light,
        );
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
        let model = msg
            .model
            .as_ref()
            .map(|m| format!(" · {}", escaped(m)))
            .unwrap_or_default();
        lines.push(Line::styled(format!("  {}{model}", escaped(name)), style));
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
            let text = escaped(&tool.detail);
            let detail = if ui.preferences.expand_tools() || text.chars().count() <= 48 {
                text
            } else {
                format!("{}…  F4 原文", text.chars().take(48).collect::<String>())
            };
            let summary = format!("{state} · {}  {detail}", escaped(&tool.name));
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

fn footer(frame: &mut Frame<'_>, input: Rect, hint: Rect, ui: &Ui, theme: Theme) {
    let slots = calendar::free_hint(ui);
    let drag = if ui.page.calendar() && ui.lane != PLAN && !ui.inspect {
        calendar::hint(ui)
    } else {
        None
    };
    let share = ui
        .composer
        .as_ref()
        .filter(|editor| editor.field.is_none() && super::Desk::shares_focus(&editor.text));
    let asking = ui.busy
        && ui
            .composer
            .as_ref()
            .is_some_and(|c| c.field.is_none() && c.text.split_whitespace().next() == Some("/ask"));
    let status = if ui.sent.is_some() {
        "正在回复 · 编辑下一条草稿 · PgUp 翻阅 · Esc 停止"
    } else if asking {
        "正在回复 · Esc 停止"
    } else if ui.busy {
        "正在处理…"
    } else if ui.batch.editing() {
        "Enter 创建共享草案 · ←→ 调整日期 · Ctrl+U 清空 · Esc 返回"
    } else if ui.library.editing() && !ui.page.resource() {
        library::hint(ui)
    } else if items::tasks::editing(ui)
        || (ui.page == Page::Center
            && !ui.chat
            && ui.lane != PLAN
            && ui.composer.is_none()
            && !ui.detail
            && !ui.help
            && !ui.desk.confirm)
    {
        items::tasks::hint(ui)
    } else if ui.help || ui.detail {
        "Esc 返回 · ↑↓ 滚动"
    } else if ui.desk.confirm {
        compare::hint(ui)
    } else if ui.inbox_frozen() {
        "收件结果待核对 · Esc 关闭 · F5 重连"
    } else if let Some(input) = &ui.composer {
        let command = input.text.split_whitespace().next();
        match input.field {
            Some(Field::Capture) => "Enter 收进收件箱 · Esc 取消",
            Some(Field::File(_)) => "Enter 确认转为工作 · Esc 取消",
            Some(Field::FileAt(_)) => "HH:MM HH:MM · Enter 转为工作并排期 · Esc 取消",
            Some(Field::Time | Field::Append) => slots.as_str(),
            Some(Field::Due) => "YYYY-MM-DD · PgUp/PgDn ±7 天 · - 清除 · Enter 保存 · Esc 取消",
            Some(Field::Rename) => "Enter 改名 · Esc 取消",
            Some(Field::Add) => "Enter 添加 · Esc 取消",
            Some(Field::AddAt(_)) => "Enter 创建后复核排期 · Esc 取消",
            Some(Field::Plan(_)) => "Enter 保存共享草稿 · Ctrl+Y 复制输入 · Esc 返回",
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
                None if ui.chat
                    && (ui.recovery.is_some() || ui.desk.interrupted_prompt().is_some()) =>
                {
                    "Ctrl+R 核对提问 · F2 选择 Agent"
                }
                Some("/ask") if ui.chat && ui.desk.agent_name() == "local" => {
                    "F2 选择 Agent 后再发送"
                }
                _ if ui.chat && ui.preferences.ctrl_enter() => {
                    "Ctrl+Enter 或 Ctrl+D 发送 · Enter 换行 · F7 设置 · Esc 返回"
                }
                _ if ui.chat && hint.width < 45 => "F2 选 Agent · Esc 返回",
                _ if ui.chat && ui.desk.drafting() => {
                    "起草中 · /review 复核 · /cancel 停止起草 · Esc 回原页"
                }
                _ if ui.chat => {
                    "Enter 发送 · Shift+Enter 换行 · Ctrl+N 新对话 · F3 列表 · F7 设置 · Ctrl+S 范围 · Esc 回原页"
                }
                _ => "Enter 发送 · Esc 取消 · Ctrl+U 清空",
            },
        }
    } else if ui.page == Page::Items && ui.lane != PLAN && !ui.batch.ids.is_empty() {
        "空格增减  % 全选  m 整体改期  Enter 连续排期  b 批量执行  Esc 取消"
    } else if ui.lane == PLAN && hint.width < 45 {
        "v 详情 · Enter 复核 · ?"
    } else if ui.lane == PLAN {
        match ui.desk.plan.as_ref().map(|p| p.status) {
            Some(PlanStatus::Applied) => {
                "Enter / u 复核撤回 · v 完整差异 · w 日程对照 · [ ] 切换 · z 新起草 · Esc 返回"
            }
            Some(PlanStatus::Draft) => {
                "1–9 / 空格 勾选 · e 调整 · w 日程对照 · o 定位 · v 详情 · Enter 复核 · [ ] 切换"
            }
            _ => "[ ] 切换 · z 新起草 · Esc 返回",
        }
    } else if ui.prefix {
        "g 今天 · d 前置 · r 后续 · Esc 取消"
    } else if ui.page.resource() {
        library::hint(ui)
    } else if let Some(hint) = drag.as_deref() {
        hint
    } else if hint.width < 48 && ui.page != Page::Today {
        match ui.page {
            Page::Inbox if ui.inbox.frozen() => "待核对 r重读 Esc返回",
            Page::Inbox if !ui.desk.can_write_work() => "只读 r刷新 Esc返回",
            Page::Inbox => "Enter详情 u导入 a记 f转 t排",
            Page::History => "↑↓选 Enter定位 Esc返回",
            Page::Center if ui.inspect => "←→换记录 PgDn翻页 Esc",
            Page::Center => "↑↓选 Enter查看 Esc返回",
            _ if ui.inspect => "Esc返回 F9关系图 ?帮助",
            Page::Graph => "←→方向 ↑↓选 Enter跟随",
            Page::Items => "/搜索 Tab换组 F4详情",
            _ => "←→换日 h/l翻页 F4详情",
        }
    } else if ui.page == Page::Inbox {
        if ui.inbox.frozen() {
            "收件结果待核对 · r 重读 · Esc 返回"
        } else if ui.desk.can_write_work() {
            "Enter 详情 · u 导入 · F 来源 · a 记录 · f 转工作 · t 转工作并排期 · r 刷新 · Esc 返回"
        } else {
            "只读收件箱 · r 刷新 · Esc 返回"
        }
    } else if ui.page == Page::History {
        "↑↓ 选择 · Enter 定位 · Esc 返回"
    } else if ui.page == Page::Center {
        if ui.inspect {
            "←→ 切换执行 · PgUp/PgDn 阅读结果 · Esc 返回"
        } else {
            "↑↓ 选择工作 · Enter 查看执行结果 · Esc 返回"
        }
    } else if ui.inspect {
        "工作详情 · Esc 返回 · F9 查看关系图 · ? 帮助"
    } else if ui.page == Page::Graph {
        "←→ 前置 / 后续   ↑↓ 选择   Enter 跟随   i 清单   V 分层   G 集合   F4 中心工作详情   Esc 返回"
    } else if !ui.desk.can_write_work() {
        "无 write 权限 · Enter 查看依赖 · c 会话 · p 计划 · ? 帮助 · q 退出"
    } else if ui.page.calendar() {
        "←→ 选日   h/l 翻页   ↑↓ 选择   Tab 待安排   t 排期   F4 详情   ? 帮助"
    } else if ui.page == Page::Items {
        "/ 筛选  Tab 换组  S 排序  v 多选  A 指派  R 记录  b 运行  Enter 详情  ? 帮助"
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
    } else if ui.desk.write_needs_refresh() {
        frame.render_widget(
            Span::styled("已保存 · 请刷新，勿重复提交", theme.warning()),
            hint,
        );
    } else if ui.desk.pending_write().is_some() {
        frame.render_widget(
            Span::styled(
                format!(
                    "勿重发 · Y 核对 · {}",
                    super::notice::pending(ui.desk.pending_reason())
                ),
                theme.warning(),
            ),
            hint,
        );
    } else if ui.desk.write_cleanup_failed() && !ui.desk.confirm && ui.composer.is_none() {
        frame.render_widget(
            Span::styled(
                "本机记录清理失败 · Y 查看回执 · 勿重复提交",
                theme.warning(),
            ),
            hint,
        );
    } else if ui.chat
        && !ui.busy
        && let Some(command) = ui
            .composer
            .as_ref()
            .and_then(|c| super::chats::completion(&c.text))
    {
        frame.render_widget(
            Span::styled(
                format!("Tab 补全 {command} · Enter 发送当前输入"),
                theme.accent(),
            ),
            hint,
        );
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
                Some(Field::AddAt(_)) => format!(" 新工作 · {target} "),
                Some(Field::Capture) => " 收件箱 · 记下想法 ".into(),
                Some(Field::File(_)) => " 核对收件 ".into(),
                Some(Field::FileAt(_)) => format!(" 转为工作并排期 · {} · {target} ", editor.date),
                Some(Field::Plan(_)) => " 编辑 ".into(),
                Some(Field::Rename) => format!(" 改名 · {target} "),
                Some(Field::Due) => format!(" 截止日期 · {target} "),
                Some(Field::Time) => format!(" 安排时间 · {} · {target} ", editor.date),
                Some(Field::Append) => format!(" 追加时段 · {} · {target} ", editor.date),
                None if ui.sent.is_some() => " 下一条草稿 · 不自动发送 ".into(),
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
        if ui.chat && editor.text.contains('\n') {
            return super::chats::message(frame, area, &editor.text, editor.cursor);
        }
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
