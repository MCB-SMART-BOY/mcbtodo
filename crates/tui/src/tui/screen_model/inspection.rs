use mcbtodo_domain::{WorkSummary, WorkUnitStatus};
use ratatui::text::Line;

use super::display_line;
use crate::tui::{
    inspector::{Inspector, Page},
    keymap::{Action, Keymap},
};

pub(in crate::tui) struct Inspection<'a> {
    pub current: String,
    pub status: &'static str,
    pub context: String,
    pub blockers: usize,
    pub sides: [Side<'a>; 2],
    pub active: usize,
    pub notice: Option<String>,
    hints: [String; 3],
}

pub(in crate::tui) struct Side<'a> {
    pub label: &'static str,
    pub selected: Option<usize>,
    rows: &'a [WorkSummary],
}

pub(in crate::tui) struct Row {
    pub title: String,
    pub state: String,
    pub unmet: bool,
    pub focused: bool,
}

fn status(item: &WorkSummary) -> &'static str {
    match item.status {
        WorkUnitStatus::Todo => "To do",
        WorkUnitStatus::InProgress => "In progress",
        WorkUnitStatus::WaitingReview => "In review",
        WorkUnitStatus::Completed => "Done",
        WorkUnitStatus::Cancelled => "Cancelled",
    }
}

impl<'a> Inspection<'a> {
    pub(super) fn project(panel: &'a Inspector, keys: &Keymap, connected: bool) -> Self {
        let details = match &panel.page {
            Page::Ready(details) => Some(details.as_ref()),
            _ => None,
        };
        let notice = match &panel.page {
            Page::Ready(_) => None,
            Page::Failed(error) => Some(display_line(error)),
            _ => Some("Loading dependencies…".into()),
        };
        let horizontal = keys.horizontal_label();
        let vertical = keys.vertical_label();
        let reload = keys.label(Action::Reload);
        let schedule = if connected && panel.schedulable().is_some() {
            "  s schedule row"
        } else {
            ""
        };
        Self {
            current: details
                .map(|d| display_line(&d.item.title))
                .unwrap_or_default(),
            status: details.map(|d| status(&d.item)).unwrap_or_default(),
            context: details
                .map(|d| {
                    format!(
                        "{} › {}",
                        display_line(&d.item.project),
                        display_line(&d.item.task)
                    )
                })
                .unwrap_or_default(),
            blockers: details.map_or(0, |d| d.blockers()),
            sides: [
                Side {
                    label: "Prerequisites",
                    selected: (!panel.outgoing).then_some(panel.row),
                    rows: details.map_or(&[], |d| d.prerequisites.as_slice()),
                },
                Side {
                    label: "Dependents",
                    selected: panel.outgoing.then_some(panel.row),
                    rows: details.map_or(&[], |d| d.dependents.as_slice()),
                },
            ],
            active: usize::from(panel.outgoing),
            notice,
            hints: [
                format!(
                    "{horizontal} side  {vertical} select  Enter follow{schedule}  Esc back  {reload} refresh"
                ),
                format!("{horizontal} {vertical} Enter Esc {reload}"),
                "←→ ↑↓ Enter Esc".into(),
            ],
        }
    }

    pub(in crate::tui) fn hint(&self, width: u16) -> &str {
        self.hints
            .iter()
            .map(String::as_str)
            .find(|hint| Line::raw(*hint).width() < usize::from(width))
            .unwrap_or("Esc")
    }
}

impl Side<'_> {
    pub(in crate::tui) fn count(&self) -> usize {
        self.rows.len()
    }

    pub(in crate::tui) fn visible(&self, capacity: usize) -> impl Iterator<Item = Row> {
        let start = self
            .selected
            .unwrap_or(0)
            .saturating_sub(capacity / 2)
            .min(self.count().saturating_sub(capacity));
        self.rows
            .iter()
            .enumerate()
            .skip(start)
            .take(capacity)
            .map(|(index, item)| Row {
                focused: Some(index) == self.selected,
                title: display_line(&item.title),
                state: if item.blocked {
                    format!("{} · blocked", status(item))
                } else {
                    status(item).to_owned()
                },
                unmet: item.status != WorkUnitStatus::Completed,
            })
    }
}
