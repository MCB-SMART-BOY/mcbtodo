//! Collect the rows and form context needed for the active terminal screen.

use std::{rc::Rc, sync::Arc};

use anyhow::Result;
use mcbtodo_client::markdown_local::{CalendarItem, InboxSummary, OutlineItem};
use mcbtodo_domain::Id;

use super::{
    Overlay, State, View, Workspace, creation, deadline, graph, picker, registry,
    review::ReviewViewport, saved_views, settings, task_workspace, time_block, undo,
    work_item_edit, work_query, workflow,
};

pub(super) enum ScreenData<'a> {
    Main(Result<ViewRows>),
    Space(&'a ReviewViewport, registry::CommandContext),
    Settings(&'a settings::Form),
    Views(&'a ReviewViewport, registry::CommandContext),
    Create(&'a ReviewViewport, registry::CommandContext, bool),
    CreateForm(&'a creation::Form),
    Deadline(&'a deadline::Form),
    TimeBlock(&'a time_block::Form),
    Inspect(&'a super::inspector::Inspector),
    Daily(&'a super::daily::Panel),
    Resume(&'a super::daily::Resume),
    Workbench(&'a super::workbench::Panel),
    GraphEdit(&'a graph::Edit, &'a ReviewViewport),
    Picker(&'a str, usize, Result<Vec<picker::Match>>),
    InboxProject(&'a [(Id, String)], usize),
    Proposals(registry::CommandContext),
    CommandMenu(&'a registry::CommandMenu, bool),
    Help(&'a ReviewViewport, registry::CommandContext),
    WorkItemReview(&'static str, &'a ReviewViewport, &'a str),
    WorkQuery(&'a work_query::Panel),
    SavedViews(&'a saved_views::Picker),
    WorkspaceViews(&'a task_workspace::SavedViewChooser),
    WorkItemEdit(&'a work_item_edit::Form),
    UndoConfirm(&'a undo::ConfirmDialog),
}

pub(super) enum ViewRows {
    Month(Vec<CalendarItem>),
    Week(Vec<CalendarItem>),
    Day(Vec<CalendarItem>),
    Agenda {
        rows: Vec<CalendarItem>,
        month_context: Option<Vec<CalendarItem>>,
    },
    Outline(Arc<Vec<OutlineItem>>),
    Inbox(Rc<[InboxSummary]>),
    Graph(Rc<[graph::Node]>),
    Timeline(Vec<CalendarItem>),
    Workflow,
    TaskWorkspace,
}

impl<'a> ScreenData<'a> {
    pub(super) fn load(state: &'a State, vault: &Workspace) -> Self {
        if state.view == View::Workflow
            && matches!(state.workflow.panel, workflow::Panel::Confirm(_))
        {
            return Self::Main(Ok(ViewRows::Workflow));
        }
        match state.overlay.under_command() {
            Overlay::None | Overlay::Time => {
                let rows = ViewRows::load(state, vault);
                if matches!(state.overlay.under_command(), Overlay::None) {
                    match &rows {
                        Ok(ViewRows::Outline(rows)) => {
                            *state.displayed_work.borrow_mut() =
                                rows.get(state.row).and_then(|row| {
                                    let item = row.work_item.as_ref()?;
                                    Some(registry::WorkFocus {
                                        row: state.row,
                                        id: row.id,
                                        title: row.title.clone(),
                                        revision: row.revision.clone(),
                                        status: item.status,
                                        source: item.source,
                                    })
                                });
                        }
                        Err(error) if error.is::<super::daemon_views::OutlineLoading>() => {}
                        _ => *state.displayed_work.borrow_mut() = None,
                    }
                }
                Self::Main(rows)
            }
            Overlay::Space(viewport) => Self::Space(viewport, state.command_context(vault)),
            Overlay::Settings(form) => Self::Settings(form),
            Overlay::Views(viewport) => Self::Views(viewport, state.command_context(vault)),
            Overlay::Create(viewport) => Self::Create(
                viewport,
                state.command_context(vault),
                state
                    .selected_project(vault)
                    .is_ok_and(|project| project.is_some()),
            ),
            Overlay::CreateForm(form) => Self::CreateForm(form),
            Overlay::Deadline(form) => Self::Deadline(form),
            Overlay::TimeBlock(form) => Self::TimeBlock(form),
            Overlay::Inspect(panel) => Self::Inspect(panel),
            Overlay::Daily(panel) => Self::Daily(panel),
            Overlay::Resume(panel) => Self::Resume(panel),
            Overlay::Workbench(panel) => Self::Workbench(panel),
            Overlay::GraphEdit { edit, viewport } => Self::GraphEdit(edit, viewport),
            Overlay::Picker { query, row } => {
                Self::Picker(query, *row, picker::matches(vault, query))
            }
            Overlay::InboxProject { row, projects, .. } => Self::InboxProject(projects, *row),
            Overlay::Proposals => Self::Proposals(state.command_context(vault)),
            Overlay::CommandMenu { menu, previous } => {
                Self::CommandMenu(menu, matches!(**previous, Overlay::Proposals))
            }
            Overlay::WorkQuery(panel) => Self::WorkQuery(panel),
            Overlay::SavedViews(picker) => Self::SavedViews(picker),
            Overlay::WorkspaceViews(picker) => Self::WorkspaceViews(picker),
            Overlay::WorkItemEdit(form) => Self::WorkItemEdit(form),
            Overlay::UndoConfirm { dialog, .. } => Self::UndoConfirm(dialog),
            Overlay::Command { .. } => unreachable!("command prompts never nest"),
            Overlay::Help(viewport) => Self::Help(
                viewport,
                registry::CommandContext::from_overlay(
                    state,
                    vault,
                    state.help_origin.as_deref().unwrap_or(&Overlay::None),
                ),
            ),
            Overlay::WorkItemReview {
                title,
                viewport,
                text,
            } => Self::WorkItemReview(title, viewport, text),
        }
    }
}

impl ViewRows {
    fn load(state: &State, vault: &Workspace) -> Result<Self> {
        Ok(match state.view {
            View::Month => Self::Month(state.calendar_entries(vault, View::Month)?),
            View::Week => Self::Week(state.calendar_entries(vault, View::Week)?),
            View::Day => Self::Day(state.day_entries(vault)?),
            View::Agenda => {
                if state.agenda_uses_month(vault) {
                    let month_rows = state.calendar_entries(vault, View::Month)?;
                    let rows = state.day_agenda_from_month(&month_rows, vault.timezone());
                    Self::Agenda {
                        rows,
                        month_context: Some(month_rows),
                    }
                } else {
                    Self::Agenda {
                        rows: state.agenda(vault)?,
                        month_context: None,
                    }
                }
            }
            View::Outline => Self::Outline(state.outline_rows(vault)?),
            View::Inbox => Self::Inbox(state.inbox_rows(vault)?),
            View::Graph => Self::Graph(state.graph_nodes(vault)?),
            View::Timeline => Self::Timeline(state.calendar_entries(vault, View::Timeline)?),
            View::Workflow => Self::Workflow,
            View::Tasks | View::Projects => Self::TaskWorkspace,
        })
    }
}
