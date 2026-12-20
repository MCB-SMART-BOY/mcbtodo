//! Explicitly selected local Markdown operations. The default client and the
//! desktop do not enable this feature. No operation retries an IPC write.
//!
//! A local binding never gives out the application's unrestricted reader or
//! writer. The exposed operations retain typed revisions and publication errors.
//! ```compile_fail
//! use mcbtodo_client::markdown_local::LocalMarkdown;
//! fn writer(local: LocalMarkdown<'_>) { let _ = local.commands(); }
//! ```
//! ```compile_fail
//! use mcbtodo_client::markdown_local::LocalMarkdown;
//! fn reader(local: LocalMarkdown<'_>) { let _ = local.queries(); }
//! ```
mod exchange;
mod migration;
pub mod workflow;

use anyhow::Result;
use chrono::{DateTime, FixedOffset};
use chrono_tz::Tz;
use mcbtodo_application::{
    DeadlineEditContext, FocusReportContext, TaskSummary, VaultCommands, VaultQueries,
};
use mcbtodo_domain::{
    Availability, Id, InboxEntry, Project, Task, WorkItem, WorkItemDependencyEdit,
    WorkItemEvidence, WorkItemPatch, WorkItemPlacement, WorkItemPlanningEdit, WorkItemStatus,
    WorkUnit,
    recurrence::ReminderSchedule,
    scheduling::AvailabilityQuery,
    time::{DateSpan, Deadline},
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_vault::{CommitReceipt, PlanEdit, PlanResult, VaultSession, VaultStore};
use std::path::Path;

pub use exchange::{CompletionEntry, MAX_PACKAGE_BYTES};
pub use mcbtodo_application::{
    CalendarEventDraft, MAX_BODY_BYTES, MAX_TITLE_CHARS, ProjectPlan, ProjectSummary,
    WorkUnitSummary, deadline_edit_context, document_revision_in_snapshot,
    preview_work_unit_dependency_change, project_calendar, project_inbox, project_outline,
    project_revision_in_snapshot, project_work_unit_graph, work_item_evidence_in_snapshot,
};
pub use mcbtodo_domain::{CalendarItem, InboxSummary, OutlineItem};
pub use mcbtodo_vault::{PersistedDocument, Revision, Vault, VaultWatcher, WriteError};

pub mod graph_diff {
    pub use mcbtodo_application::graph_diff::{Draft, GraphDiff};
}

pub mod scheduling {
    pub use mcbtodo_application::scheduling::{
        ScheduleDraft, ScheduleReview, SchedulingAvailability, TimeBlockView, WorkScheduleRecord,
        WorkScheduleView,
    };
}

pub mod work_item_batch {
    pub use mcbtodo_application::work_item_batch::{
        BatchCommit, BatchDisposition, BatchReview, Confirmation, MAX_CHANGE_BYTES, MAX_TARGETS,
        MarkedTarget, Preview, Selection,
    };
}

pub mod work_query {
    pub use mcbtodo_application::work_query::{
        GroupKey, InvalidDateRange, MAX_QUERY_BYTES, MAX_RESULT_BYTES, Preset, QueryContext,
        QueryPage, QueryResult, QueryRow, ResultTooLarge, ValidatedQuery, parse, query_work_items,
    };
}

/// A local operation keeps the explicitly selected root and civil time zone.
/// This binding is never obtained from a session ticket or a failed write.
#[derive(Clone, Copy)]
pub struct LocalMarkdown<'a> {
    root: &'a Path,
    zone: Tz,
}

// Deliberately enumerate the application operations used as-is. Adding an
// operation to VaultCommands/VaultQueries must not extend the public SDK.
macro_rules! local_operations {
    ($service:ident { $(fn $name:ident($($arg:ident: $ty:ty),*) -> $result:ty;)* }) => {
        $(pub fn $name(self, $($arg: $ty),*) -> $result {
            $service::new(self.root, self.zone).$name($($arg),*)
        })*
    };
}

impl<'a> LocalMarkdown<'a> {
    pub fn new(root: &'a Path, zone: Tz) -> Self {
        Self { root, zone }
    }
    pub fn snapshot(self) -> Result<Vault> {
        Vault::load(self.root, self.zone)
    }

    local_operations!(VaultQueries {
        fn validate() -> Result<()>;
        fn outline() -> Result<Vec<OutlineItem>>;
        fn list_projects() -> Result<Vec<ProjectSummary>>;
        fn list_tasks(project: Option<Id>) -> Result<Vec<TaskSummary>>;
        fn list_work_units(project: Option<Id>, task: Option<Id>) -> Result<Vec<WorkUnitSummary>>;
        fn list_inbox() -> Result<Vec<InboxSummary>>;
        fn list_work_items() -> Result<Vec<OutlineItem>>;
        fn get_work_item(id: Id) -> Result<Option<OutlineItem>>;
        fn work_item_evidence(id: Id) -> Result<Option<WorkItemEvidence>>;
        fn work_item_placement_revision(placement: WorkItemPlacement) -> Result<String>;
        fn query_work_items(query: &work_query::ValidatedQuery, context: work_query::QueryContext) -> Result<work_query::QueryPage>;
        fn work_unit_graph_mermaid() -> Result<String>;
        fn preview_work_unit_graph_diff(draft: &graph_diff::Draft) -> Result<graph_diff::GraphDiff>;
        fn contains_work_unit(id: Id) -> Result<bool>;
        fn focus_report_context(project: Option<Id>) -> Result<FocusReportContext>;
        fn deadline_edit_context(id: Id) -> Result<Option<DeadlineEditContext>>;
        fn calendar(window: DateSpan) -> Result<Vec<CalendarItem>>;
        fn work_schedule() -> Result<Option<scheduling::WorkScheduleView>>;
        fn scheduling_availability(query: &AvailabilityQuery) -> Result<scheduling::SchedulingAvailability>;
        fn time_blocks(target: Option<Id>, window: Option<&AvailabilityQuery>) -> Result<Vec<scheduling::TimeBlockView>>;
    });

    local_operations!(VaultCommands {
        fn create_project(project: Project, slug: Option<String>, title: String, body: String) -> Result<PersistedDocument, WriteError>;
        fn create_planned_project(id: Id, plan: ProjectPlan, title: String) -> Result<PersistedDocument, WriteError>;
        fn create_work_unit(unit: WorkUnit, title: String, body: String, revision: Revision) -> Result<PersistedDocument, WriteError>;
        fn set_work_unit_dependencies(id: Id, dependencies: Vec<Id>, revision: Revision) -> Result<PersistedDocument, WriteError>;
        fn capture_task(task: Task, title: String, body: String, revision: Revision) -> Result<PersistedDocument, WriteError>;
        fn materialize_task_occurrences(template: Id, window: DateSpan, revision: Revision) -> Result<Vec<Id>, WriteError>;
        fn capture_inbox_entry(entry: InboxEntry, title: String, body: String) -> Result<PersistedDocument, WriteError>;
        fn triage_inbox_entry(id: Id, project: Id, revision: Revision) -> Result<PersistedDocument, WriteError>;
        fn create_work_item(item: WorkItem, title: String, body: String) -> Result<PersistedDocument, WriteError>;
        fn review_work_item_batch(selection: work_item_batch::Selection) -> Result<work_item_batch::Preview>;
        fn commit_work_item_batch(confirmation: work_item_batch::Confirmation, nonblocking: bool) -> Result<work_item_batch::BatchCommit>;
        fn set_current_deadline(id: Id, deadline: Option<Deadline>) -> Result<PersistedDocument, WriteError>;
        fn set_deadline(id: Id, deadline: Option<Deadline>, revision: Revision) -> Result<PersistedDocument, WriteError>;
        fn create_all_day_event(id: Id, span: DateSpan, title: String) -> Result<PersistedDocument, WriteError>;
        fn create_events_atomic(drafts: Vec<CalendarEventDraft>) -> Result<usize, WriteError>;
        fn create_time_block(id: Id, start: DateTime<FixedOffset>, end: DateTime<FixedOffset>, availability: Availability, revision: Revision) -> Result<PersistedDocument, WriteError>;
        fn create_reminder(id: Id, target: Option<Id>, schedule: ReminderSchedule, title: String, body: String) -> Result<PersistedDocument, WriteError>;
        fn apply_plan(edits: Vec<PlanEdit>) -> Result<PlanResult, WriteError>;
        fn set_work_schedule(record: &scheduling::WorkScheduleRecord, revision: Option<&str>) -> Result<PersistedDocument, WriteError>;
        fn review_schedule(draft: scheduling::ScheduleDraft) -> Result<scheduling::ScheduleReview, WriteError>;
    });

    pub fn create_work_item_at(
        self,
        item: WorkItem,
        title: String,
        body: String,
        revision: &str,
    ) -> Result<PersistedDocument, WriteError> {
        VaultCommands::new(self.root, self.zone)
            .create_work_item_at(item, title, body, revision, false)
    }

    pub fn commit_approved_schedule(
        self,
        review: scheduling::ScheduleReview,
    ) -> Result<Vec<PersistedDocument>, WriteError> {
        VaultCommands::new(self.root, self.zone).commit_approved_schedule(review, false)
    }

    pub fn recover_plan_receipt(self, paths: &WorkspacePaths) -> Result<Option<CommitReceipt>> {
        VaultStore::new(self.root, self.zone)
            .with_session(VaultSession::default().with_history(paths.state_dir()))
            .recover_plan_receipt()
    }

    pub fn set_work_item_status(
        self,
        id: Id,
        revision: &str,
        status: WorkItemStatus,
        nonblocking: bool,
    ) -> Result<(String, bool), WriteError> {
        publication(
            VaultCommands::new(self.root, self.zone).set_work_item_status(
                id,
                revision,
                status,
                nonblocking,
            ),
        )
    }
    pub fn patch_work_item(
        self,
        id: Id,
        revision: &str,
        patch: WorkItemPatch,
        nonblocking: bool,
    ) -> Result<(String, bool), WriteError> {
        publication(VaultCommands::new(self.root, self.zone).patch_work_item(
            id,
            revision,
            patch,
            nonblocking,
        ))
    }
    pub fn edit_work_item_planning(
        self,
        id: Id,
        revision: &str,
        edit: WorkItemPlanningEdit,
        nonblocking: bool,
    ) -> Result<(String, bool), WriteError> {
        publication(
            VaultCommands::new(self.root, self.zone).edit_work_item_planning(
                id,
                revision,
                edit,
                nonblocking,
            ),
        )
    }
    pub fn edit_work_item_dependency(
        self,
        id: Id,
        revision: &str,
        edit: WorkItemDependencyEdit,
        nonblocking: bool,
    ) -> Result<(String, bool), WriteError> {
        publication(
            VaultCommands::new(self.root, self.zone).edit_work_item_dependency(
                id,
                revision,
                edit,
                nonblocking,
            ),
        )
    }
}

// Use the same (revision, directory synced) receipt as the daemon. A published
// document must not be retried just because its directory sync failed.
fn publication(
    result: Result<PersistedDocument, WriteError>,
) -> Result<(String, bool), WriteError> {
    match result {
        Ok(document) => Ok((document.revision.digest(), true)),
        Err(WriteError::PublishedButNotSynced { document, .. }) => {
            Ok((document.revision.digest(), false))
        }
        Err(error) => Err(error),
    }
}
