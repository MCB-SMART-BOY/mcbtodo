mod graph;
mod projection;
pub mod recurrence;
pub mod scheduling;
pub mod time;
mod work_item;

use std::{fmt, num::NonZeroU32, str::FromStr};

pub use graph::{GraphError, TaskGraph, validate_work_item_dependencies};
pub use projection::{
    CalendarEntry, CalendarItem, CalendarKind, DependencyOperation, InboxSummary, Occurrence,
    OutlineItem, WorkItemEvidence, WorkItemFieldAvailability, WorkItemFieldCapabilities,
    WorkItemFieldCapability, WorkItemFieldWriteSupport, WorkItemOutline, WorkItemSource,
    WorkUnitDependencyPreview, WorkUnitGraphNode,
};
pub use work_item::{
    WorkItemBatchChange, WorkItemDependencyEdit, WorkItemDestination, WorkItemFieldEdit,
    WorkItemHierarchyError, WorkItemLinks, WorkItemLocation, WorkItemPatch, WorkItemPlacement,
    WorkItemPlan, WorkItemPlanningEdit, WorkItemReadiness, resolve_work_item_locations,
};

use serde::{Deserialize, Serialize};
use time::{DateTimeSpan, Deadline, Span};

pub use uuid::Uuid as Id;

/// Namespace used to derive the executable Task created from an Inbox entry.
pub const INBOX_TASK_NAMESPACE: Id = Id::from_u128(0x6d6362746f646f000000000000000001);

#[derive(Debug, Deserialize, Serialize)]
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
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct InboxEntry {
    pub id: Id,
    pub captured_at: chrono::DateTime<chrono::Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Id>,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl InboxEntry {
    /// Stable across retries and Vault restores.
    pub fn task_id(&self) -> Id {
        Id::new_v5(&INBOX_TASK_NAMESPACE, self.id.as_bytes())
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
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

/// A native WorkItem. Roots may belong to a Project, and children inherit the
/// root's Project through the parent chain.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkItem {
    pub id: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<Id>,
    #[serde(default)]
    pub status: WorkItemStatus,
    #[serde(default)]
    pub priority: Priority,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_minutes: Option<NonZeroU32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_time: Option<DateTimeSpan>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_period: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Deadline>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub time_blocks: Vec<TimeBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_revision: Option<WorkflowRevisionHash>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceRef>,
}

impl WorkItem {
    pub fn new(id: Id) -> Self {
        Self {
            id,
            project_id: None,
            parent_id: None,
            status: WorkItemStatus::default(),
            priority: Priority::default(),
            tags: Vec::new(),
            depends_on: Vec::new(),
            estimated_minutes: None,
            planned_time: None,
            active_period: None,
            deadline: None,
            time_blocks: Vec::new(),
            workflow_revision: None,
            evidence: Vec::new(),
        }
    }

    pub fn with_placement(mut self, placement: Option<WorkItemPlacement>) -> Self {
        (self.project_id, self.parent_id) = match placement {
            Some(WorkItemPlacement::Project(id)) => (Some(id), None),
            Some(WorkItemPlacement::Parent(id)) => (None, Some(id)),
            None => (None, None),
        };
        self
    }

    pub fn links(&self) -> WorkItemLinks {
        WorkItemLinks {
            parent_id: self.parent_id,
            project_id: self.project_id,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemStatus {
    #[default]
    Todo,
    InProgress,
    WaitingReview,
    Completed,
    Cancelled,
    Archived,
}

impl WorkItemStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Todo => "todo",
            Self::InProgress => "in_progress",
            Self::WaitingReview => "waiting_review",
            Self::Completed => "completed",
            Self::Cancelled => "cancelled",
            Self::Archived => "archived",
        }
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Todo | Self::InProgress | Self::WaitingReview)
    }

    /// Completed and cancelled items reopen to Todo. Archived items are read-only.
    pub fn can_transition_to(self, next: Self) -> bool {
        self == next
            || (self.is_active() && next != Self::Archived)
            || (matches!(self, Self::Completed | Self::Cancelled) && next == Self::Todo)
    }
}

/// One locally recorded transition across the Completed boundary. Position in
/// the document's sequence establishes order, even if the wall clock changes.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WorkItemCompletion {
    pub kind: WorkItemCompletionKind,
    pub recorded_at: chrono::DateTime<chrono::Utc>,
}

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemCompletionKind {
    Completed,
    Reopened,
}

impl WorkItemCompletionKind {
    pub fn for_transition(from: WorkItemStatus, to: WorkItemStatus) -> Option<Self> {
        use WorkItemStatus::{Completed, Todo};
        match (from, to) {
            (from, Completed) if from.is_active() => Some(Self::Completed),
            (Completed, Todo) => Some(Self::Reopened),
            _ => None,
        }
    }
}

/// Identifies one persisted occurrence generated from a recurring Task template.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskOccurrence {
    pub template_id: Id,
    pub date: chrono::NaiveDate,
}

impl TaskOccurrence {
    /// Stable across retries, machines, and Vault restores.
    pub fn id(self) -> Id {
        Id::new_v5(&self.template_id, self.date.to_string().as_bytes())
    }
}

#[derive(Debug, Default, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    #[default]
    Todo,
    InProgress,
    WaitingReview,
    Completed,
    Cancelled,
    Archived,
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

impl From<TaskStatus> for WorkItemStatus {
    fn from(status: TaskStatus) -> Self {
        match status {
            TaskStatus::Todo => Self::Todo,
            TaskStatus::InProgress => Self::InProgress,
            TaskStatus::WaitingReview => Self::WaitingReview,
            TaskStatus::Completed => Self::Completed,
            TaskStatus::Cancelled => Self::Cancelled,
            TaskStatus::Archived => Self::Archived,
        }
    }
}

impl From<WorkUnitStatus> for WorkItemStatus {
    fn from(status: WorkUnitStatus) -> Self {
        match status {
            WorkUnitStatus::Todo => Self::Todo,
            WorkUnitStatus::InProgress => Self::InProgress,
            WorkUnitStatus::WaitingReview => Self::WaitingReview,
            WorkUnitStatus::Completed => Self::Completed,
            WorkUnitStatus::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    #[default]
    Busy,
    Free,
}

#[derive(Debug, Deserialize, Serialize)]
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
