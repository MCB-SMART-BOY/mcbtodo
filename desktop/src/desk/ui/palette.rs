//! Commands, menus and the keyboard guide share their labels and preconditions.
//! The query is local UI state. It is never passed to a shell or an Agent.
use super::*;
use chrome::{control, key};
use chrono::{NaiveDate, TimeDelta, Utc};
use mcbtodo_client::desk::shift_block;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    Actions,
    Guide,
    Log,
}
pub(in crate::desk) struct Palette {
    panel: Panel,
    query: String,
    selected: usize,
    scroll: UniformListScrollHandle,
    warning: Option<String>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Task {
    Add,
    Schedule,
    Rename,
    Done,
    Due,
    Unschedule,
    Details,
    Multi,
    Find,
    Today,
    Date,
    Day,
    Week,
    Month,
    Items,
    Graph,
    Canvas,
    Scopes,
    Chat,
    Agents,
    Models,
    Plans,
    Back,
    Forward,
    Undo,
    Redo,
    NewWindow,
    Theme,
    Preferences,
    Log,
    Help,
}
const TASKS: &[Task] = &[
    Task::Add,
    Task::Schedule,
    Task::Rename,
    Task::Done,
    Task::Due,
    Task::Unschedule,
    Task::Details,
    Task::Multi,
    Task::Find,
    Task::Today,
    Task::Date,
    Task::Day,
    Task::Week,
    Task::Month,
    Task::Items,
    Task::Graph,
    Task::Canvas,
    Task::Scopes,
    Task::Chat,
    Task::Models,
    Task::Agents,
    Task::Plans,
    Task::Back,
    Task::Forward,
    Task::Undo,
    Task::Redo,
    Task::NewWindow,
    Task::Preferences,
    Task::Theme,
    Task::Log,
    Task::Help,
];
impl Task {
    pub(super) fn info(self) -> (&'static str, &'static str, &'static str, Icon) {
        match self {
            Self::Add => ("新建工作", "A", "add new 新建事项", Icon::Plus),
            Self::Schedule => (
                "安排或移动时段",
                "T",
                "plan time move 改期 排期",
                Icon::Clock,
            ),
            Self::Rename => ("修改标题", "E", "rename edit 编辑", Icon::Edit),
            Self::Done => ("标为完成", "X", "done 完成", Icon::Check),
            Self::Due => ("设置截止日期", "D", "due 截止", Icon::Calendar),
            Self::Unschedule => ("取消排期", "N", "unschedule", Icon::Clock),
            Self::Details => ("查看工作详情", "Enter", "why detail 依赖", Icon::Pane),
            Self::Multi => ("切换多选", "V", "select 选区", Icon::Multi),
            Self::Find => ("搜索全部工作", "Ctrl K", "search find 查找", Icon::Find),
            Self::Today => ("回到今天", "G G", "today", Icon::Calendar),
            Self::Date => ("跳到日期", ":date", "date 日期", Icon::Calendar),
            Self::Day => ("日程 · 日", "F5", "day agenda 日视图", Icon::Calendar),
            Self::Week => ("日程 · 周", "F6", "week 周视图", Icon::Calendar),
            Self::Month => ("日程 · 月", "F7", "month 月视图", Icon::Calendar),
            Self::Items => ("工作项", "F8", "outline items 大纲", Icon::List),
            Self::Graph => ("关系图", "F9", "graph 依赖图", Icon::Graph),
            Self::Canvas => ("画布", "F10", "canvas 流程 边界", Icon::Canvas),
            Self::Scopes => (
                "工作环境与资源",
                "Ctrl S",
                "groups scopes scope",
                Icon::Scope,
            ),
            Self::Models => (
                "选择会话模型",
                "Ctrl Shift M",
                "model 模型 切换模型",
                Icon::Model,
            ),
            Self::Agents => (
                "连接 OpenCode 或 Codex",
                "",
                "agent 登录 模型 设置 接入",
                Icon::Chat,
            ),
            Self::Chat => ("独立会话", "Ctrl L", "chat agent 会话", Icon::Chat),
            Self::Plans => ("审阅共享计划", "Ctrl P", "plans 计划", Icon::Plan),
            Self::Back => ("后退", "Ctrl O", "back 返回", Icon::Left),
            Self::Forward => ("前进", "Ctrl I", "forward", Icon::Right),
            Self::Undo => ("撤销", "Ctrl Z", "undo 撤回", Icon::Undo),
            Self::Redo => ("重做", "Ctrl Shift Z", "redo", Icon::Redo),
            Self::NewWindow => (
                "在新窗口中打开",
                "Ctrl Shift N",
                "window scope 新窗口",
                Icon::Duplicate,
            ),
            Self::Preferences => (
                "设置",
                "Ctrl ,",
                "preferences settings 设置 外观 模型 快捷键",
                Icon::Settings,
            ),
            Self::Theme => (
                "切换外观",
                "Ctrl Shift T",
                "theme light dark 浅色 深色",
                Icon::Contrast,
            ),
            Self::Log => ("操作历史", "Ctrl H", "history log 记录", Icon::History),
            Self::Help => (
                "操作指南",
                "F1",
                "help shortcuts 帮助 快捷键",
                Icon::Command,
            ),
        }
    }
    pub(super) fn label(self, desk: &Desk) -> String {
        let label = self.info().0;
        let name = match self {
            Self::Undo => desk.undo_label(),
            Self::Redo => desk.redo_label(),
            _ => None,
        };
        name.map_or_else(|| label.to_string(), |s| format!("{label} · {s}"))
    }
    pub(super) fn hint(self, desk: &Desk) -> String {
        format!("{}    {}", self.label(desk), self.info().1)
    }
}
fn parts(query: &str) -> (&str, &str) {
    let q = query.trim_start().trim_start_matches(':').trim_start();
    let (name, arg) = q.split_once(char::is_whitespace).unwrap_or((q, ""));
    (name, arg.trim())
}
fn matches(query: &str) -> Vec<Task> {
    let (q, arg) = parts(query);
    let q = q.to_lowercase();
    let mut rows: Vec<_> = TASKS
        .iter()
        .copied()
        .filter(|task| {
            let (label, _, aliases, _) = task.info();
            if arg.is_empty() {
                label.contains(&q) || aliases.contains(&q)
            } else {
                label == q || aliases.split_whitespace().any(|a| a == q)
            }
        })
        .collect();
    rows.sort_by_key(|t| {
        let (label, _, aliases, _) = t.info();
        !aliases.split_whitespace().any(|a| a == q) && label != q
    });
    rows
}
fn resolve_day(input: &str, base: NaiveDate, today: NaiveDate) -> Option<NaiveDate> {
    match input {
        "today" | "今天" => Some(today),
        "tomorrow" | "明天" => today.succ_opt(),
        _ if input.starts_with(['+', '-']) => {
            let days = input.strip_suffix('d')?.parse::<i64>().ok()?;
            base.checked_add_signed(TimeDelta::try_days(days)?)
        }
        _ => input.parse().ok(),
    }
    .filter(|d| (1..=9999).contains(&d.year()))
}
impl Workbench {
    pub(super) fn enabled(&self, t: Task) -> bool {
        self.enabled_for(t, self.selected())
    }
    // Menus opened on an unselected row must preview its actions without
    // moving the selection. Recheck these same predicates when dispatching.
    pub(super) fn enabled_for(&self, t: Task, target: Option<&Row>) -> bool {
        use Task::*;
        if self.sending || self.form.is_some() || self.nav.shift.is_some() || self.room.editing() {
            return false;
        }
        if self.offline.is_some() {
            return matches!(t, Log | Help | Preferences);
        }
        let board = self.page == Page::Board;
        let write = self.shown.can_write_work();
        let single = (board || self.page == Page::Scopes && self.room.is_journal())
            && !self.nav.multi
            && self.nav.calendar_details == navigation::CalendarDetails::Work;
        match t {
            Models => self.page == Page::Chat && self.settings.is_none() && !self.shown.confirm,
            Back | Forward => self.trail.available(t == Back),
            Undo => self.shown.can_undo() && !self.shown.confirm,
            Redo => self.shown.can_redo() && !self.shown.confirm,
            Multi => board && write && matches!(self.nav.mode, Mode::Items | Mode::Day),
            Add => write && board && !self.nav.multi,
            Done => {
                single
                    && write
                    && !self.shown.confirm
                    && target.is_some_and(|r| r.ready)
                    && CompletionState::read(&self.shown).can_submit(self.sending)
            }
            Rename | Due => single && write && target.is_some_and(|r| r.item.status.is_active()),
            Schedule if self.nav.multi => board && write && !self.nav.marked.is_empty(),
            Schedule => self.enabled_for(Rename, target),
            Unschedule => {
                self.enabled_for(Rename, target) && target.is_some_and(|r| r.item.block.is_some())
            }
            Details => board && !self.nav.multi,
            Find | Today | Date => self.page != Page::Review,
            _ => true,
        }
    }
    pub(super) fn open_panel(&mut self, panel: Panel, w: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() || self.sending || self.nav.shift.is_some() {
            return;
        }
        self.completing = None;
        self.palette = Some(Palette {
            panel,
            query: String::new(),
            selected: 0,
            scroll: Default::default(),
            warning: None,
        });
        if panel == Panel::Actions {
            self.command_input.update(cx, |s, cx| {
                s.set_value("", w, cx);
                s.focus(w, cx);
            });
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }
    pub(in crate::desk) fn dismiss_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        if self.page == Page::Chat {
            self.input.update(cx, |s, cx| s.focus(w, cx));
        } else if self.nav.finding {
            self.search.update(cx, |s, cx| s.focus(w, cx));
        } else {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }
    pub(in crate::desk) fn filter_commands(
        &mut self,
        q: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .palette
            .as_ref()
            .is_none_or(|p| p.panel != Panel::Actions)
        {
            return;
        }
        if q == "ap" && self.enabled(Task::Schedule) {
            self.dismiss_palette(w, cx);
            self.perform(Task::Schedule, w, cx);
            return;
        }
        let Some(p) = &mut self.palette else { return };
        if q == " " {
            self.dismiss_palette(w, cx);
            self.find(w, cx);
            return;
        }
        p.query = q;
        p.selected = 0;
        p.warning = None;
        p.scroll.scroll_to_item(0, ScrollStrategy::Top);
        cx.notify();
    }
    pub(super) fn step_command(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(p) = &mut self.palette else { return };
        let n = match p.panel {
            Panel::Actions => matches(&p.query).len(),
            Panel::Log => self.shown.history().len(),
            Panel::Guide => GUIDE.len(),
        };
        p.selected = p
            .selected
            .saturating_add_signed(step)
            .min(n.saturating_sub(1));
        p.warning = None;
        p.scroll.scroll_to_item(p.selected, ScrollStrategy::Nearest);
        cx.notify();
    }
    pub(in crate::desk) fn apply_command(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.palette else { return };
        if p.panel == Panel::Log {
            self.locate(p.selected, w, cx);
            return;
        }
        if p.panel == Panel::Guide {
            return;
        }
        if let Some(&task) = matches(&p.query).get(p.selected) {
            self.perform(task, w, cx);
        }
    }
    fn locate(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.shown.history().get(index).cloned() else {
            return;
        };
        if self.shown.confirm {
            self.warn("请先确认计划，或按 Esc 退出预览。", cx);
            return;
        }
        if let Some(id) = entry.plan
            && self.shown.plans.iter().any(|p| p.id == id)
        {
            self.dismiss_palette(w, cx);
            self.open_plan(id, w, cx);
        } else if let Some(id) = entry.item
            && self.shown.view.rows.iter().any(|r| r.item.id == id)
        {
            self.dismiss_palette(w, cx);
            self.inspect_visible_work(id, w, cx);
        } else {
            self.warn("记录仍在，原工作或计划已不可见。", cx);
        }
    }
    fn warn(&mut self, s: &str, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.palette {
            p.warning = Some(s.into());
        }
        cx.notify();
    }
    pub(super) fn perform(&mut self, t: Task, w: &mut Window, cx: &mut Context<Self>) {
        use Task::*;
        if !self.enabled(t) {
            self.warn("此操作当前不可用，请核对选择、范围和权限。", cx);
            return;
        }
        let q = self
            .palette
            .as_ref()
            .map(|p| p.query.clone())
            .unwrap_or_default();
        let (verb, arg) = parts(&q);
        if !arg.is_empty() && !matches!(t, Date | Schedule | Rename | Add) {
            self.warn("这条命令不接受参数。", cx);
            return;
        }
        if matches!(t, Done | Unschedule | Undo | Redo)
            && !q.trim().is_empty()
            && !(t
                .info()
                .2
                .split_whitespace()
                .any(|a| a.eq_ignore_ascii_case(verb))
                || t.info().0 == verb)
        {
            self.warn("请完整输入命令，或点击操作。", cx);
            return;
        }
        if t == Date || t == Schedule && !arg.is_empty() {
            let today = Utc::now().with_timezone(&self.shown.zone).date_naive();
            let block = if self.nav.multi {
                self.nav
                    .marked
                    .first()
                    .and_then(|&id| self.shown.view.rows.iter().find(|r| r.item.id == id))
                    .and_then(|r| r.item.block)
            } else {
                self.selected().and_then(|r| r.item.block)
            };
            let from = if t == Date {
                None
            } else {
                block.map(|b| b.start.with_timezone(&self.shown.zone).date_naive())
            }
            .unwrap_or(self.shown.view.date);
            let Some(to) = resolve_day(arg, from, today) else {
                self.warn("日期请用 tomorrow、+2d 或 YYYY-MM-DD。", cx);
                return;
            };
            if t == Date {
                self.dismiss_palette(w, cx);
                self.go_day(to, w, cx);
            } else if self.nav.multi && self.nav.marked.len() > 1 {
                if self.marked_start().is_none() {
                    self.warn("整体改期需要每一项都有时段。", cx);
                    return;
                }
                self.dismiss_palette(w, cx);
                self.nav.shift = Some((from, to));
            } else {
                let value = if let Some(b) = block {
                    let Some(moved) = shift_block(b, (to - from).num_days(), self.shown.zone)
                    else {
                        self.warn("目标日期的本地时间不唯一或不存在。", cx);
                        return;
                    };
                    FormValue::schedule(&self.shown, Some(moved))
                } else {
                    FormValue::Time(format!("{to} 09:00"), "10:00".into())
                };
                self.dismiss_palette(w, cx);
                if self.nav.multi
                    && let Some(&id) = self.nav.marked.first()
                {
                    self.select(id, cx);
                    self.nav.clear_marks();
                }
                self.edit("安排时段", FormKind::Schedule, &value, w, cx);
            }
            return;
        }
        if self.palette.is_some() {
            self.dismiss_palette(w, cx);
        }
        match t {
            NewWindow => self.spawn_view(cx),
            Preferences => self.open_preferences(w, cx),
            Theme => {
                let name = crate::Appearance::cycle(w, cx);
                self.notice = Some(format!("外观 · {name}"));
                cx.notify();
            }
            Add if !arg.is_empty() => {
                self.edit("新工作", FormKind::Add, &FormValue::Text(arg.into()), w, cx)
            }
            Rename if !arg.is_empty() => self.edit(
                "编辑标题",
                FormKind::Rename,
                &FormValue::Text(arg.into()),
                w,
                cx,
            ),
            Add => self.new_work(w, cx),
            Rename => self.rename(w, cx),
            Due => self.deadline(w, cx),
            Schedule if self.nav.multi => self.shift_selection(w, cx),
            Schedule => self.start_schedule(w, cx),
            Multi => self.toggle_selection(cx),
            Details => {
                self.nav.hide_details = false;
                self.nav.compact_details = w.viewport_size().width < px(layout::SPLIT);
                cx.notify();
            }
            Find => self.find(w, cx),
            Back | Forward => self.travel(t == Back, w, cx),
            Day => self.set_mode(Mode::Day, w, cx),
            Week => self.set_mode(Mode::Week, w, cx),
            Month => self.set_mode(Mode::Month, w, cx),
            Items => self.set_mode(Mode::Items, w, cx),
            Graph => self.set_mode(Mode::Graph, w, cx),
            Canvas => self.set_mode(Mode::Canvas, w, cx),
            Scopes => self.manage_scopes(w, cx),
            Models => self.open_model_picker(w, cx),
            Agents => self.open_agent_settings(w, cx),
            Chat => self.navigate(Page::Chat, w, cx),
            Plans => self.toggle_review(w, cx),
            Log => self.open_panel(Panel::Log, w, cx),
            Help => self.open_panel(Panel::Guide, w, cx),
            Today => {
                if self.page != Page::Board {
                    self.set_mode(Mode::Day, w, cx);
                }
                self.submit(Source::Button(DeskAction::Day(None)), w, cx);
            }
            Done => self.complete_selection(w, cx),
            Unschedule => self.submit(Source::Button(DeskAction::Unschedule), w, cx),
            Undo | Redo => self.submit(
                Source::Button(if t == Undo {
                    DeskAction::Undo
                } else {
                    DeskAction::Redo
                }),
                w,
                cx,
            ),
            Date => unreachable!(),
        }
    }
}

// Gestures that don't belong to a single menu entry.
pub(super) const GUIDE: &[(&str, &str)] = &[
    ("命令面板", "Space  /  :  /  Ctrl Shift P"),
    ("新建窗口、关闭当前窗口", "Ctrl Shift N  /  Ctrl W"),
    ("切换浅色和深色", "Ctrl Shift T"),
    ("日、周、月、工作项、关系图、画布", "F5 – F10"),
    ("跳转日期", "date +2d  /  date 2026-12-18"),
    ("返回与前进", "Ctrl O  /  Ctrl I"),
    ("上一项、下一项", "K  /  J"),
    ("上一个、下一个日期", "H  /  L  或  ←  /  →"),
    ("前置、后续、回到今天", "G D  /  G R  /  G G"),
    ("搜索工作", "/  或  Space Space"),
    ("新建、改名、完成", "A  /  E  /  X"),
    ("查看详情、收起侧栏", "Enter  /  F4"),
    ("排期、截止、取消排期", "T  /  D  /  N"),
    ("选中可见的未完成工作", "%"),
    ("安排或移动时段", "Space A P"),
    ("多选、扩选、单独增减", "V  /  2 J  /  Ctrl 点击"),
    ("连续排期、整体改期", "选中后 Enter  /  M"),
    ("顺延选区", "plan +2d"),
    ("操作历史", "Ctrl H"),
    ("撤销、重做", "U  /  Shift U"),
    ("切换范围、管理工作环境", "Ctrl Shift S  /  Ctrl S"),
    ("会话、审阅计划", "Ctrl L  /  Ctrl P"),
    ("计划切换、逐行采纳", "[  ]  /  1 – 9"),
    ("复核、确认计划", "Enter  /  Ctrl Enter"),
    ("打开设置", "Ctrl ,"),
    ("选择会话模型", "Ctrl Shift M"),
    ("会话命令补全", "/  然后 Tab"),
    ("取消、退出", "Esc  /  Ctrl Q"),
];

impl Workbench {
    pub(super) fn tool(&self, t: Task, cx: &mut Context<Self>) -> Stateful<Div> {
        let (label, _, _, kind) = t.info();
        let tip = t.hint(&self.shown);
        let enabled = self.enabled(t);
        let mut b = control(label)
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
            })
            .child(icon(
                kind,
                if enabled {
                    colors().text
                } else {
                    colors().disabled
                },
            ));
        if enabled {
            b = b.on_click(cx.listener(move |app, _, w, cx| app.perform(t, w, cx)));
        } else {
            b = b.cursor_default();
        }
        b
    }
    pub(super) fn command_panel(&self, width: f32, height: f32, cx: &mut Context<Self>) -> Div {
        let p = self.palette.as_ref().unwrap();
        let small = width < 570.;
        let mut sections = row().gap_1().flex_none();
        for (page, label) in [
            (Panel::Actions, "命令"),
            (Panel::Log, "历史"),
            (Panel::Guide, "指南"),
        ] {
            let mut tab = control(label).child(label);
            if page == p.panel {
                tab = tab.bg(rgb(colors().select)).text_color(rgb(colors().sky));
            } else {
                tab = tab.on_click(cx.listener(move |app, _, w, cx| app.open_panel(page, w, cx)));
            }
            sections = sections.child(tab);
        }
        let context = if p.panel == Panel::Log {
            format!("{} · 本窗口", self.shown.scope_label())
        } else if self.nav.multi {
            format!("已选 {} 项", self.nav.marked.len())
        } else if self.page == Page::Board {
            self.shown.focus_title().unwrap_or_default().to_owned()
        } else {
            self.shown.scope_label().to_string()
        };
        let header = row()
            .flex_none()
            .h(px(40.))
            .child(sections)
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(colors().muted))
                    .child(context),
            )
            .child(
                control("close-panel")
                    .child(icon(Icon::Close, colors().muted))
                    .on_click(cx.listener(|app, _, w, cx| app.dismiss_palette(w, cx))),
            );
        let mut card = dialog(width)
            .p(px(if small { 10. } else { 16. }))
            .gap_2()
            .child(header);
        let mut rows: Vec<(Icon, String, String, String, bool)> = Vec::new();
        let commands = matches(&p.query);
        let mut hint = "↑ ↓  选择        Enter  执行        Esc  关闭";
        match p.panel {
            Panel::Actions => {
                card = card.child(
                    Input::new(&self.command_input)
                        .aria_label("搜索命令")
                        .bg(rgb(colors().bg))
                        .w_full(),
                );
                for t in &commands {
                    let (_, shortcut, aliases, kind) = t.info();
                    let on = self.enabled(*t);
                    rows.push((
                        kind,
                        t.label(&self.shown),
                        if on { shortcut } else { "不可用" }.to_string(),
                        aliases
                            .split_whitespace()
                            .next()
                            .unwrap_or_default()
                            .to_string(),
                        on,
                    ));
                }
                if !p.query.is_empty()
                    && let Some(t) = commands.get(p.selected)
                {
                    hint = match t {
                        Task::Date => "date +2d    /    date 2026-12-18",
                        Task::Schedule => "plan tomorrow    /    plan +2d",
                        Task::Add => "add 工作标题     ·     回车进入编辑",
                        Task::Rename => "rename 新标题     ·     回车进入编辑",
                        _ => hint,
                    }
                }
            }
            Panel::Log => {
                hint = "当前范围 · 本窗口   /   Enter 定位工作或计划";
                let mut actions = row().flex_none().gap_2();
                for t in [Task::Undo, Task::Redo] {
                    let mut b = self
                        .tool(t, cx)
                        .flex_1()
                        .min_w_0()
                        .justify_start()
                        .bg(rgb(colors().card))
                        .child(div().truncate().child(t.label(&self.shown)));
                    if !self.enabled(t) {
                        b = b.text_color(rgb(colors().muted));
                    }
                    actions = actions.child(b);
                }
                card = card.child(actions);
                for e in self.shown.history() {
                    rows.push((
                        if e.plan.is_some() {
                            Icon::Plan
                        } else {
                            Icon::Edit
                        },
                        e.label,
                        if e.undone { "已撤销" } else { "已提交" }.into(),
                        format!("#{}", e.seq),
                        true,
                    ));
                }
            }
            Panel::Guide => {
                hint = "工作台快捷键仅在没有编辑文字时生效";
                for &(label, shortcut) in GUIDE {
                    rows.push((
                        Icon::List,
                        label.into(),
                        shortcut.into(),
                        String::new(),
                        true,
                    ));
                }
            }
        }
        let panel = p.panel;
        let selected = p.selected;
        let row_h = if small && panel == Panel::Guide {
            60.
        } else {
            44.
        };
        let list_height = (height - 215.)
            .max(row_h)
            .min(440.)
            .min(row_h * rows.len() as f32);
        if rows.is_empty() {
            card = card.child(
                column()
                    .h(px(120.))
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(if panel == Panel::Log {
                        "这里还没有已提交的操作"
                    } else {
                        "没有找到这条命令"
                    })
                    .child(caption(if panel == Panel::Log {
                        "只记录本窗口、当前范围的可撤销操作。"
                    } else {
                        "试试 week、date +2d 或 add 工作标题"
                    })),
            );
        } else {
            let list = uniform_list(
                "command-results",
                rows.len(),
                cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let (kind, label, shortcut, alias, on) = &rows[i];
                            let active = i == selected;
                            let mut line = row()
                                .id(ElementId::named_usize("choice", i))
                                .h(px(row_h))
                                .w_full()
                                .px_3()
                                .rounded_md()
                                .bg(rgb(if active {
                                    colors().select
                                } else {
                                    colors().panel
                                }))
                                .text_color(rgb(if *on { colors().text } else { colors().muted }));
                            if panel != Panel::Guide {
                                let t = commands.get(i).copied();
                                line = line
                                    .child(icon(
                                        *kind,
                                        if active {
                                            colors().blue
                                        } else {
                                            colors().muted
                                        },
                                    ))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(colors().hover)))
                                    .on_click(cx.listener(move |app, _, w, cx| {
                                        if panel == Panel::Log {
                                            app.locate(i, w, cx);
                                        } else if let Some(t) = t {
                                            if let Some(p) = &mut app.palette
                                                && matches!(
                                                    t,
                                                    Task::Done
                                                        | Task::Unschedule
                                                        | Task::Undo
                                                        | Task::Redo
                                                )
                                                && parts(&p.query).1.is_empty()
                                            {
                                                p.query.clear();
                                            }
                                            app.perform(t, w, cx);
                                        }
                                    }));
                            }
                            if small && panel == Panel::Guide {
                                return line.child(
                                    column().gap_1().child(label.clone()).child(key(shortcut)),
                                );
                            }
                            line = line.child(div().flex_1().truncate().child(label.clone()));
                            if !small {
                                line = line.child(
                                    mono(alias.clone()).text_color(rgb(colors().muted)).mr_3(),
                                );
                            }
                            line.child(if panel == Panel::Log {
                                caption(shortcut.clone()).text_color(rgb(
                                    if shortcut == "已撤销" {
                                        colors().amber
                                    } else {
                                        colors().mint
                                    },
                                ))
                            } else {
                                key(shortcut)
                            })
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&p.scroll)
            .h(px(list_height))
            .w_full();
            card = card.child(list);
        }
        card = card.child(
            row()
                .flex_none()
                .border_t_1()
                .border_color(rgb(colors().rule))
                .pt_2()
                .child(
                    caption(p.warning.as_deref().unwrap_or(hint))
                        .text_color(rgb(if p.warning.is_some() {
                            colors().amber
                        } else {
                            colors().muted
                        }))
                        .truncate(),
                ),
        );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .justify_center()
            .pt(px(((height - 530.) * 0.32).max(10.)))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .id("dismiss-modal")
                    .bg(gpui_kit::rgba(colors().scrim))
                    .on_click(cx.listener(|app, _, w, cx| app.dismiss_palette(w, cx))),
            )
            .child(div().flex().flex_col().child(card.occlude()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_aliases_win_and_unknown_text_never_runs_a_shell() {
        assert_eq!(matches("plan tomorrow"), vec![Task::Schedule]);
        assert!(matches("workflow").is_empty());
        assert!(matches("a not-a-command").is_empty());
        assert_eq!(matches(":plan +2d")[0], Task::Schedule);
        assert_eq!(matches("plans")[0], Task::Plans);
        assert_eq!(matches("week")[0], Task::Week);
        assert_eq!(parts(":add 下一项 Work"), ("add", "下一项 Work"));
        assert!(matches("/ask").is_empty());
    }
    #[test]
    fn distinguish_today_from_the_selection_anchor() {
        let base = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let today = base.pred_opt().unwrap();
        assert_eq!(resolve_day("+1d", base, today), base.succ_opt());
        assert_eq!(resolve_day("tomorrow", base, today), Some(base));
        assert!(resolve_day("2027-02-29", base, today).is_none());
        assert!(resolve_day("+9223372036854775807d", base, today).is_none());
    }
}
