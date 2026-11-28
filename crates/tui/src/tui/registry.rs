//! Stable TUI command registry for the Phase 3 proposal-review compatibility slice.
//!
//! All matching, eligibility checks, argument binding, anchor validation, and
//! shortcut hint projections are pure in-memory operations over the current
//! terminal state and keymap. Queue reads, interactive confirmation, Vault
//! locks, and business revision checks remain at the session/Application boundary.

use std::rc::Rc;

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use mcbtodo_client::proposal::{Proposal, Status};
use mcbtodo_domain::Id;
use ratatui::text::Line;

use super::{
    Action, Overlay, State, View, Workspace,
    keymap::{self, Keymap},
    proposal_review::{self, Request},
    workflow,
};

/// Exhaustive identifier for commands managed by the TUI command registry.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum CommandId {
    ProposalOpen,
    ProposalRefresh,
    ProposalReview,
    ProposalApprove,
    ProposalReject,
}

impl CommandId {
    #[allow(dead_code)]
    pub(super) const ALL: [Self; 5] = [
        Self::ProposalOpen,
        Self::ProposalRefresh,
        Self::ProposalReview,
        Self::ProposalApprove,
        Self::ProposalReject,
    ];

    #[allow(dead_code)]
    pub(super) const fn as_str(self) -> &'static str {
        self.descriptor().stable_id
    }

    #[allow(dead_code)]
    pub(super) fn from_stable_id(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == id)
    }

    pub(super) const fn descriptor(self) -> &'static CommandDescriptor {
        match self {
            Self::ProposalOpen => &DESCRIPTORS[0],
            Self::ProposalRefresh => &DESCRIPTORS[1],
            Self::ProposalReview => &DESCRIPTORS[2],
            Self::ProposalApprove => &DESCRIPTORS[3],
            Self::ProposalReject => &DESCRIPTORS[4],
        }
    }

    pub(super) const fn primary_alias(self) -> &'static str {
        self.descriptor().aliases[0]
    }
}

/// Modal input projection defined by roadmap §12.6.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ContextKind {
    Main,
    SpaceMenu,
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

    pub(super) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(super) const fn contains(self, context: ContextKind) -> bool {
        let bit = match context {
            ContextKind::Main => Self::MAIN.0,
            ContextKind::SpaceMenu => Self::SPACE_MENU.0,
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
pub(super) enum ArgumentSchema {
    None,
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

const PROPOSAL_OPEN_ENTRIES: EntryPointSet = EntryPointSet::SPACE_MENU
    .union(EntryPointSet::COMMAND_LINE)
    .union(EntryPointSet::PALETTE);

const NORMAL_OR_COMMAND: ModeSet = ModeSet::NORMAL.union(ModeSet::COMMAND);
const NORMAL_SELECT_OR_COMMAND: ModeSet = ModeSet::NORMAL
    .union(ModeSet::SELECT)
    .union(ModeSet::COMMAND);

const PROPOSAL_SPACE_KEY: char = 'a';
const PROPOSAL_ACTION_KEYS: [(CommandId, KeyCode, bool); 4] = [
    (CommandId::ProposalRefresh, KeyCode::Char('r'), false),
    (CommandId::ProposalReview, KeyCode::Enter, false),
    (CommandId::ProposalApprove, KeyCode::Char('a'), true),
    (CommandId::ProposalReject, KeyCode::Char('x'), true),
];

const DESCRIPTORS: [CommandDescriptor; 5] = [
    CommandDescriptor {
        id: CommandId::ProposalOpen,
        stable_id: "proposal.open",
        title: "AI proposals",
        short_label: "proposals",
        description: "Review AI proposals",
        entry_points: PROPOSAL_OPEN_ENTRIES,
        contexts: PROPOSAL_OPEN_CONTEXTS,
        modes: NORMAL_SELECT_OR_COMMAND,
        arguments: ArgumentSchema::None,
        aliases: &["proposals", "proposal"],
    },
    CommandDescriptor {
        id: CommandId::ProposalRefresh,
        stable_id: "proposal.refresh",
        title: "Refresh proposals",
        short_label: "refresh",
        description: "Reload the AI proposal list",
        entry_points: PROPOSAL_ACTION_ENTRIES,
        contexts: ContextSet::PROPOSAL_LIST,
        modes: NORMAL_OR_COMMAND,
        arguments: ArgumentSchema::None,
        aliases: &["proposal refresh"],
    },
    CommandDescriptor {
        id: CommandId::ProposalReview,
        stable_id: "proposal.review",
        title: "Review proposal",
        short_label: "review",
        description: "Inspect the selected AI proposal",
        entry_points: PROPOSAL_ACTION_ENTRIES,
        contexts: ContextSet::PROPOSAL_LIST,
        modes: NORMAL_OR_COMMAND,
        arguments: ArgumentSchema::None,
        aliases: &["proposal review"],
    },
    CommandDescriptor {
        id: CommandId::ProposalApprove,
        stable_id: "proposal.approve",
        title: "Approve proposal",
        short_label: "approve",
        description: "Confirm and apply the displayed AI proposal",
        entry_points: PROPOSAL_ACTION_ENTRIES,
        contexts: ContextSet::PROPOSAL_DETAIL,
        modes: NORMAL_OR_COMMAND,
        arguments: ArgumentSchema::None,
        aliases: &["proposal approve"],
    },
    CommandDescriptor {
        id: CommandId::ProposalReject,
        stable_id: "proposal.reject",
        title: "Reject proposal",
        short_label: "reject",
        description: "Reject the displayed pending AI proposal",
        entry_points: PROPOSAL_ACTION_ENTRIES,
        contexts: ContextSet::PROPOSAL_DETAIL,
        modes: NORMAL_OR_COMMAND,
        arguments: ArgumentSchema::None,
        aliases: &["proposal reject"],
    },
];

pub(super) const fn descriptors() -> &'static [CommandDescriptor] {
    &DESCRIPTORS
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
    pub(super) proposal: ProposalFocus,
}

impl CommandContext {
    pub(super) fn from_state(state: &State, workspace: &Workspace) -> Self {
        let (context, input_owner, mode) = match &state.overlay {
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
            proposal: ProposalFocus::from_review(&state.proposals),
        }
    }
}

fn classify_overlay(state: &State, overlay: &Overlay) -> (ContextKind, InputOwner, Mode) {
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
                let mode = if (state.view.uses_dates() && state.anchor.is_some())
                    || (state.view == View::Graph && state.graph_selection.is_some())
                {
                    Mode::Select
                } else {
                    Mode::Normal
                };
                (ContextKind::Main, InputOwner::View, mode)
            }
        }
        Overlay::Space(_) => (ContextKind::SpaceMenu, InputOwner::SpaceMenu, Mode::Normal),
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
        Overlay::GraphEdit { .. } => (
            ContextKind::Confirmation,
            InputOwner::Confirmation,
            Mode::Normal,
        ),
        Overlay::Settings(_)
        | Overlay::CreateForm(_)
        | Overlay::Deadline(_)
        | Overlay::TimeBlock(_) => (ContextKind::Form, InputOwner::Form, Mode::Insert),
        Overlay::Views(_)
        | Overlay::Time
        | Overlay::Create(_)
        | Overlay::Picker { .. }
        | Overlay::ProposalActions(_)
        | Overlay::InboxProject { .. }
        | Overlay::Help(_)
        | Overlay::WorkItemEvidence { .. } => {
            (ContextKind::OtherOverlay, InputOwner::Overlay, Mode::Normal)
        }
        Overlay::Command { previous, .. } => {
            let (underlying, _, _) = classify_overlay(state, previous);
            (underlying, InputOwner::CommandPrompt, Mode::Command)
        }
    }
}

/// Bound arguments produced from controlled in-memory state during evaluation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ResolvedArgs {
    None,
    SelectedProposal(Id),
    ReviewedProposal(Rc<Proposal>),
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
    if !descriptor.contexts.contains(ctx.context) {
        return Evaluation::Disabled(match id {
            CommandId::ProposalOpen => DisabledReason::WrongContext,
            CommandId::ProposalRefresh | CommandId::ProposalReview => {
                DisabledReason::ProposalListRequired
            }
            CommandId::ProposalApprove | CommandId::ProposalReject => {
                DisabledReason::ProposalDetailRequired
            }
        });
    }
    match id {
        CommandId::ProposalOpen | CommandId::ProposalRefresh => {
            Evaluation::Enabled(ResolvedArgs::None)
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
}

impl CommandAnchor {
    pub(super) fn capture(ctx: &CommandContext) -> Self {
        Self {
            context: ctx.context,
            view: ctx.view,
            source: ctx.workspace.source,
            selected_proposal: ctx.proposal.selected_id,
            reviewed_proposal: ctx.proposal.reviewed.clone(),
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
            CommandId::ProposalOpen | CommandId::ProposalRefresh => true,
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
            binding: binding_label(descriptor.id, entry_point, keys),
            aliases: descriptor.aliases,
        })
        .collect()
}

pub(super) struct ProposalActions {
    pub(super) anchor: CommandAnchor,
    pub(super) entries: Vec<MenuEntry>,
    pub(super) selected: usize,
}

impl ProposalActions {
    pub(super) fn open(ctx: &CommandContext, keys: &Keymap) -> Option<Self> {
        let entries = available_entries(EntryPoint::ContextMenu, ctx, keys);
        (!entries.is_empty()).then(|| Self {
            anchor: CommandAnchor::capture(ctx),
            entries,
            selected: 0,
        })
    }

    pub(super) fn navigate(&mut self, code: KeyCode) {
        self.selected = match code {
            KeyCode::Up | KeyCode::Char('k') => self.selected.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => (self.selected + 1).min(self.entries.len() - 1),
            KeyCode::Home => 0,
            KeyCode::End => self.entries.len() - 1,
            _ => self.selected,
        };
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

/// Resolve a normalized Space-menu key to a registered command.
pub(super) fn resolve_space_key(code: KeyCode) -> Option<CommandId> {
    (code == KeyCode::Char(PROPOSAL_SPACE_KEY)).then_some(CommandId::ProposalOpen)
}

/// Resolve a fixed proposal-overlay key to a registered command.
///
/// Decision shortcuts (`a`, `x`) strictly require `KeyEventKind::Press`.
pub(super) fn resolve_proposal_key(has_detail: bool, key: KeyEvent) -> Option<CommandId> {
    PROPOSAL_ACTION_KEYS
        .into_iter()
        .find_map(|(id, code, detail)| {
            (detail == has_detail
                && code == key.code
                && (!detail || key.kind == KeyEventKind::Press))
                .then_some(id)
        })
}

/// Resolve the winning key label for a command under the active keymap.
pub(super) fn binding_label(
    id: CommandId,
    entry_point: EntryPoint,
    keys: &Keymap,
) -> Option<String> {
    if !id.descriptor().entry_points.contains(entry_point) {
        return None;
    }
    match (id, entry_point) {
        (CommandId::ProposalOpen, EntryPoint::SpaceMenu) => keys
            .resolves_in_space(PROPOSAL_SPACE_KEY)
            .map(|ch| ch.to_string()),
        (CommandId::ProposalOpen, EntryPoint::Palette) => keys
            .resolves_in_space(PROPOSAL_SPACE_KEY)
            .map(|ch| format!("{} {ch}", keys.label(keymap::Action::Space))),
        (CommandId::ProposalOpen, EntryPoint::CommandLine) => Some(format!(
            "{}{}",
            keys.label(keymap::Action::Command),
            id.primary_alias()
        )),
        (_, EntryPoint::CommandLine) => Some(format!(":{}", id.primary_alias())),
        _ => PROPOSAL_ACTION_KEYS
            .into_iter()
            .find_map(|(candidate, code, _)| match (candidate == id, code) {
                (true, KeyCode::Char(ch)) => Some(ch.to_string()),
                (true, KeyCode::Enter) => Some("Enter".into()),
                _ => None,
            }),
    }
}

pub(super) fn action_hint(id: CommandId, entry_point: EntryPoint, keys: &Keymap) -> Option<String> {
    let key = binding_label(id, entry_point, keys)?;
    Some(format!("{key} {}", id.descriptor().short_label))
}

pub(super) fn space_menu_entry(keys: &Keymap, context: &CommandContext) -> String {
    available_entries(EntryPoint::SpaceMenu, context, keys)
        .into_iter()
        .filter_map(|entry| Some(format!("{} {}\n", entry.binding?, entry.title)))
        .collect()
}

pub(super) fn proposal_open_help_line(keys: &Keymap) -> String {
    let descriptor = CommandId::ProposalOpen.descriptor();
    let menu = keys.label(keymap::Action::Space);
    match binding_label(CommandId::ProposalOpen, EntryPoint::SpaceMenu, keys) {
        Some(key) => format!("{menu} {key}   {}", descriptor.description),
        None => format!(
            "{}{}   {}",
            keys.label(keymap::Action::Command),
            CommandId::ProposalOpen.primary_alias(),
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

/// Map a resolved registry command into the existing TUI `Action`.
pub(super) fn action_for_resolved(id: CommandId, args: ResolvedArgs) -> Action {
    match (id, args) {
        (CommandId::ProposalOpen | CommandId::ProposalRefresh, ResolvedArgs::None) => {
            Action::Proposals(Request::List)
        }
        (CommandId::ProposalReview, ResolvedArgs::SelectedProposal(proposal_id)) => {
            Action::Proposals(Request::Show(proposal_id))
        }
        (CommandId::ProposalApprove, ResolvedArgs::ReviewedProposal(reviewed)) => {
            Action::ApplyProposal(reviewed)
        }
        (CommandId::ProposalReject, ResolvedArgs::ReviewedProposal(reviewed)) => {
            Action::Proposals(Request::Reject(reviewed))
        }
        _ => unreachable!("registry evaluation always matches resolved argument variant"),
    }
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
                .then(|| binding_label(CommandId::ProposalRefresh, EntryPoint::Shortcut, keys))
                .flatten();
            let review_hint = can_review
                .then(|| action_hint(CommandId::ProposalReview, EntryPoint::Shortcut, keys))
                .flatten();
            match (review_hint, refresh, refresh_key) {
                (Some(review_hint), Some(refresh), Some(refresh_key)) => vec![
                    format!("jk select  {review_hint}  {refresh}  : command  Esc back"),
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

        assert_eq!(descriptors().len(), CommandId::ALL.len());
        let mut stable_ids = HashSet::new();
        let mut aliases = HashSet::new();
        for (idx, (id, stable_id, title, short_label, expected_aliases)) in
            expected.into_iter().enumerate()
        {
            let descriptor = id.descriptor();
            assert_eq!(CommandId::ALL[idx], id);
            assert_eq!(descriptor.id, id);
            assert_eq!(id.as_str(), stable_id);
            assert_eq!(descriptor.stable_id, stable_id);
            assert_eq!(CommandId::from_stable_id(stable_id), Some(id));
            assert_eq!(descriptor.title, title);
            assert_eq!(descriptor.short_label, short_label);
            assert_eq!(descriptor.arguments, ArgumentSchema::None);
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
        assert!(matches!(state.overlay, Overlay::ProposalActions(_)));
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
        for cmd in CommandId::ALL {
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
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, CommandId::ProposalOpen);
        assert_eq!(entries[0].binding.as_deref(), Some("空 a"));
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
        for cmd in CommandId::ALL {
            assert_eq!(
                evaluate(cmd, &confirm_ctx),
                Evaluation::Disabled(DisabledReason::InputOwnedByFormOrConfirmation)
            );
        }
    }
}
