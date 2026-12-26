//! Direct dependency navigation. Preserve the originating view, cursor and selection.
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::Result;
use crossterm::event::KeyCode;
use mcbtodo_client::daemon_client::{DependencyDetails, dependency_details};
use mcbtodo_domain::{Id, WorkSummary};
use mcbtodo_platform::WorkspacePaths;

use super::{Action, Workspace};

#[cfg(test)]
mod tests;

pub(super) struct Inspector {
    id: Id,
    history: Vec<Id>,
    preferred: Option<Id>,
    pub(super) outgoing: bool,
    pub(super) row: usize,
    pub(super) page: Page,
}

pub(super) enum Page {
    Requested,
    Loading(Receiver<Result<DependencyDetails>>),
    Ready(Box<DependencyDetails>),
    Failed(String),
}

impl Inspector {
    pub(super) fn new(id: Id) -> Self {
        Self {
            id,
            history: Vec::new(),
            preferred: None,
            outgoing: false,
            row: 0,
            page: Page::Requested,
        }
    }

    fn rows(&self) -> &[WorkSummary] {
        match &self.page {
            Page::Ready(details) if self.outgoing => &details.dependents,
            Page::Ready(details) => &details.prerequisites,
            _ => &[],
        }
    }

    pub(super) fn target(&self) -> Option<Id> {
        if let Page::Ready(details) = &self.page {
            Some(
                self.rows()
                    .get(self.row)
                    .map_or(details.item.id, |row| row.id),
            )
        } else {
            None
        }
    }
    pub(super) fn schedulable(&self) -> Option<Id> {
        use mcbtodo_domain::WorkUnitStatus::{Cancelled, Completed};
        self.rows()
            .get(self.row)
            .filter(|row| !matches!(row.status, Cancelled | Completed))
            .map(|row| row.id)
    }

    /// These actions take priority over shortcuts borrowed from the source view.
    pub(super) fn owns_key(&self, key: KeyCode, connected: bool) -> bool {
        matches!(
            key,
            KeyCode::Esc | KeyCode::Enter | KeyCode::Home | KeyCode::End
        ) || (key == KeyCode::Char('s') && connected && self.schedulable().is_some())
    }

    pub(super) fn invalidate(&mut self) {
        if let Some(row) = self.rows().get(self.row) {
            self.preferred = Some(row.id);
        }
        // Dropping the receiver ensures that a late reply cannot replace a new focus.
        self.page = Page::Requested;
    }

    pub(super) fn handle(&mut self, key: KeyCode) -> Option<Action> {
        match key {
            KeyCode::Esc => {
                let parent = self.history.pop()?;
                self.preferred = Some(self.id);
                self.id = parent;
                self.page = Page::Requested;
            }
            KeyCode::Enter => {
                if let Some(next) = self.rows().get(self.row).map(|row| row.id) {
                    self.history.push(self.id);
                    self.id = next;
                    self.page = Page::Requested;
                }
            }
            KeyCode::Left | KeyCode::Right => {
                let outgoing = key == KeyCode::Right;
                if self.outgoing != outgoing {
                    self.outgoing = outgoing;
                    self.row = 0;
                }
            }
            KeyCode::Down => self.row = (self.row + 1).min(self.rows().len().saturating_sub(1)),
            KeyCode::Up => self.row = self.row.saturating_sub(1),
            KeyCode::Home => self.row = 0,
            KeyCode::End => self.row = self.rows().len().saturating_sub(1),
            KeyCode::Char('r') if !matches!(self.page, Page::Loading(_)) => {
                return Some(Action::Reload);
            }
            _ => {}
        }
        Some(Action::Continue)
    }

    pub(super) fn poll(&mut self, vault: &Workspace, paths: &WorkspacePaths) -> bool {
        let id = self.id;
        let result = match &self.page {
            Page::Requested => match vault {
                Workspace::Local(local) => mcbtodo_local::work_items::dependency_details(local, id),
                Workspace::Daemon { .. } => {
                    let paths = paths.clone();
                    let (tx, rx) = mpsc::channel();
                    let job = std::thread::Builder::new().spawn(move || {
                        let _ = tx.send(dependency_details(&paths, id));
                    });
                    self.page = match job {
                        Ok(_) => Page::Loading(rx),
                        Err(error) => Page::Failed(error.to_string()),
                    };
                    return true;
                }
            },
            Page::Loading(rx) => match rx.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("Dependency query stopped")),
            },
            _ => return false,
        };
        self.page = match result {
            Ok(details) => {
                let preferred = self.preferred.take();
                let find =
                    |rows: &[WorkSummary]| rows.iter().position(|row| Some(row.id) == preferred);
                (self.outgoing, self.row) = find(&details.prerequisites)
                    .map(|index| (false, index))
                    .or_else(|| find(&details.dependents).map(|index| (true, index)))
                    .unwrap_or((
                        details.prerequisites.is_empty() && !details.dependents.is_empty(),
                        0,
                    ));
                Page::Ready(Box::new(details))
            }
            Err(error) => Page::Failed(format!("{error:#}")),
        };
        true
    }
}
