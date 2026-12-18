//! Shared TUI command descriptors, availability, and typed dispatch.
//!
//! All matching, eligibility checks, argument binding, anchor validation, and
//! shortcut hint projections are pure in-memory operations over the current
//! terminal state and keymap. Queue reads, interactive confirmation, Vault
//! locks, and business revision checks remain at the session/Application boundary.

use std::rc::Rc;

use crossterm::event::KeyCode;
use mcbtodo_client::proposal::{Proposal, Status};
use mcbtodo_domain::{Id, WorkItemSource, WorkItemStatus};
use ratatui::text::Line;

use super::{
    Action, Overlay, State, View, Workspace,
    command::{Command, TimerCommand},
    creation::Kind,
    keymap::{self, Keymap},
    proposal_review::{self, Request},
    workflow,
};

/// Descriptor order is the stable discovery order for command surfaces.
macro_rules! commands {
    ($($id:ident => ($stable:literal, $title:literal, $label:literal, $description:literal,
                     $entries:expr, $contexts:expr, $modes:expr, [$($alias:literal),*]);)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub(super) enum CommandId { $($id,)* }

        const DESCRIPTORS: &[CommandDescriptor] = &[$(CommandDescriptor {
            id: CommandId::$id,
            stable_id: $stable,
            title: $title,
            short_label: $label,
            description: $description,
            entry_points: $entries,
            contexts: $contexts,
            modes: $modes,
            arguments: argument_schema(CommandId::$id),
            aliases: &[$($alias),*],
        },)*];
    };
}

impl CommandId {
    pub(super) fn from_stable_id(id: &str) -> Option<Self> {
        descriptors()
            .iter()
            .find(|candidate| candidate.stable_id == id)
            .map(|d| d.id)
    }

    pub(super) const fn descriptor(self) -> &'static CommandDescriptor {
        &DESCRIPTORS[self as usize]
    }

    pub(super) fn primary_alias(self) -> Option<&'static str> {
        self.descriptor().aliases.first().copied()
    }

    pub(super) const fn fresh_press(self) -> bool {
        !matches!(
            self,
            Self::Left | Self::Right | Self::Up | Self::Down | Self::ProposalRefresh
        )
    }
}

/// Modal input projection defined by roadmap §12.6.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Mode {
    Normal,
    Select,
    Insert,
    Command,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ModeSet(u8);

impl ModeSet {
    pub(super) const NORMAL: Self = Self(1 << 0);
    pub(super) const SELECT: Self = Self(1 << 1);
    #[allow(dead_code)]
    pub(super) const INSERT: Self = Self(1 << 2);
    pub(super) const COMMAND: Self = Self(1 << 3);

    pub(super) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(super) const fn contains(self, mode: Mode) -> bool {
        let bit = match mode {
            Mode::Normal => Self::NORMAL.0,
            Mode::Select => Self::SELECT.0,
            Mode::Insert => Self::INSERT.0,
            Mode::Command => Self::COMMAND.0,
        };
        (self.0 & bit) != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum ContextKind {
    Main,
    SpaceMenu,
    ViewsMenu,
    CreateMenu,
    TimeMenu,
    ProposalList,
    ProposalDetail,
    WorkQuery,
    SavedViews,
    WorkflowConfirm,
    Form,
    Confirmation,
    OtherOverlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ContextSet(u16);

impl ContextSet {
    pub(super) const MAIN: Self = Self(1 << 0);
    pub(super) const SPACE_MENU: Self = Self(1 << 1);
    pub(super) const PROPOSAL_LIST: Self = Self(1 << 2);
    pub(super) const PROPOSAL_DETAIL: Self = Self(1 << 3);
    pub(super) const WORK_QUERY: Self = Self(1 << 4);
    pub(super) const SAVED_VIEWS: Self = Self(1 << 5);
    const VIEWS_MENU: Self = Self(1 << 6);
    const CREATE_MENU: Self = Self(1 << 7);
    const TIME_MENU: Self = Self(1 << 8);

    pub(super) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(super) const fn contains(self, context: ContextKind) -> bool {
        let bit = match context {
            ContextKind::Main => Self::MAIN.0,
            ContextKind::SpaceMenu => Self::SPACE_MENU.0,
            ContextKind::ViewsMenu => Self::VIEWS_MENU.0,
            ContextKind::CreateMenu => Self::CREATE_MENU.0,
            ContextKind::TimeMenu => Self::TIME_MENU.0,
            ContextKind::ProposalList => Self::PROPOSAL_LIST.0,
            ContextKind::ProposalDetail => Self::PROPOSAL_DETAIL.0,
            ContextKind::WorkQuery => Self::WORK_QUERY.0,
            ContextKind::SavedViews => Self::SAVED_VIEWS.0,
            ContextKind::WorkflowConfirm
            | ContextKind::Form
            | ContextKind::Confirmation
            | ContextKind::OtherOverlay => 0,
        };
        bit != 0 && (self.0 & bit) != 0
    }
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EntryPoint {
    Shortcut,
    SpaceMenu,
    CommandLine,
    Palette,
    ContextMenu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct EntryPointSet(u8);

impl EntryPointSet {
    pub(super) const SHORTCUT: Self = Self(1 << 0);
    pub(super) const SPACE_MENU: Self = Self(1 << 1);
    pub(super) const COMMAND_LINE: Self = Self(1 << 2);
    pub(super) const PALETTE: Self = Self(1 << 3);
    pub(super) const CONTEXT_MENU: Self = Self(1 << 4);

    pub(super) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(super) const fn contains(self, entry_point: EntryPoint) -> bool {
        let bit = match entry_point {
            EntryPoint::Shortcut => Self::SHORTCUT.0,
            EntryPoint::SpaceMenu => Self::SPACE_MENU.0,
            EntryPoint::CommandLine => Self::COMMAND_LINE.0,
            EntryPoint::Palette => Self::PALETTE.0,
            EntryPoint::ContextMenu => Self::CONTEXT_MENU.0,
        };
        (self.0 & bit) != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CommandDescriptor {
    pub(super) id: CommandId,
    pub(super) stable_id: &'static str,
    pub(super) title: &'static str,
    pub(super) short_label: &'static str,
    pub(super) description: &'static str,
    pub(super) entry_points: EntryPointSet,
    pub(super) contexts: ContextSet,
    pub(super) modes: ModeSet,
    pub(super) arguments: ArgumentSchema,
    pub(super) aliases: &'static [&'static str],
}

/// Arguments the registry obtains from the displayed state before dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArgumentSchema {
    None,
    SelectedProposal,
    ReviewedProposal,
    SelectedWorkItem,
}

const fn argument_schema(id: CommandId) -> ArgumentSchema {
    match id {
        CommandId::ProposalReview => ArgumentSchema::SelectedProposal,
        CommandId::ProposalApprove | CommandId::ProposalReject => ArgumentSchema::ReviewedProposal,
        CommandId::WorkComplete
        | CommandId::WorkReopen
        | CommandId::WorkCancel
        | CommandId::WorkEvidence
        | CommandId::WorkHistory
        | CommandId::WorkAdvance
        | CommandId::WorkRetreat => ArgumentSchema::SelectedWorkItem,
        _ => ArgumentSchema::None,
    }
}

const PROPOSAL_OPEN_CONTEXTS: ContextSet = ContextSet::MAIN
    .union(ContextSet::SPACE_MENU)
    .union(ContextSet::PROPOSAL_LIST)
    .union(ContextSet::PROPOSAL_DETAIL)
    .union(ContextSet::WORK_QUERY)
    .union(ContextSet::SAVED_VIEWS);

const PROPOSAL_ACTION_ENTRIES: EntryPointSet = EntryPointSet::SHORTCUT
    .union(EntryPointSet::COMMAND_LINE)
    .union(EntryPointSet::PALETTE)
    .union(EntryPointSet::CONTEXT_MENU);

const PROPOSAL_OPEN_ENTRIES: EntryPointSet = EntryPointSet::SHORTCUT
    .union(EntryPointSet::SPACE_MENU)
    .union(EntryPointSet::COMMAND_LINE)
    .union(EntryPointSet::PALETTE);

const NORMAL_OR_COMMAND: ModeSet = ModeSet::NORMAL.union(ModeSet::COMMAND);
const NORMAL_SELECT_OR_COMMAND: ModeSet = ModeSet::NORMAL
    .union(ModeSet::SELECT)
    .union(ModeSet::COMMAND);

const MAIN_SPACE: ContextSet = ContextSet::MAIN.union(ContextSet::SPACE_MENU);
const HELP_CONTEXTS: ContextSet = MAIN_SPACE
    .union(ContextSet::PROPOSAL_LIST)
    .union(ContextSet::PROPOSAL_DETAIL);
const PROMPT_CONTEXTS: ContextSet = HELP_CONTEXTS
    .union(ContextSet::WORK_QUERY)
    .union(ContextSet::SAVED_VIEWS);
const VIEW_CONTEXTS: ContextSet = ContextSet::MAIN.union(ContextSet::VIEWS_MENU);
const TIME_CONTEXTS: ContextSet = ContextSet::MAIN.union(ContextSet::TIME_MENU);
const CREATE_CONTEXTS: ContextSet = TIME_CONTEXTS.union(ContextSet::CREATE_MENU);
const LOCAL_KEY: EntryPointSet = EntryPointSet::SHORTCUT;
const SPACE_ONLY: EntryPointSet = EntryPointSet::SPACE_MENU;
const KEY_PALETTE: EntryPointSet = LOCAL_KEY.union(EntryPointSet::PALETTE);
const COMMON: EntryPointSet = KEY_PALETTE.union(EntryPointSet::COMMAND_LINE);
const COMMON_SPACE: EntryPointSet = COMMON.union(SPACE_ONLY);
const COMMON_CONTEXT: EntryPointSet = COMMON.union(EntryPointSet::CONTEXT_MENU);

commands! {
    ProposalOpen => ("proposal.open", "AI proposals", "proposals", "Review AI proposals",
        PROPOSAL_OPEN_ENTRIES, PROPOSAL_OPEN_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["proposals", "proposal"]);
    ProposalRefresh => ("proposal.refresh", "Refresh proposals", "refresh", "Reload the AI proposal list",
        PROPOSAL_ACTION_ENTRIES, ContextSet::PROPOSAL_LIST, NORMAL_OR_COMMAND, ["proposal refresh"]);
    ProposalReview => ("proposal.review", "Review proposal", "review", "Inspect the selected AI proposal",
        PROPOSAL_ACTION_ENTRIES, ContextSet::PROPOSAL_LIST, NORMAL_OR_COMMAND, ["proposal review"]);
    ProposalApprove => ("proposal.approve", "Approve proposal", "approve", "Confirm and apply the displayed AI proposal",
        PROPOSAL_ACTION_ENTRIES, ContextSet::PROPOSAL_DETAIL, NORMAL_OR_COMMAND, ["proposal approve"]);
    ProposalReject => ("proposal.reject", "Reject proposal", "reject", "Reject the displayed pending AI proposal",
        PROPOSAL_ACTION_ENTRIES, ContextSet::PROPOSAL_DETAIL, NORMAL_OR_COMMAND, ["proposal reject"]);
    Quit => ("app.quit", "Quit", "quit", "Exit the terminal session",
        COMMON, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, ["q", "quit"]);
    Reload => ("workspace.reload", "Reload workspace", "reload", "Reload vault",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["reload"]);
    Edit => ("document.edit", "Edit source", "edit", "Open source in the external editor",
        COMMON, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, ["edit"]);
    Help => ("help.open", "Help", "help", "Show keyboard help",
        COMMON_SPACE, HELP_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["help", "?"]);
    Settings => ("settings.open", "Settings", "settings", "Open application settings",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["settings"]);
    Deadline => ("deadline.edit", "Edit deadline", "deadline", "Edit the selected document deadline",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["deadline"]);
    MainMenu => ("menu.space", "Actions menu", "menu", "Open the Space menu",
        LOCAL_KEY, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, []);
    MenuViews => ("menu.views", "switch view", "views", "Browse available views",
        SPACE_ONLY, ContextSet::SPACE_MENU, NORMAL_SELECT_OR_COMMAND, []);
    MenuCreate => ("menu.create", "create", "create", "Browse creation forms",
        SPACE_ONLY, ContextSet::SPACE_MENU, NORMAL_SELECT_OR_COMMAND, []);
    MenuTime => ("menu.time", "time operations", "time", "Browse time operations",
        SPACE_ONLY, ContextSet::SPACE_MENU, NORMAL_SELECT_OR_COMMAND, []);
    Prompt => ("command.open", "Command line", "command", "Enter a command",
        LOCAL_KEY, PROMPT_CONTEXTS, NORMAL_SELECT_OR_COMMAND, []);
    Picker => ("picker.search", "Search documents", "search", "Search Projects and WorkItems",
        KEY_PALETTE, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, []);
    Select => ("mode.select", "Toggle selection", "select", "Toggle date range or Graph node selection",
        KEY_PALETTE, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, []);
    Left => ("navigation.left", "Move left", "left", "Move left in the current view",
        LOCAL_KEY, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, []);
    Right => ("navigation.right", "Move right", "right", "Move right in the current view",
        LOCAL_KEY, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, []);
    Up => ("navigation.up", "Move up", "up", "Move up in the current view",
        LOCAL_KEY, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, []);
    Down => ("navigation.down", "Move down", "down", "Move down in the current view",
        LOCAL_KEY, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, []);
    WorkComplete => ("work.complete", "Complete WorkItem", "complete", "Complete the selected active native WorkItem",
        COMMON_CONTEXT, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item complete", "workitem complete"]);
    WorkReopen => ("work.reopen", "Reopen WorkItem", "reopen", "Reopen the selected completed or cancelled native WorkItem",
        COMMON_CONTEXT, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item reopen", "workitem reopen"]);
    WorkCancel => ("work.cancel", "Cancel WorkItem", "cancel", "Cancel the selected active native WorkItem",
        COMMON_CONTEXT, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item cancel", "workitem cancel"]);
    WorkEvidence => ("work.evidence", "WorkItem Evidence", "evidence", "Read the selected WorkItem Evidence",
        COMMON_CONTEXT, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item evidence", "workitem evidence"]);
    WorkHistory => ("work.history", "WorkItem History", "history", "Read the selected native WorkItem completion history",
        COMMON_CONTEXT, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item history", "workitem history"]);
    ViewMonth => ("view.month", "Month", "month", "Open the Month view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view month", "month"]);
    ViewWeek => ("view.week", "Week", "week", "Open the Week view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view week", "week"]);
    ViewDay => ("view.day", "Day", "day", "Open the Day view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view day", "day"]);
    ViewAgenda => ("view.agenda", "Agenda", "agenda", "Open the Agenda view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view agenda", "agenda"]);
    ViewTimeline => ("view.timeline", "Timeline", "timeline", "Open the Timeline view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view timeline", "timeline"]);
    ViewOutline => ("view.outline", "Outline", "outline", "Open the Outline view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view outline", "outline"]);
    ViewGraph => ("view.graph", "Graph", "graph", "Open the Graph view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view graph", "graph"]);
    ViewInbox => ("view.inbox", "Inbox", "inbox", "Open the Inbox view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view inbox", "inbox"]);
    ViewWorkflow => ("view.workflow", "Workflow", "workflow", "Open the Workflow view",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view workflow", "workflow"]);
    ViewTasks => ("view.tasks", "Tasks", "tasks", "Open the Tasks workspace",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view tasks", "tasks"]);
    ViewProjects => ("view.projects", "Projects", "projects", "Open the Projects workspace",
        COMMON_SPACE, VIEW_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["view projects", "projects"]);
    PaneList => ("pane.list", "Focus List", "list", "Focus the workspace List",
        COMMON, ContextSet::MAIN, NORMAL_OR_COMMAND, ["pane list"]);
    PaneTree => ("pane.tree", "Focus Tree", "tree", "Focus the workspace Tree",
        COMMON, ContextSet::MAIN, NORMAL_OR_COMMAND, ["pane tree"]);
    PaneBoard => ("pane.board", "Focus Board", "board", "Focus the workspace Board",
        COMMON, ContextSet::MAIN, NORMAL_OR_COMMAND, ["pane board"]);
    PaneInspector => ("pane.inspector", "Inspector", "inspect", "Open or close the selected object's Inspector",
        COMMON, ContextSet::MAIN, NORMAL_OR_COMMAND, ["pane inspector", "inspect"]);
    PaneNext => ("pane.next", "Next pane", "next", "Focus the next pane",
        KEY_PALETTE, ContextSet::MAIN, NORMAL_OR_COMMAND, []);
    PanePrevious => ("pane.previous", "Previous pane", "previous", "Focus the previous pane",
        KEY_PALETTE, ContextSet::MAIN, NORMAL_OR_COMMAND, []);
    WorkspaceViews => ("workspace.views", "Workspace Saved Views", "views", "Choose the shared WorkItem query",
        COMMON, ContextSet::MAIN, NORMAL_OR_COMMAND, ["workspace views"]);
    WorkspaceScope => ("workspace.scope", "Scope to Project", "scope", "Toggle the selected Project query",
        COMMON, ContextSet::MAIN, NORMAL_OR_COMMAND, ["workspace scope"]);
    QuickCapture => ("work.capture", "Quick Capture", "capture", "Capture a WorkItem in the workspace",
        COMMON, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item capture"]);
    WorkProperties => ("work.properties", "Edit WorkItem properties", "properties", "Edit the selected WorkItem in the TUI",
        COMMON_CONTEXT, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item edit", "workitem edit"]);
    WorkUndo => ("work.undo", "Undo WorkItem change", "undo", "Review the last reversible session WorkItem change",
        COMMON, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item undo"]);
    WorkAdvance => ("work.advance", "Move card forward", "advance", "Apply the next permitted Board status",
        COMMON_CONTEXT, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item advance"]);
    WorkRetreat => ("work.retreat", "Move card back", "retreat", "Apply the previous permitted Board status",
        COMMON_CONTEXT, ContextSet::MAIN, NORMAL_OR_COMMAND, ["work-item retreat"]);
    CreateProject => ("create.project", "Project", "project", "Open the Project form",
        COMMON_SPACE, CREATE_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["create project"]);
    CreateTask => ("create.task", "Task in selected Project", "task", "Open the Task in selected Project form",
        COMMON_SPACE, CREATE_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["create task"]);
    CreateWorkItem => ("create.work-item", "WorkItem", "work-item", "Open the WorkItem form",
        COMMON_SPACE, CREATE_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["create work-item", "create workitem"]);
    CreateEvent => ("create.event", "All-day event", "event", "Open the All-day event form",
        COMMON_SPACE, CREATE_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["create event"]);
    CreateDeadline => ("create.deadline", "Deadline", "deadline", "Open the Deadline form",
        COMMON_SPACE, CREATE_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["create deadline"]);
    CreateReminder => ("create.reminder", "Reminder", "reminder", "Open the Reminder form",
        COMMON_SPACE, CREATE_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["reminder", "create reminder"]);
    CreateTimeBlock => ("create.time-block", "Time block", "time-block", "Open the Time block form",
        COMMON_SPACE, CREATE_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["time-block", "create time-block"]);
    CreateRootWorkItem => ("create.work-item.root", "Root WorkItem", "capture", "Capture a WorkItem without a parent",
        COMMON, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, ["create work-item root", "create workitem root"]);
    TimerStatus => ("timer.status", "Timer status", "status", "Show the current timer",
        COMMON_SPACE, TIME_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["timer status"]);
    TimerStart => ("timer.start", "Start timer", "start", "Start focus time",
        COMMON_SPACE, TIME_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["timer start"]);
    TimerPause => ("timer.pause", "Pause timer", "pause", "Pause focus time",
        COMMON_SPACE, TIME_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["timer pause"]);
    TimerStop => ("timer.stop", "Stop timer", "stop", "Stop focus time",
        COMMON_SPACE, TIME_CONTEXTS, NORMAL_SELECT_OR_COMMAND, ["timer stop"]);
    DailyAdd => ("daily.add", "Add work", "add work", "Add work to the daemon Vault",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["add"]);
    DailyCapture => ("daily.capture", "Capture to Inbox", "capture to Inbox", "Capture to Inbox",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["capture"]);
    DailyDone => ("daily.done", "Finish selected work", "finish selected work", "Finish selected work and review unlocks",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["done"]);
    DailyReview => ("daily.review", "Review open work", "review open work", "Review overdue and unscheduled work",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["review"]);
    Workbench => ("daily.workbench", "Workbench", "workbench", "Open the daily workbench",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["workbench"]);
    Plans => ("daily.plans", "Shared plans", "shared plans", "Review shared plans",
        COMMON_SPACE, MAIN_SPACE, NORMAL_SELECT_OR_COMMAND, ["plan", "plans"]);
    Why => ("graph.why", "Inspect dependencies", "why", "Inspect blockers and dependents",
        COMMON, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, ["why"]);
    Today => ("date.today", "Today", "today", "Focus today's date",
        COMMON, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, ["today"]);
    CalendarOpen => ("calendar.open", "Open calendar selection", "open", "Open the selected date or agenda entry",
        COMMON, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, ["calendar open"]);
    CalendarPane => ("calendar.pane", "Focus other calendar pane", "pane", "Move between Month and its agenda",
        COMMON, ContextSet::MAIN, NORMAL_SELECT_OR_COMMAND, ["calendar pane"]);
}

pub(super) const fn descriptors() -> &'static [CommandDescriptor] {
    DESCRIPTORS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkspaceSource {
    Local,
    Daemon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WorkspaceCapabilities {
    pub(super) source: WorkspaceSource,
    pub(super) proposals_supported: bool,
}

impl WorkspaceCapabilities {
    pub(super) fn from_workspace(workspace: &Workspace) -> Self {
        let source = match workspace {
            Workspace::Local(_) => WorkspaceSource::Local,
            Workspace::Daemon { .. } => WorkspaceSource::Daemon,
        };
        Self {
            source,
            proposals_supported: cfg!(unix),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum InputOwner {
    View,
    SpaceMenu,
    Proposals,
    CommandPrompt,
    Form,
    Confirmation,
    Overlay,
}

#[derive(Clone, Debug)]
pub(super) struct ProposalFocus {
    pub(super) list_unavailable: bool,
    pub(super) selected_id: Option<Id>,
    pub(super) reviewed: Option<Rc<Proposal>>,
}

impl ProposalFocus {
    fn from_review(review: &proposal_review::Review) -> Self {
        let list_unavailable = review.list_unavailable();
        let selected_id = if list_unavailable {
            None
        } else {
            review.rows.get(review.row).map(|row| row.id)
        };
        let reviewed = review
            .detail
            .as_ref()
            .map(|detail| Rc::clone(detail.reviewed()));
        Self {
            list_unavailable,
            selected_id,
            reviewed,
        }
    }
}

/// Read-only in-memory context snapshot consumed by registry evaluation,
/// hint projection, and anchor verification.
#[derive(Clone, Debug)]
pub(super) struct CommandContext {
    #[allow(dead_code)]
    pub(super) workspace: WorkspaceCapabilities,
    #[allow(dead_code)]
    pub(super) view: View,
    pub(super) context: ContextKind,
    pub(super) input_owner: InputOwner,
    pub(super) mode: Mode,
    pub(super) calendar_detail: bool,
    pub(super) month_agenda: bool,
    pub(super) proposal: ProposalFocus,
    pub(super) work: Option<WorkFocus>,
}

impl CommandContext {
    pub(super) fn from_state(state: &State, workspace: &Workspace) -> Self {
        Self::from_overlay(state, workspace, &state.overlay)
    }

    pub(super) fn from_overlay(state: &State, workspace: &Workspace, overlay: &Overlay) -> Self {
        let (context, input_owner, mode) = match overlay {
            Overlay::Command { previous, .. } => {
                let (underlying, owner, _) = classify_overlay(state, previous);
                let owner = match owner {
                    InputOwner::Form | InputOwner::Confirmation => owner,
                    _ => InputOwner::CommandPrompt,
                };
                (underlying, owner, Mode::Command)
            }
            overlay => classify_overlay(state, overlay),
        };
        Self {
            workspace: WorkspaceCapabilities::from_workspace(workspace),
            view: state.view,
            context,
            input_owner,
            mode,
            calendar_detail: state.calendar_detail.is_some(),
            month_agenda: state.drilled_from_month(),
            proposal: ProposalFocus::from_review(&state.proposals),
            work: if state.view.uses_task_workspace() {
                state.pane_workspace().focused_work_focus()
            } else {
                (state.view == View::Outline)
                    .then(|| {
                        state
                            .displayed_work
                            .borrow()
                            .clone()
                            .filter(|work| work.row == state.row)
                            .or_else(|| {
                                workspace
                                    .cached_outline()
                                    .and_then(|rows| rows.get(state.row).cloned())
                                    .and_then(|row| {
                                        let item = row.work_item?;
                                        Some(WorkFocus {
                                            row: state.row,
                                            id: row.id,
                                            title: row.title,
                                            revision: row.revision,
                                            status: item.status,
                                            source: item.source,
                                        })
                                    })
                            })
                    })
                    .flatten()
            },
        }
    }
}

fn classify_overlay(state: &State, overlay: &Overlay) -> (ContextKind, InputOwner, Mode) {
    let selection_mode = state.selection_mode();
    match overlay {
        Overlay::None => {
            if state.view == View::Workflow
                && matches!(state.workflow.panel, workflow::Panel::Confirm(_))
            {
                (
                    ContextKind::WorkflowConfirm,
                    InputOwner::Confirmation,
                    Mode::Normal,
                )
            } else {
                (ContextKind::Main, InputOwner::View, selection_mode)
            }
        }
        Overlay::Space(_) => (
            ContextKind::SpaceMenu,
            InputOwner::SpaceMenu,
            selection_mode,
        ),
        Overlay::Views(_) => (
            ContextKind::ViewsMenu,
            InputOwner::SpaceMenu,
            selection_mode,
        ),
        Overlay::Create(_) => (
            ContextKind::CreateMenu,
            InputOwner::SpaceMenu,
            selection_mode,
        ),
        Overlay::Time => (ContextKind::TimeMenu, InputOwner::SpaceMenu, selection_mode),
        Overlay::Proposals => {
            let context = if state.proposals.detail.is_some() {
                ContextKind::ProposalDetail
            } else {
                ContextKind::ProposalList
            };
            (context, InputOwner::Proposals, Mode::Normal)
        }
        Overlay::WorkQuery(panel) if panel.batch.is_some() => (
            ContextKind::Confirmation,
            InputOwner::Confirmation,
            Mode::Normal,
        ),
        Overlay::WorkQuery(panel) if panel.edit.is_some() => {
            (ContextKind::Form, InputOwner::Form, Mode::Insert)
        }
        Overlay::WorkQuery(_) => (ContextKind::WorkQuery, InputOwner::Overlay, Mode::Normal),
        Overlay::SavedViews(_) => (ContextKind::SavedViews, InputOwner::Overlay, Mode::Normal),
        Overlay::GraphEdit { .. } | Overlay::UndoConfirm { .. } => (
            ContextKind::Confirmation,
            InputOwner::Confirmation,
            Mode::Normal,
        ),
        Overlay::Daily(_)
        | Overlay::Settings(_)
        | Overlay::CreateForm(_)
        | Overlay::WorkItemEdit(_)
        | Overlay::Deadline(_)
        | Overlay::TimeBlock(_) => (ContextKind::Form, InputOwner::Form, Mode::Insert),
        Overlay::Workbench(_)
        | Overlay::Resume(_)
        | Overlay::Inspect(_)
        | Overlay::Picker { .. }
        | Overlay::WorkspaceViews(_)
        | Overlay::CommandMenu { .. }
        | Overlay::InboxProject { .. }
        | Overlay::Help(_)
        | Overlay::WorkItemReview { .. } => {
            (ContextKind::OtherOverlay, InputOwner::Overlay, Mode::Normal)
        }
        Overlay::Command { previous, .. } => {
            let (underlying, _, _) = classify_overlay(state, previous);
            (underlying, InputOwner::CommandPrompt, Mode::Command)
        }
    }
}

/// Identity and revision from the currently rendered Outline row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WorkFocus {
    pub(super) row: usize,
    pub(super) id: Id,
    pub(super) title: String,
    pub(super) revision: String,
    pub(super) status: WorkItemStatus,
    pub(super) source: WorkItemSource,
}

/// Bound arguments produced from controlled in-memory state during evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ResolvedArgs {
    None,
    SelectedProposal(Id),
    ReviewedProposal(Rc<Proposal>),
    WorkItem(WorkFocus),
}

impl ResolvedArgs {
    fn schema(&self) -> ArgumentSchema {
        match self {
            Self::None => ArgumentSchema::None,
            Self::SelectedProposal(_) => ArgumentSchema::SelectedProposal,
            Self::ReviewedProposal(_) => ArgumentSchema::ReviewedProposal,
            Self::WorkItem(_) => ArgumentSchema::SelectedWorkItem,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DisabledReason {
    InputOwnedByFormOrConfirmation,
    EntryPointNotAllowed,
    WrongContext,
    WrongMode,
    ProposalListRequired,
    ProposalListUnavailable,
    NoProposalSelected,
    ProposalDetailRequired,
    ProposalNotApprovable,
    ProposalNotRejectable,
    AnchorChanged,
    DaemonRequired,
    NativeWorkRequired,
    WorkRequired,
    WorkAlreadyFinished,
    WorkStillActive,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Evaluation {
    Enabled(ResolvedArgs),
    Disabled(DisabledReason),
}

impl Evaluation {
    pub(super) const fn is_enabled(&self) -> bool {
        matches!(self, Self::Enabled(_))
    }
}

/// Single source of truth for whether a displayed proposal may be approved.
pub(super) fn can_approve_proposal(proposal: &Proposal) -> bool {
    matches!(proposal.requires_approval(), Ok(true))
}

/// Single source of truth for whether a displayed proposal may be rejected.
pub(super) fn can_reject_proposal(proposal: &Proposal) -> bool {
    proposal.status == Status::Pending
}

/// Single source of truth for command eligibility and bound arguments.
pub(super) fn evaluate(id: CommandId, ctx: &CommandContext) -> Evaluation {
    let descriptor = id.descriptor();
    if matches!(ctx.input_owner, InputOwner::Form | InputOwner::Confirmation) {
        return Evaluation::Disabled(DisabledReason::InputOwnedByFormOrConfirmation);
    }
    if !descriptor.modes.contains(ctx.mode) {
        return Evaluation::Disabled(DisabledReason::WrongMode);
    }
    // The old prompt exposed these intents from any surface with a prompt.
    // Proposal actions retain their list/detail gate even in Command mode.
    let inherited_prompt_command = ctx.mode == Mode::Command
        && descriptor.entry_points.contains(EntryPoint::CommandLine)
        && !matches!(
            id,
            CommandId::ProposalRefresh
                | CommandId::ProposalReview
                | CommandId::ProposalApprove
                | CommandId::ProposalReject
        );
    if !descriptor.contexts.contains(ctx.context) && !inherited_prompt_command {
        return Evaluation::Disabled(match id {
            CommandId::ProposalRefresh | CommandId::ProposalReview => {
                DisabledReason::ProposalListRequired
            }
            CommandId::ProposalApprove | CommandId::ProposalReject => {
                if ctx.context == ContextKind::ProposalList {
                    DisabledReason::ProposalDetailRequired
                } else {
                    DisabledReason::ProposalListRequired
                }
            }
            _ => DisabledReason::WrongContext,
        });
    }
    match id {
        CommandId::DailyAdd
        | CommandId::DailyCapture
        | CommandId::DailyDone
        | CommandId::DailyReview
        | CommandId::Workbench
        | CommandId::Plans
            if ctx.workspace.source != WorkspaceSource::Daemon =>
        {
            Evaluation::Disabled(DisabledReason::DaemonRequired)
        }
        CommandId::Why
            if !matches!(
                ctx.view,
                View::Graph | View::Day | View::Agenda | View::Outline
            ) =>
        {
            Evaluation::Disabled(DisabledReason::WrongContext)
        }
        CommandId::CalendarOpen
            if ctx.context != ContextKind::Main
                || !ctx.view.uses_dates()
                || ctx.calendar_detail =>
        {
            Evaluation::Disabled(DisabledReason::WrongContext)
        }
        CommandId::CalendarPane
            if ctx.context != ContextKind::Main
                || ctx.calendar_detail
                || !(ctx.view == View::Month || ctx.month_agenda) =>
        {
            Evaluation::Disabled(DisabledReason::WrongContext)
        }
        CommandId::ProposalReview => {
            if ctx.proposal.list_unavailable {
                return Evaluation::Disabled(DisabledReason::ProposalListUnavailable);
            }
            match ctx.proposal.selected_id {
                Some(id) => Evaluation::Enabled(ResolvedArgs::SelectedProposal(id)),
                None => Evaluation::Disabled(DisabledReason::NoProposalSelected),
            }
        }
        CommandId::ProposalApprove => match &ctx.proposal.reviewed {
            Some(reviewed) if can_approve_proposal(reviewed) => {
                Evaluation::Enabled(ResolvedArgs::ReviewedProposal(Rc::clone(reviewed)))
            }
            Some(_) => Evaluation::Disabled(DisabledReason::ProposalNotApprovable),
            None => Evaluation::Disabled(DisabledReason::ProposalDetailRequired),
        },
        CommandId::ProposalReject => match &ctx.proposal.reviewed {
            Some(reviewed) if can_reject_proposal(reviewed) => {
                Evaluation::Enabled(ResolvedArgs::ReviewedProposal(Rc::clone(reviewed)))
            }
            Some(_) => Evaluation::Disabled(DisabledReason::ProposalNotRejectable),
            None => Evaluation::Disabled(DisabledReason::ProposalDetailRequired),
        },
        CommandId::MenuCreate
            if !(ctx.view.uses_dates()
                || ctx.view == View::Outline
                || ctx.view.uses_task_workspace()) =>
        {
            Evaluation::Disabled(DisabledReason::WrongContext)
        }
        CommandId::Select if !(ctx.view.uses_dates() || ctx.view == View::Graph) => {
            Evaluation::Disabled(DisabledReason::WrongContext)
        }
        CommandId::Edit if ctx.view == View::Workflow && ctx.mode != Mode::Command => {
            Evaluation::Disabled(DisabledReason::WrongContext)
        }
        CommandId::CreateTimeBlock
            if ctx.context == ContextKind::TimeMenu && !ctx.view.uses_dates() =>
        {
            Evaluation::Disabled(DisabledReason::WrongContext)
        }
        CommandId::PaneList
        | CommandId::PaneTree
        | CommandId::PaneBoard
        | CommandId::PaneInspector
        | CommandId::PaneNext
        | CommandId::PanePrevious
        | CommandId::WorkspaceViews
        | CommandId::WorkspaceScope
        | CommandId::QuickCapture
        | CommandId::WorkProperties
        | CommandId::WorkAdvance
        | CommandId::WorkRetreat
            if !ctx.view.uses_task_workspace() || ctx.context != ContextKind::Main =>
        {
            Evaluation::Disabled(DisabledReason::WrongContext)
        }
        CommandId::WorkProperties if ctx.work.is_none() => {
            Evaluation::Disabled(DisabledReason::WorkRequired)
        }
        CommandId::WorkComplete
        | CommandId::WorkReopen
        | CommandId::WorkCancel
        | CommandId::WorkEvidence
        | CommandId::WorkHistory
        | CommandId::WorkAdvance
        | CommandId::WorkRetreat => {
            let native = id != CommandId::WorkEvidence;
            let Some(work) = &ctx.work else {
                return Evaluation::Disabled(if native {
                    DisabledReason::NativeWorkRequired
                } else {
                    DisabledReason::WorkRequired
                });
            };
            if native && work.source != WorkItemSource::Native {
                return Evaluation::Disabled(DisabledReason::NativeWorkRequired);
            }
            match id {
                CommandId::WorkComplete | CommandId::WorkCancel if !work.status.is_active() => {
                    Evaluation::Disabled(DisabledReason::WorkAlreadyFinished)
                }
                CommandId::WorkReopen
                    if !matches!(
                        work.status,
                        WorkItemStatus::Completed | WorkItemStatus::Cancelled
                    ) =>
                {
                    Evaluation::Disabled(DisabledReason::WorkStillActive)
                }
                CommandId::WorkAdvance | CommandId::WorkRetreat
                    if board_status(id, work.status).is_none() =>
                {
                    Evaluation::Disabled(DisabledReason::WrongContext)
                }
                _ => Evaluation::Enabled(ResolvedArgs::WorkItem(work.clone())),
            }
        }
        _ => Evaluation::Enabled(ResolvedArgs::None),
    }
}

pub(super) fn evaluate_for_entry(
    id: CommandId,
    entry_point: EntryPoint,
    ctx: &CommandContext,
) -> Evaluation {
    if !id.descriptor().entry_points.contains(entry_point) {
        return Evaluation::Disabled(DisabledReason::EntryPointNotAllowed);
    }
    evaluate(id, ctx)
}

/// Snapshot of the selection and displayed review captured by a context menu
/// or palette and revalidated before activation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CommandAnchor {
    context: ContextKind,
    view: View,
    source: WorkspaceSource,
    selected_proposal: Option<Id>,
    reviewed_proposal: Option<Rc<Proposal>>,
    work: Option<WorkFocus>,
}

impl CommandAnchor {
    pub(super) fn capture(ctx: &CommandContext) -> Self {
        Self {
            context: ctx.context,
            view: ctx.view,
            source: ctx.workspace.source,
            selected_proposal: ctx.proposal.selected_id,
            reviewed_proposal: ctx.proposal.reviewed.clone(),
            work: ctx.work.clone(),
        }
    }

    pub(super) fn matches(&self, id: CommandId, live: &CommandContext) -> bool {
        if self.context != live.context
            || self.view != live.view
            || self.source != live.workspace.source
            || matches!(
                live.input_owner,
                InputOwner::Form | InputOwner::Confirmation
            )
        {
            return false;
        }
        match id {
            CommandId::ProposalReview => {
                self.selected_proposal.is_some()
                    && self.selected_proposal == live.proposal.selected_id
            }
            CommandId::ProposalApprove | CommandId::ProposalReject => {
                match (&self.reviewed_proposal, &live.proposal.reviewed) {
                    (Some(opened), Some(current)) => Rc::ptr_eq(opened, current),
                    _ => false,
                }
            }
            CommandId::WorkComplete
            | CommandId::WorkReopen
            | CommandId::WorkCancel
            | CommandId::WorkEvidence
            | CommandId::WorkHistory
            | CommandId::WorkAdvance
            | CommandId::WorkRetreat
            | CommandId::WorkProperties => self.work == live.work,
            _ => true,
        }
    }
}

pub(super) fn evaluate_with_anchor(
    id: CommandId,
    entry_point: EntryPoint,
    anchor: &CommandAnchor,
    live: &CommandContext,
) -> Evaluation {
    if !id.descriptor().entry_points.contains(entry_point) {
        return Evaluation::Disabled(DisabledReason::EntryPointNotAllowed);
    }
    if !anchor.matches(id, live) {
        return Evaluation::Disabled(DisabledReason::AnchorChanged);
    }
    evaluate(id, live)
}

/// Projected entry for a menu, command palette, or context menu.
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MenuEntry {
    pub(super) id: CommandId,
    pub(super) stable_id: &'static str,
    pub(super) title: &'static str,
    pub(super) short_label: &'static str,
    pub(super) description: &'static str,
    pub(super) binding: Option<String>,
    pub(super) aliases: &'static [&'static str],
}

pub(super) fn available_entries(
    entry_point: EntryPoint,
    ctx: &CommandContext,
    keys: &Keymap,
) -> Vec<MenuEntry> {
    descriptors()
        .iter()
        .filter(|descriptor| evaluate_for_entry(descriptor.id, entry_point, ctx).is_enabled())
        .map(|descriptor| MenuEntry {
            id: descriptor.id,
            stable_id: descriptor.stable_id,
            title: descriptor.title,
            short_label: descriptor.short_label,
            description: descriptor.description,
            binding: keymap::entry_label(keys, ctx, entry_point, descriptor.id),
            aliases: descriptor.aliases,
        })
        .collect()
}

pub(super) struct CommandMenu {
    pub(super) anchor: CommandAnchor,
    entries: Vec<MenuEntry>,
    pub(super) selected: usize,
    pub(super) entry_point: EntryPoint,
    pub(super) query: String,
}

impl CommandMenu {
    pub(super) fn open(
        entry_point: EntryPoint,
        ctx: &CommandContext,
        keys: &Keymap,
    ) -> Option<Self> {
        let entries = available_entries(entry_point, ctx, keys);
        (!entries.is_empty() || entry_point == EntryPoint::Palette).then(|| Self {
            anchor: CommandAnchor::capture(ctx),
            entries,
            selected: 0,
            entry_point,
            query: String::new(),
        })
    }

    pub(super) fn matches(&self) -> impl Iterator<Item = &MenuEntry> {
        let query = self.query.to_lowercase();
        self.entries.iter().filter(move |entry| {
            [entry.stable_id, entry.title, entry.description]
                .into_iter()
                .chain(entry.aliases.iter().copied())
                .any(|text| text.to_lowercase().contains(&query))
        })
    }

    pub(super) fn navigate(&mut self, code: KeyCode) {
        let last = self.matches().count().saturating_sub(1);
        self.selected = match code {
            KeyCode::Up => self.selected.saturating_sub(1),
            KeyCode::Down => (self.selected + 1).min(last),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Char('k') if self.entry_point == EntryPoint::ContextMenu => {
                self.selected.saturating_sub(1)
            }
            KeyCode::Char('j') if self.entry_point == EntryPoint::ContextMenu => {
                (self.selected + 1).min(last)
            }
            KeyCode::Backspace if self.entry_point == EntryPoint::Palette => {
                self.query.pop();
                0
            }
            KeyCode::Char(ch)
                if self.entry_point == EntryPoint::Palette && self.query.len() < 256 =>
            {
                self.query.push(ch);
                0
            }
            _ => self.selected,
        };
    }
}

impl DisabledReason {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::DaemonRequired => "Daily edits need the default daemon Vault",
            Self::NativeWorkRequired => "Select a native WorkItem first",
            Self::WorkRequired => "Select a WorkItem first",
            Self::WorkAlreadyFinished => "WorkItem is already completed or cancelled",
            Self::WorkStillActive => "Only completed or cancelled WorkItems can be reopened",
            Self::AnchorChanged => "Selection changed · reopen commands",
            Self::ProposalListRequired => "Open the proposal list with :proposals first",
            Self::ProposalListUnavailable => "Proposal list unavailable · refresh first",
            Self::NoProposalSelected => "Select a proposal first",
            Self::ProposalDetailRequired => "Review a proposal first",
            Self::ProposalNotApprovable => "The displayed proposal cannot be approved",
            Self::ProposalNotRejectable => "The displayed proposal cannot be rejected",
            _ => "Command unavailable in this context",
        }
    }
}

/// Match TUI command-line tokens against registered proposal command aliases.
pub(super) fn parse_command_line(parts: &[&str]) -> Option<Result<CommandId, String>> {
    for descriptor in descriptors() {
        for alias in descriptor.aliases {
            if alias.split_whitespace().eq(parts.iter().copied()) {
                return Some(Ok(descriptor.id));
            }
        }
    }
    if parts.first() == Some(&"proposal") {
        return Some(Err(
            "Usage: proposal refresh|review|approve|reject".to_owned()
        ));
    }
    None
}

pub(super) fn action_hint(id: CommandId, entry_point: EntryPoint, keys: &Keymap) -> Option<String> {
    let key = keys.proposal_label(id)?;
    id.descriptor()
        .entry_points
        .contains(entry_point)
        .then(|| format!("{key} {}", id.descriptor().short_label))
}

pub(super) fn proposal_open_help_line(keys: &Keymap) -> String {
    let descriptor = CommandId::ProposalOpen.descriptor();
    let menu = keys.label(keymap::Action::Space);
    match keys.proposal_space_label() {
        Some(key) => format!("{menu} {key}   {}", descriptor.description),
        None => format!(
            "{}{}   {}",
            keys.label(keymap::Action::Command),
            descriptor.aliases[0],
            descriptor.description
        ),
    }
}

pub(super) fn proposal_actions_help_line(keys: &Keymap) -> String {
    let items = [
        CommandId::ProposalRefresh,
        CommandId::ProposalReview,
        CommandId::ProposalApprove,
        CommandId::ProposalReject,
    ]
    .into_iter()
    .filter_map(|id| action_hint(id, EntryPoint::Shortcut, keys))
    .collect::<Vec<_>>()
    .join(", ");
    format!("Proposals: {items}")
}

pub(super) enum Dispatch {
    Effect(Action),
    Intent(Command),
}

/// Bind menu, prompt and keyboard invocation to one terminal intent.
pub(super) fn dispatch(id: CommandId, args: ResolvedArgs) -> Dispatch {
    use CommandId as Id;
    debug_assert_eq!(id.descriptor().arguments, args.schema());
    let effect = match (id, args) {
        (Id::ProposalOpen | Id::ProposalRefresh, ResolvedArgs::None) => {
            Some(Action::Proposals(Request::List))
        }
        (Id::ProposalReview, ResolvedArgs::SelectedProposal(proposal_id)) => {
            Some(Action::Proposals(Request::Show(proposal_id)))
        }
        (Id::ProposalApprove, ResolvedArgs::ReviewedProposal(reviewed)) => {
            Some(Action::ApplyProposal(reviewed))
        }
        (Id::ProposalReject, ResolvedArgs::ReviewedProposal(reviewed)) => {
            Some(Action::Proposals(Request::Reject(reviewed)))
        }
        (Id::WorkComplete | Id::WorkReopen | Id::WorkCancel, ResolvedArgs::WorkItem(work)) => {
            Some(Action::SetWorkItemStatus {
                id: work.id,
                revision: work.revision,
                status: match id {
                    Id::WorkComplete => WorkItemStatus::Completed,
                    Id::WorkCancel => WorkItemStatus::Cancelled,
                    _ => WorkItemStatus::Todo,
                },
            })
        }
        (Id::WorkEvidence, ResolvedArgs::WorkItem(work)) => Some(Action::WorkItemEvidence(work.id)),
        (Id::WorkHistory, ResolvedArgs::WorkItem(work)) => Some(Action::WorkItemHistory(work.id)),
        (Id::WorkAdvance | Id::WorkRetreat, ResolvedArgs::WorkItem(work)) => {
            Some(Action::SetWorkItemStatus {
                id: work.id,
                revision: work.revision,
                status: board_status(id, work.status).expect("validated Board destination"),
            })
        }
        _ => None,
    };
    if let Some(action) = effect {
        return Dispatch::Effect(action);
    }
    Dispatch::Intent(match id {
        Id::Quit => Command::Quit,
        Id::Reload => Command::Reload,
        Id::Edit => Command::Edit,
        Id::Help => Command::Help,
        Id::Settings => Command::Settings,
        Id::Deadline => Command::EditDeadline,
        Id::MainMenu | Id::MenuViews | Id::MenuCreate | Id::MenuTime => Command::OpenMenu(id),
        Id::Prompt => Command::OpenPrompt,
        Id::Picker => Command::Search(String::new()),
        Id::Select => Command::ToggleSelect,
        Id::Left | Id::Right | Id::Up | Id::Down => Command::Navigate(id),
        Id::DailyAdd => Command::Daily(super::daily::Kind::Add, String::new()),
        Id::DailyCapture => Command::Daily(super::daily::Kind::Capture, String::new()),
        Id::DailyDone => Command::Daily(super::daily::Kind::Done, String::new()),
        Id::DailyReview => Command::Review,
        Id::Workbench => Command::Workbench,
        Id::Plans => Command::Plans,
        Id::Why => Command::Why,
        Id::Today => Command::Today,
        Id::CalendarOpen => Command::CalendarOpen,
        Id::CalendarPane => Command::CalendarPane,
        Id::ViewMonth => Command::View(View::Month),
        Id::ViewWeek => Command::View(View::Week),
        Id::ViewDay => Command::View(View::Day),
        Id::ViewAgenda => Command::View(View::Agenda),
        Id::ViewTimeline => Command::View(View::Timeline),
        Id::ViewOutline => Command::View(View::Outline),
        Id::ViewGraph => Command::View(View::Graph),
        Id::ViewInbox => Command::View(View::Inbox),
        Id::ViewWorkflow => Command::View(View::Workflow),
        Id::ViewTasks => Command::View(View::Tasks),
        Id::ViewProjects => Command::View(View::Projects),
        Id::PaneList
        | Id::PaneTree
        | Id::PaneBoard
        | Id::PaneInspector
        | Id::PaneNext
        | Id::PanePrevious
        | Id::WorkspaceViews
        | Id::WorkspaceScope
        | Id::QuickCapture
        | Id::WorkProperties
        | Id::WorkUndo => Command::Workspace(id),
        Id::CreateProject => Command::Create(Kind::Project),
        Id::CreateTask => Command::Create(Kind::Task),
        Id::CreateWorkItem => Command::Create(Kind::WorkItem),
        Id::CreateEvent => Command::Create(Kind::Event),
        Id::CreateDeadline => Command::Create(Kind::Deadline),
        Id::CreateReminder => Command::Create(Kind::Reminder),
        Id::CreateRootWorkItem => Command::CreateIndependentWorkItem,
        Id::CreateTimeBlock => Command::TimeBlock,
        Id::TimerStatus => Command::Timer(TimerCommand::Status),
        Id::TimerStart => Command::Timer(TimerCommand::Start),
        Id::TimerPause => Command::Timer(TimerCommand::Pause),
        Id::TimerStop => Command::Timer(TimerCommand::Stop),
        _ => unreachable!("registry evaluation always binds the declared arguments"),
    })
}

fn board_status(id: CommandId, from: WorkItemStatus) -> Option<WorkItemStatus> {
    let to = if id == CommandId::WorkAdvance {
        super::task_workspace::next_status(from)
    } else {
        super::task_workspace::prev_status(from)
    }?;
    from.can_transition_to(to).then_some(to)
}

/// Complete hint groups for the proposal overlay, projected from the same
/// registry eligibility rules used during command dispatch.
pub(super) struct ProposalHints {
    groups: Vec<String>,
}

impl ProposalHints {
    pub(super) fn project(ctx: &CommandContext, keys: &Keymap) -> Self {
        let mut groups = if ctx.context == ContextKind::ProposalDetail {
            let approve = evaluate_for_entry(CommandId::ProposalApprove, EntryPoint::Shortcut, ctx)
                .is_enabled()
                .then(|| action_hint(CommandId::ProposalApprove, EntryPoint::Shortcut, keys))
                .flatten();
            let reject = evaluate_for_entry(CommandId::ProposalReject, EntryPoint::Shortcut, ctx)
                .is_enabled()
                .then(|| action_hint(CommandId::ProposalReject, EntryPoint::Shortcut, keys))
                .flatten();
            match (approve, reject) {
                (Some(approve), Some(reject)) => vec![
                    format!("{approve}  {reject}  Esc list  jk scroll  w wrap"),
                    format!("{approve}  {reject} Esc"),
                    format!("{approve}  Esc"),
                    "Esc".into(),
                ],
                (Some(approve), None) => vec![
                    format!("{approve}  Esc list  jk scroll  w wrap"),
                    format!("{approve}  Esc list"),
                    format!("{approve}  Esc"),
                    "Esc".into(),
                ],
                (None, Some(reject)) => vec![
                    format!("{reject}  Esc list  jk scroll  w wrap"),
                    format!("{reject}  Esc list"),
                    format!("{reject}  Esc"),
                    "Esc".into(),
                ],
                (None, None) => vec![
                    "Esc list  jk scroll  w wrap".into(),
                    "Esc list  jk  w wrap".into(),
                    "Esc list".into(),
                    "Esc".into(),
                ],
            }
        } else {
            let can_review =
                evaluate_for_entry(CommandId::ProposalReview, EntryPoint::Shortcut, ctx)
                    .is_enabled();
            let can_refresh =
                evaluate_for_entry(CommandId::ProposalRefresh, EntryPoint::Shortcut, ctx)
                    .is_enabled();
            let refresh = can_refresh
                .then(|| action_hint(CommandId::ProposalRefresh, EntryPoint::Shortcut, keys))
                .flatten();
            let refresh_key = can_refresh
                .then(|| keys.proposal_label(CommandId::ProposalRefresh))
                .flatten();
            let review_hint = can_review
                .then(|| action_hint(CommandId::ProposalReview, EntryPoint::Shortcut, keys))
                .flatten();
            match (review_hint, refresh, refresh_key) {
                (Some(review_hint), Some(refresh), Some(refresh_key)) => vec![
                    format!(
                        "jk select  {review_hint}  {refresh}  {} command  Esc back",
                        keys.proposal_command_label(false)
                    ),
                    format!("jk  {review_hint}  {refresh_key}  Esc"),
                    format!("{review_hint}  {refresh_key}  Esc"),
                    "Esc back".into(),
                    "Esc".into(),
                ],
                (None, Some(refresh), _) => vec![
                    format!("{refresh}  Esc back"),
                    format!("{refresh}  Esc"),
                    "Esc".into(),
                ],
                _ => vec!["Esc back".into(), "Esc".into()],
            }
        };
        if descriptors()
            .iter()
            .any(|d| evaluate_for_entry(d.id, EntryPoint::ContextMenu, ctx).is_enabled())
        {
            groups.insert(0, format!("{}  F4 actions", groups[0]));
        }
        Self { groups }
    }

    pub(super) fn visible(&self, width: u16) -> &str {
        self.groups
            .iter()
            // The renderer leaves one leading column of padding before the hint.
            .find(|hint| Line::raw(hint.as_str()).width() < usize::from(width))
            .map(String::as_str)
            .unwrap_or_default()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::{
        collections::{BTreeSet, HashSet},
        fs,
        path::Path,
        rc::Rc,
    };

    use chrono_tz::Tz;
    use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
    use mcbtodo_client::proposal::{Operation, ReviewConflict, Status, submit};
    use mcbtodo_domain::Id;
    use mcbtodo_platform::{TuiTheme, WorkspacePaths};
    use mcbtodo_vault::Vault;
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::json;

    use super::*;
    use crate::tui::{
        Action, Overlay, State, View, Workspace, calendar_tests::screen, command::Command,
        creation, proposal_review::Request, render, session, tests::fixture, theme,
    };

    const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/vault");
    const ZONE: Tz = chrono_tz::Asia::Shanghai;
    const RUST_OS: &str = "10000000-0000-4000-8000-000000000001";

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_prompt(state: &mut State, vault: &Workspace, input: &str) {
        assert_eq!(
            state.handle(key(KeyCode::Char(':')), vault),
            Action::Continue
        );
        for ch in input.chars() {
            assert_eq!(
                state.handle(key(KeyCode::Char(ch)), vault),
                Action::Continue
            );
        }
    }

    fn submit_capture(paths: &WorkspacePaths, title: &str) -> Id {
        submit(
            Path::new(ROOT),
            ZONE,
            paths,
            Operation::CaptureTask {
                project_id: RUST_OS.parse().unwrap(),
                title: title.into(),
                body: String::new(),
            },
            None,
        )
        .unwrap()
        .proposal_id
    }

    fn workflow_operation() -> Operation {
        let graph = r#"schema: mcbtodo.workflow/v1
id: registry-workflow
name: Registry workflow
entry: check
nodes:
  check:
    kind: script
    runner: nushell
    source: scripts/check.nu
    timeout_seconds: 30
    capabilities: []
    outputs: {summary: string}
  report: {kind: action, action: report.create}
edges:
  - {from: check, to: report}
bindings:
  - {from: {node: check, port: summary}, to: {node: report, port: summary}}
"#;
        let mut sources = mcbtodo_workflow::ScriptSources::new();
        sources.insert(
            "scripts/check.nu".to_owned(),
            b"print 'registry check'\n".to_vec(),
        );
        Operation::PublishWorkflow {
            draft: mcbtodo_workflow::WorkflowDraft::new(graph.to_owned(), sources).unwrap(),
        }
    }

    fn set_proposal_status(paths: &WorkspacePaths, id: Id, status: Status) {
        let path = paths.proposals_dir().join(format!("{id}.json"));
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        record["status"] = json!(status);
        fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    }

    fn render_themed(
        state: &State,
        vault: &Workspace,
        width: u16,
        height: u16,
        palette: TuiTheme,
    ) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        let model = session::present(state, vault);
        let frame = terminal
            .draw(|frame| render::draw(frame, &model, theme::Theme::with_palette(palette)))
            .unwrap();
        let mut lines = Vec::new();
        for y in 0..height {
            let mut row = String::new();
            for x in 0..width {
                row.push_str(frame.buffer[(x, y)].symbol());
            }
            lines.push(row);
        }
        lines.join("\n")
    }

    #[test]
    fn descriptors_have_unique_stable_ids_and_exact_aliases() {
        let expected = [
            (
                CommandId::ProposalOpen,
                "proposal.open",
                "AI proposals",
                "proposals",
                &["proposals", "proposal"][..],
            ),
            (
                CommandId::ProposalRefresh,
                "proposal.refresh",
                "Refresh proposals",
                "refresh",
                &["proposal refresh"][..],
            ),
            (
                CommandId::ProposalReview,
                "proposal.review",
                "Review proposal",
                "review",
                &["proposal review"][..],
            ),
            (
                CommandId::ProposalApprove,
                "proposal.approve",
                "Approve proposal",
                "approve",
                &["proposal approve"][..],
            ),
            (
                CommandId::ProposalReject,
                "proposal.reject",
                "Reject proposal",
                "reject",
                &["proposal reject"][..],
            ),
        ];

        assert!(descriptors().len() > expected.len());
        let mut stable_ids = HashSet::new();
        let mut aliases = HashSet::new();
        for (idx, (id, stable_id, title, short_label, expected_aliases)) in
            expected.into_iter().enumerate()
        {
            let descriptor = id.descriptor();
            assert_eq!(descriptors()[idx].id, id);
            assert_eq!(descriptor.id, id);
            assert_eq!(id.descriptor().stable_id, stable_id);
            assert_eq!(descriptor.stable_id, stable_id);
            assert_eq!(CommandId::from_stable_id(stable_id), Some(id));
            assert_eq!(descriptor.title, title);
            assert_eq!(descriptor.short_label, short_label);
            assert_eq!(descriptor.aliases, expected_aliases);
            assert!(stable_ids.insert(descriptor.stable_id));
            for alias in descriptor.aliases {
                assert!(aliases.insert(*alias), "duplicate alias {alias}");
            }
        }
        assert_eq!(CommandId::from_stable_id("proposal.unknown"), None);

        // Preserve command-line syntax, whitespace splitting, and exact error distinction.
        assert_eq!(
            Command::parse("  proposal  ").unwrap().registry_id(),
            Some(CommandId::ProposalOpen)
        );
        assert_eq!(
            Command::parse("proposals").unwrap().registry_id(),
            Some(CommandId::ProposalOpen)
        );
        assert_eq!(
            Command::parse("  proposal   refresh  ")
                .unwrap()
                .registry_id(),
            Some(CommandId::ProposalRefresh)
        );
        assert_eq!(
            Command::parse("proposal review").unwrap().registry_id(),
            Some(CommandId::ProposalReview)
        );
        assert_eq!(
            Command::parse("proposal approve").unwrap().registry_id(),
            Some(CommandId::ProposalApprove)
        );
        assert_eq!(
            Command::parse("proposal reject").unwrap().registry_id(),
            Some(CommandId::ProposalReject)
        );
        assert_eq!(
            Command::parse("proposal extra").err().as_deref(),
            Some("Usage: proposal refresh|review|approve|reject")
        );
        assert_eq!(
            Command::parse("proposal review extra").err().as_deref(),
            Some("Usage: proposal refresh|review|approve|reject")
        );
        assert_eq!(
            Command::parse("proposals extra").err().as_deref(),
            Some("Type :help for available commands")
        );
    }

    #[test]
    fn all_five_entry_points_share_command_id_args_and_actions_with_duplicate_titles() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = fixture();
        let mut ids = [
            submit_capture(&paths, "Duplicate title"),
            submit_capture(&paths, "Duplicate title"),
        ];
        ids.sort_unstable();
        let (first, second) = (ids[0], ids[1]);
        assert_ne!(first, second);

        let mut state = State::new("2026-11-20".parse().unwrap());

        // 1. proposal.open: Space a, :proposal, :proposals, Palette
        assert_eq!(
            state.handle(key(KeyCode::Char(' ')), &vault),
            Action::Continue
        );
        let space_open = state.handle(key(KeyCode::Char('a')), &vault);
        assert_eq!(space_open, Action::Proposals(Request::List));
        assert!(matches!(state.overlay, Overlay::Proposals));

        state.overlay = Overlay::None;
        type_prompt(&mut state, &vault, "proposal");
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), space_open);

        state.overlay = Overlay::None;
        type_prompt(&mut state, &vault, "proposals");
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), space_open);

        state.overlay = Overlay::None;
        let anchor = CommandAnchor::capture(&state.command_context(&vault));
        let (action, eval) = state.activate_anchored_command(
            CommandId::ProposalOpen,
            EntryPoint::Palette,
            &anchor,
            &vault,
        );
        assert_eq!(eval, Evaluation::Enabled(ResolvedArgs::None));
        assert_eq!(action, space_open);
        assert!(matches!(state.overlay, Overlay::Proposals));

        // Load list with two distinct UUIDs sharing the same title.
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::List)
            .unwrap();
        assert_eq!(state.proposals.rows.len(), 2);
        assert_eq!(state.proposals.rows[0].id, first);
        assert_eq!(state.proposals.rows[1].id, second);

        // 2. proposal.refresh: r, :proposal refresh, Palette, ContextMenu
        let key_refresh = state.handle(key(KeyCode::Char('r')), &vault);
        assert_eq!(key_refresh, Action::Proposals(Request::List));
        type_prompt(&mut state, &vault, "proposal refresh");
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), key_refresh);
        for entry_point in [EntryPoint::Palette, EntryPoint::ContextMenu] {
            let anchor = CommandAnchor::capture(&state.command_context(&vault));
            let (action, eval) = state.activate_anchored_command(
                CommandId::ProposalRefresh,
                entry_point,
                &anchor,
                &vault,
            );
            assert_eq!(eval, Evaluation::Enabled(ResolvedArgs::None));
            assert_eq!(action, key_refresh);
        }

        // 3. proposal.review on second identical-title item: Enter, :proposal review, Palette, ContextMenu
        state.handle(key(KeyCode::Down), &vault);
        assert_eq!(state.proposals.row, 1);
        let key_review = state.handle(key(KeyCode::Enter), &vault);
        assert_eq!(key_review, Action::Proposals(Request::Show(second)));
        type_prompt(&mut state, &vault, "proposal review");
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), key_review);
        for entry_point in [EntryPoint::Palette, EntryPoint::ContextMenu] {
            let anchor = CommandAnchor::capture(&state.command_context(&vault));
            let (action, eval) = state.activate_anchored_command(
                CommandId::ProposalReview,
                entry_point,
                &anchor,
                &vault,
            );
            assert_eq!(
                eval,
                Evaluation::Enabled(ResolvedArgs::SelectedProposal(second))
            );
            assert_eq!(action, key_review);
        }

        // Open detail for `second`, then move list row back to `first` to prove
        // detail decisions bind the displayed Rc<Proposal> rather than the list row.
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(second))
            .unwrap();
        let displayed = Rc::clone(state.proposals.detail.as_ref().unwrap().reviewed());
        assert_eq!(displayed.id, second);
        state.proposals.row = 0;

        // 4. proposal.approve: a, :proposal approve, Palette, ContextMenu
        let key_approve = state.handle(key(KeyCode::Char('a')), &vault);
        let Action::ApplyProposal(approved_rc) = &key_approve else {
            panic!("expected ApplyProposal");
        };
        assert!(Rc::ptr_eq(approved_rc, &displayed));
        type_prompt(&mut state, &vault, "proposal approve");
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), key_approve);
        for entry_point in [EntryPoint::Palette, EntryPoint::ContextMenu] {
            let anchor = CommandAnchor::capture(&state.command_context(&vault));
            let (action, eval) = state.activate_anchored_command(
                CommandId::ProposalApprove,
                entry_point,
                &anchor,
                &vault,
            );
            assert_eq!(
                eval,
                Evaluation::Enabled(ResolvedArgs::ReviewedProposal(Rc::clone(&displayed)))
            );
            let Action::ApplyProposal(rc) = action else {
                panic!("expected ApplyProposal from {entry_point:?}");
            };
            assert!(Rc::ptr_eq(&rc, &displayed));
        }

        // 5. proposal.reject: x, :proposal reject, Palette, ContextMenu
        let key_reject = state.handle(key(KeyCode::Char('x')), &vault);
        let Action::Proposals(Request::Reject(rejected_rc)) = &key_reject else {
            panic!("expected Reject");
        };
        assert!(Rc::ptr_eq(rejected_rc, &displayed));
        type_prompt(&mut state, &vault, "proposal reject");
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), key_reject);
        for entry_point in [EntryPoint::Palette, EntryPoint::ContextMenu] {
            let anchor = CommandAnchor::capture(&state.command_context(&vault));
            let (action, eval) = state.activate_anchored_command(
                CommandId::ProposalReject,
                entry_point,
                &anchor,
                &vault,
            );
            assert_eq!(
                eval,
                Evaluation::Enabled(ResolvedArgs::ReviewedProposal(Rc::clone(&displayed)))
            );
            let Action::Proposals(Request::Reject(rc)) = action else {
                panic!("expected Reject from {entry_point:?}");
            };
            assert!(Rc::ptr_eq(&rc, &displayed));
        }
    }

    #[test]
    fn palette_and_context_menu_revalidate_anchors_and_reject_stale_targets() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = fixture();
        let mut ids = [
            submit_capture(&paths, "Same title"),
            submit_capture(&paths, "Same title"),
        ];
        ids.sort_unstable();
        let (first, second) = (ids[0], ids[1]);

        let mut state = State::new("2026-11-20".parse().unwrap());
        state.overlay = Overlay::Proposals;
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::List)
            .unwrap();

        // Capture anchor on `first` in list.
        let list_ctx = state.command_context(&vault);
        let palette_entries = available_entries(EntryPoint::Palette, &list_ctx, &state.keymap);
        let entry_ids: Vec<_> = palette_entries.iter().map(|entry| entry.id).collect();
        assert_eq!(
            entry_ids,
            vec![
                CommandId::ProposalOpen,
                CommandId::ProposalRefresh,
                CommandId::ProposalReview,
                CommandId::Help,
            ]
        );
        let list_anchor = CommandAnchor::capture(&list_ctx);

        // Selection moves to `second` before activation -> anchor check must fail.
        state.proposals.row = 1;
        for entry_point in [EntryPoint::Palette, EntryPoint::ContextMenu] {
            let (action, eval) = state.activate_anchored_command(
                CommandId::ProposalReview,
                entry_point,
                &list_anchor,
                &vault,
            );
            assert_eq!(action, Action::Continue);
            assert_eq!(eval, Evaluation::Disabled(DisabledReason::AnchorChanged));
        }

        // Open detail for `first` and capture detail anchor.
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(first))
            .unwrap();
        let detail_ctx = state.command_context(&vault);
        let detail_entries = available_entries(EntryPoint::ContextMenu, &detail_ctx, &state.keymap);
        let detail_ids: Vec<_> = detail_entries.iter().map(|entry| entry.id).collect();
        assert_eq!(
            detail_ids,
            vec![CommandId::ProposalApprove, CommandId::ProposalReject]
        );
        let detail_anchor = CommandAnchor::capture(&detail_ctx);

        // Replace detail with a fresh Show (same or different UUID) -> old anchor is stale.
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(second))
            .unwrap();
        for id in [CommandId::ProposalApprove, CommandId::ProposalReject] {
            let (action, eval) =
                state.activate_anchored_command(id, EntryPoint::Palette, &detail_anchor, &vault);
            assert_eq!(action, Action::Continue);
            assert_eq!(eval, Evaluation::Disabled(DisabledReason::AnchorChanged));
        }

        // Closing detail also invalidates detail anchor.
        let second_anchor = CommandAnchor::capture(&state.command_context(&vault));
        state.proposals.detail = None;
        let (action, eval) = state.activate_anchored_command(
            CommandId::ProposalApprove,
            EntryPoint::ContextMenu,
            &second_anchor,
            &vault,
        );
        assert_eq!(action, Action::Continue);
        assert_eq!(eval, Evaluation::Disabled(DisabledReason::AnchorChanged));

        // Form taking ownership disables anchored ProposalOpen.
        let main_anchor = CommandAnchor::capture(&state.command_context(&vault));
        state.overlay = Overlay::CreateForm(creation::Form::work_item(None));
        let (action, eval) = state.activate_anchored_command(
            CommandId::ProposalOpen,
            EntryPoint::Palette,
            &main_anchor,
            &vault,
        );
        assert_eq!(action, Action::Continue);
        assert_eq!(eval, Evaluation::Disabled(DisabledReason::AnchorChanged));
    }

    #[test]
    fn context_menu_uses_the_live_anchor_and_requires_a_fresh_enter() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = fixture();
        let id = submit_capture(&paths, "Menu review");
        let mut state = State::new("2026-11-20".parse().unwrap());
        state.overlay = Overlay::Proposals;
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(id))
            .unwrap();
        let displayed = Rc::clone(state.proposals.detail.as_ref().unwrap().reviewed());
        assert_eq!(state.handle(key(KeyCode::F(4)), &vault), Action::Continue);
        let repeat =
            KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Repeat);
        assert_eq!(state.handle(repeat, &vault), Action::Continue);
        assert!(matches!(state.overlay, Overlay::CommandMenu { .. }));
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::ApplyProposal(displayed)
        );
        assert!(matches!(state.overlay, Overlay::Proposals));

        state.handle(key(KeyCode::F(4)), &vault);
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(id))
            .unwrap();
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), Action::Continue);
        assert_eq!(state.message, "Proposal selection changed · reopen actions");
        assert!(matches!(state.overlay, Overlay::Proposals));
    }

    #[test]
    fn input_priority_modes_fresh_press_and_guidance_are_preserved() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = fixture();
        let id = submit_capture(&paths, "Priority check");
        let mut state = State::new("2026-11-20".parse().unwrap());

        // Normal & Select mode projection (calendar range + Graph selection).
        assert_eq!(state.command_context(&vault).mode, Mode::Normal);
        state.anchor = Some(state.day);
        assert_eq!(state.command_context(&vault).mode, Mode::Select);
        assert!(evaluate(CommandId::ProposalOpen, &state.command_context(&vault)).is_enabled());
        state.anchor = None;

        state.switch(View::Graph, &vault);
        state.graph_selection = Some(BTreeSet::from([id]));
        assert_eq!(state.command_context(&vault).mode, Mode::Select);
        assert!(evaluate(CommandId::ProposalOpen, &state.command_context(&vault)).is_enabled());
        state.graph_selection = None;
        state.switch(View::Month, &vault);

        // Outside Proposals, proposal subcommands guide user and emit no effect.
        type_prompt(&mut state, &vault, "proposal approve");
        assert_eq!(state.command_context(&vault).mode, Mode::Command);
        assert_eq!(
            state.command_context(&vault).input_owner,
            InputOwner::CommandPrompt
        );
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), Action::Continue);
        assert_eq!(
            state.message,
            "Open the proposal list with :proposals first"
        );
        assert!(matches!(state.overlay, Overlay::None));

        // Form owns input -> all five commands disabled.
        state.overlay = Overlay::CreateForm(creation::Form::work_item(None));
        let form_ctx = state.command_context(&vault);
        assert_eq!(form_ctx.input_owner, InputOwner::Form);
        assert_eq!(form_ctx.mode, Mode::Insert);
        for cmd in descriptors().iter().map(|descriptor| descriptor.id) {
            assert_eq!(
                evaluate(cmd, &form_ctx),
                Evaluation::Disabled(DisabledReason::InputOwnedByFormOrConfirmation)
            );
        }

        // Open detail and verify held Repeat on a/x/Enter never fires a decision, while Ctrl+C quits.
        state.overlay = Overlay::Proposals;
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(id))
            .unwrap();
        for ch in ['a', 'x'] {
            let repeat = KeyEvent::new_with_kind(
                KeyCode::Char(ch),
                KeyModifiers::NONE,
                KeyEventKind::Repeat,
            );
            assert_eq!(state.handle(repeat, &vault), Action::Continue);
        }
        assert_eq!(
            state.handle(
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
                &vault
            ),
            Action::Quit
        );
    }

    #[test]
    fn hints_match_eligibility_across_all_states_widths_and_themes() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = fixture();
        let mut state = State::new("2026-11-20".parse().unwrap());
        state.overlay = Overlay::Proposals;

        // 1. Empty list: Refresh enabled, Review disabled.
        let empty_ctx = state.command_context(&vault);
        assert!(evaluate(CommandId::ProposalRefresh, &empty_ctx).is_enabled());
        assert!(!evaluate(CommandId::ProposalReview, &empty_ctx).is_enabled());
        for palette in [
            TuiTheme::Default,
            TuiTheme::HighContrast,
            TuiTheme::Monochrome,
        ] {
            for (w, h) in [(100, 30), (28, 6), (24, 5)] {
                let rendered = render_themed(&state, &vault, w, h, palette);
                let footer = rendered.lines().last().unwrap();
                assert!(
                    footer.contains("r refresh"),
                    "{w}x{h} {palette:?}:\n{rendered}"
                );
                assert!(
                    !footer.contains("Enter review"),
                    "{w}x{h} {palette:?}:\n{rendered}"
                );
                assert!(footer.contains("Esc"), "{w}x{h} {palette:?}:\n{rendered}");
            }
        }

        // 2. Populated list: Refresh + Review enabled; 24x5 chooses complete narrow group without clipping Esc.
        let pending_id = submit_capture(&paths, "中文 Rust proposal");
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::List)
            .unwrap();
        let list_ctx = state.command_context(&vault);
        assert!(evaluate(CommandId::ProposalRefresh, &list_ctx).is_enabled());
        assert!(evaluate(CommandId::ProposalReview, &list_ctx).is_enabled());
        let narrow_list = render_themed(&state, &vault, 24, 5, TuiTheme::Monochrome);
        assert_eq!(
            narrow_list.lines().last().unwrap().trim(),
            "Enter review  r  Esc"
        );
        let compact_list = render_themed(&state, &vault, 28, 6, TuiTheme::HighContrast);
        assert_eq!(
            compact_list.lines().last().unwrap().trim(),
            "jk  Enter review  r  Esc"
        );
        let wide_list = render_themed(&state, &vault, 100, 30, TuiTheme::Default);
        assert!(wide_list.contains("jk select  Enter review  r refresh  : command  Esc back"));

        // 3. Applying Workflow: Approve enabled, Reject disabled (hints match evaluation).
        let wf_id = submit(Path::new(ROOT), ZONE, &paths, workflow_operation(), None)
            .unwrap()
            .proposal_id;
        set_proposal_status(&paths, wf_id, Status::Applying);
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(wf_id))
            .unwrap();
        let wf_ctx = state.command_context(&vault);
        assert!(evaluate(CommandId::ProposalApprove, &wf_ctx).is_enabled());
        assert_eq!(
            evaluate(CommandId::ProposalReject, &wf_ctx),
            Evaluation::Disabled(DisabledReason::ProposalNotRejectable)
        );
        for (w, h) in [(100, 30), (28, 6), (24, 5)] {
            let rendered = render_themed(&state, &vault, w, h, TuiTheme::HighContrast);
            let footer = rendered.lines().last().unwrap();
            assert!(footer.contains("a approve"), "{w}x{h}:\n{rendered}");
            assert!(!footer.contains("x reject"), "{w}x{h}:\n{rendered}");
            assert!(footer.contains("Esc"), "{w}x{h}:\n{rendered}");
        }

        // 4. Stale replacement after detail opens: reject_reviewed returns ReviewConflict, zero writes.
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(pending_id))
            .unwrap();
        let original_rev = Vault::load(Path::new(ROOT), ZONE)
            .unwrap()
            .revision(RUST_OS.parse().unwrap())
            .unwrap()
            .digest();
        let proposal_file = paths.proposals_dir().join(format!("{pending_id}.json"));
        let mut mutated: serde_json::Value =
            serde_json::from_slice(&fs::read(&proposal_file).unwrap()).unwrap();
        mutated["operation"]["title"] = json!("Mutated title");
        let mutated_bytes = serde_json::to_vec(&mutated).unwrap();
        fs::write(&proposal_file, &mutated_bytes).unwrap();

        let reject_action = state.handle(key(KeyCode::Char('x')), &vault);
        let Action::Proposals(req @ Request::Reject(_)) = reject_action else {
            panic!("expected Reject request");
        };
        let err = state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &req)
            .unwrap_err();
        assert!(err.is::<ReviewConflict>());
        assert_eq!(
            state.proposals.failure_message("review", &err),
            "Proposal changed · Enter to review again"
        );
        assert!(state.proposals.detail.is_none());
        assert_eq!(fs::read(&proposal_file).unwrap(), mutated_bytes);
        assert_eq!(
            Vault::load(Path::new(ROOT), ZONE)
                .unwrap()
                .revision(RUST_OS.parse().unwrap())
                .unwrap()
                .digest(),
            original_rev
        );
    }

    #[test]
    fn custom_unicode_and_cross_scope_keymaps_keep_proposal_hints_and_fixed_keys_consistent() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = fixture();
        let id = submit_capture(&paths, "中文映射检查");

        let mut state = State::new("2026-11-20".parse().unwrap());
        state.keymap = Keymap::from_test_config(
            "[keys]\nspace = '空'\ncommand = '；'\nhelp = '帮'\nreload = 'u'\n",
        );

        // Space menu opens via '空', displays 'a AI proposals' and 'u reload'; 'u' triggers Reload, 'a' opens proposals.
        assert_eq!(
            state.handle(key(KeyCode::Char('空')), &vault),
            Action::Continue
        );
        let space_screen = screen(&state, &vault, 80, 24);
        assert!(space_screen.contains("a AI proposals"), "{space_screen}");
        assert!(space_screen.contains("u reload"), "{space_screen}");
        assert_eq!(
            state.handle(key(KeyCode::Char('u')), &vault),
            Action::Reload
        );

        assert_eq!(
            state.handle(key(KeyCode::Char('空')), &vault),
            Action::Continue
        );
        assert_eq!(
            state.handle(key(KeyCode::Char('a')), &vault),
            Action::Proposals(Request::List)
        );
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::List)
            .unwrap();

        // Inside Proposals, fixed ':', 'r', Enter, 'a', 'x' remain active despite command='；' and reload='u'.
        assert_eq!(
            state.handle(key(KeyCode::Char('r')), &vault),
            Action::Proposals(Request::List)
        );
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::Proposals(Request::Show(id))
        );
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(id))
            .unwrap();
        assert_eq!(
            state.handle(key(KeyCode::Char(':')), &vault),
            Action::Continue
        );
        assert!(matches!(state.overlay, Overlay::Command { .. }));
        assert_eq!(state.handle(key(KeyCode::Esc), &vault), Action::Continue);
        assert!(matches!(state.overlay, Overlay::Proposals));

        // Help and Palette bindings reflect the remapped Space and Command keys.
        state.overlay = Overlay::None;
        assert_eq!(
            state.handle(key(KeyCode::Char('帮')), &vault),
            Action::Continue
        );
        let help = screen(&state, &vault, 100, 30);
        assert!(help.contains("空 a   Review AI proposals"), "{help}");
        assert!(
            help.contains("Proposals: r refresh, Enter review, a approve, x reject"),
            "{help}"
        );
        assert!(
            help.contains("；   view, search, timer, workflow, proposals"),
            "{help}"
        );

        state.overlay = Overlay::None;
        let entries = available_entries(
            EntryPoint::Palette,
            &state.command_context(&vault),
            &state.keymap,
        );
        let entry = entries
            .iter()
            .find(|entry| entry.id == CommandId::ProposalOpen)
            .unwrap();
        assert_eq!(entry.binding.as_deref(), Some("空 a"));
    }

    #[test]
    fn command_context_captures_daemon_workspace_source_without_io() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let daemon_vault = Workspace::daemon(ZONE, paths);
        let state = State::new("2026-11-20".parse().unwrap());
        let ctx = state.command_context(&daemon_vault);
        assert_eq!(ctx.workspace.source, WorkspaceSource::Daemon);
        assert_eq!(ctx.workspace.proposals_supported, cfg!(unix));
        assert!(evaluate(CommandId::ProposalOpen, &ctx).is_enabled());
    }

    #[test]
    fn unavailable_list_confirmations_and_applying_eligibility_stay_consistent() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let vault = fixture();
        let task_id = submit_capture(&paths, "Applying task");
        let wf_id = submit(Path::new(ROOT), ZONE, &paths, workflow_operation(), None)
            .unwrap()
            .proposal_id;

        let mut state = State::new("2026-11-20".parse().unwrap());
        state.overlay = Overlay::Proposals;
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::List)
            .unwrap();

        // Capture anchor on list item, then corrupt another file so refresh enters Unavailable.
        let list_anchor = CommandAnchor::capture(&state.command_context(&vault));
        let corrupt = paths
            .proposals_dir()
            .join("00000000-0000-4000-8000-000000000099.json");
        fs::write(&corrupt, b"{").unwrap();
        assert!(
            state
                .proposals
                .execute(Path::new(ROOT), ZONE, &paths, &Request::List)
                .is_err()
        );
        let unavailable_ctx = state.command_context(&vault);
        assert!(evaluate(CommandId::ProposalRefresh, &unavailable_ctx).is_enabled());
        assert_eq!(
            evaluate(CommandId::ProposalReview, &unavailable_ctx),
            Evaluation::Disabled(DisabledReason::ProposalListUnavailable)
        );
        let (action, eval) = state.activate_anchored_command(
            CommandId::ProposalReview,
            EntryPoint::Palette,
            &list_anchor,
            &vault,
        );
        assert_eq!(action, Action::Continue);
        assert_eq!(eval, Evaluation::Disabled(DisabledReason::AnchorChanged));
        fs::remove_file(&corrupt).unwrap();
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::List)
            .unwrap();

        // Non-workflow Applying is strictly read-only; Workflow Applying allows Approve only.
        set_proposal_status(&paths, task_id, Status::Applying);
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(task_id))
            .unwrap();
        let non_wf_ctx = state.command_context(&vault);
        assert_eq!(
            evaluate(CommandId::ProposalApprove, &non_wf_ctx),
            Evaluation::Disabled(DisabledReason::ProposalNotApprovable)
        );
        assert_eq!(
            evaluate(CommandId::ProposalReject, &non_wf_ctx),
            Evaluation::Disabled(DisabledReason::ProposalNotRejectable)
        );

        set_proposal_status(&paths, wf_id, Status::Applying);
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(wf_id))
            .unwrap();
        let wf_anchor = CommandAnchor::capture(&state.command_context(&vault));
        // Re-opening the same UUID replaces the reviewed Rc<Proposal>, invalidating the old anchor.
        state
            .proposals
            .execute(Path::new(ROOT), ZONE, &paths, &Request::Show(wf_id))
            .unwrap();
        let (action, eval) = state.activate_anchored_command(
            CommandId::ProposalApprove,
            EntryPoint::ContextMenu,
            &wf_anchor,
            &vault,
        );
        assert_eq!(action, Action::Continue);
        assert_eq!(eval, Evaluation::Disabled(DisabledReason::AnchorChanged));

        // Graph dependency confirmation modal owns input and disables all registry commands.
        state.overlay = Overlay::None;
        state.switch(View::Graph, &vault);
        let source: Id = "30000000-0000-4000-8000-000000000001".parse().unwrap();
        let target: Id = "30000000-0000-4000-8000-000000000003".parse().unwrap();
        state.row = state
            .row_ids(&vault)
            .iter()
            .position(|&id| id == source)
            .unwrap();
        assert_eq!(
            state.handle(key(KeyCode::Char('x')), &vault),
            Action::Continue
        );
        state.row = state
            .row_ids(&vault)
            .iter()
            .position(|&id| id == target)
            .unwrap();
        assert_eq!(
            state.handle(key(KeyCode::Char('a')), &vault),
            Action::Continue
        );
        assert!(matches!(state.overlay, Overlay::GraphEdit { .. }));
        let confirm_ctx = state.command_context(&vault);
        assert_eq!(confirm_ctx.context, ContextKind::Confirmation);
        assert_eq!(confirm_ctx.input_owner, InputOwner::Confirmation);
        for cmd in descriptors().iter().map(|descriptor| descriptor.id) {
            assert_eq!(
                evaluate(cmd, &confirm_ctx),
                Evaluation::Disabled(DisabledReason::InputOwnedByFormOrConfirmation)
            );
        }
    }

    #[test]
    fn all_registered_descriptors_have_unique_ids_and_aliases() {
        let mut stable_ids = HashSet::new();
        let mut aliases = HashSet::new();
        for descriptor in descriptors() {
            assert_eq!(descriptor.id.descriptor(), descriptor);
            assert_eq!(
                CommandId::from_stable_id(descriptor.stable_id),
                Some(descriptor.id)
            );
            assert!(
                stable_ids.insert(descriptor.stable_id),
                "duplicate stable_id {}",
                descriptor.stable_id
            );
            for alias in descriptor.aliases {
                assert!(aliases.insert(*alias), "duplicate alias {alias}");
                assert_eq!(
                    Command::parse(alias).unwrap().registry_id(),
                    Some(descriptor.id),
                    "alias {alias} did not parse back to {:?}",
                    descriptor.id
                );
            }
        }
    }

    #[test]
    fn modal_sequences_swaps_select_overrides_dynamic_help_and_form_isolation_work() {
        let vault = fixture();
        let mut state = State::new("2026-11-20".parse().unwrap());
        state.keymap = Keymap::from_test_config(
            r#"
palette = true

[keys.normal]
q = "workspace.reload"
r = "app.quit"
"z w" = "view.week"
"z d" = "view.day"
"z m" = "view.month"
"帮" = "help.open"

[keys.normal.space]
o = "menu.views"

[keys.normal.time]
B = "create.time-block"
S = "timer.start"

[keys.select.month]
"z w" = "view.agenda"
"#,
        );

        // 1. Key swaps execute swapped actions.
        assert_eq!(
            state.handle(key(KeyCode::Char('q')), &vault),
            Action::Reload
        );
        assert_eq!(state.handle(key(KeyCode::Char('r')), &vault), Action::Quit);

        // 2. Prefix sequence pending hint, Esc cancellation, and unbound sequence notice.
        assert_eq!(
            state.handle(key(KeyCode::Char('z')), &vault),
            Action::Continue
        );
        assert!(state.message.starts_with("z →"), "{}", state.message);
        assert_eq!(state.handle(key(KeyCode::Esc), &vault), Action::Continue);
        assert!(state.message.is_empty());
        assert_eq!(state.view, View::Month);

        assert_eq!(
            state.handle(key(KeyCode::Char('z')), &vault),
            Action::Continue
        );
        assert_eq!(
            state.handle(key(KeyCode::Char('x')), &vault),
            Action::Continue
        );
        assert_eq!(state.message, "Unbound sequence z x");
        assert_eq!(state.view, View::Month);

        // 3. Normal `z w` -> Week; Select/Month `z w` -> Agenda.
        state.handle(key(KeyCode::Char('z')), &vault);
        state.handle(key(KeyCode::Char('w')), &vault);
        assert_eq!(state.view, View::Week);
        state.handle(key(KeyCode::Char('z')), &vault);
        state.handle(key(KeyCode::Char('m')), &vault);
        assert_eq!(state.view, View::Month);

        // Dynamic Help in Normal/Month reflects `z w` -> Week and `Space o` without false disabled text.
        state.handle(key(KeyCode::Char('帮')), &vault);
        let normal_help = screen(&state, &vault, 100, 30);
        assert!(
            normal_help.contains("Normal · Month · Main"),
            "{normal_help}"
        );
        assert!(
            normal_help.contains("F5   Command Palette"),
            "{normal_help}"
        );
        assert!(
            normal_help.contains("z w   Open the Week view"),
            "{normal_help}"
        );
        assert!(
            normal_help.contains("Space o   Browse available views\n")
                || (normal_help.contains("Space o   Browse available views")
                    && !normal_help
                        .contains("Space o   Browse available views · Command unavailable")),
            "{normal_help}"
        );
        // Pressing Unicode help key again closes Help and restores Month.
        state.handle(key(KeyCode::Char('帮')), &vault);
        assert!(matches!(state.overlay, Overlay::None));

        // Enter Select mode in Month -> Help and `z w` reflect Select override (Agenda).
        state.handle(key(KeyCode::Char('v')), &vault);
        assert_eq!(state.command_context(&vault).mode, Mode::Select);
        state.handle(key(KeyCode::Char('帮')), &vault);
        let select_help = screen(&state, &vault, 100, 30);
        assert!(
            select_help.contains("Select · Month · Main"),
            "{select_help}"
        );
        assert!(
            select_help.contains("z w   Open the Agenda view"),
            "{select_help}"
        );
        state.handle(key(KeyCode::Esc), &vault);
        state.handle(key(KeyCode::Char('z')), &vault);
        state.handle(key(KeyCode::Char('w')), &vault);
        assert_eq!(state.view, View::Agenda);

        // 4. Time menu footer dynamically projects remapped keys in wide and 24x5 monochrome.
        state.overlay = Overlay::Time;
        let time_wide = render_themed(&state, &vault, 80, 10, TuiTheme::HighContrast);
        assert!(
            time_wide.contains("Esc  B add time block  i status  S start  p pause  x stop"),
            "{time_wide}"
        );
        let time_compact = render_themed(&state, &vault, 24, 5, TuiTheme::Monochrome);
        assert_eq!(
            time_compact.lines().last().unwrap().trim(),
            "Esc  B block  i/S/p/x"
        );
        state.overlay = Overlay::None;

        // 5. Creation form owns Insert input: remapped `z`, `q`, `帮`, `F5` never trigger commands.
        state.handle(key(KeyCode::Char(' ')), &vault);
        state.handle(key(KeyCode::Char('c')), &vault);
        state.handle(key(KeyCode::Char('w')), &vault);
        assert!(matches!(state.overlay, Overlay::CreateForm(_)));
        for ch in ['z', 'q', '帮'] {
            assert_eq!(
                state.handle(key(KeyCode::Char(ch)), &vault),
                Action::Continue
            );
        }
        assert_eq!(state.handle(key(KeyCode::F(5)), &vault), Action::Continue);
        assert!(matches!(state.overlay, Overlay::CreateForm(_)));
        let form_screen = render_themed(&state, &vault, 80, 12, TuiTheme::HighContrast);
        assert!(form_screen.contains("zq帮"), "{form_screen}");
        state.handle(key(KeyCode::Esc), &vault);
        assert!(matches!(state.overlay, Overlay::None));
    }

    #[test]
    fn palette_opt_out_narrow_rendering_and_settings_diagnostics_work() {
        let home = tempfile::tempdir().unwrap();
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize().unwrap();
        let vault = fixture();

        // 1. Narrow 28x6 NO_COLOR/monochrome Palette filters, right-aligns long queries, and runs on fresh Enter.
        let mut state = State::new("2026-11-20".parse().unwrap());
        state.keymap = Keymap::from_test_config("[keys.normal]\n\"z w\" = \"view.week\"\n");
        assert_eq!(state.handle(key(KeyCode::F(5)), &vault), Action::Continue);
        assert!(matches!(state.overlay, Overlay::CommandMenu { .. }));
        for ch in "view.week".chars() {
            state.handle(key(KeyCode::Char(ch)), &vault);
        }
        let narrow = render_themed(&state, &vault, 28, 6, TuiTheme::Monochrome);
        assert!(narrow.contains("> view.week"), "{narrow}");
        assert!(narrow.contains("Week · z w"), "{narrow}");
        // Held Repeat Enter does not execute.
        let repeat =
            KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Repeat);
        assert_eq!(state.handle(repeat, &vault), Action::Continue);
        assert!(matches!(state.overlay, Overlay::CommandMenu { .. }));
        // Fresh Enter executes Week view.
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), Action::Continue);
        assert_eq!(state.view, View::Week);

        // Long Unicode query stays within 28x6 without panicking and shows empty state.
        state.handle(key(KeyCode::F(5)), &vault);
        for ch in "超长过滤词不存在的命令测试查询".chars() {
            state.handle(key(KeyCode::Char(ch)), &vault);
        }
        let empty_narrow = render_themed(&state, &vault, 28, 6, TuiTheme::Monochrome);
        assert!(
            empty_narrow.contains("No matching commands"),
            "{empty_narrow}"
        );
        state.handle(key(KeyCode::Esc), &vault);
        assert!(matches!(state.overlay, Overlay::None));

        // 2. Explicit palette = false disables F5 and hides Palette from Help.
        state.keymap = Keymap::from_test_config("palette = false\n");
        assert_eq!(state.handle(key(KeyCode::F(5)), &vault), Action::Continue);
        assert!(matches!(state.overlay, Overlay::None));
        state.handle(key(KeyCode::Char('?')), &vault);
        let help = screen(&state, &vault, 100, 30);
        assert!(!help.contains("F5   Command Palette"), "{help}");
        state.handle(key(KeyCode::Esc), &vault);

        // 3. Conflict keymap surfaces exact diagnostic on Settings -> F2 and preserves file on Esc.
        let conflict = "[keys.normal]\nz = \"view.week\"\n\"z d\" = \"view.day\"\n";
        fs::write(paths.keymap_path(), conflict).unwrap();
        state.open_settings(&paths);
        state.apply_settings(
            crate::tui::settings::Command::OpenKeyboard,
            &paths,
            vault.timezone(),
        );
        assert!(
            state.message.contains("Keymap prefix conflict"),
            "{}",
            state.message
        );
        let diag_screen = render_themed(&state, &vault, 100, 16, TuiTheme::HighContrast);
        assert!(
            diag_screen.contains("Keymap prefix conflict"),
            "{diag_screen}"
        );
        assert_eq!(fs::read_to_string(paths.keymap_path()).unwrap(), conflict);

        // 4. Valid modal keymap reloads live on F5 in Keyboard settings and refuses legacy overwrite.
        let valid_modal = "[keys.normal]\n\"z w\" = \"view.week\"\n";
        fs::write(paths.keymap_path(), valid_modal).unwrap();
        state.apply_settings(
            crate::tui::settings::Command::Reload,
            &paths,
            vault.timezone(),
        );
        assert!(state.keymap.is_modal());
        assert_eq!(
            state
                .keymap
                .command_label(
                    Mode::Normal,
                    keymap::KeyScope::View(View::Month),
                    CommandId::ViewWeek
                )
                .as_deref(),
            Some("z w")
        );
        state.apply_settings(
            crate::tui::settings::Command::Save,
            &paths,
            vault.timezone(),
        );
        assert!(
            state.message.contains("edited in keymap.toml"),
            "{}",
            state.message
        );
        assert_eq!(
            fs::read_to_string(paths.keymap_path()).unwrap(),
            valid_modal
        );
    }

    #[test]
    fn work_item_registry_commands_share_dispatch_and_reject_stale_anchors() {
        let dir = tempfile::tempdir().unwrap();
        mcbtodo_application::VaultCommands::new(dir.path(), ZONE)
            .create_work_item(
                mcbtodo_domain::WorkItem::new(Id::new_v4()),
                "Native focus check".into(),
                String::new(),
            )
            .unwrap();
        let mut vault = Workspace::load(dir.path(), ZONE).unwrap();
        let mut state = State::new("2026-11-20".parse().unwrap());
        state.switch(View::Outline, &vault);
        state.row = 0;
        let _ = session::present(&state, &vault);

        // Shortcut `c`, F4 Context Menu, F5 Palette, and `:work-item complete` emit the exact same Action.
        let expected = state.handle(key(KeyCode::Char('c')), &vault);
        let Action::SetWorkItemStatus {
            id,
            ref revision,
            status: WorkItemStatus::Completed,
        } = expected
        else {
            panic!("expected Completed action, got {expected:?}");
        };
        let target_id = id;
        let target_rev = revision.clone();

        type_prompt(&mut state, &vault, "work-item complete");
        assert_eq!(state.handle(key(KeyCode::Enter), &vault), expected);

        let anchor = CommandAnchor::capture(&state.command_context(&vault));
        for entry in [EntryPoint::ContextMenu, EntryPoint::Palette] {
            let (action, eval) =
                state.activate_anchored_command(CommandId::WorkComplete, entry, &anchor, &vault);
            assert!(eval.is_enabled());
            assert_eq!(action, expected);
        }

        // Cancel is available in ContextMenu/Palette/CommandLine on active item; Reopen is disabled.
        let ctx = state.command_context(&vault);
        assert!(evaluate(CommandId::WorkCancel, &ctx).is_enabled());
        assert_eq!(
            evaluate(CommandId::WorkReopen, &ctx),
            Evaluation::Disabled(DisabledReason::WorkStillActive)
        );
        type_prompt(&mut state, &vault, "work-item cancel");
        assert_eq!(
            state.handle(key(KeyCode::Enter), &vault),
            Action::SetWorkItemStatus {
                id: target_id,
                revision: target_rev.clone(),
                status: WorkItemStatus::Cancelled,
            }
        );

        // External write + reload while F4/F5 is open invalidates the captured anchor.
        mcbtodo_application::VaultCommands::new(dir.path(), ZONE)
            .set_work_item_status(target_id, &target_rev, WorkItemStatus::Completed, true)
            .unwrap();
        let refreshed = Vault::load(dir.path(), ZONE).unwrap();
        state.install_vault(&mut vault, refreshed);
        let (action, eval) = state.activate_anchored_command(
            CommandId::WorkComplete,
            EntryPoint::ContextMenu,
            &anchor,
            &vault,
        );
        assert_eq!(action, Action::Continue);
        assert_eq!(eval, Evaluation::Disabled(DisabledReason::AnchorChanged));
    }

    #[test]
    fn stale_screen_single_key_completion_rejects_without_writing_and_recovers_after_reload() {
        for (keymap_toml, complete_key) in [
            ("", 'c'),
            ("[keys.normal.outline]\nC = \"work.complete\"\n", 'C'),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let home = tempfile::tempdir().unwrap();
            let paths = WorkspacePaths::from_home(home.path().to_owned());
            let created = mcbtodo_application::VaultCommands::new(dir.path(), ZONE)
                .create_work_item(
                    mcbtodo_domain::WorkItem::new(Id::new_v4()),
                    "Stale single key check".into(),
                    String::new(),
                )
                .unwrap();
            let item_path = dir
                .path()
                .join("work-items")
                .join(format!("{}.md", created.id));
            let mut vault = Workspace::load(dir.path(), ZONE).unwrap();
            let mut state = State::new("2026-11-28".parse().unwrap());
            if !keymap_toml.is_empty() {
                state.keymap = Keymap::from_test_config(keymap_toml);
            }
            state.switch(View::Outline, &vault);
            state.row = 0;
            let _ = session::present(&state, &vault);

            // External writer advances the WorkItem revision before the user's single-key press.
            let updated = mcbtodo_application::VaultCommands::new(dir.path(), ZONE)
                .edit_work_item_planning(
                    created.id,
                    &created.revision.digest(),
                    mcbtodo_domain::WorkItemPlanningEdit::SetEstimate {
                        minutes: std::num::NonZeroU32::new(30).unwrap(),
                    },
                    true,
                )
                .unwrap();
            let external_bytes = fs::read(&item_path).unwrap();

            // Held Repeat key never triggers completion.
            let repeat = KeyEvent::new_with_kind(
                KeyCode::Char(complete_key),
                KeyModifiers::NONE,
                KeyEventKind::Repeat,
            );
            assert_eq!(state.handle(repeat, &vault), Action::Continue);
            assert_eq!(fs::read(&item_path).unwrap(), external_bytes);

            // Single-key press on the stale screen carries the observed stale revision and is rejected with zero writes.
            let stale_action = state.handle(key(KeyCode::Char(complete_key)), &vault);
            let Action::SetWorkItemStatus {
                id,
                revision,
                status: WorkItemStatus::Completed,
            } = stale_action
            else {
                panic!("expected stale SetWorkItemStatus, got {stale_action:?}");
            };
            assert_eq!(id, created.id);
            assert_eq!(revision, created.revision.digest());
            state.set_work_item_status(
                dir.path(),
                &mut vault,
                &paths,
                id,
                revision,
                WorkItemStatus::Completed,
            );
            assert!(
                state.message.contains("WorkItem update failed")
                    && state.message.to_lowercase().contains("revision"),
                "{}",
                state.message
            );
            assert_eq!(fs::read(&item_path).unwrap(), external_bytes);
            assert_eq!(
                vault
                    .local()
                    .work_item_row(created.id)
                    .unwrap()
                    .work_item
                    .unwrap()
                    .status,
                WorkItemStatus::Todo
            );

            // After the reload installs the new revision, a fresh single-key press completes it.
            let _ = session::present(&state, &vault);
            let fresh_action = state.handle(key(KeyCode::Char(complete_key)), &vault);
            let Action::SetWorkItemStatus {
                id,
                revision,
                status: WorkItemStatus::Completed,
            } = fresh_action
            else {
                panic!("expected fresh SetWorkItemStatus, got {fresh_action:?}");
            };
            assert_eq!(revision, updated.revision.digest());
            state.set_work_item_status(
                dir.path(),
                &mut vault,
                &paths,
                id,
                revision,
                WorkItemStatus::Completed,
            );
            assert_eq!(state.message, "WorkItem · completed");
            let completed_bytes = fs::read(&item_path).unwrap();
            assert_ne!(completed_bytes, external_bytes);

            // Repeated single-key presses after completion are rejected in-memory with zero writes.
            let _ = session::present(&state, &vault);
            for _ in 0..2 {
                assert_eq!(
                    state.handle(key(KeyCode::Char(complete_key)), &vault),
                    Action::Continue
                );
                assert_eq!(state.message, "WorkItem is already completed or cancelled");
                assert_eq!(fs::read(&item_path).unwrap(), completed_bytes);
            }
        }
    }
}
