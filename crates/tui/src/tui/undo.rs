//! Session-local, revision-bound inverse operations through the normal write path.

use std::path::Path;

use mcbtodo_client::daemon_client::{self, WriteFailure};
use mcbtodo_client::markdown_local::LocalMarkdown;
use mcbtodo_client::markdown_local::{PersistedDocument, WriteError};
use mcbtodo_domain::{Id, WorkItemPatch, WorkItemStatus};
use mcbtodo_platform::WorkspacePaths;

use super::{
    Overlay, State, Workspace,
    review::{ReviewViewport, append_review_line},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Mutation {
    Patch(WorkItemPatch),
    Status(WorkItemStatus),
}

impl Mutation {
    pub(super) fn write(
        self,
        root: &Path,
        vault: &Workspace,
        paths: &WorkspacePaths,
        id: Id,
        revision: &str,
    ) -> Result<(String, bool), WriteFailure> {
        match vault {
            Workspace::Daemon { .. } => match self {
                Self::Patch(patch) => {
                    daemon_client::patch_work_item(paths, id, revision.into(), patch)
                }
                Self::Status(status) => {
                    daemon_client::set_work_item_status(paths, id, revision.into(), status)
                }
            },
            Workspace::Local(local) => {
                let commands = LocalMarkdown::new(root, local.timezone()).commands();
                local_result(match self {
                    Self::Patch(patch) => commands.patch_work_item(id, revision, patch, true),
                    Self::Status(status) => {
                        commands.set_work_item_status(id, revision, status, true)
                    }
                })
            }
        }
    }
}

fn local_result(
    result: Result<PersistedDocument, WriteError>,
) -> Result<(String, bool), WriteFailure> {
    match result {
        Ok(document) => Ok((document.revision.digest(), true)),
        Err(WriteError::PublishedButNotSynced { document, .. }) => {
            Ok((document.revision.digest(), false))
        }
        Err(WriteError::StaleRevision { .. }) => Err(WriteFailure::StaleRevision),
        Err(error) => Err(WriteFailure::Rejected(error.to_string())),
    }
}

const MAX_UNDO_DEPTH: usize = 32;
const SCOPE: &str =
    "Session scope · property form edits and reversible native workspace status changes";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct UndoEntry {
    pub(super) id: Id,
    pub(super) title: String,
    pub(super) revision: String,
    pub(super) before_revision: String,
    pub(super) summary: String,
    pub(super) inverse: Mutation,
}

#[derive(Default)]
pub(super) struct UndoStack(Vec<UndoEntry>);

impl UndoStack {
    pub(super) fn push(&mut self, entry: UndoEntry) {
        if self.0.len() == MAX_UNDO_DEPTH {
            self.0.remove(0);
        }
        self.0.push(entry);
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub(super) struct ConfirmDialog {
    pub(super) entry: UndoEntry,
    pub(super) viewport: ReviewViewport,
    pub(super) text: String,
}

impl State {
    pub(super) fn open_undo_confirm(&mut self) {
        let Some(entry) = self.undo_stack.0.last().cloned() else {
            self.message = format!("Nothing to undo · {SCOPE}");
            return;
        };
        let mut text = String::from("Undo ");
        append_review_line(&mut text, &entry.title);
        text.push('\n');
        append_review_line(&mut text, &entry.summary);
        text.push_str(&format!(
            "\nUUID {}\nRevision {}\n\n{SCOPE}\nConcurrent edits can reject this change.",
            entry.id, entry.revision
        ));
        self.overlay = Overlay::UndoConfirm {
            dialog: Box::new(ConfirmDialog {
                entry,
                viewport: ReviewViewport::default(),
                text,
            }),
            previous: Box::new(std::mem::take(&mut self.overlay)),
        };
        self.message.clear();
    }

    pub(super) fn execute_undo(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        entry: UndoEntry,
    ) {
        if self.undo_stack.0.last() != Some(&entry) {
            self.message = "Undo selection changed · reopen Undo".into();
            return;
        }
        let board_follow = match &entry.inverse {
            Mutation::Status(status)
                if self.view.uses_task_workspace()
                    && self.pane_workspace().effective_primary_pane()
                        == super::task_workspace::Pane::Board
                    && self.pane_workspace().board_selected == Some(entry.id) =>
            {
                Some(*status)
            }
            _ => None,
        };
        let result = entry
            .inverse
            .write(root, vault, paths, entry.id, &entry.revision);
        match result {
            Ok((revision, synced)) => {
                self.undo_stack.0.pop();
                if let Some(previous) = self
                    .undo_stack
                    .0
                    .iter_mut()
                    .rev()
                    .find(|op| op.id == entry.id)
                    && previous.revision == entry.before_revision
                {
                    previous.revision = revision;
                }
                if let Some(status) = board_follow {
                    self.pane_workspace_mut().focus_board_card(entry.id, status);
                }
                self.finish_work_item_write(
                    root,
                    vault,
                    Ok(synced),
                    &format!("Undone · {}", entry.summary),
                );
            }
            Err(error) => {
                // A stale or ambiguous write cannot be retried using the old token.
                if matches!(error, WriteFailure::StaleRevision | WriteFailure::Unknown) {
                    self.undo_stack.0.pop();
                }
                self.reload(root, vault);
                self.message = format!("Undo failed · {error}");
            }
        }
    }
}
