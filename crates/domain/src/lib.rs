mod daily;
pub mod edit;
pub use edit::{Edit, EditReceipt, Restore, UndoChange};
mod graph;
pub mod planning;
mod projection;
pub mod recurrence;
pub mod scheduling;
pub mod time;
mod work_item;
pub mod workspace;

use std::{fmt, str::FromStr};

pub use daily::{DailyBatchKind, DailyPage, DailyQuery, DailyResult, ReviewItem, WorkSummary};
pub use graph::{DependencyPlan, GraphError, TaskGraph, validate_work_item_dependencies};
pub use projection::{
    CalendarEntry, CalendarItem, CalendarKind, DependencyOperation, InboxSummary, Occurrence,
    OutlineItem, WorkItemEvidence, WorkItemFieldAvailability, WorkItemFieldCapabilities,
    WorkItemFieldCapability, WorkItemFieldWriteSupport, WorkItemOutline, WorkItemSource,
    WorkUnitDependencyPreview, WorkUnitGraphNode,
};
pub use work_item::{
    WorkItem, WorkItemCompleted, WorkItemCompletion, WorkItemCompletionKind, WorkItemStatus,
    WorkItemStatus as TaskStatus,
};
pub use work_item::{
    WorkItemBatchChange, WorkItemDependencyEdit, WorkItemDestination, WorkItemFieldEdit,
    WorkItemHierarchyError, WorkItemLinks, WorkItemLocation, WorkItemPatch, WorkItemPlacement,
    WorkItemPlan, WorkItemPlanningEdit, WorkItemReadiness, resolve_work_item_locations,
};

use serde::{Deserialize, Serialize};
use time::{DateTimeSpan, Deadline, Span};

pub use uuid::Uuid as Id;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unlocked {
    pub id: Id,
    pub title: String,
}

/// Secondary status after publication. No warning authorizes resubmission.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionWarning {
    Pending,
    RefreshFailed,
    InvalidGraph,
    StoreUnavailable,
}

/// Feedback for this submission only. A retry never replays an old unlock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoneReceipt {
    pub id: Id,
    pub title: String,
    pub revision: String,
    pub completed: bool,
    pub event_id: Option<Id>,
    pub unlocked: Vec<Unlocked>,
    pub projection_warning: Option<crate::ProjectionWarning>,
}

/// Upper bound on nonblank input lines, before resolving duplicate targets.
pub const MAX_DONE_TARGETS: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoneItem {
    pub id: Id,
    pub title: String,
    pub revision: String,
    /// Absent when this unit was already complete before the submission.
    pub event_id: Option<Id>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoneBatchReceipt {
    /// One entry per resolved UUID, in order of first appearance in the input.
    pub items: Vec<DoneItem>,
    /// Direct successors that became actionable and remain so after the batch.
    pub unlocked: Vec<Unlocked>,
    pub projection_warning: Option<crate::ProjectionWarning>,
}

/// Namespace used to derive the executable Task created from an Inbox entry.
pub const INBOX_TASK_NAMESPACE: Id = Id::from_u128(0x6d6362746f646f000000000000000001);

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Project {
    pub id: Id,
    #[serde(default)]
    pub status: ProjectStatus,
    pub active_period: Option<Span>,
    pub deadline: Option<Deadline>,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// A captured item that has not yet been turned into project work.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InboxEntry {
    pub id: Id,
    pub captured_at: chrono::DateTime<chrono::Utc>,
    /// Set only by filing directly as executable work. Distinguishes it
    /// from a Task at the same deterministic destination.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filed_work_id: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Id>,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl InboxEntry {
    /// Stable across retries and Vault restores.
    pub fn task_id(&self) -> Id {
        self.work_item_id()
    }

    /// Preserve the retry identity across Task → WorkItem migration.
    pub fn work_item_id(&self) -> Id {
        Id::new_v5(&INBOX_TASK_NAMESPACE, self.id.as_bytes())
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProjectStatus {
    Planned,
    #[default]
    Active,
    Completed,
    Cancelled,
    Archived,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct Task {
    pub id: Id,
    pub project_id: Id,
    #[serde(default)]
    pub status: TaskStatus,
    #[serde(default)]
    pub priority: Priority,
    pub active_period: Option<Span>,
    pub deadline: Option<Deadline>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<recurrence::CalendarRecurrence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<TaskOccurrence>,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl Task {
    pub fn new(id: Id, project_id: Id) -> Self {
        Self {
            id,
            project_id,
            status: TaskStatus::default(),
            priority: Priority::default(),
            active_period: None,
            deadline: None,
            recurrence: None,
            occurrence: None,
            tags: Vec::new(),
        }
    }
}

/// Identifies one persisted occurrence generated from a recurring template.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkItemOccurrence {
    pub template_id: Id,
    pub date: chrono::NaiveDate,
}

pub type TaskOccurrence = WorkItemOccurrence;

impl WorkItemOccurrence {
    /// Stable across retries, machines, and Vault restores.
    pub fn id(self) -> Id {
        Id::new_v5(&self.template_id, self.date.to_string().as_bytes())
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
    Urgent,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkUnit {
    pub id: Id,
    pub project_id: Id,
    pub parent_task_id: Id,
    #[serde(default)]
    pub status: WorkUnitStatus,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub depends_on: Vec<Id>,
    pub estimated_minutes: Option<u32>,
    pub deadline: Option<Deadline>,
    #[serde(default)]
    pub time_blocks: Vec<TimeBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_revision: Option<WorkflowRevisionHash>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceRef>,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// The content hash of a published workflow revision.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String")]
pub struct WorkflowRevisionHash(String);

#[derive(Debug, thiserror::Error)]
#[error("expected a workflow revision hash of 64 lowercase hexadecimal digits")]
pub struct InvalidWorkflowRevisionHash;

impl TryFrom<String> for WorkflowRevisionHash {
    type Error = InvalidWorkflowRevisionHash;

    fn try_from(hash: String) -> Result<Self, Self::Error> {
        if hash.len() == 64
            && hash
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        {
            Ok(Self(hash))
        } else {
            Err(InvalidWorkflowRevisionHash)
        }
    }
}

impl FromStr for WorkflowRevisionHash {
    type Err = InvalidWorkflowRevisionHash;

    fn from_str(hash: &str) -> Result<Self, Self::Err> {
        hash.to_owned().try_into()
    }
}

impl WorkflowRevisionHash {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WorkflowRevisionHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A persisted workflow step and any artifact recorded with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRef {
    pub run_id: Id,
    pub step_index: u32,
}

/// A recorded transition of a WorkUnit to completed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct WorkUnitCompleted {
    pub event_id: Id,
    pub work_unit_id: Id,
    pub project_id: Id,
    pub parent_task_id: Id,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    pub previous_status: WorkUnitStatus,
    /// The references present when the transition was recorded.
    pub evidence: Vec<EvidenceRef>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkUnitStatus {
    #[default]
    Todo,
    InProgress,
    WaitingReview,
    Completed,
    Cancelled,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    #[default]
    Busy,
    Free,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CalendarEvent {
    pub id: Id,
    pub when: Span,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<recurrence::CalendarRecurrence>,
    #[serde(default)]
    pub availability: Availability,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct TimeBlock {
    pub when: DateTimeSpan,
    #[serde(default)]
    pub availability: Availability,
}
