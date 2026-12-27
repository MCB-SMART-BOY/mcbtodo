//! Navigation never submits an edit. Only the serial worker can change the
//! displayed civil day, scope or shared plan.
use super::*;
use chrono::{Days, Months, NaiveDate};
use mcbtodo_domain::WorkItemStatus;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Today,
    Week,
    Month,
    Items,
    Graph,
    Inbox,
    Journal,
    Library,
    Center,
    History,
}

impl Page {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Today => "今日工作台",
            Self::Week => "周历",
            Self::Month => "月历",
            Self::Items => "工作项",
            Self::Graph => "关系图",
            Self::Journal => "手账",
            Self::Library => "目录与集合",
            Self::Inbox => "收件箱",
            Self::Center => "任务中心",
            Self::History => "操作历史",
        }
    }
    pub(super) fn calendar(self) -> bool {
        matches!(self, Self::Week | Self::Month)
    }
    pub(super) fn resource(self) -> bool {
        matches!(self, Self::Journal | Self::Library)
    }
    pub(super) fn work(self) -> bool {
        matches!(
            self,
            Self::Today | Self::Week | Self::Month | Self::Items | Self::Graph | Self::Center
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Filter {
    All,
    Active,
    Unscheduled,
    Blocked,
    Completed,
    Ready,
    Agent,
    Running,
    Review,
    Morning,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Sort {
    #[default]
    Original,
    Due,
    Start,
    Title,
    Group,
}
impl Sort {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Original => "默认",
            Self::Due => "截止",
            Self::Start => "开始",
            Self::Title => "标题",
            Self::Group => "归属和状态",
        }
    }
    fn next(self) -> Self {
        match self {
            Self::Original => Self::Due,
            Self::Due => Self::Start,
            Self::Start => Self::Title,
            Self::Title => Self::Group,
            Self::Group => Self::Original,
        }
    }
}

impl Filter {
    fn next(self, reverse: bool) -> Self {
        use Filter::*;
        let filters = [
            All,
            Active,
            Unscheduled,
            Blocked,
            Completed,
            Ready,
            Agent,
            Running,
            Review,
            Morning,
        ];
        let index = filters.iter().position(|&f| f == self).unwrap_or(0);
        filters[(index + if reverse { filters.len() - 1 } else { 1 }) % filters.len()]
    }
    fn matches(self, row: &Row) -> bool {
        match self {
            Self::All => true,
            Self::Active => row.item.status.is_active() && !row.item.inbox,
            Self::Morning => row.overdue || row.unscheduled,
            Self::Unscheduled => {
                !row.item.inbox && row.item.status.is_active() && row.item.block.is_none()
            }
            Self::Blocked => row.item.status.is_active() && !row.ready,
            Self::Completed => row.item.status == WorkItemStatus::Completed,
            Self::Ready => row.item.status.is_active() && row.ready,
            Self::Agent => matches!(
                row.item.execution.assignment.executor,
                Some(mcbtodo_domain::workspace::Performer::Agent(_))
            ),
            Self::Running | Self::Review => {
                use mcbtodo_domain::workspace::RunStatus;
                let status = if self == Self::Running {
                    RunStatus::Running
                } else {
                    RunStatus::PendingReview
                };
                row.item
                    .execution
                    .runs
                    .last()
                    .is_some_and(|run| run.status == status)
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Visit {
    page: Page,
    lane: usize,
    date: Option<NaiveDate>,
    focus: Option<Id>,
    filter: Filter,
    sort: Sort,
    query: String,
    successors: bool,
    relative: Option<Id>,
}

pub(super) enum PendingDay {
    History { forward: bool, from: Visit },
    Jump { from: Visit, page: Page },
}

impl Ui {
    pub(super) fn daily_groups(desk: &Desk) -> [Vec<usize>; 3] {
        let mut groups = desk.group_indices();
        for group in &mut groups {
            group.retain(|&i| {
                let w = &desk.view.rows[i].item;
                w.status.is_active() && !w.inbox
            });
        }
        groups
    }

    pub(super) fn filter_name(&self) -> &'static str {
        match self.item_filter {
            Filter::All => "全部",
            Filter::Active => "未完成",
            Filter::Unscheduled => "待安排",
            Filter::Blocked => "受阻",
            Filter::Completed => "已完成",
            Filter::Ready => "可执行",
            Filter::Agent => "Agent",
            Filter::Running => "执行中",
            Filter::Review => "待复核",
            Filter::Morning => "逾期或未排期",
        }
    }

    pub(super) fn reset_navigation(&mut self) {
        self.canvas = Default::default();
        self.sort = Sort::default();
        self.back.clear();
        self.forward.clear();
        self.restoring = None;
        self.items.clear();
        self.query.clear();
        self.item_filter = Filter::All;
        self.page = Page::Today;
        self.item_index = 0;
        self.inbox = Default::default();
        self.tasks = Default::default();
        self.search = None;
        self.chats = Default::default();
        self.mouse = calendar::Mouse::new(&self.desk);
        self.batch = Default::default();
        self.library.reset(&self.desk);
        self.history_index = 0;
        self.inspect = false;
        self.prefix = false;
    }

    // Explicit navigation and receipts refer to a specific work. Keep a
    // previous search only if the destination would still be selectable.
    pub(super) fn reveal_item(&mut self, focus: Option<Id>) {
        if let Some(id) = focus
            && let Some(row) = self.desk.view.rows.iter().find(|r| r.item.id == id)
            && (!self.item_filter.matches(row)
                || !palette::matches(row, &self.query.to_lowercase()))
        {
            self.query.clear();
            self.item_filter = Filter::All;
        }
    }

    pub(super) fn rebuild(&mut self, focus: Option<Id>) {
        let view = &self.desk.view;
        self.items.clear();
        if self.page.calendar() {
            self.items = calendar::day_indices(&self.desk);
            self.day_count = self.items.len();
            let mut unscheduled: Vec<_> = view
                .rows
                .iter()
                .enumerate()
                .filter(|(_, r)| {
                    !r.item.inbox
                        && r.item.status.is_active()
                        && r.item.block.is_none()
                        && r.item.due != Some(view.date)
                })
                .map(|(i, _)| i)
                .collect();
            unscheduled.sort_by_key(|&i| {
                let due = view.rows[i].item.due;
                (due.is_none(), due, !view.rows[i].ready)
            });
            self.items.extend(unscheduled);
            calendar::filter_items(self);
        } else if self.page.work() && self.page != Page::Today {
            let query = self.query.to_lowercase();
            self.items
                .extend(view.rows.iter().enumerate().filter_map(|(i, row)| {
                    let show = match self.page {
                        Page::Items => {
                            self.item_filter.matches(row) && palette::matches(row, &query)
                        }
                        Page::Graph => !row.item.inbox,
                        Page::Center => items::tasks::visible(&self.tasks, &self.desk, row),
                        _ => false,
                    };
                    show.then_some(i)
                }));
            if self.page == Page::Items {
                match self.sort {
                    Sort::Original => {}
                    Sort::Due => self.items.sort_by_key(|&i| {
                        let due = view.rows[i].item.due;
                        (due.is_none(), due)
                    }),
                    Sort::Start => self.items.sort_by_key(|&i| {
                        let start = view.rows[i].item.blocks().map(|b| b.start).min();
                        (start.is_none(), start)
                    }),
                    Sort::Title => self
                        .items
                        .sort_by_cached_key(|&i| view.rows[i].item.title.to_lowercase()),
                    Sort::Group => self.items.sort_by_key(|&i| {
                        let item = &view.rows[i].item;
                        (item.home, item.status as u8)
                    }),
                }
            }
            if self.page == Page::Center {
                self.items.sort_by_key(|&i| {
                    std::cmp::Reverse(
                        view.rows[i]
                            .item
                            .execution
                            .runs
                            .last()
                            .map(|run| run.started),
                    )
                });
            }
        }
        let view = &self.desk.view;
        self.item_index = self
            .items
            .iter()
            .position(|&i| Some(view.rows[i].item.id) == focus)
            .unwrap_or_else(|| self.item_index.min(self.items.len().saturating_sub(1)));
        if self.lane != PLAN {
            self.desk.focus = self.focus();
        }
    }

    fn edges(&self) -> &[Id] {
        self.row().map_or(&[], |r| {
            if self.successors {
                &r.dependents
            } else {
                &r.requires
            }
        })
    }
    pub(super) fn relative(&self) -> Option<Id> {
        (self.page == Page::Graph)
            .then(|| self.edges().get(self.neighbor).copied())
            .flatten()
    }
    pub(super) fn keep_relative(&mut self, id: Option<Id>) {
        self.neighbor = self
            .edges()
            .iter()
            .position(|&other| Some(other) == id)
            .unwrap_or_default();
    }

    pub(super) fn visit(&self) -> Visit {
        Visit {
            page: self.page,
            lane: self.lane,
            date: self.desk.pinned_date(),
            focus: self.focus(),
            query: self.query.clone(),
            filter: self.item_filter,
            sort: self.sort,
            successors: self.successors,
            relative: self.relative(),
        }
    }
    pub(super) fn remember(&mut self, visit: Visit) {
        if !visit.page.work() || visit.lane == PLAN {
            return;
        }
        if self.back.last() != Some(&visit) {
            if self.back.len() >= 100 {
                self.back.remove(0);
            }
            self.back.push(visit);
        }
        self.forward.clear();
    }
    pub(super) fn restore(&mut self, visit: Visit) {
        self.page = visit.page;
        self.lane = visit.lane;
        self.item_filter = visit.filter;
        self.sort = visit.sort;
        self.query = visit.query;
        self.successors = visit.successors;
        self.inspect = false;
        self.retain_focus(visit.focus);
        self.sync_filter();
        self.rebuild(visit.focus);
        self.keep_relative(visit.relative);
    }
    // Commit the history movement only after the resident accepted the
    // requested date. Reconnect never completes an abandoned navigation.
    pub(super) fn finish_travel(&mut self, forward: bool, from: Visit) {
        let (source, destination) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        if let Some(to) = source.pop() {
            if from.page.work() && from.lane != PLAN {
                destination.push(from);
            }
            self.restore(to);
        }
    }

    fn travel(&mut self, forward: bool) -> Action {
        if self.page.resource()
            && let Some(action) = library::history(self, forward)
        {
            return action;
        }
        let Some(to) = (if forward {
            self.forward.last()
        } else {
            self.back.last()
        }) else {
            self.feedback = Some(
                if forward {
                    "没有更后的位置"
                } else {
                    "没有更早的位置"
                }
                .into(),
            );
            return Action::Draw;
        };
        let from = self.visit();
        if to.date != self.desk.pinned_date() {
            if self.offline.is_some() {
                return Action::Draw;
            }
            self.restoring = Some(PendingDay::History { forward, from });
            return Action::control(DeskAction::Day(to.date));
        }
        self.finish_travel(forward, from);
        Action::Draw
    }

    pub(super) fn request_day(&mut self, date: Option<NaiveDate>, page: Page) -> Action {
        if self.offline.is_some() {
            self.error = Some("换日需要连接工作区，按 F5 重连".into());
            return Action::Draw;
        }
        self.restoring = Some(PendingDay::Jump {
            from: self.visit(),
            page,
        });
        Action::control(DeskAction::Day(date))
    }

    pub(super) fn finish_day(&mut self, pending: PendingDay) {
        match pending {
            PendingDay::History { forward, from } => self.finish_travel(forward, from),
            PendingDay::Jump { from, page } => {
                let focus = from.focus;
                if from.date != self.desk.pinned_date() || from.page != page {
                    self.remember(from);
                }
                if self.page != page {
                    self.activate(page, focus);
                }
            }
        }
    }

    pub(super) fn open(&mut self, page: Page) -> Action {
        if page.calendar()
            && !self.page.calendar()
            && self.lane != PLAN
            && let Some(row) = self.row()
            && let Some(block) = calendar::segments::selected(self, row)
            && row.item.due != Some(self.desk.view.date)
            && !calendar::scheduled_today(&self.desk, row)
        {
            let date = block.start.with_timezone(&self.desk.zone).date_naive();
            return self.request_day(Some(date), page);
        }
        if self.page != page {
            self.remember(self.visit());
        }
        self.activate(page, self.focus())
    }

    fn activate(&mut self, page: Page, focus: Option<Id>) -> Action {
        self.mouse.reset();
        if page != Page::Graph {
            self.canvas = Default::default();
        }
        if self.lane == PLAN {
            self.lane = self.filter;
        }
        self.page = page;
        if page == Page::Items {
            self.reveal_item(focus);
        }
        self.run_index = 0;
        self.run_scroll = 0;
        self.inspect = false;
        self.neighbor = 0;
        self.item_index = 0;
        self.feedback = None;
        self.history_index = 0;
        self.retain_focus(focus);
        self.sync_filter();
        self.rebuild(focus);
        match page {
            Page::Center => items::tasks::open(self),
            Page::Journal | Page::Library => library::open(self),
            Page::Inbox => self.load_inbox(),
            _ => Action::Draw,
        }
    }

    fn graph_key(&mut self, code: KeyCode) -> Option<Action> {
        use KeyCode::*;
        if !self.inspect
            && let Some(action) = canvas::key(self, code)
        {
            return Some(action);
        }
        match code {
            Left | Right | Tab | BackTab | Char('h' | 'l') => {
                self.successors = match code {
                    Tab | BackTab => !self.successors,
                    _ => matches!(code, Right | Char('l')),
                };
                self.neighbor = 0;
            }
            Enter => {
                if let Some(id) = self.relative()
                    && let Some(i) = self
                        .items
                        .iter()
                        .position(|&i| self.desk.view.rows[i].item.id == id)
                {
                    self.remember(self.visit());
                    self.item_index = i;
                    self.desk.focus = Some(id);
                    self.neighbor = 0;
                } else {
                    self.feedback = Some("此方向没有可打开的关联工作".into());
                }
            }
            Up | Down | Home | End | Char('j' | 'k') | PageUp | PageDown => {
                let len = self.edges().len();
                super::super::workbench::move_cursor(&mut self.neighbor, len, code);
            }
            _ => return None,
        }
        Some(Action::Draw)
    }

    fn shift_day(&mut self, forward: bool, page: bool) -> Action {
        let day = self.desk.view.date;
        let next = if page && self.page == Page::Month {
            if forward {
                day.checked_add_months(Months::new(1))
            } else {
                day.checked_sub_months(Months::new(1))
            }
        } else {
            let step = Days::new(if page && self.page == Page::Week {
                7
            } else {
                1
            });
            if forward {
                day.checked_add_days(step)
            } else {
                day.checked_sub_days(step)
            }
        };
        if let Some(date) = next {
            return self.request_day(Some(date), self.page);
        }
        Action::Draw
    }

    fn history_key(&mut self, code: KeyCode) -> Action {
        let history = self.desk.history();
        if code == KeyCode::Enter
            && let Some(entry) = history.get(self.history_index)
        {
            if let Some(plan) = entry.plan {
                return Action::control(DeskAction::Plan(plan));
            }
            if let Some(id) = entry.item {
                if self
                    .desk
                    .view
                    .rows
                    .iter()
                    .any(|r| r.item.id == id && calendar::visible(r))
                {
                    return self.activate(Page::Items, Some(id));
                }
                self.feedback = Some("这项工作已不在当前范围".into());
            }
        } else {
            super::super::workbench::move_cursor(&mut self.history_index, history.len(), code);
        }
        Action::Draw
    }

    pub(super) fn route(&mut self, key: KeyEvent) -> Action {
        use KeyCode::*;
        self.feedback = None;
        let code = key.code;
        let plan = self.lane == PLAN;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        if !plan
            && self.page == Page::Items
            && !self.inspect
            && let Some(action) = batch::key(self, key)
        {
            return action;
        }
        if !plan
            && self.page == Page::Center
            && let Some(action) = items::tasks::key(self, key)
        {
            return action;
        }
        if !plan
            && (self.page.calendar() || self.page == Page::Today)
            && let Some(action) = calendar::key(self, key)
        {
            return action;
        }
        if std::mem::take(&mut self.prefix) {
            return match code {
                Char('g') if self.page == Page::Journal => library::today(self),
                Char('g') => self.request_day(None, self.page),
                Char('d' | 'r') => {
                    self.successors = code == Char('r');
                    self.open(Page::Graph)
                }
                _ => Action::Draw,
            };
        }
        match code {
            F(1) | Char('?') => {
                self.help = true;
                self.viewport = Default::default();
                return Action::Draw;
            }
            #[cfg(target_os = "linux")]
            Char('O') => {
                if !self.desk.is_owner()
                    || self.desk.session_id().is_some()
                    || std::env::var_os("MCB_SESSION").is_some()
                {
                    self.error = Some("仅本机库主可另开工作区".into());
                } else if self.library.unsaved()
                    || self.desk.confirm
                    || self.desk.pending_write().is_some()
                    || self.desk.write_needs_refresh()
                    || self.desk.drafting()
                {
                    self.error = Some("先保存编辑、处理确认并核对写入回执".into());
                } else {
                    return Action::Window(windows::Change::Choose);
                }
                return Action::Draw;
            }
            F(2) => return accounts::open(self, 0),
            F(3) => return accounts::open(self, 5),
            Char(',') if ctrl => return accounts::open(self, 5),
            F(6) => return self.open(Page::Week),
            F(7) => return self.open(Page::Month),
            F(8) => return self.open(Page::Items),
            F(9) => return self.open(Page::Graph),
            Char('o') if ctrl => return self.travel(false),
            Char('i') if ctrl => return self.travel(true),
            Left | Right if alt => return self.travel(code == Right),
            Char('p' | 'P') if ctrl && key.modifiers.contains(KeyModifiers::SHIFT) => {
                return self.open_picker(false);
            }
            Char('k') if ctrl => return search::open(self),
            Char('s') if ctrl && !self.chat && !key.modifiers.contains(KeyModifiers::SHIFT) => {
                return self.open(Page::Library);
            }
            Char('G') if !plan && self.page == Page::Graph => return library::graph(self),
            Char('+' | '-') if !plan && self.page == Page::Graph && !self.inspect => {
                return canvas::zoom(self, code == Char('+'));
            }
            Char('C') if !ctrl && !alt => return self.switch_appearance(),
            Char('t' | 'T') if ctrl && key.modifiers.contains(KeyModifiers::SHIFT) => {
                return self.switch_appearance();
            }
            Char('b') if ctrl => {
                self.collapsed = !self.collapsed;
                return Action::Draw;
            }
            Char('h') if ctrl => return self.open(Page::History),
            Char('g') if ctrl && !plan && self.page == Page::Journal => {
                return library::today(self);
            }
            Char('g') if ctrl && !plan => return self.request_day(None, self.page),
            Char('y' | 'Y') if (ctrl || alt) && !plan && self.page.resource() => {
                return if key.kind == KeyEventKind::Press {
                    library::copy(self, alt)
                } else {
                    Action::Draw
                };
            }
            Char('z' | 'y') if ctrl && !plan => {
                return self.replay(
                    code == Char('y') || key.modifiers.contains(KeyModifiers::SHIFT),
                    key.kind,
                );
            }
            Char('p' | 'l' | 's') if ctrl => return self.navigate(key),
            _ if ctrl || alt => return Action::Draw,
            _ if !plan
                && self.page == Page::Library
                && matches!(code, Char(' ' | 'E' | '+' | '-' | 'P')) =>
            {
                if let Some(act) = library::directory_key(self, code) {
                    return act;
                }
                if code == Char(' ') {
                    return self.open_picker(false);
                }
            }
            Char('z')
                if !plan && (self.page == Page::Graph || self.inspect && self.page.work()) =>
            {
                return library::sources(self);
            }
            Char('Z') if !plan && self.page == Page::Graph => return library::collections(self),
            Char(':') => return self.open_picker(false),
            Char(' ') if !plan => return self.open_picker(false),
            Char('B') => return self.open(Page::Inbox),
            Char('J') => return self.open(Page::Journal),
            Char('L') => return self.open(Page::Library),
            Char('T') => return self.open(Page::Center),
            Char('H') => return self.open(Page::History),
            Char('Y') => return items::activity::open(self),
            Char('I') if !plan && self.page == Page::Items => return self.load_inbox(),
            Char('M') if !plan && self.page == Page::Items && self.inspect => {
                return inbox::filed(self);
            }
            Char('0') => return self.open(Page::Today),
            Char('i') if !plan && !self.inspect && self.page == Page::Graph => {
                return self.graph_key(code).unwrap_or(Action::Draw);
            }
            Char('i' | 'p') if !plan && self.page == Page::Journal => {
                return library::key(self, key).unwrap_or(Action::Draw);
            }
            Char('s' | 'p' | 'i' | 'c' | 'z') => return self.navigate(key),
            Char('/') if !plan && self.page != Page::Today => return self.open_picker(true),
            Char('w') if plan && self.desk.plan.is_some() => {
                self.detail = true;
                self.comparing = true;
                self.viewport = Default::default();
                return Action::Draw;
            }
            Char('o') if plan => {
                let target = self
                    .desk
                    .plan
                    .as_ref()
                    .and_then(|p| p.rows.get(self.selected[PLAN]))
                    .map(|r| r.id);
                if let Some(id) = target
                    && self
                        .desk
                        .view
                        .rows
                        .iter()
                        .any(|r| r.item.id == id && calendar::visible(r))
                {
                    return self.activate(Page::Items, Some(id));
                }
                self.feedback = Some("此项尚未创建或不在当前范围".into());
                return Action::Draw;
            }
            Char('1'..='9' | ' ' | 'e') if plan && self.plan_unresolved() => {
                self.error = Some("计划回执待核对，请先用 /plan 重读".into());
                return Action::Draw;
            }
            Char(n @ '1'..='9')
                if plan
                    && key.kind == KeyEventKind::Press
                    && self
                        .desk
                        .plan
                        .as_ref()
                        .is_some_and(|p| p.status == PlanStatus::Draft) =>
            {
                let i = n as usize - '1' as usize;
                if i < self.len(PLAN) {
                    self.selected[PLAN] = i;
                    return Action::control(DeskAction::Toggle(i));
                }
                return Action::Draw;
            }
            _ if plan => return self.navigate(key),
            _ => {}
        }
        if self.page.resource()
            && let Some(action) = library::key(self, key)
        {
            return action;
        }
        if code == Esc && self.page != Page::Today {
            if self.page == Page::Items
                && (!self.query.is_empty() || self.item_filter != Filter::All)
            {
                self.query.clear();
                self.item_filter = Filter::All;
                self.rebuild(self.focus());
                return Action::Draw;
            }
            if !self.back.is_empty() {
                return self.travel(false);
            }
            return self.open(Page::Today);
        }
        if self.page == Page::Inbox {
            return self.inbox_key(key);
        }
        if self.page == Page::History {
            return self.history_key(code);
        }
        if self.page == Page::Center {
            match code {
                Char('n' | 'x' | 'e' | 't' | 'm' | '+' | 'd' | 'a') => {
                    self.feedback = Some("按 F8 编辑工作 · A 指派 · R 记录与复核".into());
                    return Action::Draw;
                }
                Left | Right | PageUp | PageDown if !self.inspect => return Action::Draw,
                Left | Right => {
                    let count = self.row().map_or(0, |r| r.item.execution.runs.len());
                    self.run_index = if code == Right {
                        (self.run_index + 1).min(count.saturating_sub(1))
                    } else {
                        self.run_index.saturating_sub(1)
                    };
                    self.run_scroll = 0;
                    return Action::Draw;
                }
                PageUp | PageDown => {
                    let (offset, height) = self.run_window.get();
                    let step = height.saturating_sub(1).max(1);
                    self.run_scroll = if code == PageDown {
                        offset.saturating_add(step)
                    } else {
                        offset.saturating_sub(step)
                    };
                    return Action::Draw;
                }
                Up | Down | Home | End | Char('j' | 'k') => {
                    self.run_index = 0;
                    self.run_scroll = 0;
                }
                _ => {}
            }
        }
        if self.page.resource() {
            return Action::Draw;
        }
        if self.page != Page::Center && (self.page != Page::Graph || self.inspect) {
            match code {
                Char('b') => return items::tasks::prepare(self),
                Char('A') => return items::tasks::assign(self),
                Char('R') => return items::tasks::record(self),
                _ => {}
            }
        }
        if self.page == Page::Graph
            && !self.inspect
            && matches!(code, Char('n' | 'x' | 'e' | 't' | 'm' | '+' | 'd'))
        {
            self.feedback = Some("F4 打开中心工作详情后操作 · Enter 跟随关联工作".into());
            return Action::Draw;
        }
        if self.page == Page::Graph
            && self.inspect
            && matches!(
                code,
                Enter
                    | Up
                    | Down
                    | Left
                    | Right
                    | Home
                    | End
                    | PageUp
                    | PageDown
                    | Tab
                    | BackTab
                    | Char('h' | 'j' | 'k' | 'l')
            )
        {
            if code == Enter {
                self.inspect = false;
            }
            return Action::Draw;
        }
        if self.page == Page::Graph
            && let Some(action) = self.graph_key(code)
        {
            return action;
        }
        match code {
            Char('n')
                if self.page.calendar()
                    && !self.inspect
                    && self.row().is_some_and(|r| {
                        r.item.block.is_some() && !calendar::scheduled_today(&self.desk, r)
                    }) =>
            {
                self.error = Some("排期在其他日期，按 Enter 核对详情后再取消".into());
                Action::Draw
            }
            Char('g') => {
                self.prefix = true;
                Action::Draw
            }
            Char('U' | 'u') => self.replay(code == Char('U'), key.kind),
            Char('1'..='3') => {
                if self.page != Page::Today {
                    self.open(Page::Today);
                }
                self.navigate(key)
            }
            Char('h' | 'l') | PageUp | PageDown => {
                self.shift_day(matches!(code, Char('l') | PageDown), true)
            }
            Left | Right if self.page.calendar() => self.shift_day(code == Right, false),
            Char('S') if self.page == Page::Items => {
                self.sort = self.sort.next();
                self.rebuild(self.focus());
                Action::Draw
            }
            Tab | BackTab if self.page == Page::Items => {
                self.item_filter = self.item_filter.next(code == BackTab);
                let focus = self.focus();
                self.item_index = 0;
                self.rebuild(focus);
                Action::Draw
            }
            Tab | BackTab if self.page.calendar() => {
                let day_count = self.day_count;
                self.item_index = if self.item_index < day_count && day_count < self.items.len() {
                    day_count
                } else {
                    0
                };
                self.desk.focus = self.focus();
                Action::Draw
            }
            Up | Down | Home | End | Char('j' | 'k') if self.page != Page::Today => {
                super::super::workbench::move_cursor(&mut self.item_index, self.items.len(), code);
                self.desk.focus = self.focus();
                Action::Draw
            }
            Enter if self.page != Page::Today => {
                self.inspect = !self.inspect;
                Action::Draw
            }
            Char('x' | 't' | 'm' | '+' | 'e' | 'd' | 'n')
                if self.row().is_some_and(|r| !r.item.status.is_active()) =>
            {
                self.error = Some("这项工作已结束".into());
                Action::Draw
            }
            _ => self.navigate(key),
        }
    }

    fn switch_appearance(&mut self) -> Action {
        let theme = Theme::workstation(session::no_color_requested());
        if theme == theme.with_light_surface(true) {
            self.feedback = Some("当前终端使用 ANSI 或无彩模式，保留原配色".into());
        } else {
            self.light = !self.light;
        }
        Action::Draw
    }

    pub(super) fn replay(&mut self, redo: bool, kind: KeyEventKind) -> Action {
        if kind != KeyEventKind::Press {
            return Action::Draw;
        }
        if redo && self.desk.can_redo() {
            return Action::control(DeskAction::Redo);
        }
        if !redo && self.desk.can_undo() {
            return Action::control(DeskAction::Undo);
        }
        self.error = Some(
            if redo {
                "此范围没有可重做的操作"
            } else {
                "此范围没有可撤回的操作"
            }
            .into(),
        );
        Action::Draw
    }
}
