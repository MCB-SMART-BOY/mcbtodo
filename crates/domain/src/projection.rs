use chrono::NaiveDate;
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::{
    Availability, EvidenceRef, Id, TimeBlock, WorkItemStatus, WorkflowRevisionHash,
    time::{DateSpan, DateTimeSpan, Deadline, Span},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarKind {
    ActivePeriod,
    Event,
    TaskOccurrence,
    TimeBlock,
    Deadline,
}

impl CalendarKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::ActivePeriod => "active",
            Self::Event => "event",
            Self::TaskOccurrence => "task",
            Self::TimeBlock => "block",
            Self::Deadline => "due",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Occurrence {
    Span(Span),
    Deadline(Deadline),
}

impl Occurrence {
    pub fn on_day(self, day: NaiveDate, zone: Tz) -> bool {
        match self {
            Self::Span(span) => span.overlaps_day(day, zone),
            Self::Deadline(deadline) => deadline.on_day(day, zone),
        }
    }

    /// Shared by direct projection and narrower reads of an expanded window.
    pub fn in_range(self, dates: DateSpan, zone: Tz) -> bool {
        match self {
            Self::Span(Span::DateSpan(span)) => span.overlaps(dates),
            Self::Span(Span::DateTimeSpan(span)) => span.overlaps_dates(dates, zone),
            Self::Deadline(deadline) => deadline
                .local_date(zone)
                .is_some_and(|day| dates.contains(day)),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CalendarEntry<'a> {
    pub id: Id,
    pub title: &'a str,
    pub kind: CalendarKind,
    pub busy: bool,
    pub occurrence: Occurrence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrence_key: Option<crate::scheduling::OccurrenceKey>,
}

/// An owned calendar occurrence that can cross the client boundary.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarItem {
    pub id: Id,
    pub title: String,
    pub kind: CalendarKind,
    pub busy: bool,
    pub occurrence: Occurrence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence_key: Option<crate::scheduling::OccurrenceKey>,
}

impl CalendarItem {
    pub fn on_day(&self, day: NaiveDate, timezone: Tz) -> bool {
        self.occurrence.on_day(day, timezone)
    }
}

impl From<CalendarEntry<'_>> for CalendarItem {
    fn from(entry: CalendarEntry<'_>) -> Self {
        Self {
            id: entry.id,
            title: entry.title.to_owned(),
            kind: entry.kind,
            busy: entry.busy,
            occurrence: entry.occurrence,
            occurrence_key: entry.occurrence_key,
        }
    }
}

impl<'a> CalendarEntry<'a> {
    pub fn task_occurrence(id: Id, title: &'a str, date: NaiveDate) -> Self {
        let span = DateSpan::new(date, date).expect("a date is a valid inclusive span");
        Self::span(
            id,
            title,
            CalendarKind::TaskOccurrence,
            Availability::Free,
            Span::DateSpan(span),
        )
    }

    pub fn active(id: Id, title: &'a str, span: Span) -> Self {
        Self::span(
            id,
            title,
            CalendarKind::ActivePeriod,
            Availability::Free,
            span,
        )
    }

    pub fn event(id: Id, title: &'a str, span: Span, availability: Availability) -> Self {
        Self::span(id, title, CalendarKind::Event, availability, span)
    }

    pub fn time_block(
        id: Id,
        title: &'a str,
        span: crate::time::DateTimeSpan,
        availability: Availability,
    ) -> Self {
        Self::span(
            id,
            title,
            CalendarKind::TimeBlock,
            availability,
            Span::DateTimeSpan(span),
        )
    }

    pub fn deadline(id: Id, title: &'a str, deadline: Deadline) -> Self {
        Self {
            id,
            title,
            kind: CalendarKind::Deadline,
            busy: false,
            occurrence: Occurrence::Deadline(deadline),
            occurrence_key: None,
        }
    }

    fn span(
        id: Id,
        title: &'a str,
        kind: CalendarKind,
        availability: Availability,
        span: Span,
    ) -> Self {
        Self {
            id,
            title,
            kind,
            busy: availability == Availability::Busy,
            occurrence: Occurrence::Span(span),
            occurrence_key: None,
        }
    }

    pub fn on_day(&self, day: NaiveDate, zone: Tz) -> bool {
        self.occurrence.on_day(day, zone)
    }

    pub fn in_range(&self, dates: DateSpan, zone: Tz) -> bool {
        self.occurrence.in_range(dates, zone)
    }
}

/// A row in the Outline, shared with WorkItem queries.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct OutlineItem {
    pub id: Id,
    pub depth: usize,
    pub title: String,
    /// Displayable path used for search. The UUID remains the document identity.
    pub source_path: String,
    pub project_id: Option<Id>,
    pub task_id: Option<Id>,
    pub blocked: bool,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_item: Option<WorkItemOutline>,
}

impl OutlineItem {
    /// Only a Project is its own Project context.
    pub fn is_project(&self) -> bool {
        self.depth == 0 && self.project_id == Some(self.id)
    }

    pub fn is_legacy_task(&self) -> bool {
        self.work_item.as_ref().map_or(self.depth == 1, |item| {
            item.source == WorkItemSource::LegacyTask
        })
    }

    pub fn is_legacy_work_unit(&self) -> bool {
        self.work_item.as_ref().map_or(self.depth == 2, |item| {
            item.source == WorkItemSource::LegacyWorkUnit
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkItemOutline {
    pub source: WorkItemSource,
    pub parent_id: Option<Id>,
    pub status: WorkItemStatus,
    /// Absent only when reading older daemon replies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readiness: Option<crate::WorkItemReadiness>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_time: Option<DateTimeSpan>,
    /// A date or date-time window, without a reservation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_period: Option<Span>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<Deadline>,
    /// Explicit blocks, independent of `planned_time`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub time_blocks: Vec<TimeBlock>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_revision: Option<WorkflowRevisionHash>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceRef>,
    /// Per-field read compatibility. This is deliberately separate from the
    /// projected values so an omitted value can mean either a supported
    /// default or that the source schema has no such field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field_capabilities: Option<WorkItemFieldCapabilities>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkItemFieldCapabilities {
    pub estimated_minutes: WorkItemFieldCapability,
    pub planned_time: WorkItemFieldCapability,
    pub active_period: WorkItemFieldCapability,
    pub deadline: WorkItemFieldCapability,
    pub time_blocks: WorkItemFieldCapability,
    pub depends_on: WorkItemFieldCapability,
    pub workflow_revision: WorkItemFieldCapability,
    pub evidence: WorkItemFieldCapability,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemFieldAvailability {
    Present,
    Default,
    NoCorrespondingField,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemFieldWriteSupport {
    Supported,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkItemFieldCapability {
    pub availability: WorkItemFieldAvailability,
    /// Support via native WorkItem field-edit commands, subject to revision
    /// and lifecycle checks. Legacy commands and Markdown edits are separate.
    pub native_command_write: WorkItemFieldWriteSupport,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkItemSource {
    LegacyTask,
    LegacyWorkUnit,
    Native,
}

/// Recorded references and binding from one Markdown revision. Reading these
/// links does not verify runtime traces or record a completion.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkItemEvidence {
    pub id: Id,
    pub source: WorkItemSource,
    pub revision: String,
    pub workflow_revision: Option<WorkflowRevisionHash>,
    pub evidence: Vec<EvidenceRef>,
}

/// A captured Markdown Inbox entry and its current assignment.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct InboxSummary {
    pub id: Id,
    pub title: String,
    pub captured_at: chrono::DateTime<chrono::Utc>,
    pub project_id: Option<Id>,
    pub tags: Vec<String>,
    pub revision: String,
}

/// A node in the ordered WorkUnit dependency graph. Edges use WorkUnit identities.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkUnitGraphNode {
    pub status: crate::WorkUnitStatus,
    pub id: Id,
    pub title: String,
    pub blocked: bool,
    pub prerequisites: Vec<Id>,
    pub dependents: Vec<Id>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DependencyOperation {
    Add,
    Remove,
}

/// A dependency edit and its display context from the same Vault snapshot.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct WorkUnitDependencyPreview {
    pub target: Id,
    pub prerequisites: Vec<Id>,
    pub added: Vec<Id>,
    pub removed: Vec<Id>,
    pub newly_blocked: Vec<Id>,
    pub unblocked: Vec<Id>,
    /// Digest of the target Markdown revision the edit was based on.
    pub revision: String,
    pub titles: std::collections::BTreeMap<Id, String>,
}
