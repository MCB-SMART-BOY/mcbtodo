mod calendar;
mod calendar_async;
mod clipboard;
mod command;
mod creation;
mod daemon_views;
mod daily;
mod deadline;
mod deadline_io;
#[cfg(unix)]
mod desk;
mod graph;
mod inspector;
mod keymap;
mod markdown;
mod picker;
mod proposal_review;
mod registry;
mod render;
mod review;
mod saved_views;
mod screen_data;
mod screen_model;
mod session;
mod settings;
#[cfg(target_os = "linux")]
mod setup;
mod task_workspace;
mod theme;
mod time_block;
mod timeline;
mod undo;
mod watch;
#[cfg(target_os = "linux")]
pub use setup::choose_workspace;
mod work_item_batch;
mod work_item_edit;
mod work_query;
mod workbench;
mod workflow;
mod workspace;

#[cfg(unix)]
pub use desk::{run_week, run_workspace, run_workspace_with_options};
pub use session::{TuiOptions, TuiStart, repair_config, run, run_with_options};

/// Check an optional keymap without initializing a terminal.
pub fn validate_keymap(paths: &mcbtodo_platform::WorkspacePaths) -> anyhow::Result<()> {
    keymap::Keymap::load_config(paths).map(drop)
}

use std::{
    cell::RefCell,
    collections::BTreeSet,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};

use anyhow::{Context, Result};
use chrono::{Datelike, Days, NaiveDate};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use mcbtodo_client::daemon_client::TimerOperation;
use mcbtodo_domain::{
    CalendarKind, DependencyOperation, Id, Occurrence, WorkItemCompletionKind,
    WorkItemDependencyEdit, WorkItemPlanningEdit, WorkItemSource, WorkItemStatus, time::Span,
};
use mcbtodo_local::markdown_local::{
    CalendarItem, InboxSummary, LocalMarkdown, OutlineItem, project_calendar, project_inbox,
    project_revision_in_snapshot, work_item_evidence_in_snapshot,
};
use mcbtodo_local::markdown_local::{Revision, Vault, WriteError};
use mcbtodo_local::proposal::Proposal;
#[cfg(test)]
use mcbtodo_platform::AppConfig;
use mcbtodo_platform::{HomeViewPolicy, TuiTheme, WorkspacePaths};
#[cfg(test)]
use ratatui::Terminal;

use self::command::{Command, TimerCommand};
use self::workspace::Workspace;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum View {
    Month,
    Week,
    Day,
    Agenda,
    Outline,
    Graph,
    Timeline,
    Workflow,
    Inbox,
    Tasks,
    Projects,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FocusIdentity {
    Document(Id),
    Calendar {
        id: Id,
        kind: CalendarKind,
        occurrence: Occurrence,
    },
}

#[derive(Clone, Copy)]
struct PendingTaskCapture {
    project_id: Option<Id>,
}

impl FocusIdentity {
    fn document_id(self) -> Id {
        match self {
            Self::Document(id) | Self::Calendar { id, .. } => id,
        }
    }
}

fn calendar_focus(item: &CalendarItem) -> FocusIdentity {
    FocusIdentity::Calendar {
        id: item.id,
        kind: item.kind,
        occurrence: item.occurrence,
    }
}

fn focus_date(focus: FocusIdentity, timezone: chrono_tz::Tz) -> Option<NaiveDate> {
    match focus {
        FocusIdentity::Calendar {
            occurrence: Occurrence::Span(Span::DateSpan(span)),
            ..
        } => Some(span.start()),
        FocusIdentity::Calendar {
            occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
            ..
        } => Some(span.start().with_timezone(&timezone).date_naive()),
        FocusIdentity::Calendar {
            occurrence: Occurrence::Deadline(deadline),
            ..
        } => deadline.local_date(timezone),
        FocusIdentity::Document(_) => None,
    }
}

impl View {
    const ALL: [Self; 11] = [
        Self::Month,
        Self::Week,
        Self::Day,
        Self::Agenda,
        Self::Outline,
        Self::Graph,
        Self::Timeline,
        Self::Workflow,
        Self::Inbox,
        Self::Tasks,
        Self::Projects,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Month => "Month",
            Self::Week => "Week",
            Self::Day => "Day",
            Self::Agenda => "Agenda",
            Self::Outline => "Outline",
            Self::Graph => "Graph",
            Self::Timeline => "Timeline",
            Self::Workflow => "Workflow",
            Self::Inbox => "Inbox",
            Self::Tasks => "Tasks",
            Self::Projects => "Projects",
        }
    }

    fn uses_dates(self) -> bool {
        matches!(self, Self::Month | Self::Week | Self::Day | Self::Agenda)
    }

    fn uses_task_workspace(self) -> bool {
        matches!(self, Self::Tasks | Self::Projects)
    }

    fn uses_calendar(self) -> bool {
        matches!(
            self,
            Self::Month | Self::Week | Self::Day | Self::Agenda | Self::Timeline
        )
    }

    fn saved_name(self) -> &'static str {
        match self {
            Self::Month => "month",
            Self::Week => "week",
            Self::Day => "day",
            Self::Agenda => "agenda",
            Self::Outline => "outline",
            Self::Graph => "graph",
            Self::Timeline => "timeline",
            Self::Workflow => "workflow",
            Self::Inbox => "inbox",
            Self::Tasks => "tasks",
            Self::Projects => "projects",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        let name = name.trim();
        Self::ALL.into_iter().find(|view| view.saved_name() == name)
    }
}

fn initial_view(paths: &WorkspacePaths, policy: HomeViewPolicy) -> Result<View> {
    if policy == HomeViewPolicy::Month {
        return Ok(View::Month);
    }
    let saved = mcbtodo_client::preferences::terminal::last_view(paths)
        .context("loading the saved home view")?;
    Ok(saved
        .as_deref()
        .and_then(View::from_name)
        .unwrap_or(View::Month))
}

#[derive(Default)]
enum Overlay {
    #[default]
    None,
    Space(review::ReviewViewport),
    WorkQuery(work_query::Panel),
    SavedViews(saved_views::Picker),
    WorkspaceViews(task_workspace::SavedViewChooser),
    WorkItemEdit(work_item_edit::Form),
    UndoConfirm {
        dialog: Box<undo::ConfirmDialog>,
        previous: Box<Overlay>,
    },
    Settings(settings::Form),
    Views(review::ReviewViewport),
    Time,
    Create(review::ReviewViewport),
    CreateForm(creation::Form),
    Deadline(deadline::Form),
    TimeBlock(time_block::Form),
    Inspect(Box<inspector::Inspector>),
    Resume(daily::Resume),
    Workbench(Box<workbench::Panel>),
    Daily(Box<daily::Panel>),
    GraphEdit {
        edit: graph::Edit,
        viewport: review::ReviewViewport,
    },
    Picker {
        query: String,
        row: usize,
    },
    Proposals,
    CommandMenu {
        menu: Box<registry::CommandMenu>,
        previous: Box<Overlay>,
    },
    InboxProject {
        inbox_id: Id,
        revision: InboxRevision,
        projects: Vec<(Id, String)>,
        row: usize,
    },
    Help(review::ReviewViewport),
    WorkItemReview {
        title: &'static str,
        viewport: review::ReviewViewport,
        text: String,
    },
    Command {
        input: String,
        previous: Box<Overlay>,
        overflowed: bool,
    },
}

impl Overlay {
    fn under_command(&self) -> &Self {
        match self {
            Self::Command { previous, .. } => previous,
            _ => self,
        }
    }

    fn under_command_mut(&mut self) -> &mut Self {
        match self {
            Self::Command { previous, .. } => previous,
            _ => self,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum InboxRevision {
    Local(Revision),
    Daemon(String),
}

#[derive(PartialEq, Eq, Debug)]
enum Action {
    Continue,
    Quit,
    Reload,
    Edit,
    OpenSettings,
    Settings(settings::Command),
    Timer(TimerOperation),
    Markdown(markdown::Step),
    CreateCalendar(creation::Submission),
    CreateReminder(creation::Submission),
    CreateTimeBlock(time_block::Submission),
    OpenDeadline(Id),
    Daily(daily::Step),
    Workbench(workbench::Step),
    RefreshDeadline,
    SetDeadline(deadline::Submission),
    SetGraphDependencies(graph::Submission),
    CreateTask(creation::Submission),
    CreateWorkItem(creation::Submission),
    SetWorkItemStatus {
        id: Id,
        revision: String,
        status: WorkItemStatus,
    },
    EditWorkItemPlanning {
        id: Id,
        revision: String,
        edit: WorkItemPlanningEdit,
    },
    PatchWorkItem(work_item_edit::Submission),
    Undo(undo::UndoEntry),
    WorkspaceSavedView(Option<String>),
    OpenWorkspaceViews,
    EditWorkItemDependency {
        id: Id,
        revision: String,
        edit: WorkItemDependencyEdit,
    },
    PreviewWorkItemBatch(mcbtodo_local::markdown_local::work_item_batch::Selection),
    CommitWorkItemBatch(mcbtodo_local::markdown_local::work_item_batch::Confirmation),
    WorkItemEvidence(Id),
    WorkItemHistory(Id),
    SavedView(saved_views::Command),
    Proposals(proposal_review::Request),
    ApplyProposal(Rc<Proposal>),
    Workflow(workflow::Operation),
    TriageInbox {
        inbox_id: Id,
        project_id: Id,
        revision: InboxRevision,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CalendarBackEntry {
    view: View,
    day: NaiveDate,
    week_hour: usize,
    focus: Option<FocusIdentity>,
    document_id: Option<Id>,
    row: usize,
}

struct State {
    markdown: markdown::Controls,
    day: NaiveDate,
    follow_today: bool,
    six_weeks: bool,
    today: NaiveDate,
    anchor: Option<NaiveDate>,
    view: View,
    calendar_back: Vec<CalendarBackEntry>,
    calendar_detail: Option<calendar::DetailState>,
    overlay: Overlay,
    pending_task_capture: Option<PendingTaskCapture>,
    pending_calendar_preview: Option<daily::PendingPreview>,
    row: usize,
    document_id: Option<Id>,
    calendar_focus: Option<FocusIdentity>,
    pending_calendar_focus: Option<FocusIdentity>,
    week_hour: usize,
    graph_selection: Option<BTreeSet<Id>>,
    graph_nodes: RefCell<Option<Rc<[graph::Node]>>>,
    proposals: proposal_review::Review,
    work_queries: work_query::Loader,
    task_workspace: task_workspace::WorkspaceState,
    project_workspace: task_workspace::WorkspaceState,
    workspace_outline: Option<Arc<Vec<OutlineItem>>>,
    undo_stack: undo::UndoStack,
    workflow: workflow::State,
    keymap: keymap::Keymap,
    pending_keys: Option<(registry::Mode, keymap::KeyScope, keymap::Sequence)>,
    help_origin: Option<Box<Overlay>>,
    displayed_work: RefCell<Option<registry::WorkFocus>>,
    home_view: HomeViewPolicy,
    no_color: bool,
    has_timezone_override: bool,
    workspace_zone: Option<chrono_tz::Tz>,
    message: String,
    vault_warning: Option<String>,
}

impl State {
    fn new(day: NaiveDate) -> Self {
        Self {
            markdown: Default::default(),
            day,
            follow_today: false,
            six_weeks: false,
            today: day,
            anchor: None,
            view: View::Month,
            calendar_back: Vec::new(),
            calendar_detail: None,
            overlay: Overlay::None,
            pending_task_capture: None,
            pending_calendar_preview: None,
            row: 0,
            document_id: None,
            calendar_focus: None,
            pending_calendar_focus: None,
            week_hour: 0,
            graph_selection: None,
            graph_nodes: RefCell::new(None),
            proposals: proposal_review::Review::default(),
            work_queries: work_query::Loader::default(),
            task_workspace: task_workspace::WorkspaceState::default(),
            project_workspace: task_workspace::WorkspaceState::projects(),
            workspace_outline: None,
            undo_stack: undo::UndoStack::default(),
            workflow: workflow::State::default(),
            keymap: keymap::Keymap::default(),
            pending_keys: None,
            help_origin: None,
            displayed_work: RefCell::new(None),
            home_view: HomeViewPolicy::default(),
            no_color: false,
            has_timezone_override: false,
            workspace_zone: None,
            message: String::new(),
            vault_warning: None,
        }
    }

    fn pane_workspace(&self) -> &task_workspace::WorkspaceState {
        if self.view == View::Projects {
            &self.project_workspace
        } else {
            &self.task_workspace
        }
    }

    fn pane_workspace_mut(&mut self) -> &mut task_workspace::WorkspaceState {
        if self.view == View::Projects {
            &mut self.project_workspace
        } else {
            &mut self.task_workspace
        }
    }

    fn calendar_back_view(&self) -> Option<View> {
        self.calendar_back.last().map(|entry| entry.view)
    }

    fn drilled_from_month(&self) -> bool {
        self.view == View::Agenda && self.calendar_back_view() == Some(View::Month)
    }

    fn day_agenda_from_month(
        &self,
        month_rows: &[CalendarItem],
        timezone: chrono_tz::Tz,
    ) -> Vec<CalendarItem> {
        let mut entries: Vec<_> = month_rows
            .iter()
            .filter(|entry| entry.on_day(self.day, timezone))
            .cloned()
            .collect();
        calendar::sort_agenda(&mut entries, timezone);
        entries
    }

    fn selected_range(&self) -> (NaiveDate, NaiveDate) {
        let anchor = self.anchor.unwrap_or(self.day);
        (anchor.min(self.day), anchor.max(self.day))
    }

    fn change_day(&mut self, delta: i32) {
        let next = if delta >= 0 {
            self.day.checked_add_days(Days::new(delta as u64))
        } else {
            self.day
                .checked_sub_days(Days::new(u64::from(delta.unsigned_abs())))
        };
        if let Some(next) = next.filter(|day| (1..=9999).contains(&day.year())) {
            self.set_day(next);
        }
    }

    fn follow_today(&mut self, today: NaiveDate) {
        self.today = today;
        self.set_day(today);
        self.follow_today = true;
    }

    fn set_day(&mut self, day: NaiveDate) {
        if self.day != day {
            self.follow_today = false;
            self.calendar_detail = None;
            if matches!(self.view, View::Month | View::Week) {
                self.calendar_focus = None;
            }
        }
        if calendar::monday_of(self.day) != calendar::monday_of(day) {
            self.week_hour = 0;
        }
        if self.day != day {
            self.pending_calendar_focus = None;
        }
        self.day = day;
        if matches!(self.view, View::Day | View::Agenda) {
            self.row = 0;
        }
    }

    fn switch(&mut self, view: View, vault: &Workspace) {
        self.calendar_back.clear();
        self.calendar_detail = None;
        self.switch_preserving_back(view, vault);
    }

    fn drill_down(&mut self, target: View, vault: &Workspace) {
        if self.view == target {
            return;
        }
        let origin = CalendarBackEntry {
            view: self.view,
            day: self.day,
            week_hour: self.week_hour,
            focus: self.selected_focus(vault).or(self.pending_calendar_focus),
            document_id: self.document_id,
            row: self.row,
        };
        self.calendar_back.push(origin);
        self.switch_preserving_back(target, vault);
    }

    fn pop_calendar_back(&mut self, vault: &Workspace) -> bool {
        let agenda_focus = if self.drilled_from_month()
            && self
                .calendar_back
                .last()
                .is_some_and(|origin| origin.day == self.day)
        {
            self.selected_focus(vault)
        } else {
            None
        };
        let Some(origin) = self.calendar_back.pop() else {
            return false;
        };
        self.calendar_detail = None;
        self.view = origin.view;
        self.day = origin.day;
        self.week_hour = origin.week_hour;
        self.row = origin.row;
        self.calendar_focus = agenda_focus.or(origin.focus);
        self.pending_calendar_focus = self.calendar_focus;
        self.document_id = self
            .calendar_focus
            .map(FocusIdentity::document_id)
            .or(origin.document_id);
        self.sync_row(vault, self.calendar_focus);
        true
    }

    fn open_calendar_detail(&mut self, vault: &Workspace) {
        if self.view != View::Agenda {
            return;
        }
        let entries = match self.agenda(vault) {
            Ok(entries) => entries,
            Err(error) => {
                self.message = if error.is::<calendar_async::CalendarLoading>() {
                    "Calendar is loading · try again once loaded".into()
                } else {
                    "Calendar entries unavailable".into()
                };
                return;
            }
        };
        let Some(entry) = entries.get(self.row) else {
            self.message = "No calendar entry on this date".into();
            return;
        };
        let focus = calendar_focus(entry);
        self.calendar_focus = Some(focus);
        self.document_id = Some(entry.id);
        self.calendar_detail = Some(calendar::DetailState::new(
            focus, self.day, self.view, self.row,
        ));
        self.message.clear();
    }

    fn close_calendar_detail(&mut self, vault: &Workspace) -> bool {
        let Some(detail) = self.calendar_detail.take() else {
            return false;
        };
        self.day = detail.day;
        self.row = detail.origin_row;
        self.calendar_focus = Some(detail.focus);
        self.document_id = Some(detail.focus.document_id());
        self.sync_row(vault, Some(detail.focus));
        true
    }

    fn switch_preserving_back(&mut self, view: View, vault: &Workspace) {
        if self.view != view {
            self.displayed_work.get_mut().take();
            self.calendar_detail = None;
            let selected = if self.view == View::Week && view == View::Day {
                self.week(vault).ok().and_then(|week| {
                    week.focused_timed(self.day, self.week_hour, vault.timezone())
                        .map(calendar_focus)
                })
            } else {
                self.selected_focus(vault)
            }
            .or(self.pending_calendar_focus.take());
            match selected {
                Some(focus @ FocusIdentity::Calendar { .. }) => {
                    self.calendar_focus = Some(focus);
                }
                Some(FocusIdentity::Document(_)) => self.calendar_focus = None,
                None => {}
            }
            let preferred = selected.or_else(|| {
                (matches!(self.view, View::Month | View::Week)
                    && matches!(view, View::Agenda | View::Day | View::Month | View::Week))
                .then_some(self.calendar_focus)
                .flatten()
                .or_else(|| self.document_id.map(FocusIdentity::Document))
            });
            self.document_id = preferred.map(FocusIdentity::document_id);
            // An Agenda range can focus an occurrence outside the selected date.
            if view == View::Day
                && self.view != View::Agenda
                && let Some(focus @ FocusIdentity::Calendar { occurrence, .. }) = selected
                && !occurrence.on_day(self.day, vault.timezone())
                && let Some(day) = focus_date(focus, vault.timezone())
            {
                self.set_day(day);
            }
            if self.view == View::Workflow {
                self.workflow.close();
            }
            self.view = view;
            self.row = 0;
            self.sync_row(vault, preferred);
        }
    }

    fn sync_row(&mut self, vault: &Workspace, preferred: Option<FocusIdentity>) {
        let focuses = match self.try_row_focuses(vault) {
            Ok(focuses) => {
                self.pending_calendar_focus = None;
                focuses
            }
            Err(_) if self.view.uses_calendar() => {
                if preferred.is_some() {
                    self.pending_calendar_focus = preferred;
                }
                return;
            }
            Err(_) => Vec::new(),
        };
        if let Some(focus) = preferred {
            if focuses.get(self.row) == Some(&focus) {
                return;
            }
            if let Some(index) = focuses.iter().position(|&candidate| candidate == focus) {
                self.row = index;
                return;
            }
            if let Some(index) = focuses
                .iter()
                .position(|candidate| candidate.document_id() == focus.document_id())
            {
                self.row = index;
                return;
            }
        }
        self.row = self.row.min(focuses.len().saturating_sub(1));
    }

    fn calendar_loading(&self, vault: &Workspace) -> bool {
        self.view.uses_calendar()
            && matches!(
                self.try_row_focuses(vault),
                Err(error) if error.is::<calendar_async::CalendarLoading>()
            )
    }

    fn row_ids(&self, vault: &Workspace) -> Vec<Id> {
        self.row_focuses(vault)
            .into_iter()
            .map(FocusIdentity::document_id)
            .collect()
    }

    fn selected_focus(&self, vault: &Workspace) -> Option<FocusIdentity> {
        if self.view.uses_task_workspace() {
            return self
                .pane_workspace()
                .selected_document_id()
                .map(FocusIdentity::Document);
        }
        self.row_focuses(vault).get(self.row).copied()
    }

    fn row_focuses(&self, vault: &Workspace) -> Vec<FocusIdentity> {
        // The presenter displays query errors. Navigation has no rows to move through.
        self.try_row_focuses(vault).unwrap_or_default()
    }

    fn try_row_focuses(&self, vault: &Workspace) -> Result<Vec<FocusIdentity>> {
        let calendar = match self.view {
            View::Month | View::Week | View::Workflow | View::Tasks | View::Projects => {
                return Ok(Vec::new());
            }
            View::Day => self.day_entries(vault),
            View::Agenda => self.agenda(vault),
            View::Timeline => self.calendar_entries(vault, View::Timeline),
            View::Outline => {
                return Ok(self
                    .outline_rows(vault)?
                    .iter()
                    .map(|row| FocusIdentity::Document(row.id))
                    .collect());
            }
            View::Graph => {
                return Ok(self
                    .graph_nodes(vault)?
                    .iter()
                    .map(|node| FocusIdentity::Document(node.id))
                    .collect());
            }
            View::Inbox => {
                return Ok(self
                    .inbox_rows(vault)?
                    .iter()
                    .filter(|entry| entry.project_id.is_none())
                    .map(|entry| FocusIdentity::Document(entry.id))
                    .collect());
            }
        };
        Ok(calendar?.iter().map(calendar_focus).collect())
    }

    fn calendar_window(&self, view: View) -> mcbtodo_domain::time::DateSpan {
        self.calendar_window_at(view, self.day)
    }

    fn calendar_window_at(&self, view: View, day: NaiveDate) -> mcbtodo_domain::time::DateSpan {
        if self.six_weeks && matches!(view, View::Day | View::Week | View::Month) {
            let start = calendar::monday_of(day.with_day(1).expect("valid first day"));
            return calendar::window(View::Agenda, day, (start, start + Days::new(41)));
        }
        calendar::window(view, day, self.selected_range())
    }

    fn calendar_entries(&self, vault: &Workspace, view: View) -> Result<Vec<CalendarItem>> {
        let dates = self.calendar_window(view);
        let mut rows = match vault {
            Workspace::Daemon { timezone, views } => views.calendar(dates, *timezone),
            Workspace::Local(vault) => project_calendar(vault, dates),
        }?;
        let visible = calendar::window(view, self.day, self.selected_range());
        if visible != dates {
            rows.retain(|row| row.occurrence.in_range(visible, vault.timezone()));
        }
        Ok(rows)
    }

    fn outline_rows(&self, vault: &Workspace) -> Result<Arc<Vec<OutlineItem>>> {
        vault.outline()
    }

    fn inbox_rows(&self, vault: &Workspace) -> Result<Rc<[InboxSummary]>> {
        match vault {
            Workspace::Daemon { views, .. } => views.inbox(),
            Workspace::Local(vault) => Ok(project_inbox(vault).into()),
        }
    }

    fn day_entries(&self, vault: &Workspace) -> Result<Vec<CalendarItem>> {
        let mut entries = self.calendar_entries(vault, View::Day)?;
        calendar::sort_day(&mut entries, vault.timezone());
        Ok(entries)
    }

    fn agenda_uses_month(&self, vault: &Workspace) -> bool {
        self.drilled_from_month()
            && self.anchor.is_none()
            && match vault {
                Workspace::Local(_) => true,
                Workspace::Daemon { timezone, views } => {
                    let dates = self.calendar_window(View::Month);
                    views.calendar(dates, *timezone).is_ok()
                }
            }
    }

    fn agenda(&self, vault: &Workspace) -> anyhow::Result<Vec<CalendarItem>> {
        if self.agenda_uses_month(vault) {
            let month_rows = self.calendar_entries(vault, View::Month)?;
            return Ok(self.day_agenda_from_month(&month_rows, vault.timezone()));
        }
        let mut entries = self.calendar_entries(vault, View::Agenda)?;
        calendar::sort_agenda(&mut entries, vault.timezone());
        Ok(entries)
    }

    fn week(&self, vault: &Workspace) -> Result<calendar::Week> {
        Ok(calendar::Week::from_entries(
            self.day,
            vault.timezone(),
            self.calendar_entries(vault, View::Week)?,
        )
        .with_slots(self.workspace_zone.is_some()))
    }

    fn selection_mode(&self) -> registry::Mode {
        let selecting = if self.view == View::Graph {
            self.graph_selection.is_some()
        } else {
            self.anchor.is_some()
        };
        if selecting && keymap::KeyScope::View(self.view).supports(registry::Mode::Select) {
            registry::Mode::Select
        } else {
            registry::Mode::Normal
        }
    }

    fn command_context(&self, vault: &Workspace) -> registry::CommandContext {
        registry::CommandContext::from_state(self, vault)
    }

    fn dispatch_command_id(
        &mut self,
        id: registry::CommandId,
        entry_point: registry::EntryPoint,
        vault: &Workspace,
    ) -> Action {
        let context = self.command_context(vault);
        let evaluation = registry::evaluate_for_entry(id, entry_point, &context);
        if entry_point == registry::EntryPoint::CommandLine
            && let Overlay::Command { previous, .. } = &mut self.overlay
        {
            self.overlay = std::mem::take(previous.as_mut());
        }
        self.apply_registry_evaluation(id, entry_point, evaluation, vault)
    }

    fn activate_anchored_command(
        &mut self,
        id: registry::CommandId,
        entry_point: registry::EntryPoint,
        anchor: &registry::CommandAnchor,
        vault: &Workspace,
    ) -> (Action, registry::Evaluation) {
        let context = self.command_context(vault);
        let evaluation = registry::evaluate_with_anchor(id, entry_point, anchor, &context);
        let action = self.apply_registry_evaluation(id, entry_point, evaluation.clone(), vault);
        (action, evaluation)
    }

    fn apply_registry_evaluation(
        &mut self,
        id: registry::CommandId,
        entry_point: registry::EntryPoint,
        evaluation: registry::Evaluation,
        vault: &Workspace,
    ) -> Action {
        use registry::{CommandId, Dispatch, EntryPoint, Evaluation};
        match evaluation {
            Evaluation::Enabled(args) => {
                if entry_point == EntryPoint::SpaceMenu
                    && !matches!(
                        id,
                        CommandId::Help
                            | CommandId::Deadline
                            | CommandId::MenuCreate
                            | CommandId::MenuViews
                            | CommandId::MenuTime
                    )
                {
                    self.overlay = Overlay::None;
                }
                if id == CommandId::ProposalOpen {
                    self.overlay = Overlay::Proposals;
                    self.proposals.detail = None;
                    self.message.clear();
                }
                match registry::dispatch(id, args) {
                    Dispatch::Effect(action) => action,
                    Dispatch::Intent(command) => self.execute(command, vault),
                }
            }
            Evaluation::Disabled(reason) => {
                if entry_point != EntryPoint::Shortcut
                    || matches!(
                        id,
                        CommandId::WorkComplete
                            | CommandId::WorkReopen
                            | CommandId::WorkCancel
                            | CommandId::WorkEvidence
                    )
                {
                    self.message = reason.message().into();
                }
                Action::Continue
            }
        }
    }

    fn execute(&mut self, command: Command, vault: &Workspace) -> Action {
        match command {
            Command::Quit => return Action::Quit,
            Command::Reload => return Action::Reload,
            Command::Edit => return Action::Edit,
            Command::Workbench | Command::Plans => {
                self.overlay = Overlay::None;
                return Action::Workbench(workbench::Step::Open {
                    plans: matches!(command, Command::Plans),
                });
            }
            Command::Review => {
                self.overlay = Overlay::None;
                if matches!(vault, Workspace::Local(_)) {
                    self.message = "Review needs the default daemon Vault".into();
                } else {
                    return Action::Daily(daily::Step::Review);
                }
            }
            Command::Daily(daily::Kind::Undo, _)
                if self.view.uses_task_workspace()
                    || matches!(vault, Workspace::Local(_))
                    || self.displayed_work.borrow().as_ref().is_some_and(|work| {
                        self.view == View::Outline
                            && work.row == self.row
                            && work.source == WorkItemSource::Native
                    }) =>
            {
                self.open_undo_confirm();
            }
            Command::Daily(kind, value) => {
                self.overlay = Overlay::None;
                if matches!(vault, Workspace::Local(_)) {
                    self.message = "Daily edits need the default daemon Vault".into();
                } else {
                    return Action::Daily(daily::Step::Open(kind, value));
                }
            }
            Command::Why => match self.selected_document(vault) {
                Some(id)
                    if matches!(
                        self.view,
                        View::Graph | View::Day | View::Agenda | View::Outline
                    ) =>
                {
                    self.message.clear();
                    self.overlay = Overlay::Inspect(Box::new(inspector::Inspector::new(id)));
                }
                _ => self.message = "Select a WorkUnit in Graph, Day, Agenda or Outline".into(),
            },
            Command::EditDeadline => {
                if self.calendar_loading(vault) {
                    self.message = "Calendar is loading · try again once loaded".into();
                } else {
                    match self.selected_document(vault) {
                        Some(id) => return Action::OpenDeadline(id),
                        None => self.message = "Select a Project, Task or WorkUnit first".into(),
                    }
                }
            }
            Command::EditWorkItemPlanning(edit) => {
                if let Some(row) = self.selected_native_work_item(vault) {
                    return Action::EditWorkItemPlanning {
                        id: row.id,
                        revision: row.revision,
                        edit,
                    };
                }
            }
            Command::EditWorkItemDependency(edit) => {
                if let Some(row) = self.selected_native_work_item(vault) {
                    return Action::EditWorkItemDependency {
                        id: row.id,
                        revision: row.revision,
                        edit,
                    };
                }
            }
            Command::Today => {
                let today = chrono::Utc::now()
                    .with_timezone(&vault.timezone())
                    .date_naive();
                self.calendar_detail = None;
                self.follow_today(today);
            }
            Command::Date(day) => {
                self.set_day(day);
                self.follow_today = false;
            }
            Command::CalendarPane => {
                if self.drilled_from_month() {
                    self.pop_calendar_back(vault);
                } else {
                    self.drill_down(View::Agenda, vault);
                }
            }
            Command::CalendarOpen => match self.view {
                View::Month | View::Day => self.drill_down(View::Agenda, vault),
                View::Week => self.drill_down(View::Day, vault),
                View::Agenda => self.open_calendar_detail(vault),
                _ => {}
            },
            Command::WorkQuery(request) => {
                self.open_work_query(request);
            }
            Command::WorkBatch(work_item_batch::BatchCommand::Clear) => match &mut self.overlay {
                Overlay::WorkQuery(panel) => self.message = panel.clear_marks(),
                _ => self.message = "Open a WorkItem query first".into(),
            },
            Command::WorkBatch(work_item_batch::BatchCommand::Preview(change)) => {
                let selection = match &self.overlay {
                    Overlay::WorkQuery(panel) => panel.batch_selection(change),
                    _ => Err(anyhow::anyhow!("Mark rows in a WorkItem query first")),
                };
                match selection {
                    Ok(selection) => return Action::PreviewWorkItemBatch(selection),
                    Err(error) => self.message = error.to_string(),
                }
            }
            Command::SavedView(command) => return Action::SavedView(command),
            Command::Help => {
                self.help_origin = Some(Box::new(std::mem::take(&mut self.overlay)));
                self.overlay = Overlay::Help(Default::default());
            }
            Command::OpenPrompt => self.open_command(),
            Command::OpenMenu(menu) => {
                self.overlay = match menu {
                    registry::CommandId::MainMenu => Overlay::Space(Default::default()),
                    registry::CommandId::MenuViews => Overlay::Views(Default::default()),
                    registry::CommandId::MenuCreate => Overlay::Create(Default::default()),
                    registry::CommandId::MenuTime => Overlay::Time,
                    _ => unreachable!("registry menu"),
                };
                self.message.clear();
            }
            Command::ToggleSelect => {
                if self.view.uses_dates() {
                    self.anchor = self.anchor.is_none().then_some(self.day);
                    if self.view == View::Agenda {
                        self.pending_calendar_focus = None;
                        self.row = 0;
                    }
                } else if self.view == View::Graph {
                    self.graph_selection = if self.graph_selection.is_some() {
                        None
                    } else {
                        self.selected_document(vault).map(|id| BTreeSet::from([id]))
                    };
                }
            }
            Command::Navigate(id) => self.navigate(id, vault),
            Command::Settings => return Action::OpenSettings,
            Command::Search(query) => self.overlay = Overlay::Picker { query, row: 0 },
            Command::Registered(registry::CommandId::DailyCapture)
                if self.view.uses_task_workspace() =>
            {
                return self.dispatch_command_id(
                    registry::CommandId::QuickCapture,
                    registry::EntryPoint::CommandLine,
                    vault,
                );
            }
            Command::Registered(id) => {
                return self.dispatch_command_id(id, registry::EntryPoint::CommandLine, vault);
            }
            Command::TimeBlock => {
                self.overlay = Overlay::None;
                self.message.clear();
                let outline = if self.view == View::Outline {
                    self.outline_rows(vault)
                } else {
                    vault.outline_for_action()
                };
                match outline {
                    Ok(rows) => {
                        self.overlay = Overlay::TimeBlock(time_block::Form::new(
                            self.day,
                            vault.timezone(),
                            &rows,
                        ));
                    }
                    Err(error) => {
                        self.message = format!("Cannot load WorkUnits · {error:#} · r reload");
                    }
                }
            }
            Command::Create(kind) => {
                let form = match kind {
                    creation::Kind::Task => {
                        self.open_task_capture(vault, None);
                        return Action::Continue;
                    }
                    creation::Kind::WorkItem => {
                        self.overlay = Overlay::None;
                        match self.selected_work_item_destination(vault) {
                            Ok(destination) => {
                                self.message.clear();
                                creation::Form::work_item(destination)
                            }
                            Err(error) => {
                                self.message =
                                    format!("Cannot load WorkItem placement · {error:#}");
                                return Action::Continue;
                            }
                        }
                    }
                    creation::Kind::Reminder => {
                        self.overlay = Overlay::None;
                        match self.selected_time_target(vault, true) {
                            Ok(target) => {
                                self.message.clear();
                                creation::Form::reminder(vault.timezone(), target)
                            }
                            Err(error) => {
                                self.message = format!("Cannot load reminder target · {error:#}");
                                return Action::Continue;
                            }
                        }
                    }
                    kind => creation::Form::new(kind, self.day, self.selected_range()),
                };
                self.overlay = Overlay::CreateForm(form);
            }
            Command::CreateIndependentWorkItem => {
                self.message.clear();
                self.overlay = Overlay::CreateForm(creation::Form::work_item(None));
            }
            Command::Workspace(id) => return self.execute_workspace(id),
            Command::View(view) => {
                self.switch(view, vault);
                self.message.clear();
                if view == View::Workflow {
                    return self.workflow.open();
                }
            }
            Command::Workflow(command) => {
                if self.view == View::Workflow {
                    return self.workflow.run_command(command, &mut self.message);
                }
                self.message = "Open the Workflow view first".into();
            }
            Command::GraphDependencies(operation) => {
                if self.view != View::Graph {
                    self.message = "Open Graph and select source WorkUnits first".into();
                    return Action::Continue;
                }
                let Some(target) = self.selected_document(vault) else {
                    return Action::Continue;
                };
                let Some(sources) = self.graph_selection.as_ref() else {
                    self.message = "Select source WorkUnits with v/x first".into();
                    return Action::Continue;
                };
                let preview = match vault {
                    Workspace::Daemon { timezone, views } => {
                        views.preview_dependency_change(target, sources, operation, *timezone)
                    }
                    Workspace::Local(vault) => {
                        mcbtodo_local::markdown_local::preview_work_unit_dependency_change(
                            vault, target, sources, operation,
                        )
                    }
                };
                match preview {
                    Ok(edit) => {
                        self.overlay = Overlay::GraphEdit {
                            edit,
                            viewport: review::ReviewViewport::default(),
                        };
                        self.message.clear();
                    }
                    Err(error) => self.message = format!("Graph edit unavailable · {error:#}"),
                }
            }
            Command::Timer(operation) => {
                return Action::Timer(match operation {
                    TimerCommand::Status => TimerOperation::Status,
                    TimerCommand::Start => match self.selected_time_target(vault, false) {
                        Ok(work_unit_id) => TimerOperation::Start { work_unit_id },
                        Err(error) => {
                            self.message = format!("Cannot load timer target · {error:#}");
                            return Action::Continue;
                        }
                    },
                    TimerCommand::Pause => TimerOperation::Pause,
                    TimerCommand::Stop => TimerOperation::Stop,
                });
            }
        }
        Action::Continue
    }

    fn resolve_key(&mut self, key: &mut KeyEvent, vault: &Workspace) -> Option<Action> {
        use keymap::{KeyScope, Resolution};
        use registry::{CommandId, EntryPoint};

        let context = self.command_context(vault);
        // Overlays borrow navigation only. A remap or prefix must never
        // dispatch unrelated commands or turn a key into a confirmation.
        let help = matches!(self.overlay, Overlay::Help(_));
        let inspect = matches!(self.overlay, Overlay::Inspect(_));
        let confirm = context.context == registry::ContextKind::WorkflowConfirm;
        let local = help || inspect || confirm;
        let (mode, scope) = if local {
            (self.selection_mode(), KeyScope::View(self.view))
        } else if let Some(scope) = KeyScope::from_context(&context)
            && matches!(
                context.mode,
                registry::Mode::Normal | registry::Mode::Select
            )
        {
            (context.mode, scope)
        } else {
            self.pending_keys = None;
            return None;
        };
        if let Some((pending_mode, previous, _)) = &self.pending_keys {
            if key.code == KeyCode::Esc {
                self.pending_keys = None;
                self.message.clear();
                return Some(Action::Continue);
            }
            if (*pending_mode, *previous) != (mode, scope) {
                self.pending_keys = None;
                self.message.clear();
            } else if key.kind != KeyEventKind::Press {
                return Some(Action::Continue);
            }
        }
        // Only the first stroke belongs to the inspector. A pending
        // navigation sequence consumes its own suffix, even Enter or s.
        if self.pending_keys.is_none()
            && let Overlay::Inspect(panel) = &self.overlay
            && panel.owns_key(key.code, self.workspace_zone.is_some())
        {
            return None;
        }
        if !local && key.kind == KeyEventKind::Press {
            let entry = match key.code {
                KeyCode::F(4) => Some(EntryPoint::ContextMenu),
                KeyCode::F(5) if self.keymap.palette => Some(EntryPoint::Palette),
                _ => None,
            };
            if self.pending_keys.is_none()
                && let Some(entry) = entry
                && let Some(menu) = registry::CommandMenu::open(entry, &context, &self.keymap)
            {
                self.overlay = Overlay::CommandMenu {
                    menu: Box::new(menu),
                    previous: Box::new(std::mem::take(&mut self.overlay)),
                };
                return Some(Action::Continue);
            }
        }
        let pending = self.pending_keys.take();
        let had_prefix = pending.is_some();
        let mut input = pending.map(|(_, _, input)| input).unwrap_or_default();
        input.push(key.code);
        match self.keymap.resolve_where(mode, scope, &input, |id| {
            !local
                || match id {
                    CommandId::Up | CommandId::Down => true,
                    CommandId::Left | CommandId::Right | CommandId::Reload => inspect,
                    CommandId::Help => help,
                    _ => false,
                }
        }) {
            Resolution::Match(id) => {
                if had_prefix {
                    self.message.clear();
                }
                if id.fresh_press() && key.kind != KeyEventKind::Press {
                    return Some(Action::Continue);
                }
                if local || scope == KeyScope::View(View::Workflow) {
                    let code = match id {
                        CommandId::Reload => Some(KeyCode::Char('r')),
                        CommandId::Left => Some(KeyCode::Left),
                        CommandId::Right => Some(KeyCode::Right),
                        CommandId::Up => Some(KeyCode::Up),
                        CommandId::Down => Some(KeyCode::Down),
                        CommandId::Help if help => Some(KeyCode::Esc),
                        _ => None,
                    };
                    if let Some(code) = code {
                        key.code = code;
                        return None;
                    }
                }
                Some(self.dispatch_command_id(id, scope.entry_point(), vault))
            }
            Resolution::Pending(next) => {
                if key.kind == KeyEventKind::Press {
                    self.message = format!(
                        "{} → {} · Esc",
                        keymap::sequence_label(&input),
                        next.join(" · ")
                    );
                    self.pending_keys = Some((mode, scope, input));
                }
                Some(Action::Continue)
            }
            Resolution::Miss if had_prefix => {
                self.message = format!("Unbound sequence {}", keymap::sequence_label(&input));
                Some(Action::Continue)
            }
            Resolution::Miss
                if (local || scope == KeyScope::View(View::Workflow))
                    && matches!(key.code, KeyCode::Char('h' | 'j' | 'k' | 'l' | 'r')) =>
            {
                Some(Action::Continue)
            }
            Resolution::Miss => None,
        }
    }

    fn handle_workflow(&mut self, key: KeyEvent, vault: &Workspace) -> Option<Action> {
        if matches!(self.workflow.panel, workflow::Panel::Confirm(_)) {
            return self.workflow.handle(key, &self.keymap);
        }
        if let Some(command) = self.workflow.command_for_key(key.code) {
            return Some(self.execute(Command::Workflow(command), vault));
        }
        self.workflow.handle(key, &self.keymap)
    }

    fn handle(&mut self, mut key: KeyEvent, vault: &Workspace) -> Action {
        use Action::*;
        if key.kind == KeyEventKind::Release {
            return Continue;
        }
        if self.cancel_calendar_preview() && key.code == KeyCode::Esc {
            return Continue;
        }
        if let Some(action) = self.markdown_key(key, vault) {
            return action;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return if key.code == KeyCode::Char('c') {
                Quit
            } else {
                Continue
            };
        }
        if self.pending_task_capture.take().is_some() {
            self.message.clear();
        }
        if let Some(action) = self.resolve_key(&mut key, vault) {
            return action;
        }
        match &mut self.overlay {
            Overlay::WorkspaceViews(chooser) => {
                match key.code {
                    KeyCode::Esc => self.overlay = Overlay::None,
                    KeyCode::Enter if key.kind == KeyEventKind::Press => {
                        let selected = chooser.selected_id().map(str::to_owned);
                        self.overlay = Overlay::None;
                        return WorkspaceSavedView(selected);
                    }
                    code => chooser.navigate(code),
                }
                return Continue;
            }
            Overlay::WorkItemEdit(form) => {
                if key.code == KeyCode::Esc {
                    self.overlay = Overlay::None;
                } else if key.kind == KeyEventKind::Press || key.code != KeyCode::Enter {
                    return form.handle(key.code, vault.timezone());
                }
                return Continue;
            }
            Overlay::UndoConfirm { dialog, previous } => {
                match key.code {
                    KeyCode::Esc => self.overlay = std::mem::take(previous.as_mut()),
                    KeyCode::Enter if key.kind == KeyEventKind::Press => {
                        let entry = dialog.entry.clone();
                        self.overlay = std::mem::take(previous.as_mut());
                        return Undo(entry);
                    }
                    code => dialog.viewport.scroll(code),
                }
                return Continue;
            }
            Overlay::Settings(form) => {
                self.message.clear();
                match form.handle(key.code) {
                    settings::Input::Continue => {}
                    settings::Input::Close => {
                        self.overlay = Overlay::Space(Default::default());
                    }
                    settings::Input::Command(command) => return Settings(command),
                }
                return Continue;
            }
            Overlay::Workbench(panel) => {
                self.message.clear();
                if let Some(action) = panel.handle(key, &mut self.message) {
                    return action;
                }
                self.overlay = Overlay::None;
                return Continue;
            }
            Overlay::Resume(panel) => {
                self.message.clear();
                if let Some(action) = panel.handle(key) {
                    return action;
                }
                self.overlay = Overlay::None;
                return Continue;
            }
            Overlay::Daily(panel) => {
                if matches!(key.code, KeyCode::Char(_) | KeyCode::Backspace) {
                    self.message.clear();
                }
                if let Some(action) = panel.handle(key) {
                    return action;
                }
                self.overlay = panel.close();
                self.message.clear();
                if matches!(self.overlay, Overlay::Workbench(_)) {
                    return Workbench(workbench::Step::Reload);
                }
                return Continue;
            }
            Overlay::Inspect(panel) => {
                if key.code == KeyCode::Char('s')
                    && panel.owns_key(key.code, self.workspace_zone.is_some())
                {
                    return Daily(daily::Step::Open(daily::Kind::Schedule, String::new()));
                }
                match panel.handle(key.code) {
                    Some(Reload) if matches!(vault, Workspace::Daemon { .. }) => panel.invalidate(),
                    Some(action) => return action,
                    None => self.overlay = Overlay::None,
                }
                return Continue;
            }
            Overlay::GraphEdit { viewport, .. } => {
                match key.code {
                    KeyCode::Esc | KeyCode::Char('n') => self.overlay = Overlay::None,
                    KeyCode::Char('y') | KeyCode::Enter => {
                        let edit = match std::mem::replace(&mut self.overlay, Overlay::None) {
                            Overlay::GraphEdit { edit, .. } => edit,
                            _ => unreachable!(),
                        };
                        return SetGraphDependencies(graph::Submission {
                            target: edit.target,
                            prerequisites: edit.prerequisites,
                            revision: edit.revision,
                        });
                    }
                    _ => viewport.scroll(key.code),
                }
                return Continue;
            }
            Overlay::WorkQuery(panel) => {
                if let Some(review) = &mut panel.batch {
                    match key.code {
                        KeyCode::Esc => {
                            let cancelled = review.can_confirm();
                            panel.batch = None;
                            if cancelled {
                                self.message =
                                    "Batch cancelled · no selected documents written".into();
                            }
                        }
                        KeyCode::Enter if key.kind == KeyEventKind::Press => {
                            if let Some(approval) = review.take_confirmation() {
                                return Action::CommitWorkItemBatch(approval);
                            }
                        }
                        code => review.viewport.scroll(code),
                    }
                    return Continue;
                }
                if let Some(form) = &mut panel.edit {
                    match key.code {
                        KeyCode::Esc => {
                            panel.edit = None;
                            self.message.clear();
                        }
                        KeyCode::Enter if key.kind != KeyEventKind::Press => {}
                        key => return form.handle(key, vault.timezone()),
                    }
                    return Continue;
                }
                match key.code {
                    KeyCode::Esc => self.overlay = Overlay::None,
                    KeyCode::Char(' ') if key.kind == KeyEventKind::Press => {
                        self.message = panel.toggle_mark();
                    }
                    KeyCode::Char('c') if key.kind == KeyEventKind::Press => {
                        self.message = panel.clear_marks();
                    }
                    KeyCode::Char('/') => {
                        self.open_command();
                        self.paste_command("work-search ");
                    }
                    KeyCode::Char('r') => return Action::Reload,
                    KeyCode::Enter if key.kind == KeyEventKind::Press => {
                        match panel
                            .selected_row()
                            .ok_or("Select a confirmed query row")
                            .and_then(work_item_edit::Form::new)
                        {
                            Ok(form) => {
                                panel.edit = Some(form);
                                self.message.clear();
                            }
                            Err(message) => self.message = message.into(),
                        }
                    }
                    key => panel.navigate(key),
                }
                return Continue;
            }
            Overlay::SavedViews(picker) => {
                match key.code {
                    KeyCode::Esc => self.overlay = Overlay::None,
                    KeyCode::Char('r') => return SavedView(saved_views::Command::List),
                    KeyCode::Enter if key.kind == KeyEventKind::Press => {
                        return SavedView(picker.open_selected());
                    }
                    key => picker.navigate(key),
                }
                return Continue;
            }
            Overlay::Command {
                input,
                previous,
                overflowed,
            } => {
                match key.code {
                    KeyCode::Esc => self.overlay = std::mem::take(previous.as_mut()),
                    KeyCode::Enter if key.kind == KeyEventKind::Press => {
                        let parsed = if *overflowed {
                            Err("Command exceeds the input size limit".into())
                        } else {
                            Command::parse(input)
                        };
                        if let Ok(command @ Command::Registered(_)) = parsed {
                            return self.execute(command, vault);
                        }
                        self.overlay = match &parsed {
                            Ok(
                                Command::SavedView(_)
                                | Command::WorkQuery(_)
                                | Command::WorkBatch(_),
                            )
                            | Err(_) => std::mem::take(previous.as_mut()),
                            _ => Overlay::None,
                        };
                        match parsed {
                            Ok(command) => return self.execute(command, vault),
                            Err(error) => self.message = error,
                        }
                    }
                    KeyCode::Backspace => {
                        input.pop();
                    }
                    KeyCode::Char(character)
                        if input.len() + character.len_utf8() <= work_query::COMMAND_LIMIT =>
                    {
                        input.push(character)
                    }
                    KeyCode::Char(_) => {
                        *overflowed = true;
                        self.message = "Command exceeds the input size limit".into()
                    }
                    _ => {}
                }
                return Continue;
            }
            Overlay::Picker { query, row } => {
                match key.code {
                    KeyCode::Esc => self.overlay = Overlay::None,
                    KeyCode::Enter => {
                        let Ok(matches) = picker::matches(vault, query) else {
                            return Continue;
                        };
                        let selected = matches.get(*row).map(|item| item.id);
                        self.overlay = Overlay::None;
                        if let Some(id) = selected {
                            self.switch(View::Outline, vault);
                            self.document_id = Some(id);
                            self.sync_row(vault, Some(FocusIdentity::Document(id)));
                            self.message.clear();
                        } else {
                            self.message = "No matching documents".into();
                        }
                    }
                    KeyCode::Up => {
                        *row = row.saturating_sub(1);
                    }
                    KeyCode::Down => {
                        if let Ok(matches) = picker::matches(vault, query) {
                            *row = move_row(*row, true, matches.len());
                        }
                    }
                    KeyCode::Backspace => {
                        query.pop();
                        *row = 0;
                    }
                    KeyCode::Char(character) => {
                        query.push(character);
                        *row = 0;
                    }
                    _ => {}
                }
                return Continue;
            }
            Overlay::InboxProject {
                inbox_id,
                revision,
                projects,
                row,
            } => {
                match key.code {
                    KeyCode::Esc => self.overlay = Overlay::None,
                    KeyCode::Enter => {
                        if let Some((project_id, _)) = projects.get(*row) {
                            let action = TriageInbox {
                                inbox_id: *inbox_id,
                                project_id: *project_id,
                                revision: revision.clone(),
                            };
                            self.overlay = Overlay::None;
                            return action;
                        }
                        self.message = "No Project available".into();
                    }
                    KeyCode::Up | KeyCode::Char('k') => *row = row.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        *row = move_row(*row, true, projects.len());
                    }
                    _ => {}
                }
                return Continue;
            }
            Overlay::Help(viewport) => {
                if key.code == KeyCode::Esc {
                    self.overlay = self
                        .help_origin
                        .take()
                        .map(|overlay| *overlay)
                        .unwrap_or_default();
                } else {
                    viewport.scroll(key.code);
                }
                return Continue;
            }
            Overlay::WorkItemReview { viewport, .. } => {
                if matches!(key.code, KeyCode::Esc | KeyCode::Char('?')) {
                    self.overlay = Overlay::None;
                } else {
                    viewport.scroll(key.code);
                }
                return Continue;
            }
            Overlay::Space(viewport) => {
                if key.code == KeyCode::Esc {
                    self.overlay = Overlay::None;
                } else {
                    viewport.scroll(key.code);
                }
                return Continue;
            }
            Overlay::Views(viewport) | Overlay::Create(viewport) => {
                if key.code == KeyCode::Esc {
                    self.overlay = Overlay::Space(Default::default());
                } else {
                    viewport.scroll(key.code);
                }
                return Continue;
            }
            Overlay::CreateForm(_)
                if key.code == KeyCode::Enter && key.kind != KeyEventKind::Press =>
            {
                return Continue;
            }
            Overlay::CreateForm(form) => {
                if let Some(action) = form.handle(key.code, &mut self.message) {
                    return action;
                }
                self.message.clear();
                self.overlay = Overlay::None;
                return Continue;
            }
            Overlay::Deadline(form) => {
                if let Some(action) = form.handle(key.code, &mut self.message) {
                    return action;
                }
                self.message.clear();
                self.overlay = Overlay::None;
                return Continue;
            }
            Overlay::Time => {
                if key.code == KeyCode::Esc {
                    self.overlay = Overlay::Space(Default::default());
                }
                return Continue;
            }
            Overlay::TimeBlock(form) => {
                if let Some(action) = form.handle(key.code, &mut self.message) {
                    return action;
                }
                self.message.clear();
                self.overlay = Overlay::None;
                return Continue;
            }
            Overlay::Proposals => {
                if let Some(action) = self.proposals.handle(key, &mut self.message) {
                    return action;
                }
                self.message.clear();
                self.overlay = Overlay::None;
                return Continue;
            }
            Overlay::CommandMenu { menu, previous } => {
                match key.code {
                    KeyCode::Esc => self.overlay = std::mem::take(previous.as_mut()),
                    KeyCode::Enter if key.kind == KeyEventKind::Press => {
                        let Some(id) = menu.matches().nth(menu.selected).map(|entry| entry.id)
                        else {
                            return Continue;
                        };
                        let anchor = menu.anchor.clone();
                        let entry_point = menu.entry_point;
                        self.overlay = std::mem::take(previous.as_mut());
                        let (action, evaluation) =
                            self.activate_anchored_command(id, entry_point, &anchor, vault);
                        if evaluation
                            == registry::Evaluation::Disabled(
                                registry::DisabledReason::AnchorChanged,
                            )
                            && matches!(self.overlay, Overlay::Proposals)
                        {
                            self.message = "Proposal selection changed · reopen actions".into();
                        }
                        return action;
                    }
                    code => menu.navigate(code),
                }
                return Continue;
            }
            Overlay::None => {}
        }
        if self.view == View::Workflow
            && let Some(action) = self.handle_workflow(key, vault)
        {
            return action;
        }
        if self.view.uses_task_workspace() {
            return self.handle_panes(key, vault);
        }
        if let Some(detail) = &self.calendar_detail
            && key.code != KeyCode::Char('g')
        {
            match key.code {
                KeyCode::Esc => {
                    self.close_calendar_detail(vault);
                }
                KeyCode::PageUp | KeyCode::PageDown | KeyCode::Home | KeyCode::End => {
                    detail.viewport.scroll(key.code);
                }
                _ => {}
            }
            return Continue;
        }
        match key.code {
            KeyCode::Char('t') if self.view == View::Inbox => {
                let entries = match self.inbox_rows(vault) {
                    Ok(entries) => entries,
                    Err(error) => {
                        self.message = format!("Inbox unavailable · {error:#}");
                        return Continue;
                    }
                };
                let Some(entry) = entries
                    .iter()
                    .filter(|entry| entry.project_id.is_none())
                    .nth(self.row)
                else {
                    self.message = "Inbox is empty".into();
                    return Continue;
                };
                let inbox_id = entry.id;
                let revision = match vault {
                    Workspace::Daemon { .. } => Some(InboxRevision::Daemon(entry.revision.clone())),
                    Workspace::Local(vault) => {
                        vault.revision(inbox_id).cloned().map(InboxRevision::Local)
                    }
                };
                let Some(revision) = revision else {
                    self.message = "Inbox entry has no revision; reload the Vault".into();
                    return Continue;
                };
                let outline = match vault.outline_for_action() {
                    Ok(outline) => outline,
                    Err(error) => {
                        self.message = format!("Project list unavailable · {error:#}");
                        return Continue;
                    }
                };
                self.overlay = Overlay::InboxProject {
                    inbox_id,
                    revision,
                    projects: outline
                        .iter()
                        .filter(|row| row.is_project())
                        .map(|row| (row.id, row.title.clone()))
                        .collect(),
                    row: 0,
                };
                self.message.clear();
            }
            KeyCode::Char('g') if matches!(self.view, View::Day | View::Agenda | View::Outline) => {
                if self.calendar_loading(vault) {
                    self.message = "Calendar is loading · try again once loaded".into();
                    return Continue;
                }
                let Some(id) = self.selected_document(vault) else {
                    self.message = "Select a WorkUnit to open Graph".into();
                    return Continue;
                };
                match self.graph_nodes(vault) {
                    Ok(nodes) if nodes.iter().any(|node| node.id == id) => {
                        self.document_id = Some(id);
                        self.switch(View::Graph, vault);
                        self.message.clear();
                    }
                    Ok(_) => self.message = "Select a WorkUnit to open Graph".into(),
                    Err(error) => self.message = format!("Graph unavailable · {error:#}"),
                }
            }
            KeyCode::Esc if self.view == View::Graph => self.graph_selection = None,
            KeyCode::Esc if self.view.uses_dates() => {
                if self.anchor.take().is_some() {
                    if self.view == View::Agenda {
                        self.pending_calendar_focus = None;
                        self.row = 0;
                    }
                } else if !self.pop_calendar_back(vault) && self.view == View::Agenda {
                    self.pending_calendar_focus = None;
                    self.row = 0;
                }
            }
            KeyCode::Char('x') if self.view == View::Graph => {
                if let Some(id) = self.selected_document(vault) {
                    let selected = self.graph_selection.get_or_insert_with(BTreeSet::new);
                    if !selected.remove(&id) {
                        selected.insert(id);
                    }
                }
            }
            KeyCode::Char('a' | 'd') if self.view == View::Graph => {
                let operation = if key.code == KeyCode::Char('a') {
                    mcbtodo_domain::DependencyOperation::Add
                } else {
                    mcbtodo_domain::DependencyOperation::Remove
                };
                return self.execute(Command::GraphDependencies(operation), vault);
            }
            KeyCode::PageUp if self.view == View::Week => self.change_day(-7),
            KeyCode::PageDown if self.view == View::Week => self.change_day(7),
            KeyCode::Left => self.navigate(registry::CommandId::Left, vault),
            KeyCode::Right => self.navigate(registry::CommandId::Right, vault),
            KeyCode::Up => self.navigate(registry::CommandId::Up, vault),
            KeyCode::Down => self.navigate(registry::CommandId::Down, vault),
            _ => {}
        }
        Continue
    }

    fn navigate(&mut self, id: registry::CommandId, vault: &Workspace) {
        use registry::CommandId::{Down, Left, Right, Up};
        if self.view.uses_task_workspace() {
            let code = match id {
                Left => KeyCode::Left,
                Right => KeyCode::Right,
                Up => KeyCode::Up,
                Down => KeyCode::Down,
                _ => return,
            };
            self.navigate_panes(code);
            return;
        }
        if let Some(detail) = &self.calendar_detail {
            match id {
                Up => detail.viewport.scroll(KeyCode::Up),
                Down => detail.viewport.scroll(KeyCode::Down),
                _ => {}
            }
            return;
        }
        match id {
            Left | Right if self.view.uses_dates() || self.view == View::Timeline => {
                self.change_day(if id == Left { -1 } else { 1 });
            }
            Left | Right if self.view == View::Graph => self.follow_edge(id == Right, vault),
            Up | Down => self.vertical(id == Down, vault),
            _ => {}
        }
    }

    fn vertical(&mut self, down: bool, vault: &Workspace) {
        match self.view {
            View::Month => self.change_day(if down { 7 } else { -7 }),
            View::Week => {
                if let Ok(week) = self.week(vault) {
                    let hour = self.week_hour.min(week.hours.len().saturating_sub(1));
                    self.week_hour = move_row(hour, down, week.hours.len());
                }
            }
            View::Graph => {
                let (row, id) = {
                    let nodes = self.graph_nodes(vault).unwrap_or_default();
                    let row = move_row(self.row, down, nodes.len());
                    (row, nodes.get(row).map(|node| node.id))
                };
                self.row = row;
                if let Some(id) = id {
                    self.document_id = Some(id);
                }
            }
            View::Day | View::Agenda | View::Outline | View::Timeline | View::Inbox => {
                if let Ok(focuses) = self.try_row_focuses(vault) {
                    self.row = move_row(self.row, down, focuses.len());
                    if let Some(focus) = focuses.get(self.row) {
                        self.document_id = Some(focus.document_id());
                    }
                }
            }
            View::Workflow | View::Tasks | View::Projects => {}
        }
    }

    fn triage_inbox(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        inbox_id: Id,
        project_id: Id,
        revision: InboxRevision,
    ) {
        use mcbtodo_client::daemon_client::{WriteFailure, triage_inbox};

        let result = match revision {
            InboxRevision::Daemon(inbox_revision) => {
                triage_inbox(paths, inbox_id, project_id, inbox_revision)
            }
            InboxRevision::Local(revision) => match LocalMarkdown::new(root, vault.timezone())
                .triage_inbox_entry(inbox_id, project_id, revision)
            {
                Ok(_) => Ok(true),
                Err(WriteError::PublishedButNotSynced { document, .. })
                    if document.id == inbox_id =>
                {
                    Ok(false)
                }
                Err(
                    WriteError::StaleRevision { .. }
                    | WriteError::InboxEntryNotFound { .. }
                    | WriteError::ProjectNotFound { .. },
                ) => Err(WriteFailure::StaleRevision),
                Err(error) => Err(WriteFailure::Rejected(format!("{error:#}"))),
            },
        };
        self.message = match result {
            Ok(synced) => {
                self.reload(root, vault);
                let saved = if synced {
                    "Inbox entry converted to Task"
                } else {
                    "Inbox entry converted · directory sync could not be confirmed"
                };
                if self.message == "Vault reloaded" {
                    saved.into()
                } else {
                    format!("{saved} · {}", self.message)
                }
            }
            Err(WriteFailure::StaleRevision) => {
                "Inbox entry or Project changed · r to reload, then retry".into()
            }
            Err(WriteFailure::Rejected(error)) => format!("Inbox triage failed · {error}"),
            Err(WriteFailure::Unknown) => {
                self.reload(root, vault);
                format!("Inbox triage outcome unknown · Check entry {inbox_id} before retrying")
            }
        };
    }

    fn follow_edge(&mut self, forward: bool, vault: &Workspace) {
        let next = {
            let nodes = self.graph_nodes(vault).unwrap_or_default();
            nodes.get(self.row).and_then(|node| {
                let neighbors = if forward {
                    &node.dependents
                } else {
                    &node.prerequisites
                };
                neighbors.first().map(|&row| (row, nodes[row].id))
            })
        };
        if let Some((row, id)) = next {
            self.row = row;
            self.document_id = Some(id);
        }
    }

    fn source(&self, vault: &Workspace) -> Result<Option<PathBuf>> {
        let selected = if let Some(detail) = &self.calendar_detail {
            Some(detail.focus.document_id())
        } else if self.view.uses_task_workspace() {
            self.pane_workspace().selected_document_id()
        } else {
            self.try_row_focuses(vault)?
                .get(self.row)
                .map(|focus| focus.document_id())
        };
        let Some(id) = selected else {
            return Ok(None);
        };
        match vault {
            Workspace::Daemon { views, .. } => views.document_source(id).map(Some),
            Workspace::Local(vault) => Ok(vault.source(id).map(Path::to_owned)),
        }
    }

    fn selected_document(&self, vault: &Workspace) -> Option<Id> {
        if self.view.uses_task_workspace() {
            return self.pane_workspace().selected_document_id();
        }
        if let Some(detail) = &self.calendar_detail {
            return Some(detail.focus.document_id());
        }
        if self.view == View::Graph {
            return self
                .graph_nodes(vault)
                .ok()?
                .get(self.row)
                .map(|node| node.id);
        }
        self.row_ids(vault).get(self.row).copied()
    }

    fn selected_time_target(&self, vault: &Workspace, accepts_tasks: bool) -> Result<Option<Id>> {
        let eligible = |row: &OutlineItem| {
            row.is_legacy_work_unit() || (accepts_tasks && row.is_legacy_task())
        };
        if self.view == View::Outline {
            return Ok(self
                .outline_rows(vault)?
                .get(self.row)
                .filter(|row| eligible(row))
                .map(|row| row.id));
        }
        let selected = if self.view.uses_task_workspace() {
            self.pane_workspace().selected_document_id()
        } else {
            self.try_row_focuses(vault)?
                .get(self.row)
                .map(|focus| focus.document_id())
        };
        let Some(id) = selected else {
            return Ok(None);
        };
        let eligible = match vault {
            Workspace::Daemon { .. } => vault
                .outline_for_action()?
                .iter()
                .any(|row| row.id == id && eligible(row)),
            Workspace::Local(vault) if accepts_tasks => vault.is_reminder_target(id),
            Workspace::Local(vault) => vault.is_work_unit(id),
        };
        Ok(eligible.then_some(id))
    }

    fn graph_nodes(&self, vault: &Workspace) -> Result<Rc<[graph::Node]>> {
        let vault = match vault {
            Workspace::Daemon { timezone, views } => return views.graph(*timezone),
            Workspace::Local(vault) => vault,
        };
        let mut cached = self.graph_nodes.borrow_mut();
        Ok(cached
            .get_or_insert_with(|| {
                graph::nodes(&mcbtodo_local::markdown_local::project_work_unit_graph(vault).nodes)
                    .into()
            })
            .clone())
    }

    fn selected_work_item_destination(
        &self,
        vault: &Workspace,
    ) -> Result<Option<creation::WorkItemDestination>> {
        use mcbtodo_domain::WorkItemPlacement;

        if self.view.uses_task_workspace() {
            return self
                .pane_workspace()
                .quick_capture_destination(self.workspace_outline.as_deref().map(Vec::as_slice));
        }
        if self.view != View::Outline {
            return Ok(None);
        }
        let rows = self.outline_rows(vault)?;
        let Some(row) = rows.get(self.row) else {
            return Ok(None);
        };
        let placement = if row.is_project() {
            WorkItemPlacement::Project(row.id)
        } else if row.work_item.is_some() {
            WorkItemPlacement::Parent(row.id)
        } else {
            anyhow::bail!("selected Outline item has no WorkItem placement metadata");
        };
        Ok(Some(creation::WorkItemDestination {
            placement,
            title: row.title.clone(),
            revision: row.revision.clone(),
        }))
    }

    fn selected_project(&self, vault: &Workspace) -> Result<Option<creation::TaskProject>> {
        if self.view != View::Outline {
            return Ok(None);
        }
        let rows = self.outline_rows(vault)?;
        let Some(row) = rows.get(self.row).filter(|row| row.is_project()) else {
            return Ok(None);
        };
        let revision = match vault {
            Workspace::Daemon { .. } => creation::ProjectRevision::Daemon(row.revision.clone()),
            Workspace::Local(local) => {
                let Some(revision) = project_revision_in_snapshot(local, row.id) else {
                    return Ok(None);
                };
                creation::ProjectRevision::Local(revision)
            }
        };
        Ok(Some(creation::TaskProject {
            id: row.id,
            title: row.title.clone(),
            revision,
        }))
    }

    fn open_task_capture(&mut self, vault: &Workspace, pending: Option<PendingTaskCapture>) {
        match self.selected_project(vault) {
            Ok(Some(project))
                if pending
                    .and_then(|intent| intent.project_id)
                    .is_none_or(|id| id == project.id) =>
            {
                self.message.clear();
                self.overlay = Overlay::CreateForm(creation::Form::task(project));
            }
            Ok(_) => {
                self.message = "Select a Project in Outline to capture a Task".into();
            }
            Err(error) if error.is::<daemon_views::OutlineLoading>() => {
                // No row numbers survive a refresh. Keep the retained focus, if any,
                // and resolve the target only after the active snapshot restores it.
                self.pending_task_capture = Some(pending.unwrap_or(PendingTaskCapture {
                    project_id: self.document_id,
                }));
                self.overlay = Overlay::None;
                self.message = "Waiting for Project list · Any key cancels Task capture".into();
            }
            Err(error) => {
                self.message = format!("Cannot load Projects · {error:#} · r reload");
            }
        }
    }

    fn reload(&mut self, root: &Path, vault: &mut Workspace) {
        if matches!(vault, Workspace::Daemon { .. }) {
            self.refresh_daemon_views(vault);
            self.task_workspace.invalidate();
            self.project_workspace.invalidate();
            self.message = "Vault reloaded".into();
            return;
        }
        match LocalMarkdown::new(root, vault.timezone()).snapshot() {
            Ok(next) => {
                self.install_vault(vault, next);
                self.vault_warning = None;
                self.message = "Vault reloaded".into();
            }
            Err(error) => {
                self.message = format!("Reload failed · {error:#}");
            }
        }
    }

    fn set_work_item_status(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        id: Id,
        revision: String,
        status: WorkItemStatus,
    ) {
        let before = self
            .view
            .uses_task_workspace()
            .then(|| self.pane_workspace().focused_work_focus())
            .flatten()
            .filter(|work| work.id == id && work.revision == revision);
        let result = undo::Mutation::Status(status).write(root, vault, paths, id, &revision);
        if let (Some(work), Ok((new_revision, _))) = (&before, &result) {
            if self.pane_workspace().effective_primary_pane() == task_workspace::Pane::Board {
                self.pane_workspace_mut().focus_board_card(id, status);
            }
            if work.source == WorkItemSource::Native
                && work.status.is_active()
                && status != work.status
                && status.can_transition_to(work.status)
                && new_revision != &revision
            {
                self.undo_stack.push(undo::UndoEntry {
                    id,
                    title: work.title.clone(),
                    revision: new_revision.clone(),
                    before_revision: revision.clone(),
                    summary: format!("{} → {}", work.status.as_str(), status.as_str()),
                    inverse: undo::Mutation::Status(work.status),
                });
            }
        }
        self.finish_work_item_write(
            root,
            vault,
            result
                .map(|(_, synced)| synced)
                .map_err(anyhow::Error::from),
            status.as_str(),
        );
    }

    fn selected_native_work_item(&mut self, vault: &Workspace) -> Option<registry::WorkFocus> {
        let focused = if self.view.uses_task_workspace() {
            self.pane_workspace().focused_work_focus()
        } else if self.view == View::Outline {
            match self.outline_rows(vault) {
                Ok(rows) => rows.get(self.row).and_then(|row| {
                    let item = row.work_item.as_ref()?;
                    Some(registry::WorkFocus {
                        id: row.id,
                        row: self.row,
                        title: row.title.clone(),
                        revision: row.revision.clone(),
                        status: item.status,
                        source: item.source,
                    })
                }),
                Err(error) => {
                    self.message = format!("Cannot load Outline · {error:#}");
                    return None;
                }
            }
        } else {
            None
        };
        focused
            .filter(|work| work.source == WorkItemSource::Native)
            .or_else(|| {
                self.message =
                    "Select a native WorkItem in Tasks, Projects or Outline first".into();
                None
            })
    }

    fn edit_work_item_planning(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        id: Id,
        revision: String,
        edit: WorkItemPlanningEdit,
    ) {
        let result = match vault {
            Workspace::Daemon { .. } => {
                mcbtodo_client::daemon_client::edit_work_item_planning(paths, id, revision, edit)
                    .map(|(_, synced)| synced)
                    .map_err(anyhow::Error::from)
            }
            Workspace::Local(local) => LocalMarkdown::new(root, local.timezone())
                .edit_work_item_planning(id, &revision, edit, true)
                .map(|(_, synced)| synced)
                .map_err(anyhow::Error::from),
        };
        let label = match edit {
            WorkItemPlanningEdit::SetEstimate { .. } => "estimate saved",
            WorkItemPlanningEdit::ClearEstimate => "estimate cleared",
            WorkItemPlanningEdit::SetPlan { .. } => "plan saved",
            WorkItemPlanningEdit::ClearPlan => "plan cleared",
        };
        self.finish_work_item_write(root, vault, result, label);
    }

    fn edit_work_item_dependency(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        id: Id,
        revision: String,
        edit: WorkItemDependencyEdit,
    ) {
        let result = match vault {
            Workspace::Daemon { .. } => {
                mcbtodo_client::daemon_client::edit_work_item_dependency(paths, id, revision, edit)
                    .map(|(_, synced)| synced)
                    .map_err(anyhow::Error::from)
            }
            Workspace::Local(local) => LocalMarkdown::new(root, local.timezone())
                .edit_work_item_dependency(id, &revision, edit, true)
                .map(|(_, synced)| synced)
                .map_err(anyhow::Error::from),
        };
        let label = match edit.operation {
            DependencyOperation::Add => "prerequisite added",
            DependencyOperation::Remove => "prerequisite absent",
        };
        self.finish_work_item_write(root, vault, result, label);
    }

    fn open_work_item_evidence(&mut self, vault: &Workspace, paths: &WorkspacePaths, id: Id) {
        let result = match vault {
            Workspace::Daemon { .. } => {
                mcbtodo_client::daemon_client::work_item_evidence(paths, id)
            }
            Workspace::Local(local) => work_item_evidence_in_snapshot(local, id)
                .ok_or_else(|| anyhow::anyhow!("WorkItem {id} was not found")),
        };
        match result {
            Ok(item) => {
                let binding = item
                    .workflow_revision
                    .as_ref()
                    .map_or("None", |revision| revision.as_str());
                let mut lines = vec![
                    format!("WorkItem {}", item.id),
                    format!("Workflow Binding: {binding}"),
                ];
                if item.evidence.is_empty() {
                    lines.push("No recorded Evidence".into());
                }
                lines.extend(item.evidence.into_iter().map(|reference| {
                    format!("Run {} · step {}", reference.run_id, reference.step_index)
                }));
                self.show_work_item_review(" WorkItem Evidence ", lines.join("\n"));
            }
            Err(error) => self.message = format!("Evidence query failed · {error:#}"),
        }
    }

    fn open_work_item_history(&mut self, vault: &Workspace, paths: &WorkspacePaths, id: Id) {
        let result = match vault {
            Workspace::Daemon { .. } => mcbtodo_client::daemon_client::work_item_history(paths, id),
            Workspace::Local(local) => local.work_item_history(id).and_then(|items| {
                items.with_context(|| format!("Native WorkItem {id} was not found"))
            }),
        };
        match result {
            Ok(items) => {
                let text = if items.is_empty() {
                    "No recorded completion history".into()
                } else {
                    use std::fmt::Write as _;
                    let mut text = String::new();
                    for (index, item) in items.iter().enumerate() {
                        let label = match item.kind {
                            WorkItemCompletionKind::Completed => "Completed",
                            WorkItemCompletionKind::Reopened => "Reopened",
                        };
                        let time = item.recorded_at.with_timezone(&vault.timezone());
                        let _ =
                            writeln!(text, "{}. {label}\n{}", index + 1, time.format("%F %T %:z"));
                    }
                    text.truncate(text.trim_end().len());
                    text
                };
                self.show_work_item_review(" Completion History ", text);
            }
            Err(error) => self.message = format!("WorkItem history query failed · {error:#}"),
        }
    }

    fn show_work_item_review(&mut self, title: &'static str, text: String) {
        self.message.clear();
        self.overlay = Overlay::WorkItemReview {
            title,
            viewport: Default::default(),
            text,
        };
    }

    fn finish_work_item_write(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        result: anyhow::Result<bool>,
        label: &str,
    ) {
        match result {
            Ok(synced) => {
                self.reload(root, vault);
                let result = format!("WorkItem · {label}");
                if self.message == "Vault reloaded" {
                    self.message = result;
                } else {
                    self.message = format!("{result} · {}", self.message);
                }
                if !synced {
                    self.message.push_str(" · Directory sync uncertain");
                }
            }
            Err(error) => {
                self.reload(root, vault);
                self.message = format!("WorkItem update failed · {error:#}");
            }
        }
    }

    fn refresh_external(&mut self, root: &Path, vault: &mut Workspace) -> bool {
        let Workspace::Local(local) = vault else {
            self.refresh_daemon_views(vault);
            return true;
        };
        match LocalMarkdown::new(root, local.timezone()).snapshot() {
            Ok(next) => {
                let recovered = self.vault_warning.take().is_some();
                if local.has_same_documents(&next) {
                    // A local action may already have loaded these exact bytes.
                    return recovered;
                }
                self.install_vault(vault, next);
                self.message = "Vault reloaded".into();
                true
            }
            Err(error) => {
                let warning = format!("Reload failed · {error:#}");
                if self.vault_warning.as_ref() == Some(&warning) {
                    return false;
                }
                self.vault_warning = Some(warning);
                true
            }
        }
    }

    fn install_vault(&mut self, vault: &mut Workspace, next: Vault) {
        let preferred = self
            .calendar_detail
            .as_ref()
            .map(|detail| detail.focus)
            .or_else(|| self.selected_focus(vault))
            .or_else(|| self.document_id.map(FocusIdentity::Document));
        *vault = Workspace::Local(std::sync::Arc::new(next));
        self.invalidate_work_query();
        *self.graph_nodes.get_mut() = None;
        *self.displayed_work.get_mut() = None;
        self.restore_focus(vault, preferred);
    }

    fn refresh_daemon_views(&mut self, vault: &mut Workspace) {
        let preferred = self
            .calendar_detail
            .as_ref()
            .map(|detail| detail.focus)
            .or_else(|| self.selected_focus(vault))
            .or(self.pending_calendar_focus)
            .or_else(|| self.document_id.map(FocusIdentity::Document));
        vault.invalidate_daemon_views();
        // Keep rows for the same query during watcher refresh. The observed
        // revision still binds edits if the next reply has not arrived yet.
        self.task_workspace.refresh();
        self.project_workspace.refresh();
        self.invalidate_query_overlay();
        if matches!(self.overlay, Overlay::CommandMenu { .. }) {
            *self.displayed_work.get_mut() = None;
        }
        self.restore_focus(vault, preferred);
    }

    fn invalidate_work_query(&mut self) {
        self.task_workspace.invalidate();
        self.project_workspace.invalidate();
        self.invalidate_query_overlay();
    }

    fn invalidate_query_overlay(&mut self) {
        self.workspace_outline = None;
        if let Overlay::WorkQuery(panel) = self.overlay.under_command_mut() {
            panel.invalidate(&mut self.work_queries);
        }
    }

    fn poll_work_query(&mut self, vault: &Workspace, paths: &WorkspacePaths) -> bool {
        if let Overlay::WorkQuery(panel) = self.overlay.under_command_mut() {
            panel.poll(&mut self.work_queries, vault, paths)
        } else {
            false
        }
    }

    fn open_command(&mut self) {
        self.overlay = Overlay::Command {
            input: String::new(),
            previous: Box::new(std::mem::take(&mut self.overlay)),
            overflowed: false,
        };
    }

    fn open_work_query(&mut self, request: work_query::Request) {
        let mut panel = work_query::Panel::new(request);
        if let Overlay::WorkQuery(previous) = &mut self.overlay {
            panel.preserve_marks_from(previous);
        }
        panel.invalidate(&mut self.work_queries);
        self.overlay = Overlay::WorkQuery(panel);
        self.message.clear();
    }

    fn paste_command(&mut self, text: &str) {
        if self.markdown_paste(text) {
            return;
        }
        if let Overlay::WorkItemEdit(form) = &mut self.overlay {
            form.paste(text);
            return;
        }
        if let Overlay::WorkQuery(panel) = &mut self.overlay
            && let Some(form) = &mut panel.edit
        {
            form.paste(text);
            return;
        }
        if let Overlay::Command {
            input, overflowed, ..
        } = &mut self.overlay
        {
            if text.len() <= work_query::COMMAND_LIMIT - input.len() {
                input.push_str(text);
            } else {
                *overflowed = true;
                self.message = "Paste exceeds the command input size limit".into();
            }
        }
    }

    fn sync_calendar_demand(&mut self, vault: &mut Workspace) -> bool {
        let projection = if self.view == View::Agenda && self.agenda_uses_month(vault) {
            View::Month
        } else {
            self.view
        };
        let Workspace::Daemon { timezone, views } = vault else {
            return false;
        };
        // These full-screen panels own their rows. Keep invalidating the
        // underlying calendar on changes, but request it only on return.
        let covered = matches!(
            self.overlay.under_command(),
            Overlay::Workbench(_) | Overlay::Resume(_) | Overlay::Daily(_)
        );
        let target = (projection.uses_calendar() && !covered)
            .then(|| (self.calendar_window(projection), *timezone));
        let update = views.sync_calendar_window(target);
        self.apply_calendar_update(vault, update)
    }

    fn poll_calendar(&mut self, vault: &mut Workspace) -> bool {
        let Workspace::Daemon { views, .. } = vault else {
            return false;
        };
        let update = views.poll_calendar();
        self.apply_calendar_update(vault, update)
    }

    fn apply_calendar_update(
        &mut self,
        vault: &Workspace,
        update: calendar_async::CalendarUpdate,
    ) -> bool {
        match update {
            calendar_async::CalendarUpdate::None => return false,
            calendar_async::CalendarUpdate::Redraw => return true,
            calendar_async::CalendarUpdate::RowsChanged => {}
        }
        if matches!(self.view, View::Day | View::Agenda | View::Timeline) {
            let preferred = self.pending_calendar_focus.take();
            self.sync_row(vault, preferred);
            if let Some(focus) = self.selected_focus(vault) {
                self.calendar_focus = Some(focus);
                self.document_id = Some(focus.document_id());
            }
        }
        true
    }

    fn poll_outline(&mut self, vault: &mut Workspace) -> bool {
        let Workspace::Daemon { timezone, views } = vault else {
            return false;
        };
        let received_rows = match views.poll_outline(*timezone) {
            None => return false,
            Some(daemon_views::OutlineUpdate::RowsChanged) => true,
            Some(daemon_views::OutlineUpdate::Redraw) => false,
        };
        if received_rows && self.view == View::Outline {
            self.sync_row(vault, self.document_id.map(FocusIdentity::Document));
            if let Some(id) = self.selected_document(vault) {
                self.document_id = Some(id);
            }
        }
        if received_rows && let Overlay::Picker { row, .. } = &mut self.overlay {
            *row = 0;
        }
        if let Some(pending) = self.pending_task_capture.take() {
            self.open_task_capture(vault, Some(pending));
        }
        true
    }

    fn restore_focus(&mut self, vault: &Workspace, preferred: Option<FocusIdentity>) {
        if let Overlay::Resume(panel) = &mut self.overlay {
            panel.changed = true;
        }
        if let Overlay::Inspect(panel) = &mut self.overlay {
            panel.invalidate();
        }
        self.document_id = preferred.map(FocusIdentity::document_id);
        self.sync_row(vault, preferred);
        if self.graph_selection.is_some()
            && let Ok(nodes) = self.graph_nodes(vault)
            && let Some(selected) = &mut self.graph_selection
        {
            let known: BTreeSet<_> = nodes.iter().map(|node| node.id).collect();
            selected.retain(|id| known.contains(id));
        }
    }

    fn apply_proposal(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        reviewed: &Proposal,
    ) {
        let id = reviewed.id;
        let zone = vault.timezone();
        let apply = mcbtodo_local::proposal::Queue::open(root, zone, paths)
            .and_then(|queue| crate::proposal::apply_reviewed_interactively(&queue, reviewed));
        if let Err(error) = apply {
            self.message = self.proposals.failure_message("apply", &error);
            return;
        }

        self.reload(root, vault);
        let mut message = format!("Applied proposal {id}");
        if self.message != "Vault reloaded" {
            message.push_str(" · ");
            message.push_str(&self.message);
        }
        self.proposals.detail = None;
        if let Err(error) =
            self.proposals
                .execute(root, zone, paths, &proposal_review::Request::List)
        {
            // The write succeeded even if the queue could not be refreshed.
            message.push_str(&format!(" · Proposal list refresh failed · {error:#}"));
        }
        self.message = message;
    }

    fn set_graph_dependencies(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        edit: graph::Submission,
    ) {
        let target = edit.target;
        let local = match vault {
            Workspace::Local(local) => local,
            Workspace::Daemon { views, .. } => {
                self.message = match views.set_dependencies(edit) {
                    Ok(synced) => {
                        self.graph_selection = None;
                        vault.invalidate_daemon_views();
                        self.sync_row(vault, Some(FocusIdentity::Document(target)));
                        if synced {
                            "Dependencies updated".into()
                        } else {
                            "Dependencies updated · directory sync could not be confirmed".into()
                        }
                    }
                    Err(mcbtodo_client::daemon_client::WriteFailure::StaleRevision) => {
                        vault.invalidate_daemon_views();
                        "WorkUnit changed · r to reload, then retry".into()
                    }
                    Err(mcbtodo_client::daemon_client::WriteFailure::Rejected(error)) => {
                        format!("Graph edit failed · {error}")
                    }
                    Err(mcbtodo_client::daemon_client::WriteFailure::Unknown) => {
                        vault.invalidate_daemon_views();
                        self.sync_row(vault, Some(FocusIdentity::Document(target)));
                        format!(
                            "Graph edit outcome unknown · Check WorkUnit {target} before retrying"
                        )
                    }
                };
                return;
            }
        };
        let Some(revision) = local
            .revision(target)
            .filter(|r| r.digest() == edit.revision)
        else {
            self.message = "WorkUnit changed · r to reload, then retry".into();
            return;
        };
        match LocalMarkdown::new(root, local.timezone()).set_work_unit_dependencies(
            target,
            edit.prerequisites,
            revision.clone(),
        ) {
            Ok(_) => {
                self.graph_selection = None;
                self.reload(root, vault);
                if self.message == "Vault reloaded" {
                    self.message = "Dependencies updated".into();
                }
            }
            Err(WriteError::StaleRevision { .. }) => {
                self.message = "WorkUnit changed · r to reload, then retry".into();
            }
            Err(error) => self.message = format!("Graph edit failed · {error:#}"),
        }
    }
}

fn move_row(row: usize, down: bool, len: usize) -> usize {
    if down {
        row.saturating_add(1).min(len.saturating_sub(1))
    } else {
        row.saturating_sub(1)
    }
}

impl State {
    fn open_settings(&mut self, paths: &WorkspacePaths) {
        self.message.clear();
        self.overlay = Overlay::Settings(settings::Form::load(paths));
    }

    fn apply_settings(
        &mut self,
        command: settings::Command,
        paths: &WorkspacePaths,
        active_timezone: chrono_tz::Tz,
    ) -> Option<TuiTheme> {
        let Overlay::Settings(form) = &mut self.overlay else {
            unreachable!("Settings commands originate from the Settings overlay");
        };
        match command {
            settings::Command::OpenKeyboard => {
                let loaded = settings::ShortcutForm::load(paths);
                if let Ok(shortcuts) = &loaded
                    && let Err(error) = shortcuts.loaded()
                {
                    self.message = format!("{error:#}");
                }
                form.subpage = Some(settings::Subpage::Keyboard(loaded));
                return None;
            }
            settings::Command::OpenAgents => {
                form.subpage = Some(settings::Subpage::Agents(settings::AgentPage::load(paths)));
                return None;
            }
            #[cfg(target_os = "linux")]
            settings::Command::OpenCodex => {
                self.message.clear();
                form.subpage = Some(settings::Subpage::Codex(settings::CodexForm::load(paths)));
                return None;
            }
            settings::Command::Reload => {
                let result = form.reload(paths);
                if result.is_ok()
                    && let Some(settings::Subpage::Keyboard(Ok(shortcuts))) = &form.subpage
                {
                    match shortcuts.loaded() {
                        Ok(loaded) => self.keymap = loaded.clone(),
                        Err(error) => {
                            self.message = format!("{error:#}");
                            return None;
                        }
                    }
                }
                self.message = settings::reload_feedback(result);
                return None;
            }
            settings::Command::Save => {}
        }

        match &mut form.subpage {
            Some(settings::Subpage::Keyboard(Ok(shortcuts))) => {
                self.message = match shortcuts.save(paths) {
                    Ok((written, keymap)) => {
                        self.keymap = keymap;
                        form.subpage = None;
                        if written {
                            "Key bindings saved"
                        } else {
                            "Key bindings unchanged"
                        }
                        .into()
                    }
                    Err(error) => settings::save_error(&error),
                };
                return None;
            }
            Some(settings::Subpage::Keyboard(Err(_))) => return None,
            #[cfg(target_os = "linux")]
            Some(settings::Subpage::Agents(page)) => {
                self.message = match page.save(paths) {
                    Ok(message) => message.into(),
                    Err(error) => settings::save_error(&error),
                };
                return None;
            }
            #[cfg(not(target_os = "linux"))]
            Some(settings::Subpage::Agents(_)) => return None,
            #[cfg(target_os = "linux")]
            Some(settings::Subpage::Codex(draft)) => {
                if let Ok(draft) = draft {
                    self.message = match draft.save(paths) {
                        Ok(written) => {
                            form.subpage =
                                Some(settings::Subpage::Agents(settings::AgentPage::load(paths)));
                            if written {
                                "Codex settings saved · Used on the next attempt"
                            } else {
                                "Codex settings unchanged"
                            }
                            .into()
                        }
                        Err(error) => settings::save_error(&error),
                    };
                }
                return None;
            }
            None => {}
        }

        let preferences = form.preferences.as_mut().ok()?;
        let worker_limit_changed = preferences.worker_limit_changed();
        let (updated, written) = match preferences.save(paths) {
            Ok(saved) => saved,
            Err(error) => {
                self.message = settings::save_error(&error);
                return None;
            }
        };
        self.message = if written {
            "Settings saved"
        } else {
            "Settings unchanged"
        }
        .into();
        if updated.timezone != active_timezone {
            self.message.push_str(if self.has_timezone_override {
                " · Restart without --timezone to apply"
            } else {
                " · Restart for the new timezone"
            });
        }
        if worker_limit_changed {
            self.message.push_str(" · Restart daemon for Worker slots");
        }
        self.home_view = updated.home_view;
        self.overlay = Overlay::None;
        Some(updated.tui_theme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    pub(super) fn fixture() -> Workspace {
        Workspace::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/vault"),
            "Asia/Shanghai".parse().unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn settings_save_shortcuts_and_update_the_live_hints_and_input() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = Workspace::load(home.path(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let screen = |state: &State, width, height| -> Result<String> {
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            let model = session::present(state, &vault);
            let frame =
                terminal.draw(|frame| render::draw(frame, &model, theme::Theme::default()))?;
            Ok(frame
                .buffer
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect())
        };
        let open = |state: &mut State| {
            assert_eq!(
                state.handle(key(KeyCode::F(2)), &vault),
                Action::Settings(settings::Command::OpenKeyboard)
            );
            state.apply_settings(settings::Command::OpenKeyboard, &paths, vault.timezone());
        };
        let save = |state: &mut State| {
            assert_eq!(
                state.handle(key(KeyCode::Enter), &vault),
                Action::Settings(settings::Command::Save)
            );
            state.apply_settings(settings::Command::Save, &paths, vault.timezone());
        };

        state.open_settings(&paths);
        assert!(screen(&state, 24, 5)?.contains("F2"));
        state.handle(key(KeyCode::Char('x')), &vault);
        open(&mut state);
        assert!(screen(&state, 24, 5)?.contains("> Quit q"));
        save(&mut state);
        assert_eq!(state.message, "Key bindings unchanged");
        assert!(!paths.keymap_path().exists());
        assert!(!paths.keymap_path().with_extension("lock").exists());

        open(&mut state);
        state.handle(key(KeyCode::Char('Q')), &vault);
        state.handle(key(KeyCode::Esc), &vault);
        assert!(!paths.keymap_path().exists());

        open(&mut state);
        state.handle(key(KeyCode::Char('r')), &vault);
        state.handle(key(KeyCode::Down), &vault);
        state.handle(key(KeyCode::Char('r')), &vault);
        state.handle(key(KeyCode::Home), &vault);
        save(&mut state);
        assert!(state.message.contains("assigned"));
        assert!(!paths.keymap_path().exists());
        state.handle(key(KeyCode::Char('Q')), &vault);
        save(&mut state);
        assert!(screen(&state, 24, 5)?.contains("> TZ UTCx"));
        assert!(!paths.config_path().exists());
        assert!(std::fs::read_to_string(paths.keymap_path())?.contains("Q = \"app.quit\""));

        let edited = "# An unrelated comment\n[keys.normal]\n'Q' = 'app.quit'\n";
        std::fs::write(paths.keymap_path(), edited)?;
        open(&mut state);
        save(&mut state);
        assert_eq!(state.message, "Key bindings unchanged");
        assert_eq!(std::fs::read_to_string(paths.keymap_path())?, edited);

        open(&mut state);
        state.handle(key(KeyCode::Char('0')), &vault);
        let intervening = "# Edited while Settings was open\n[keys.normal]\n'Q' = 'app.quit'\n";
        std::fs::write(paths.keymap_path(), intervening)?;
        save(&mut state);
        assert_eq!(state.message, "Config changed on disk · F5 reload");
        assert_eq!(std::fs::read_to_string(paths.keymap_path())?, intervening);
        assert_eq!(
            state.handle(key(KeyCode::F(5)), &vault),
            Action::Settings(settings::Command::Reload)
        );
        state.apply_settings(settings::Command::Reload, &paths, vault.timezone());
        assert!(screen(&state, 24, 5)?.contains("> Quit Q"));
        state.handle(key(KeyCode::Delete), &vault);
        assert!(screen(&state, 24, 5)?.contains("> Quit q"));
        state.handle(key(KeyCode::Esc), &vault);
        assert!(screen(&state, 24, 5)?.contains("> TZ UTCx"));
        state.handle(key(KeyCode::Esc), &vault);
        state.handle(key(KeyCode::Esc), &vault);
        state.handle(key(KeyCode::Char('?')), &vault);
        screen(&state, 80, 34)?;
        state.handle(key(KeyCode::End), &vault);
        let help = screen(&state, 80, 34)?;
        assert!(help.contains("Q   Quit"), "{help}");
        state.handle(key(KeyCode::Esc), &vault);
        assert_eq!(state.handle(key(KeyCode::Char('Q')), &vault), Action::Quit);
        assert_eq!(
            state.handle(key(KeyCode::Char('0')), &vault),
            Action::Continue
        );
        Ok(())
    }

    #[test]
    fn settings_repairs_an_invalid_keymap_only_on_save() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let path = paths.keymap_path();
        let invalid = "[keys.normal]\nF5 = 'app.quit'\n";
        std::fs::write(&path, invalid)?;
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        state.open_settings(&paths);

        let open = |state: &mut State| {
            assert_eq!(
                state.handle(key(KeyCode::F(2)), &vault),
                Action::Settings(settings::Command::OpenKeyboard)
            );
            state.apply_settings(settings::Command::OpenKeyboard, &paths, vault.timezone());
        };
        open(&mut state);
        let model = session::present(&state, &vault);
        let mut terminal = Terminal::new(TestBackend::new(64, 10))?;
        let screen: String = terminal
            .draw(|frame| render::draw(frame, &model, theme::Theme::default()))?
            .buffer
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(screen.contains("Invalid keymap"), "{screen}");
        assert!(screen.contains("> Quit q"), "{screen}");
        assert!(screen.contains("Enter replace"), "{screen}");
        state.handle(key(KeyCode::Esc), &vault);
        assert_eq!(std::fs::read_to_string(&path)?, invalid);

        open(&mut state);
        let intervening = "[keys.normal]\n'Q' = 'app.quit'\n";
        std::fs::write(&path, intervening)?;
        state.apply_settings(settings::Command::Save, &paths, vault.timezone());
        assert!(state.message.contains("changed on disk"));
        assert_eq!(std::fs::read_to_string(&path)?, intervening);
        state.handle(key(KeyCode::Esc), &vault);

        std::fs::write(&path, invalid)?;
        open(&mut state);
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        state.apply_settings(settings::Command::Save, &paths, vault.timezone());
        assert_eq!(state.message, "Key bindings saved");
        assert_eq!(
            keymap::Keymap::load_config(&paths)?,
            keymap::Keymap::default()
        );
        assert_eq!(state.keymap, keymap::Keymap::default());
        Ok(())
    }

    #[test]
    fn keyboard_read_error_keeps_preferences_draft_and_retries_in_place() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let config_before = std::fs::read(paths.config_path())?;
        let path = paths.keymap_path();
        std::fs::create_dir(&path)?;

        state.open_settings(&paths);
        state.handle(key(KeyCode::Char('x')), &vault);
        assert_eq!(
            state.handle(key(KeyCode::F(2)), &vault),
            Action::Settings(settings::Command::OpenKeyboard)
        );
        state.apply_settings(settings::Command::OpenKeyboard, &paths, vault.timezone());

        let mut terminal = Terminal::new(TestBackend::new(64, 10))?;
        let render_settings = |terminal: &mut Terminal<TestBackend>, state: &State| {
            let model = session::present(state, &vault);
            let frame =
                terminal.draw(|frame| render::draw(frame, &model, theme::Theme::default()))?;
            Ok::<String, anyhow::Error>(frame.buffer.content.iter().map(|c| c.symbol()).collect())
        };
        let screen = render_settings(&mut terminal, &state)?;
        assert!(screen.contains("Cannot read keymap.toml"), "{screen}");
        assert!(screen.contains("F5 retry"), "{screen}");
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), Action::Continue);
        assert_eq!(std::fs::read(paths.config_path())?, config_before);
        assert!(path.is_dir());

        assert_eq!(
            state.handle(key(KeyCode::F(5)), &vault),
            Action::Settings(settings::Command::Reload)
        );
        state.apply_settings(settings::Command::Reload, &paths, vault.timezone());
        assert!(state.message.contains("Cannot reload settings"));
        assert!(render_settings(&mut terminal, &state)?.contains("Cannot read keymap.toml"));

        std::fs::remove_dir(&path)?;
        assert_eq!(
            state.handle(key(KeyCode::F(5)), &vault),
            Action::Settings(settings::Command::Reload)
        );
        state.apply_settings(settings::Command::Reload, &paths, vault.timezone());
        assert!(render_settings(&mut terminal, &state)?.contains("> Quit q"));
        state.handle(key(KeyCode::Char('Q')), &vault);
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        state.apply_settings(settings::Command::Save, &paths, vault.timezone());
        assert!(render_settings(&mut terminal, &state)?.contains("> TZ UTCx"));
        assert_eq!(std::fs::read(paths.config_path())?, config_before);
        assert!(std::fs::read_to_string(&path)?.contains("Q = \"app.quit\""));
        Ok(())
    }

    #[test]
    fn configured_printable_keys_never_remap_control_c() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        std::fs::write(
            paths.keymap_path(),
            "[keys.normal]\n'c' = 'workspace.reload'\n'Q' = 'app.quit'\n",
        )?;
        let vault = Workspace::load(home.path(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        state.keymap = keymap::Keymap::load_config(&paths)?;

        assert_eq!(
            state.handle(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
                &vault
            ),
            Action::Reload
        );
        assert_eq!(
            state.handle(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                &vault
            ),
            Action::Quit
        );
        Ok(())
    }

    #[test]
    fn settings_validate_save_and_discard_drafts() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = Workspace::load(home.path(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        assert_eq!(
            state.handle(key(KeyCode::Char(' ')), &vault),
            Action::Continue
        );
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::OpenSettings
        );
        state.open_settings(&paths);
        assert_eq!(state.handle(key(KeyCode::Delete), &vault), Action::Continue);
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            None
        );
        assert_eq!(state.message, "Invalid IANA timezone");
        assert!(!paths.config_path().exists());
        for code in "Asia/Shanghai"
            .chars()
            .map(KeyCode::Char)
            .chain([KeyCode::Tab, KeyCode::Right])
        {
            assert_eq!(state.handle(key(code), &vault), Action::Continue);
        }
        let config = AppConfig {
            timezone: chrono_tz::Asia::Shanghai,
            home_view: HomeViewPolicy::RestoreLastView,
            ..AppConfig::default()
        };
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            Some(config.tui_theme)
        );
        assert!(matches!(state.overlay, Overlay::None));
        assert_eq!(
            state.message,
            "Settings saved · Restart for the new timezone"
        );
        assert_eq!(state.home_view, config.home_view);
        assert_eq!(paths.load_config()?, config);

        for code in [KeyCode::Char(':'), KeyCode::Char('s')]
            .into_iter()
            .chain("ettings".chars().map(KeyCode::Char))
        {
            assert_eq!(state.handle(key(code), &vault), Action::Continue);
        }
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::OpenSettings
        );
        state.open_settings(&paths);
        for code in [KeyCode::Delete, KeyCode::Esc] {
            assert_eq!(state.handle(key(code), &vault), Action::Continue);
        }
        assert!(matches!(state.overlay, Overlay::Space(_)));
        assert_eq!(state.home_view, config.home_view);
        assert_eq!(paths.load_config()?, config);
        assert_eq!(vault.timezone(), chrono_tz::UTC);
        Ok(())
    }

    #[test]
    fn settings_restart_feedback_tracks_the_active_vault_timezone() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let save = |state: &mut State, keys: &[KeyCode]| {
            state.open_settings(&paths);
            for &code in keys {
                assert_eq!(
                    state.handle(KeyEvent::new(code, KeyModifiers::NONE), &vault),
                    Action::Continue
                );
            }
            assert_eq!(
                state.handle(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &vault),
                Action::Settings(settings::Command::Save)
            );
            state.apply_settings(settings::Command::Save, &paths, vault.timezone());
        };
        let timezone_keys = |name: &str| {
            [KeyCode::Delete]
                .into_iter()
                .chain(name.chars().map(KeyCode::Char))
                .collect::<Vec<_>>()
        };

        save(&mut state, &timezone_keys("Asia/Shanghai"));
        assert_eq!(
            state.message,
            "Settings saved · Restart for the new timezone"
        );
        save(&mut state, &[KeyCode::Tab, KeyCode::Tab, KeyCode::Right]);
        assert_eq!(
            state.message,
            "Settings saved · Restart for the new timezone"
        );
        save(&mut state, &[]);
        assert_eq!(
            state.message,
            "Settings unchanged · Restart for the new timezone"
        );
        save(&mut state, &timezone_keys("UTC"));
        assert_eq!(state.message, "Settings saved");
        assert_eq!(paths.load_config()?.timezone, vault.timezone());
        Ok(())
    }

    #[test]
    fn reloading_settings_after_a_conflict_edits_the_new_values_in_place() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let initial = paths.initialize_config()?;
        let vault = Workspace::load(&paths.vault_root(), initial.timezone)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);

        state.open_settings(&paths);
        state.handle(key(KeyCode::Tab), &vault);
        state.handle(key(KeyCode::Right), &vault);
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        let edited = "timezone = 'Asia/Tokyo'\n";
        std::fs::write(paths.config_path(), edited)?;
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            None
        );
        assert_eq!(state.message, "Config changed on disk · F5 reload");
        assert!(matches!(state.overlay, Overlay::Settings(_)));
        assert_eq!(std::fs::read_to_string(paths.config_path())?, edited);
        assert_eq!(state.home_view, HomeViewPolicy::Month);

        let config_path = paths.config_path();
        std::fs::remove_file(&config_path)?;
        std::fs::create_dir(&config_path)?;
        state.apply_settings(settings::Command::Reload, &paths, vault.timezone());
        assert!(state.message.starts_with("Cannot reload settings"));
        let Overlay::Settings(form) = &state.overlay else {
            panic!("an unreadable config should keep the current draft");
        };
        let preferences = form.preferences.as_ref().expect("loaded draft");
        assert_eq!(preferences.row(preferences.field()).1, "Restore last view");
        std::fs::remove_dir(&config_path)?;
        std::fs::write(&config_path, edited)?;

        assert_eq!(
            state.handle(key(KeyCode::F(5)), &vault),
            Action::Settings(settings::Command::Reload)
        );
        state.apply_settings(settings::Command::Reload, &paths, vault.timezone());
        let Overlay::Settings(form) = &state.overlay else {
            panic!("reloading should stay in Settings");
        };
        let preferences = form.preferences.as_ref().expect("reloaded draft");
        assert!(preferences.field() == settings::Field::HomeView);
        assert_eq!(preferences.row(preferences.field()).1, "Month");
        assert_eq!(preferences.row(settings::Field::Timezone).1, "Asia/Tokyo");
        state.handle(key(KeyCode::Right), &vault);
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            Some(initial.tui_theme)
        );
        assert_eq!(paths.load_config()?.timezone, chrono_tz::Asia::Tokyo);
        assert_eq!(
            paths.load_config()?.home_view,
            HomeViewPolicy::RestoreLastView
        );
        assert_eq!(state.home_view, HomeViewPolicy::RestoreLastView);
        assert_eq!(vault.timezone(), chrono_tz::UTC);
        Ok(())
    }

    #[test]
    fn settings_pages_work_when_preferences_cannot_be_read() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let config = paths.config_path();
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);

        std::fs::remove_file(&config)?;
        std::fs::create_dir(&config)?;
        state.open_settings(&paths);
        let mut terminal = Terminal::new(TestBackend::new(64, 12))?;
        let model = session::present(&state, &vault);
        let buffer = terminal
            .draw(|frame| render::draw(frame, &model, theme::Theme::default()))?
            .buffer;
        let rendered: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("Cannot read config.toml"));
        assert!(rendered.contains("F2 keys  F3 agents  F5 retry"));
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), Action::Continue);

        assert_eq!(
            state.handle(key(KeyCode::F(2)), &vault),
            Action::Settings(settings::Command::OpenKeyboard)
        );
        state.apply_settings(settings::Command::OpenKeyboard, &paths, vault.timezone());
        state.handle(key(KeyCode::Char('Q')), &vault);
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        state.apply_settings(settings::Command::Save, &paths, vault.timezone());
        assert_eq!(state.message, "Key bindings saved");
        assert!(std::fs::read_to_string(paths.keymap_path())?.contains("Q = \"app.quit\""));
        assert!(config.is_dir());

        assert_eq!(
            state.handle(key(KeyCode::F(3)), &vault),
            Action::Settings(settings::Command::OpenAgents)
        );
        state.apply_settings(settings::Command::OpenAgents, &paths, vault.timezone());
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), Action::Continue);
        state.handle(key(KeyCode::Esc), &vault);

        std::fs::remove_dir(&config)?;
        let fixed = "timezone = 'Asia/Tokyo'\n";
        std::fs::write(&config, fixed)?;
        assert_eq!(
            state.handle(key(KeyCode::F(5)), &vault),
            Action::Settings(settings::Command::Reload)
        );
        state.apply_settings(settings::Command::Reload, &paths, vault.timezone());
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            Some(TuiTheme::Default)
        );
        assert_eq!(std::fs::read_to_string(&config)?, fixed);
        assert_eq!(state.handle(key(KeyCode::Char('Q')), &vault), Action::Quit);
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn agent_settings_change_default_for_inherited_routes_only() -> Result<()> {
        use mcbtodo_platform::agent_policy::AgentBackend::{Codex, UnixSocket};

        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let revision = "a".repeat(64);
        let original = format!(
            "provider = 'unix_socket'\ntimeout_seconds = 42\nmax_output_bytes = 900\n\
             [providers]\nunix_socket = 'state/local.sock'\ncodex = 'state/model.sock'\n\
             [[allow]]\ncapability = 'summarize'\nrevision = '{revision}'\n\
             [[allow]]\ncapability = 'review'\nrevision = '{revision}'\nprovider = 'unix_socket'\n"
        );
        let path = paths.agent_policy_path();
        std::fs::write(&path, &original)?;
        let press = |state: &mut State, code| {
            if let Action::Settings(command) =
                state.handle(KeyEvent::new(code, KeyModifiers::NONE), &vault)
            {
                state.apply_settings(command, &paths, vault.timezone());
            }
        };

        state.open_settings(&paths);
        press(&mut state, KeyCode::F(3));
        press(&mut state, KeyCode::Enter);
        assert_eq!(std::fs::read_to_string(&path)?, original);
        press(&mut state, KeyCode::Down);
        assert_eq!(std::fs::read_to_string(&path)?, original);

        let intervening = format!("{original}# external edit\n");
        std::fs::write(&path, &intervening)?;
        press(&mut state, KeyCode::Enter);
        assert!(state.message.contains("F5 reload"));
        assert_eq!(std::fs::read_to_string(&path)?, intervening);

        press(&mut state, KeyCode::F(5));
        press(&mut state, KeyCode::Down);
        press(&mut state, KeyCode::Enter);
        let saved = paths.load_agent_policy()?.context("missing saved policy")?;
        assert_eq!(saved.backend(), Codex);
        assert_eq!(saved.timeout().as_secs(), 42);
        assert_eq!(saved.max_output_bytes(), Some(900));
        assert_eq!(saved.grant_count(Codex), 1);
        assert_eq!(saved.grant_count(UnixSocket), 1);
        let route = saved
            .route("summarize", &revision)
            .context("missing inherited route")?;
        assert_eq!(route.backend, Codex);
        assert_eq!(route.endpoint, std::path::Path::new("state/model.sock"));
        let route = saved
            .route("review", &revision)
            .context("missing explicit route")?;
        assert_eq!(route.backend, UnixSocket);
        assert_eq!(route.endpoint, std::path::Path::new("state/local.sock"));
        assert!(saved.route("summarize", &"b".repeat(64)).is_none());

        press(&mut state, KeyCode::Up);
        let mut terminal = Terminal::new(TestBackend::new(24, 9))?;
        let model = session::present(&state, &vault);
        let buffer = terminal
            .draw(|frame| render::draw(frame, &model, theme::Theme::default()))?
            .buffer;
        let rendered: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("> unix_socket 1 grant"), "{rendered}");
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn agent_settings_edit_only_the_selected_endpoint() -> Result<()> {
        use mcbtodo_platform::agent_policy::AgentBackend::Codex;

        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let revision = "a".repeat(64);
        let original = format!(
            "provider = 'codex'\ntimeout_seconds = 42\nmax_output_bytes = 900\n\
             [providers]\nunix_socket = 'state/local.sock'\ncodex = 'state/model.sock'\n\
             [[allow]]\ncapability = 'summarize'\nrevision = '{revision}'\n\
             [[allow]]\ncapability = 'review'\nrevision = '{revision}'\nprovider = 'unix_socket'\n"
        );
        let path = paths.agent_policy_path();
        std::fs::write(&path, &original)?;
        let press = |state: &mut State, code| {
            if let Action::Settings(command) =
                state.handle(KeyEvent::new(code, KeyModifiers::NONE), &vault)
            {
                state.apply_settings(command, &paths, vault.timezone());
            }
        };
        let edit = |state: &mut State, text: &str| {
            press(state, KeyCode::Delete);
            for character in text.chars() {
                press(state, KeyCode::Char(character));
            }
        };

        state.open_settings(&paths);
        press(&mut state, KeyCode::F(3));
        press(&mut state, KeyCode::Up);
        press(&mut state, KeyCode::F(6));
        let mut terminal = Terminal::new(TestBackend::new(24, 9))?;
        let model = session::present(&state, &vault);
        let buffer = terminal
            .draw(|frame| render::draw(frame, &model, theme::Theme::default()))?
            .buffer;
        let rendered: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(rendered.contains("state/local.sock"), "{rendered}");
        press(&mut state, KeyCode::Enter);
        assert_eq!(state.message, "Agent endpoint unchanged");
        assert_eq!(std::fs::read_to_string(&path)?, original);

        press(&mut state, KeyCode::F(6));
        edit(&mut state, "state/discard.sock");
        press(&mut state, KeyCode::Esc);
        assert_eq!(std::fs::read_to_string(&path)?, original);

        press(&mut state, KeyCode::F(6));
        edit(&mut state, "../outside.sock");
        press(&mut state, KeyCode::Enter);
        assert!(state.message.contains("relative path"));
        assert_eq!(std::fs::read_to_string(&path)?, original);

        edit(&mut state, "state/review.sock");
        let external = format!("{original}# comment-only external edit\n");
        std::fs::write(&path, &external)?;
        press(&mut state, KeyCode::Enter);
        assert!(state.message.contains("F5 reload"));
        assert_eq!(std::fs::read_to_string(&path)?, external);

        let removed = "[providers]\ncodex = 'state/model.sock'\n";
        std::fs::write(&path, removed)?;
        press(&mut state, KeyCode::F(5));
        assert!(state.message.contains("no longer configured"));
        let Overlay::Settings(form) = &state.overlay else {
            panic!("reload should keep the endpoint editor open");
        };
        let Some(settings::Subpage::Agents(page)) = &form.subpage else {
            panic!("reload should keep Agents open");
        };
        assert_eq!(
            page.endpoint_draft(),
            Some(("unix_socket", "state/review.sock"))
        );
        assert_eq!(std::fs::read_to_string(&path)?, removed);
        std::fs::write(&path, &external)?;

        press(&mut state, KeyCode::F(5));
        edit(&mut state, "state/review.sock");
        press(&mut state, KeyCode::Enter);

        let saved = paths.load_agent_policy()?.context("missing saved policy")?;
        assert_eq!(saved.backend(), Codex);
        assert_eq!(saved.timeout().as_secs(), 42);
        assert_eq!(saved.max_output_bytes(), Some(900));
        assert_eq!(
            saved.route("summarize", &revision).unwrap().endpoint,
            std::path::Path::new("state/model.sock")
        );
        assert_eq!(
            saved.route("review", &revision).unwrap().endpoint,
            std::path::Path::new("state/review.sock")
        );
        assert!(saved.route("review", &"b".repeat(64)).is_none());
        assert!(!paths.codex_provider_path().exists());
        Ok(())
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn codex_settings_reject_stale_and_invalid_drafts_without_changing_policy() -> Result<()> {
        use mcbtodo_platform::codex_config::{CodexConfig, ScalarType};

        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let policy = "[providers]\nunix_socket = 'state/agent.sock'\n";
        std::fs::write(paths.agent_policy_path(), policy)?;
        let path = paths.codex_provider_path();
        let original = "executable = '/optional/codex'\ncapability = 'summary'\n\
                        instructions = '整理 tasks'\n[outputs]\ntitle = 'string'\n";

        let press = |state: &mut State, code| {
            if let Action::Settings(command) =
                state.handle(KeyEvent::new(code, KeyModifiers::NONE), &vault)
            {
                state.apply_settings(command, &paths, vault.timezone());
            }
        };
        let edit_outputs = |state: &mut State, text: &str| {
            press(state, KeyCode::Delete);
            for character in text.chars() {
                press(state, KeyCode::Char(character));
            }
        };
        state.open_settings(&paths);
        press(&mut state, KeyCode::F(3));
        press(&mut state, KeyCode::F(4));
        press(&mut state, KeyCode::Enter);
        assert!(
            state
                .message
                .contains("Executable must be an absolute path")
        );
        assert!(!path.exists());
        std::fs::write(&path, original)?;
        press(&mut state, KeyCode::F(5));
        press(&mut state, KeyCode::Enter);
        assert_eq!(state.message, "Codex settings unchanged");
        assert_eq!(std::fs::read_to_string(&path)?, original);

        press(&mut state, KeyCode::F(4));
        press(&mut state, KeyCode::BackTab);
        edit_outputs(&mut state, "title=bogus");
        press(&mut state, KeyCode::Enter);
        assert!(state.message.contains("Output types"));
        assert_eq!(std::fs::read_to_string(&path)?, original);

        edit_outputs(&mut state, "title=string, count=integer");
        let external = format!("{original}# externally edited\n");
        std::fs::write(&path, &external)?;
        press(&mut state, KeyCode::Enter);
        assert_eq!(state.message, "Config changed on disk · F5 reload");
        assert_eq!(std::fs::read_to_string(&path)?, external);
        press(&mut state, KeyCode::F(5));
        edit_outputs(&mut state, "title=string, count=integer");
        press(&mut state, KeyCode::Enter);
        assert!(state.message.starts_with("Codex settings saved"));
        let saved = CodexConfig::parse(&std::fs::read_to_string(&path)?)?;
        assert_eq!(saved.instructions, "整理 tasks");
        assert_eq!(saved.outputs["count"], ScalarType::Integer);
        assert_eq!(std::fs::read_to_string(paths.agent_policy_path())?, policy);
        Ok(())
    }

    #[test]
    fn saving_unchanged_settings_preserves_file_bytes_and_absence() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = Workspace::load(home.path(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let save_key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        let save_unchanged = |state: &mut State| {
            state.open_settings(&paths);
            assert_eq!(
                state.handle(save_key, &vault),
                Action::Settings(settings::Command::Save)
            );
            assert_eq!(
                state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
                Some(TuiTheme::Default)
            );
            assert_eq!(state.message, "Settings unchanged");
        };

        save_unchanged(&mut state);
        assert!(!paths.config_path().exists());
        let default = paths.initialize_config()?;
        let edited = "# Keep this comment\n\ntimezone = 'UTC'\n";
        std::fs::write(paths.config_path(), edited)?;
        assert_eq!(paths.load_config()?, default);
        save_unchanged(&mut state);
        assert_eq!(std::fs::read_to_string(paths.config_path())?, edited);
        assert!(!paths.config_path().with_extension("lock").exists());
        Ok(())
    }

    #[test]
    fn preferences_conflict_on_comment_only_edit() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let mut state = State::new("2026-11-24".parse()?);
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        state.open_settings(&paths);
        for code in [KeyCode::BackTab, KeyCode::Right] {
            state.handle(KeyEvent::new(code, KeyModifiers::NONE), &vault);
        }
        let path = paths.config_path();
        let commented = format!(
            "# Edited in an external editor\n{}",
            std::fs::read_to_string(&path)?
        );
        std::fs::write(&path, &commented)?;
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            None
        );
        assert_eq!(state.message, "Config changed on disk · F5 reload");
        assert_eq!(std::fs::read_to_string(&path)?, commented);
        Ok(())
    }

    #[test]
    fn preferences_can_explicitly_replace_a_config_broken_during_the_session() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let vault = Workspace::load(&paths.vault_root(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let path = paths.config_path();
        let invalid = "timezone = 'invalid'\n";
        std::fs::write(&path, invalid)?;

        state.open_settings(&paths);
        let mut terminal = Terminal::new(TestBackend::new(24, 5))?;
        let model = session::present(&state, &vault);
        let buffer = terminal
            .draw(|frame| render::draw(frame, &model, theme::Theme::default()))?
            .buffer;
        assert!(buffer.content.chunks(24).any(|row| {
            row.iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
                .contains("Enter replace")
        }));
        state.handle(key(KeyCode::Esc), &vault);
        assert_eq!(std::fs::read_to_string(&path)?, invalid);

        state.open_settings(&paths);
        let edited = "# Edited after opening Settings\n";
        std::fs::write(&path, edited)?;
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            None
        );
        assert_eq!(std::fs::read_to_string(&path)?, edited);

        std::fs::write(&path, invalid)?;
        state.open_settings(&paths);
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            Some(TuiTheme::Default)
        );
        assert_eq!(paths.load_config()?, AppConfig::default());
        Ok(())
    }

    #[test]
    fn settings_groups_preferences_and_keeps_one_focus_order() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(directory.path().to_owned());
        let vault = Workspace::load(directory.path(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let mut terminal = Terminal::new(TestBackend::new(64, 14))?;

        state.open_settings(&paths);
        state.handle(key(KeyCode::BackTab), &vault);
        #[cfg(target_os = "linux")]
        state.handle(key(KeyCode::BackTab), &vault);
        state.handle(key(KeyCode::Right), &vault);
        let model = session::present(&state, &vault);
        let buffer = terminal
            .draw(|frame| render::draw(frame, &model, theme::Theme::default()))?
            .buffer;
        let rows: Vec<String> = buffer
            .content
            .chunks(64)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect();
        let row_of = |text| {
            rows.iter()
                .position(|row| row.contains(text))
                .unwrap_or_else(|| panic!("missing {text:?} in {rows:?}"))
        };
        assert!(row_of("General") < row_of("TZ UTC"));
        assert!(row_of("TZ UTC") < row_of("Home Month"));
        assert!(row_of("Home Month") < row_of("Appearance"));
        assert!(
            row_of("←/→ change") < row_of("> Theme High contrast"),
            "the header should show how to change the focused choice"
        );
        assert!(row_of("Appearance") < row_of("> Theme High contrast"));
        #[cfg(target_os = "linux")]
        {
            assert!(row_of("> Theme High contrast") < row_of("Daemon"));
            assert!(row_of("Daemon") < row_of("Worker slots 1"));
        }
        assert!(row_of("> Theme High contrast") < row_of("F5 reload"));
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn settings_save_the_worker_limit_for_the_next_daemon_start() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(directory.path().to_owned());
        let vault = Workspace::load(directory.path(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);

        state.open_settings(&paths);
        for code in [KeyCode::BackTab, KeyCode::Left, KeyCode::Right] {
            assert_eq!(state.handle(key(code), &vault), Action::Continue);
        }
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        state.apply_settings(settings::Command::Save, &paths, vault.timezone());
        assert_eq!(paths.load_config()?.worker_slots.get(), 2);
        assert_eq!(
            state.message,
            "Settings saved · Restart daemon for Worker slots"
        );
        assert!(!paths.state_dir().exists());
        Ok(())
    }

    #[test]
    fn compact_settings_keep_the_field_error_and_actions_visible() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(directory.path().to_owned());
        let vault = Workspace::load(directory.path(), chrono_tz::UTC)?;
        let mut state = State::new("2026-11-24".parse()?);
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let mut terminal = Terminal::new(TestBackend::new(24, 5))?;
        let mut draw = |state: &State| -> Result<Vec<String>> {
            let model = session::present(state, &vault);
            let theme = theme::Theme::with_palette(mcbtodo_platform::TuiTheme::Monochrome);
            Ok(terminal
                .draw(|frame| render::draw(frame, &model, theme))?
                .buffer
                .content
                .chunks(24)
                .map(|row| row.iter().map(|cell| cell.symbol()).collect())
                .collect())
        };

        state.handle(key(KeyCode::Char(' ')), &vault);
        draw(&state)?;
        state.handle(key(KeyCode::Down), &vault);
        assert!(
            draw(&state)?
                .iter()
                .any(|row| row.contains("Enter settings"))
        );
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::OpenSettings
        );
        state.open_settings(&paths);
        let rows = draw(&state)?;
        assert!(rows.iter().any(|row| row.contains("> TZ UTC")));
        assert!(rows.iter().all(|row| !row.contains("General")));
        state.handle(key(KeyCode::Tab), &vault);
        state.handle(key(KeyCode::Right), &vault);
        let rows = draw(&state)?;
        assert!(
            rows.iter()
                .any(|row| row.contains("> Home Restore last view"))
        );
        assert!(rows[4].contains("←/→ Enter Esc"), "{rows:?}");
        state.handle(key(KeyCode::Tab), &vault);
        state.handle(key(KeyCode::Right), &vault);
        let rows = draw(&state)?;
        assert!(
            rows.iter().any(|row| row.contains("> Theme High contrast")),
            "{rows:?}"
        );
        #[cfg(target_os = "linux")]
        {
            state.handle(key(KeyCode::Tab), &vault);
            let rows = draw(&state)?;
            assert!(
                rows.iter().any(|row| row.contains("> Worker slots 1")),
                "{rows:?}"
            );
        }
        state.handle(key(KeyCode::Tab), &vault);
        state.handle(key(KeyCode::Delete), &vault);
        state.handle(key(KeyCode::BackTab), &vault);
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Settings(settings::Command::Save)
        );
        assert_eq!(
            state.apply_settings(settings::Command::Save, &paths, vault.timezone()),
            None
        );
        let rows = draw(&state)?;
        assert!(rows.iter().any(|row| row.contains("> TZ ▏")), "{rows:?}");
        assert!(
            rows.iter().any(|row| row.contains("Invalid IANA timezone")),
            "{rows:?}"
        );
        assert!(rows[4].contains("Del Enter Esc"), "{rows:?}");
        Ok(())
    }

    #[test]
    fn short_help_scrolls_to_the_last_shortcut_and_returns_to_the_view() {
        let vault = fixture();
        let mut state = State::new("2026-11-24".parse().unwrap());
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        let screen = |state: &State| {
            let mut terminal = Terminal::new(TestBackend::new(28, 6)).unwrap();
            let model = session::present(state, &vault);
            terminal
                .draw(|frame| render::draw(frame, &model, theme::Theme::default()))
                .unwrap()
                .buffer
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        state.handle(key(KeyCode::Char('?')), &vault);
        let start = screen(&state);
        assert!(start.contains("Search Projects"));
        assert!(!start.contains("q   Quit"));
        state.handle(key(KeyCode::End), &vault);
        let end = screen(&state);
        assert!(end.contains("q   Quit"), "{end}");
        assert!(!end.contains("Search Projects"));
        assert!(end.contains("Esc back"));
        state.handle(key(KeyCode::Home), &vault);
        assert_eq!(screen(&state), start);
        state.handle(key(KeyCode::Esc), &vault);
        assert!(matches!(state.overlay, Overlay::None));
        assert_eq!(state.view, View::Month);
    }

    #[test]
    fn narrow_workspace_menu_can_reach_hidden_commands() {
        let root = tempfile::tempdir().unwrap();
        let vault = Workspace::load(root.path(), chrono_tz::UTC).unwrap();
        let day = "2026-11-24".parse().unwrap();
        let mut state = State::new(day);
        let press =
            |state: &mut State, code| state.handle(KeyEvent::new(code, KeyModifiers::NONE), &vault);
        let screen = |state: &State| {
            let mut terminal = Terminal::new(TestBackend::new(24, 5)).unwrap();
            let model = session::present(state, &vault);
            let theme = theme::Theme::with_palette(mcbtodo_platform::TuiTheme::Monochrome);
            terminal
                .draw(|frame| render::draw(frame, &model, theme))
                .unwrap();
            terminal.backend().buffer().clone()
        };
        let row = |buffer: &ratatui::buffer::Buffer, y| {
            (0..24).map(|x| buffer[(x, y)].symbol()).collect::<String>()
        };

        press(&mut state, KeyCode::Char(' '));
        let first = screen(&state);
        assert!(row(&first, 0).ends_with("MENU"));
        assert!(row(&first, 2).contains("c create"));
        assert_eq!(first[(23, 2)].symbol(), "│");
        assert!(row(&first, 4).contains("Esc back"));
        press(&mut state, KeyCode::End);
        assert!(row(&screen(&state), 2).contains("? help"));
        press(&mut state, KeyCode::Home);
        assert_eq!(screen(&state), first);
        press(&mut state, KeyCode::Esc);
        assert!(matches!(state.overlay, Overlay::None));
        assert_eq!((state.view, state.day), (View::Month, day));

        press(&mut state, KeyCode::Char(' '));
        let _ = screen(&state);
        press(&mut state, KeyCode::End);
        assert!(matches!(
            press(&mut state, KeyCode::Char('a')),
            Action::Proposals(_)
        ));
    }

    #[test]
    fn compact_view_selector_reaches_every_view_and_preserves_back_navigation() {
        let root = tempfile::tempdir().unwrap();
        let vault = Workspace::load(root.path(), chrono_tz::UTC).unwrap();
        let mut state = State::new("2026-11-24".parse().unwrap());
        let press =
            |state: &mut State, code| state.handle(KeyEvent::new(code, KeyModifiers::NONE), &vault);
        let screen = |state: &State| {
            let mut terminal = Terminal::new(TestBackend::new(24, 5)).unwrap();
            let model = session::present(state, &vault);
            let theme = theme::Theme::with_palette(mcbtodo_platform::TuiTheme::Monochrome);
            terminal
                .draw(|frame| render::draw(frame, &model, theme))
                .unwrap();
            terminal.backend().buffer().clone()
        };
        let row = |buffer: &ratatui::buffer::Buffer, y| {
            (0..24).map(|x| buffer[(x, y)].symbol()).collect::<String>()
        };

        press(&mut state, KeyCode::Char(' '));
        press(&mut state, KeyCode::Char('u'));
        let first = screen(&state);
        assert!(row(&first, 0).ends_with("VIEWS"));
        assert!(row(&first, 2).contains("m Month · current"));
        assert_eq!(first[(23, 2)].symbol(), "│");
        assert!(row(&first, 4).contains("Esc back"));
        for label in [
            "w Week",
            "d Day",
            "a Agenda",
            "t Timeline",
            "l Outline",
            "g Graph",
            "i Inbox",
            "s Tasks",
            "p Projects",
            "f Workflow",
        ] {
            press(&mut state, KeyCode::Down);
            assert!(row(&screen(&state), 2).contains(label), "{label}");
        }
        press(&mut state, KeyCode::Home);
        press(&mut state, KeyCode::End);
        assert!(row(&screen(&state), 2).contains("f Workflow"));
        press(&mut state, KeyCode::Home);
        assert_eq!(screen(&state), first);
        press(&mut state, KeyCode::Esc);
        assert!(matches!(state.overlay, Overlay::Space(_)));
        assert_eq!(state.view, View::Month);
        press(&mut state, KeyCode::Char('u'));
        assert!(matches!(
            press(&mut state, KeyCode::Char('f')),
            Action::Workflow(_)
        ));
        assert!(matches!(state.overlay, Overlay::None));
        assert_eq!(state.view, View::Workflow);
    }

    #[test]
    fn menu_switches_views_and_preserves_inclusive_selection() {
        let vault = fixture();
        let mut state = State::new("2026-11-24".parse().unwrap());
        for key in ['v', 'l', ' ', 'u', 'a'] {
            state.handle(
                KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE),
                &vault,
            );
        }
        assert!(state.view == View::Agenda);
        assert_eq!(
            state.selected_range(),
            ("2026-11-24".parse().unwrap(), "2026-11-25".parse().unwrap())
        );
        assert!(
            state
                .agenda(&vault)
                .unwrap()
                .iter()
                .any(|entry| entry.title == "校园活动")
        );
        state.handle(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), &vault);
        assert_eq!(state.selected_range(), (state.day, state.day));
    }

    #[test]
    fn command_line_and_menus_dispatch_the_same_intents() {
        let vault = fixture();
        let day = "2026-11-24".parse().unwrap();
        let press = |state: &mut State, text: &str| {
            let mut action = Action::Continue;
            for ch in text.chars() {
                let code = if ch == '\n' {
                    KeyCode::Enter
                } else {
                    KeyCode::Char(ch)
                };
                action = state.handle(KeyEvent::new(code, KeyModifiers::NONE), &vault);
            }
            action
        };
        for (typed, menu, expected, view) in [
            (
                ":view workflow\n",
                " uf",
                workflow::ReadRequest::List { before: None }.action(),
                View::Workflow,
            ),
            (
                ":timer start\n",
                " ts",
                Action::Timer(TimerOperation::Start { work_unit_id: None }),
                View::Month,
            ),
            (":settings\n", " \n", Action::OpenSettings, View::Month),
        ] {
            for input in [typed, menu] {
                let mut state = State::new(day);
                assert_eq!(press(&mut state, input), expected, "{input:?}");
                assert_eq!(state.view, view);
                assert_eq!(state.day, day);
            }
        }
    }

    #[test]
    fn saved_home_view_names_are_stable_and_invalid_values_do_not_resolve() {
        for (view, name) in [
            (View::Month, "month"),
            (View::Week, "week"),
            (View::Day, "day"),
            (View::Agenda, "agenda"),
            (View::Outline, "outline"),
            (View::Graph, "graph"),
            (View::Timeline, "timeline"),
            (View::Workflow, "workflow"),
            (View::Inbox, "inbox"),
        ] {
            assert_eq!(view.saved_name(), name);
            assert_eq!(View::from_name(name), Some(view));
        }
        assert_eq!(View::from_name("unknown"), None);
        assert_eq!(View::from_name("../config.toml"), None);
    }

    #[test]
    fn startup_view_reads_state_only_when_restoring_the_last_view() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_path_buf());
        paths.initialize()?;
        assert_eq!(
            initial_view(&paths, HomeViewPolicy::RestoreLastView)?,
            View::Month
        );
        let last_view = paths.last_view_path();
        paths.write_state_file(&last_view, b"agenda\n")?;
        assert_eq!(
            initial_view(&paths, HomeViewPolicy::RestoreLastView)?,
            View::Agenda
        );
        paths.write_state_file(&last_view, b"unknown")?;
        assert_eq!(
            initial_view(&paths, HomeViewPolicy::RestoreLastView)?,
            View::Month
        );
        std::fs::remove_file(&last_view)?;
        std::fs::create_dir(&last_view)?;
        assert!(initial_view(&paths, HomeViewPolicy::RestoreLastView).is_err());
        assert_eq!(initial_view(&paths, HomeViewPolicy::Month)?, View::Month);
        Ok(())
    }

    #[test]
    fn configured_view_keys_switch_views() {
        let vault = fixture();
        let mut state = State::new("2026-11-24".parse().unwrap());
        state.keymap = keymap::Keymap::from_test_config(
            "[keys.normal]\n[keys.normal.views]\n'8' = 'view.agenda'\n",
        );

        for key in [' ', 'u', '8'] {
            state.handle(
                KeyEvent::new(KeyCode::Char(key), KeyModifiers::NONE),
                &vault,
            );
        }

        assert_eq!(state.view.label(), "Agenda");
        assert!(matches!(state.overlay, Overlay::None));
    }

    #[test]
    fn shortcut_hints_follow_the_same_keymap_as_input() {
        let vault = fixture();
        let mut state = State::new("2026-11-24".parse().unwrap());
        state.keymap = keymap::Keymap::from_test_config(
            "[keys.normal]\n'M' = 'menu.space'\n'!' = 'help.open'\n\
            'H' = 'navigation.left'\n'J' = 'navigation.down'\n'K' = 'navigation.up'\n\
            'L' = 'navigation.right'\n'P' = 'picker.search'\n'R' = 'workspace.reload'\n\
            'Q' = 'app.quit'\n\
            [keys.normal.space]\n'!' = 'help.open'\n'R' = 'workspace.reload'\n\
            [keys.normal.views]\n'8' = 'view.agenda'\n[keys.normal.workflow]\n\
            'h' = 'navigation.left'\n'l' = 'navigation.right'\n",
        );

        let screen = |state: &State| {
            let mut terminal = Terminal::new(TestBackend::new(92, 35)).unwrap();
            let model = session::present(state, &vault);
            terminal
                .draw(|frame| render::draw(frame, &model, theme::Theme::default()))
                .unwrap()
                .buffer
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>()
        };
        let press = |state: &mut State, ch| {
            state.handle(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE), &vault)
        };

        let month = screen(&state);
        assert!(month.contains("HJKL move"));
        assert!(month.contains("P search  M menu"));
        press(&mut state, 'M');
        let space = screen(&state);
        assert!(space.contains("R reload"));
        assert!(space.contains("! help"));
        press(&mut state, 'u');
        assert!(screen(&state).contains("8 Agenda"));
        press(&mut state, '8');
        assert_eq!(state.view, View::Agenda);

        press(&mut state, '!');
        let help = screen(&state);
        assert!(help.contains("P   Search Projects"));
        assert!(help.contains("M u m/w/d/8/l/g/f/i"));
        assert!(help.contains("R   Reload vault"));
        state.handle(KeyEvent::new(KeyCode::End, KeyModifiers::NONE), &vault);
        let end = screen(&state);
        assert!(end.contains("work-item evidence"));
        assert!(end.contains("Q   Quit"));

        state.overlay = Overlay::None;
        state.view = View::Workflow;
        let workflow = screen(&state);
        assert!(workflow.contains("Run list unavailable · R retry"));
        assert!(workflow.contains("R refresh  ! help"));
        assert!(matches!(press(&mut state, 'R'), Action::Workflow(_)));
    }

    #[test]
    fn month_renders_deadlines_and_busy_entries_at_normal_and_narrow_sizes() {
        let vault = fixture();
        let state = State::new("2026-11-20".parse().unwrap());
        for (width, height) in [(84, 24), (35, 14)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let model = session::present(&state, &vault);
            let full = terminal
                .draw(|frame| render::draw(frame, &model, theme::Theme::default()))
                .unwrap();
            let text = full
                .buffer
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect::<String>();
            assert!(text.contains("Month"));
            assert!(text.contains("20*"));
            assert!(text.contains("25*"));
        }
    }

    #[test]
    fn month_keeps_focused_day_visible_in_short_and_very_narrow_terminals() {
        use ratatui::style::Modifier;

        let vault = fixture();
        let state = State::new("2026-11-25".parse().unwrap());
        let model = session::present(&state, &vault);
        for (width, height) in [(19, 12), (68, 8)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
            let frame = terminal
                .draw(|frame| {
                    render::draw(
                        frame,
                        &model,
                        theme::Theme::with_palette(mcbtodo_platform::TuiTheme::Monochrome),
                    )
                })
                .unwrap();
            let row = (2..height - 2)
                .find(|&row| frame.buffer[(1, row)].symbol() == "›")
                .expect("focused day must be scrolled into view");
            let selected = (3..9)
                .map(|col| frame.buffer[(col, row)].symbol())
                .collect::<String>();
            assert_eq!(selected, "Wed 25");
            assert!(frame.buffer[(3, row)].modifier.contains(Modifier::BOLD));
            assert_eq!(frame.buffer[(0, row)].symbol(), "│");
            assert_eq!(frame.buffer[(width - 1, row)].symbol(), "│");
        }
    }

    #[test]
    fn failed_reload_preserves_last_valid_snapshot() {
        let mut vault = fixture();
        let temp = tempfile::tempdir().unwrap();
        let mut state = State::new("2026-11-20".parse().unwrap());
        let before = vault.local().graph_mermaid();
        state.reload(&temp.path().join("missing"), &mut vault);
        assert!(state.message.starts_with("Reload failed"));
        assert_eq!(vault.local().graph_mermaid(), before);
    }
}

#[cfg(test)]
pub(super) mod calendar_tests;
#[cfg(test)]
pub(super) mod creation_tests;
#[cfg(test)]
mod deadline_tests;
#[cfg(test)]
mod inbox_tests;
#[cfg(test)]
mod picker_tests;
#[cfg(all(test, target_os = "linux"))]
mod watch_tests;
#[cfg(test)]
mod workflow_tests;
