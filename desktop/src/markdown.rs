//! One daemon-backed workspace. Background reads never hold the window.
//! The calendar and graph share an atomic ViewCache. The inspector loads
//! its entire neighborhood from a separate, version-checked daily query.
mod edit;
mod navigation;
mod planning;
mod ui;

use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use chrono_tz::Tz;
use gpui_kit::{
    App, AppContext as _, Context, KeyBinding, ScrollStrategy, UniformListScrollHandle, Window,
    actions,
};
use mcbtodo_client::daemon_client::{
    self, DependencyDetails, TimerOperation, VaultWatchStatus, ViewCache,
};
use mcbtodo_client::model::{CalendarItem, Id, InboxSummary, time::DateSpan};
use mcbtodo_client::model::{TimerState, TimerStatus};
use mcbtodo_client::model::{TuiTheme, WorkspacePaths};

use self::navigation::{Location, Schedule, Slot, neighbors, restore_day};
mod palette;
use palette::Palette;

actions!(
    mcbtodo_desktop,
    [
        Quit,
        PrevDay,
        NextDay,
        PrevMonth,
        NextMonth,
        Today,
        Reload,
        Up,
        Down,
        First,
        Last,
        Open,
        Back,
        Board,
        NextLane,
        PlanOpen,
        PlanNew,
        PlanAppend,
        PlanUp,
        PlanDown,
        PlanPageUp,
        PlanPageDown,
        PlanToggle,
        PlanAdjust,
        PlanConfirm,
        PlanUndo,
        PlanReload,
        PlanCommit,
        PlanClose,
        PlanPrev,
        PlanNext,
        Agenda,
        Work,
        Graph,
        Review,
        Rename,
        Unschedule,
        Reopen,
        Undo,
        Link,
        Unlink,
        Prerequisite,
        Dependent,
        TimerToggle,
        TimerStop,
        Add,
        FollowUp,
        Capture,
        Inbox,
        FileItem,
        Due,
        ScheduleBlock,
        MoveBlock,
        PrevBlock,
        NextBlock,
        Done,
        Confirm,
        Unlock,
        Cancel,
        Revise,
        ClearDate,
        Dismiss
    ]
);

const CONTEXT: &str = "McbTodo";
const PLANNING: &str = "McbPlan";
const PLAN_INPUT: &str = "McbPlanInput";
const PLAN_CONFIRM: &str = "McbPlanConfirm";
const EDITING: &str = "McbEdit";
const CHOOSING: &str = "McbChooseBlock";

pub fn bind_keys(cx: &mut App) {
    macro_rules! bind {
        ($($action:ident: [$($key:literal),+]),+ $(,)?) => {
            cx.bind_keys([$($(KeyBinding::new($key, $action, Some(CONTEXT)),)+)+]);
        }
    }
    bind! {
        Board: ["w"], NextLane: ["tab"], PlanOpen: ["p"], PlanNew: ["z"],
        Quit: ["q", "cmd-q"], PrevDay: ["left","h"], NextDay: ["right","l"],
        PrevMonth: ["[","pageup"], NextMonth: ["]","pagedown"], Today: ["t"],
        Reload: ["r","f5"], Up: ["up","k"], Down: ["down","j"], Open: ["enter"],
        First: ["home"], Last: ["end"],
        Back: ["escape","ctrl-o"], Agenda: ["f7"], Work: ["f8"], Graph: ["f9"],
        Prerequisite: ["g d"], Dependent: ["g r"], TimerToggle: ["ctrl-t"], TimerStop: ["ctrl-shift-t"],
        Add: ["a"], FollowUp: ["f"], Capture: ["c"], Inbox: ["i"],
        FileItem: ["ctrl-enter"], Due: ["d"], ScheduleBlock: ["s"], MoveBlock: ["m"], Done: ["x"],
        Dismiss: ["ctrl-l"], Unlock:["u"],
        Review: ["v", "f6"], Rename: ["e"], Unschedule: ["n"], Reopen: ["o"],
        Undo: ["ctrl-z"], Link: ["b"], Unlink: ["shift-b"],
    }
    cx.bind_keys([
        KeyBinding::new("escape", PlanClose, Some(PLANNING)),
        KeyBinding::new("escape", PlanClose, Some(PLAN_CONFIRM)),
        KeyBinding::new("escape", PlanClose, Some(PLAN_INPUT)),
        KeyBinding::new("pageup", PlanPageUp, Some(PLANNING)),
        KeyBinding::new("pagedown", PlanPageDown, Some(PLANNING)),
        KeyBinding::new("pageup", PlanPageUp, Some(PLAN_CONFIRM)),
        KeyBinding::new("pagedown", PlanPageDown, Some(PLAN_CONFIRM)),
        KeyBinding::new("enter", PlanConfirm, Some(PLAN_INPUT)),
        KeyBinding::new("enter", PlanConfirm, Some(PLANNING)),
        KeyBinding::new("ctrl-enter", PlanCommit, Some(PLAN_CONFIRM)),
        KeyBinding::new("r", PlanReload, Some(PLANNING)),
        KeyBinding::new("u", PlanUndo, Some(PLANNING)),
        KeyBinding::new("space", PlanToggle, Some(PLANNING)),
        KeyBinding::new("j", PlanDown, Some(PLANNING)),
        KeyBinding::new("k", PlanUp, Some(PLANNING)),
        KeyBinding::new("up", PlanUp, Some(PLANNING)),
        KeyBinding::new("down", PlanDown, Some(PLANNING)),
        KeyBinding::new("left", PlanPrev, Some(PLANNING)),
        KeyBinding::new("right", PlanNext, Some(PLANNING)),
        KeyBinding::new("a", PlanAppend, Some(PLANNING)),
        KeyBinding::new("e", PlanAdjust, Some(PLANNING)),
        KeyBinding::new("enter", Confirm, Some(EDITING)),
        KeyBinding::new("escape", Cancel, Some(EDITING)),
        KeyBinding::new("ctrl-d", ClearDate, Some(EDITING)),
        KeyBinding::new("ctrl-e", Revise, Some(EDITING)),
        KeyBinding::new("up", PrevBlock, Some(CHOOSING)),
        KeyBinding::new("k", PrevBlock, Some(CHOOSING)),
        KeyBinding::new("down", NextBlock, Some(CHOOSING)),
        KeyBinding::new("j", NextBlock, Some(CHOOSING)),
        KeyBinding::new("enter", Confirm, Some(CHOOSING)),
        KeyBinding::new("escape", Cancel, Some(CHOOSING)),
    ]);
}

fn should_roll(live: Option<NaiveDate>, selected: NaiveDate, today: NaiveDate) -> bool {
    live == Some(selected) && selected != today
}

pub struct WorkspaceApp {
    paths: WorkspacePaths,
    timezone: Tz,
    workspace_zone: Tz,
    theme: TuiTheme,
    palette: Palette,
    day: NaiveDate,
    live_day: Option<NaiveDate>,
    cache: ViewCache,
    schedule: Schedule,
    location: Location,
    history: Vec<(NaiveDate, Location)>,
    details: Option<DependencyDetails>,
    inbox: Vec<InboxSummary>,
    board: planning::Board,
    review: Vec<mcbtodo_client::model::ReviewItem>,
    review_task: Option<gpui_kit::Task<()>>,
    review_error: Option<String>,
    review_counts: [usize; 3],
    inbox_task: Option<gpui_kit::Task<()>>,
    inbox_error: Option<String>,
    editor: Option<edit::Editor>,
    window_title: &'static str,
    notice: Option<edit::Notice>,
    pending: bool,
    load_error: Option<String>,
    watch: Option<VaultWatchStatus>,
    detail_error: Option<String>,
    timer: Option<TimerStatus>,
    timer_error: Option<String>,
    timer_task: Option<gpui_kit::Task<()>>,
    timer_writing: bool,
    viewport: gpui_kit::Size<gpui_kit::Pixels>,
    focus_handle: gpui_kit::FocusHandle,
    list_scroll: UniformListScrollHandle,
    edges_scroll: [UniformListScrollHandle; 2],
    // Replacing a task drops its receiver, even when returning to an earlier
    // selection before that selection's first request has finished.
    views_task: Option<gpui_kit::Task<()>>,
    detail_task: Option<gpui_kit::Task<()>>,
    _tick: gpui_kit::Task<()>,
}

impl WorkspaceApp {
    pub fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        paths: WorkspacePaths,
        timezone: Tz,
        workspace_zone: Tz,
        theme: TuiTheme,
        opening: crate::Opening,
    ) -> Self {
        let zone = if !opening.agenda {
            workspace_zone
        } else {
            timezone
        };
        let day = opening
            .date
            .unwrap_or_else(|| chrono::Utc::now().with_timezone(&zone).date_naive());
        let mut app = Self {
            paths,
            timezone,
            workspace_zone,
            theme,
            palette: Palette::for_choice(theme),
            day,
            live_day: opening.date.is_none().then_some(day),
            cache: ViewCache::default(),
            schedule: Schedule::default(),
            location: if opening.review {
                Location::Review(None)
            } else if opening.agenda {
                Location::Day(None)
            } else {
                Location::Board(0, None)
            },
            board: planning::Board::default(),
            history: Vec::new(),
            details: None,
            inbox: Vec::new(),
            review: Vec::new(),
            review_task: None,
            review_error: None,
            review_counts: [0; 3],
            inbox_task: None,
            inbox_error: None,
            editor: None,
            window_title: "",
            notice: None,
            pending: true,
            load_error: None,
            watch: None,
            detail_error: None,
            timer: None,
            timer_error: None,
            timer_task: None,
            timer_writing: false,
            viewport: window.viewport_size(),
            focus_handle: cx.focus_handle(),
            list_scroll: UniformListScrollHandle::new(),
            edges_scroll: Default::default(),
            views_task: None,
            detail_task: None,
            _tick: cx.spawn(async move |this, cx| {
                let mut poll_plans = false;
                loop {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    let Some(entity) = this.upgrade() else { break };
                    let paths = entity.update(cx, |app, cx| {
                        poll_plans = !poll_plans;
                        if poll_plans
                            && matches!(app.location, Location::Board(..))
                            && app.board.panel.is_none()
                        {
                            app.read_plans(cx);
                        }
                        if app.live_day.is_some()
                            && app.board.panel.is_none()
                            && !app.pending
                            && app.editor.is_none()
                            && matches!(
                                app.location,
                                Location::Board(..) | Location::Day(_) | Location::Review(_)
                            )
                        {
                            let today = app.today();
                            if should_roll(app.live_day, app.day, today) {
                                app.go_to_today(today, cx);
                            }
                        }
                        app.run_timer(TimerOperation::Status, cx);
                        app.paths.clone()
                    });
                    drop(entity);
                    let observed = cx
                        .background_spawn(
                            async move { daemon_client::vault_watch_status(&paths).ok() },
                        )
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        if app.pending {
                            return;
                        }
                        if observed.is_some()
                            && (app.watch != observed
                                || app.load_error.is_some()
                                || (matches!(app.location, Location::Board(..))
                                    && app.board.error.is_some()))
                        {
                            app.reload(cx);
                        } else if observed.is_none() && app.watch.take().is_some() {
                            cx.notify();
                        }
                    });
                }
            }),
        };
        app.reload(cx);
        window.focus(&app.focus_handle, cx);
        app
    }

    fn grid_start(&self) -> NaiveDate {
        let first = self.day.with_day(1).unwrap();
        first - chrono::Duration::days(i64::from(first.weekday().num_days_from_monday()))
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if matches!(self.location, Location::Board(..)) {
            // The workbench already contains the day's rows and write
            // revisions. Only build the six-week projection when requested.
            self.run_timer(TimerOperation::Status, cx);
            self.read_board(cx);
            self.read_plans(cx);
            return;
        }
        self.board.loading = None;
        self.board.data = None;
        if matches!(self.location, Location::Inbox(_)) {
            self.read_inbox(cx);
        }
        self.run_timer(TimerOperation::Status, cx);
        self.pending = true;
        self.load_error = None;
        let paths = self.paths.clone();
        let start = self.grid_start();
        let window = DateSpan::new(start, start + chrono::Duration::days(41)).unwrap();
        let request = daemon_client::view_request(&self.cache, self.timezone.name(), window);
        self.views_task = Some(cx.spawn(async move |this, cx| {
            // Sample before fetching. An edit during the read must still
            // invalidate it on the next probe.
            let (watch, result) = cx
                .background_spawn(async move {
                    let watch = daemon_client::vault_watch_status(&paths).ok();
                    (watch, daemon_client::fetch_view_update(&paths, request))
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.pending = false;
                let old = app.cache.version();
                match result.and_then(|update| update.apply(&mut app.cache)) {
                    Ok(()) => {
                        app.watch = watch;
                        if old != app.cache.version() || app.schedule.start != Some(start) {
                            app.schedule = Schedule::build(&app.cache, start, app.timezone);
                        }
                        if matches!(app.location, Location::Review(_)) {
                            app.read_review(cx);
                        } else if matches!(app.location, Location::Inbox(_) | Location::Board(..)) {
                            cx.notify();
                        } else {
                            app.locate(app.location, cx);
                        }
                    }
                    Err(err) => {
                        app.load_error = Some(err.to_string());
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }

    // The daily query and the date grid have independent versions. Finish
    // selecting the work UUID before asking for its editable revision.
    fn read_review(&mut self, cx: &mut Context<Self>) {
        let paths = self.paths.clone();
        let day = self.day;
        self.review_error = None;
        self.review_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { daemon_client::review(&paths, day) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.review_task = None;
                let Location::Review(previous) = app.location else {
                    return;
                };
                if app.day != day {
                    return;
                }
                let id = match result {
                    Ok(rows) => {
                        let id = previous
                            .filter(|id| rows.iter().any(|r| r.item.id == *id))
                            .or_else(|| rows.first().map(|r| r.item.id));
                        app.review_counts =
                            rows.iter()
                                .fold([0; 3], |[overdue, yesterday, unscheduled], row| {
                                    [
                                        overdue + usize::from(row.overdue),
                                        yesterday + usize::from(row.yesterday),
                                        unscheduled + usize::from(row.unscheduled),
                                    ]
                                });
                        app.review = rows;
                        id
                    }
                    Err(error) => {
                        app.review.clear();
                        app.review_error = Some(error.to_string());
                        None
                    }
                };
                app.locate(Location::Review(id), cx);
            });
        }));
        cx.notify();
    }

    fn rows(&self) -> &[usize] {
        self.schedule.day(self.day)
    }

    fn agenda_row(&self, index: usize) -> &CalendarItem {
        &self.cache.calendar()[self.rows()[index]]
    }

    fn selected_work(&self) -> Option<Id> {
        match self.location {
            Location::Board(..) => self.location.id().filter(|id| {
                self.board
                    .data
                    .as_ref()
                    .is_some_and(|b| b.revisions.contains_key(id))
            }),
            Location::Day(_) => self
                .location
                .id()
                .filter(|id| self.schedule.work.contains_key(id)),
            _ => self.location.id(),
        }
    }

    fn locate(&mut self, location: Location, cx: &mut Context<Self>) {
        let opened_board = matches!(location, Location::Board(..))
            && !matches!(self.location, Location::Board(..));
        if matches!(self.location, Location::Board(..)) && !matches!(location, Location::Board(..))
        {
            self.location = location;
            self.detail_task = None;
            self.details = None;
            self.reload(cx);
            return;
        }
        if !matches!(location, Location::Board(..)) {
            self.board.loading = None;
            self.board.data = None;
        }
        let opened_inbox =
            matches!(location, Location::Inbox(_)) && !matches!(self.location, Location::Inbox(_));
        let opened_review = matches!(location, Location::Review(_))
            && !matches!(self.location, Location::Review(_));
        if !matches!(location, Location::Review(_)) {
            self.review_task = None;
            self.review.clear();
        }
        self.location = match location {
            Location::Day(key) => {
                Location::Day(restore_day(self.rows(), self.cache.calendar(), key))
            }
            Location::Work(id) => {
                Location::Work(self.schedule.restore_work(self.cache.graph(), id))
            }
            graph => graph,
        };
        if opened_inbox {
            self.read_inbox(cx);
        }
        self.detail_task = None;
        self.detail_error = None;
        self.details = None;
        if opened_board {
            self.read_board(cx);
            self.read_plans(cx);
            return;
        }
        if opened_review {
            self.read_review(cx);
            return;
        }
        self.reveal();
        cx.notify();
        if self.board_summary().is_some() {
            return;
        }
        let Some(id) = self.selected_work() else {
            return;
        };
        let paths = self.paths.clone();
        self.detail_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { daemon_client::dependency_details(&paths, id) })
                .await;
            let _ = this.update(cx, |app, cx| {
                match result {
                    Ok(details) => {
                        if matches!(app.location, Location::Board(..))
                            && app.board.data.as_ref().and_then(|b| b.revisions.get(&id))
                                != Some(&details.revision)
                        {
                            app.detail_error = Some("工作项已变更，按 R 重新读取。".into());
                            cx.notify();
                            return;
                        }
                        if matches!(app.location, Location::Review(_))
                            && app
                                .index()
                                .is_none_or(|i| app.review[i].revision != details.revision)
                        {
                            app.detail_error = Some("工作项已变更，按 R 重新读取。".into());
                            cx.notify();
                            return;
                        }
                        if let Location::Graph { edge, .. } = &mut app.location
                            && !neighbors(&details).any(|row| Some(row.id) == *edge)
                        {
                            *edge = neighbors(&details).next().map(|row| row.id);
                        }
                        app.details = Some(details);
                        app.reveal();
                    }
                    Err(err) => app.detail_error = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
    }

    fn index(&self) -> Option<usize> {
        match self.location {
            Location::Board(lane, slot) => self.board.index(lane, slot?),
            Location::Review(id) => self.review.iter().position(|row| Some(row.item.id) == id),
            Location::Inbox(id) => self.inbox.iter().position(|row| Some(row.id) == id),
            Location::Day(key) => self
                .rows()
                .iter()
                .position(|&i| Some(Slot::from(&self.cache.calendar()[i])) == key),
            Location::Work(id) => self.schedule.work.get(&id?).copied(),
            Location::Graph { edge, .. } => {
                neighbors(self.details.as_ref()?).position(|r| Some(r.id) == edge)
            }
        }
    }

    fn reveal(&self) {
        let Some(index) = self.index() else { return };
        if let Location::Board(lane, _) = self.location {
            self.board.scroll[lane].scroll_to_item(index, ScrollStrategy::Nearest);
        } else if matches!(self.location, Location::Graph { .. }) {
            let split = self.details.as_ref().unwrap().prerequisites.len();
            let side = usize::from(index >= split);
            self.edges_scroll[side].scroll_to_item(index - split * side, ScrollStrategy::Nearest);
        } else {
            self.list_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    fn select_index(&mut self, i: usize, cx: &mut Context<Self>) {
        match self.location {
            Location::Board(lane, _) => self.select_board(lane, i, cx),
            Location::Day(_) if i < self.rows().len() => {
                self.locate(Location::Day(Some(self.agenda_row(i).into())), cx)
            }
            Location::Work(_) if i < self.cache.graph().len() => {
                self.locate(Location::Work(Some(self.cache.graph()[i].id)), cx)
            }
            Location::Review(_) if i < self.review.len() => {
                self.locate(Location::Review(Some(self.review[i].item.id)), cx)
            }
            Location::Inbox(_) if i < self.inbox.len() => {
                self.locate(Location::Inbox(Some(self.inbox[i].id)), cx)
            }
            Location::Graph { root, .. } => {
                if let Some(details) = &self.details
                    && let Some(row) = neighbors(details).nth(i)
                {
                    self.location = Location::Graph {
                        root,
                        edge: Some(row.id),
                    };
                    self.reveal();
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    fn today(&self) -> NaiveDate {
        let zone = if matches!(self.location, Location::Board(..) | Location::Review(_)) {
            self.workspace_zone
        } else {
            self.timezone
        };
        chrono::Utc::now().with_timezone(&zone).date_naive()
    }

    fn go_to_today(&mut self, today: NaiveDate, cx: &mut Context<Self>) {
        self.select_day(today, cx);
        self.live_day = Some(today);
    }

    fn select_day(&mut self, day: NaiveDate, cx: &mut Context<Self>) {
        self.live_day = None;
        let old = self.grid_start();
        self.history.clear();
        self.day = day;
        if let Location::Board(lane, _) = self.location {
            self.location = Location::Board(lane, None);
            self.details = None;
            self.detail_task = None;
            self.board.data = None;
            if old == self.grid_start() {
                self.read_board(cx);
            }
        } else if matches!(self.location, Location::Review(_)) {
            self.review.clear();
            self.details = None;
            self.detail_task = None;
            self.location = Location::Review(None);
            if old == self.grid_start() {
                self.read_review(cx);
            }
        } else {
            self.locate(Location::Day(None), cx);
        }
        if old != self.grid_start() {
            self.reload(cx);
        }
    }

    fn horizontal(&mut self, right: bool, cx: &mut Context<Self>) {
        if matches!(self.location, Location::Graph { .. }) {
            if let Some(details) = &self.details {
                if right && !details.dependents.is_empty() {
                    self.select_index(details.prerequisites.len(), cx);
                } else if !right && !details.prerequisites.is_empty() {
                    self.select_index(0, cx);
                }
            }
        } else {
            self.select_day(
                self.day + chrono::Duration::days(if right { 1 } else { -1 }),
                cx,
            );
        }
    }

    fn len(&self) -> usize {
        match self.location {
            Location::Graph { .. } => self
                .details
                .as_ref()
                .map_or(0, |d| d.prerequisites.len() + d.dependents.len()),
            Location::Board(lane, _) => self.board.len(lane),
            Location::Day(_) => self.rows().len(),
            Location::Work(_) => self.cache.graph().len(),
            Location::Inbox(_) => self.inbox.len(),
            Location::Review(_) => self.review.len(),
        }
    }

    fn show_graph(&mut self, id: Id, cx: &mut Context<Self>) {
        self.history.push((self.day, self.location));
        let edge = self
            .details
            .as_ref()
            .filter(|d| d.item.id == id)
            .and_then(|d| neighbors(d).next())
            .map(|r| r.id);
        let next = Location::Graph { root: id, edge };
        self.edges_scroll = Default::default();
        if !matches!(self.location, Location::Board(..))
            && self.details.as_ref().is_some_and(|d| d.item.id == id)
        {
            self.location = next;
            cx.notify();
        } else {
            self.locate(next, cx);
        }
    }

    fn run_timer(&mut self, operation: TimerOperation, cx: &mut Context<Self>) {
        let status = operation == TimerOperation::Status;
        if self.timer_writing || status && self.timer_task.is_some() {
            return;
        }
        self.timer_writing = !status;
        let paths = self.paths.clone();
        self.timer_task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { daemon_client::timer(&paths, operation) })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.timer_task = None;
                app.timer_writing = false;
                match result {
                    Ok(status) => {
                        app.timer = Some(status);
                        app.timer_error = None;
                    }
                    Err(err) => app.timer_error = Some(err.to_string()),
                }
                cx.notify();
            });
        }));
    }
}
