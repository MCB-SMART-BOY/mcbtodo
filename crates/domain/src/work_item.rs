use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::{
    EvidenceRef, Id, Priority, TimeBlock, WorkItemOccurrence, WorkUnitCompleted, WorkUnitStatus,
    WorkflowRevisionHash,
    recurrence::CalendarRecurrence,
    time::{DateTimeSpan, Deadline, Span},
};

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
    /// The template's rule. Persisted instances have their own independent status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<CalendarRecurrence>,
    /// Stable (template UUID, local calendar date), distinct from the parent edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<WorkItemOccurrence>,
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
            recurrence: None,
            occurrence: None,
            time_blocks: Vec::new(),
            workflow_revision: None,
            evidence: Vec::new(),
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
    pub fn is_active(self) -> bool {
        matches!(self, Self::Todo | Self::InProgress | Self::WaitingReview)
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

/// Read-only v2 interpretation of an existing completion. References denote
/// the event-time hierarchy, even if the WorkItem has subsequently moved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WorkItemCompleted {
    pub event_id: Id,
    pub work_item_id: Id,
    pub parent_id: Option<Id>,
    pub project_id: Option<Id>,
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    pub previous_status: WorkItemStatus,
    pub evidence: Vec<EvidenceRef>,
}

impl From<&WorkUnitCompleted> for WorkItemCompleted {
    fn from(event: &WorkUnitCompleted) -> Self {
        Self {
            event_id: event.event_id,
            work_item_id: event.work_unit_id,
            parent_id: Some(event.parent_task_id),
            project_id: Some(event.project_id),
            occurred_at: event.occurred_at,
            previous_status: event.previous_status.into(),
            evidence: event.evidence.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkItemReadiness {
    Ready,
    Blocked { prerequisite_ids: Vec<Id> },
    NotApplicable,
}

impl WorkItemReadiness {
    pub fn derive(
        status: WorkItemStatus,
        prerequisites: impl IntoIterator<Item = (Id, WorkItemStatus)>,
    ) -> Self {
        if !status.is_active() {
            return Self::NotApplicable;
        }
        let mut prerequisite_ids: Vec<_> = prerequisites
            .into_iter()
            .filter_map(|(id, status)| (status != WorkItemStatus::Completed).then_some(id))
            .collect();
        prerequisite_ids.sort_unstable();
        if prerequisite_ids.is_empty() {
            Self::Ready
        } else {
            Self::Blocked { prerequisite_ids }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Id, WorkItemReadiness as Readiness, WorkItemStatus as Status};

    #[test]
    fn only_completion_satisfies_a_prerequisite_and_only_active_items_wait() {
        let first = Id::from_u128(1);
        let second = Id::from_u128(2);
        let completed = Id::from_u128(3);
        let prerequisites = [
            (second, Status::Archived),
            (first, Status::Cancelled),
            (completed, Status::Completed),
        ];
        for status in [Status::Todo, Status::InProgress, Status::WaitingReview] {
            assert_eq!(
                Readiness::derive(status, prerequisites),
                Readiness::Blocked {
                    prerequisite_ids: vec![first, second]
                },
            );
            assert_eq!(
                Readiness::derive(status, [(completed, Status::Completed)]),
                Readiness::Ready
            );
        }
        for status in [Status::Completed, Status::Cancelled, Status::Archived] {
            assert_eq!(
                Readiness::derive(status, prerequisites),
                Readiness::NotApplicable
            );
        }
    }
}
