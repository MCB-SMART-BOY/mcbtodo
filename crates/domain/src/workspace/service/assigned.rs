//! A host can expose just the assigned work's run channel. The underlying
//! ordinary session still has its original rights outside that channel.
use super::{Cursor, Id};
use crate::workspace::RunStatus;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssignedRunStatus {
    pub item: Id,
    pub scope: Id,
    pub user: Id,
    pub session: Id,
    pub base: Cursor,
    pub ready: bool,
    pub can_start: bool,
    pub can_finish: bool,
    /// The active run of this member, never a previous or unrelated run.
    pub run: Option<Id>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunOperation {
    Start,
    Finish,
    Stop,
}

impl RunOperation {
    pub fn accepts(self, status: RunStatus) -> bool {
        matches!(
            (self, status),
            (Self::Start, RunStatus::Running)
                | (Self::Finish, RunStatus::PendingReview | RunStatus::Failed)
                | (Self::Stop, RunStatus::Stopped)
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AssignedRun {
    Start,
    Finish { success: bool, result: String },
    Stop { reason: String },
}

impl AssignedRun {
    pub fn operation(&self) -> RunOperation {
        match self {
            Self::Start => RunOperation::Start,
            Self::Finish { .. } => RunOperation::Finish,
            Self::Stop { .. } => RunOperation::Stop,
        }
    }

    pub fn status(&self) -> RunStatus {
        match self {
            Self::Start => RunStatus::Running,
            Self::Finish { success: true, .. } => RunStatus::PendingReview,
            Self::Finish { success: false, .. } => RunStatus::Failed,
            Self::Stop { .. } => RunStatus::Stopped,
        }
    }
}

/// The outcome at the original commit. Later human decisions do not change it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunReceipt {
    pub item: Id,
    pub run: Id,
    pub operation: RunOperation,
    pub request_id: Id,
    pub commit: Id,
    pub cursor: Cursor,
    pub status: RunStatus,
}
