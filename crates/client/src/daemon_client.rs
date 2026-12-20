//! IPC used by the CLI and terminal client. The protocol crate owns framing and peer checks.
pub mod legacy;
pub mod runtime;

use std::{
    collections::BTreeSet,
    io,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, FixedOffset};
use chrono_tz::Tz;
#[cfg(feature = "markdown-local")]
use mcbtodo_application::ProjectPlan;
#[cfg(feature = "markdown-local")]
use mcbtodo_application::work_item_batch::{BatchCommit, Confirmation, Preview, Selection};
#[cfg(feature = "markdown-local")]
use mcbtodo_application::work_query::{MAX_RESULT_BYTES, QueryResult};
use mcbtodo_domain::{
    CalendarItem, DependencyOperation, Id, InboxSummary, OutlineItem, Priority, WorkItem,
    WorkItemCompletion, WorkItemDependencyEdit, WorkItemEvidence, WorkItemPatch, WorkItemPlacement,
    WorkItemPlanningEdit, WorkItemStatus, WorkUnitDependencyPreview, WorkUnitGraphNode,
    time::{DateSpan, DateTimeSpan, Deadline},
};
use mcbtodo_platform::WorkspacePaths;
#[cfg(feature = "markdown-local")]
use mcbtodo_protocol::ProjectDates;
use mcbtodo_protocol::{
    ProtocolError, Request, Response, TimerStatus, request, request_cancellable,
    workflow::{WorkflowRequest, WorkflowResponse},
};
use mcbtodo_workflow::run::RunSummary;

pub use mcbtodo_protocol::{
    Edit, EditReceipt, ErrorCode, VaultWatchStatus, ViewCache, focus::DailyFocusReport,
};

/// Maximum size for a single encoded daemon request, including its envelope.
pub const MAX_REQUEST_BYTES: u32 = mcbtodo_protocol::wire::MAX_FRAME_BYTES;

/// Categories needed by terminal clients to distinguish a failed submission
/// from a lost receipt without inspecting IPC frames or diagnostic text.
pub enum TransportFailure {
    OutcomeUnknown(String),
    PermissionDenied(String),
    TooLarge(String),
    Unavailable(String),
}

pub fn transport_failure(error: &anyhow::Error) -> Option<TransportFailure> {
    use TransportFailure::*;
    Some(match error.downcast_ref::<ProtocolError>()? {
        ProtocolError::OutcomeUnknown(message) => OutcomeUnknown(message.clone()),
        ProtocolError::Io(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            PermissionDenied(e.to_string())
        }
        e @ ProtocolError::FrameSize(_) => TooLarge(e.to_string()),
        e => Unavailable(e.to_string()),
    })
}

use mcbtodo_domain::planning::{DayPlan, PlanRequest, PlanResponse, PlanSummary, Workbench};

fn planning(paths: &WorkspacePaths, action: PlanRequest) -> Result<PlanResponse> {
    match send_command(paths, Request::Planning { action })? {
        Response::Planning(reply) => Ok(reply),
        _ => bail!("Unexpected planning response. Check the plan before retrying."),
    }
}

pub fn plan(paths: &WorkspacePaths, request: PlanRequest) -> Result<DayPlan> {
    let expected = match &request {
        PlanRequest::Show { id }
        | PlanRequest::Revise { id, .. }
        | PlanRequest::Apply { id, .. }
        | PlanRequest::Undo { id, .. } => Some(*id),
        _ => None,
    };
    match planning(paths, request)? {
        PlanResponse::Plan(plan) if expected.is_none_or(|id| plan.id == id) => Ok(*plan),
        _ => bail!("Unexpected plan. Check the plan before retrying."),
    }
}

pub fn plans(paths: &WorkspacePaths) -> Result<Vec<PlanSummary>> {
    match planning(paths, PlanRequest::List)? {
        PlanResponse::Plans(plans) => Ok(plans),
        _ => bail!("Expected plan list"),
    }
}

pub fn workbench(paths: &WorkspacePaths, date: chrono::NaiveDate) -> Result<Workbench> {
    match planning(paths, PlanRequest::Workbench { date })? {
        PlanResponse::Workbench(board) if board.date == date => Ok(*board),
        _ => bail!("Expected workbench for {date}"),
    }
}

#[derive(Debug)]
pub struct RemoteError {
    pub code: ErrorCode,
    pub message: String,
}
impl std::fmt::Display for RemoteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.code, self.message)
    }
}
impl std::error::Error for RemoteError {}
impl RemoteError {
    pub fn outcome_unknown(&self) -> bool {
        matches!(self.code, ErrorCode::OutcomeUnknown | ErrorCode::Internal)
    }
}

/// Validate the response once for every client, including the difference
/// between a read-only preview and an acknowledged mutation.
pub fn edit(paths: &WorkspacePaths, edit: Edit) -> Result<EditReceipt> {
    let preview_undo = matches!(&edit, Edit::PreviewUndo { .. });
    let is_undo = preview_undo || matches!(&edit, Edit::Undo { .. });
    let removed = match &edit {
        Edit::Unschedule { remove, .. } => Some(*remove),
        _ => None,
    };
    let (target, day, block) = match &edit {
        Edit::Rename { target, .. }
        | Edit::Dependency { target, .. }
        | Edit::Unschedule { target, .. }
        | Edit::Undo { target, .. }
        | Edit::PreviewUndo { target, .. }
        | Edit::Reopen { target, .. } => (target.parse::<Id>().ok(), None, None),
        Edit::Due { target, date, .. } => (target.parse::<Id>().ok(), *date, None),
        Edit::Schedule {
            target,
            preview,
            replace,
            revision,
            ..
        } => (
            target.parse::<Id>().ok(),
            None,
            Some((*preview, *replace, revision.clone())),
        ),
        _ => (None, None, None),
    };
    let Response::Edited(receipt) = send_command(paths, Request::Edit { edit })? else {
        bail!("Unexpected edit response. Inspect before retrying.")
    };
    let valid = target.is_none_or(|id| id == receipt.id)
        && day == receipt.date
        && is_undo == receipt.undo.is_some()
        && match block {
            None => {
                receipt.preview == preview_undo
                    && (!preview_undo || !receipt.changed)
                    && receipt.before == removed
                    && receipt.after.is_none()
                    && receipt.conflicts.is_empty()
            }
            Some((preview, old, revision)) => {
                receipt.preview == preview
                    && receipt.before == old
                    && receipt.after.is_some()
                    && (!preview
                        || (!receipt.changed
                            && revision.is_none_or(|r| r.eq_ignore_ascii_case(&receipt.revision))))
            }
        };
    anyhow::ensure!(valid, "Inconsistent edit receipt. Inspect before retrying.");
    Ok(*receipt)
}

pub fn preview_undo(
    paths: &WorkspacePaths,
    id: Id,
    revision: String,
) -> Result<mcbtodo_domain::UndoChange> {
    let result = edit(
        paths,
        Edit::PreviewUndo {
            target: id.to_string(),
            revision: Some(revision.clone()),
        },
    )?;
    anyhow::ensure!(
        result.revision.eq_ignore_ascii_case(&revision),
        "Undo preview has changed"
    );
    result.undo.map(|c| *c).context("Expected undo preview")
}

pub fn complete(
    paths: &WorkspacePaths,
    id: Id,
    revision: String,
) -> Result<mcbtodo_domain::DoneReceipt> {
    legacy::complete(&paths.socket_path(), id.to_string(), Some(revision))
}

mod dependencies;
pub use dependencies::{DependencyDetails, dependency_details, edit_target, resolve_work, review};

#[derive(Debug, PartialEq, Eq)]
pub enum TimerOperation {
    Status,
    Start { work_unit_id: Option<Id> },
    Pause,
    Stop,
}

pub fn timer(paths: &WorkspacePaths, operation: TimerOperation) -> Result<TimerStatus> {
    let request = match operation {
        TimerOperation::Status => Request::Status,
        TimerOperation::Start { work_unit_id } => Request::Start { work_unit_id },
        TimerOperation::Pause => Request::Pause,
        TimerOperation::Stop => Request::Stop,
    };
    match send_command(paths, request)? {
        Response::Status(status) => Ok(status),
        _ => bail!("unexpected response to timer request"),
    }
}

#[cfg(feature = "markdown-local")]
pub fn query_work_items(
    paths: &WorkspacePaths,
    timezone: Tz,
    as_of: chrono::DateTime<chrono::Utc>,
    preset: Option<&str>,
    query_json: Option<&str>,
) -> Result<QueryResult> {
    match send_command(
        paths,
        Request::QueryWorkItems {
            timezone: timezone.name().into(),
            as_of,
            preset: preset.map(str::to_owned),
            query_json: query_json.map(str::to_owned),
        },
    )
    .context("WorkItem query requires a running daemon with query support")?
    {
        Response::WorkItemQuery { page } => {
            if serde_json::to_vec(&page)?.len() > MAX_RESULT_BYTES {
                bail!("daemon WorkItem query response exceeds the size limit");
            }
            let result: QueryResult = serde_json::from_value(page)?;
            if result.timezone != timezone || result.as_of != as_of {
                bail!("daemon WorkItem query response does not match the requested clock");
            }
            Ok(result)
        }
        _ => bail!("unexpected daemon WorkItem query response"),
    }
}

/// Compatibility with pre-migration workflow callers.
#[deprecated(note = "use daemon_client::runtime or the typed workflow helpers instead")]
pub fn workflow(paths: &WorkspacePaths, operation: WorkflowRequest) -> Result<WorkflowResponse> {
    send_workflow(paths, operation)
}

fn send_workflow(paths: &WorkspacePaths, operation: WorkflowRequest) -> Result<WorkflowResponse> {
    match send_command(paths, Request::Workflow(operation))? {
        Response::Workflow(response) => Ok(response),
        _ => bail!("unexpected response to workflow request"),
    }
}

pub struct WorkflowRunPage {
    pub runs: Vec<RunSummary>,
    pub next_before: Option<Id>,
}

pub fn workflow_runs(paths: &WorkspacePaths, before: Option<Id>) -> Result<WorkflowRunPage> {
    let WorkflowResponse::Runs { runs, next_before } =
        send_workflow(paths, WorkflowRequest::List { before })?
    else {
        bail!("unexpected response to workflow list request");
    };
    if before.is_some() && before == next_before {
        bail!("daemon returned the same page cursor");
    }
    Ok(WorkflowRunPage { runs, next_before })
}

pub fn workflow_run(paths: &WorkspacePaths, run_id: Id) -> Result<RunSummary> {
    let response = send_workflow(paths, WorkflowRequest::Inspect { run_id })?;
    checked_workflow_run(run_id, response)
}

pub fn workflow_step(paths: &WorkspacePaths, run_id: Id, index: u32) -> Result<serde_json::Value> {
    let WorkflowResponse::Step { step } =
        send_workflow(paths, WorkflowRequest::Step { run_id, index })?
    else {
        bail!("unexpected response to workflow step request");
    };
    Ok(step)
}

pub fn decide_workflow(
    paths: &WorkspacePaths,
    run_id: Id,
    node: String,
    approved: bool,
    review: Option<String>,
) -> Result<RunSummary, WriteFailure> {
    submit_write(
        paths,
        Request::Workflow(WorkflowRequest::Decide {
            run_id,
            node,
            approved,
            review,
        }),
        |response| match response {
            Response::Workflow(response) => checked_workflow_run(run_id, response).ok(),
            _ => None,
        },
    )
}

fn checked_workflow_run(run_id: Id, response: WorkflowResponse) -> Result<RunSummary> {
    match response {
        WorkflowResponse::Run(run) if run.id == run_id => Ok(run),
        _ => bail!("unexpected workflow response for run {run_id}"),
    }
}

#[cfg(feature = "markdown-local")]
pub fn create_planned_project(
    paths: &WorkspacePaths,
    id: Id,
    title: String,
    plan: ProjectPlan,
) -> Result<bool, WriteFailure> {
    let dates = match plan {
        ProjectPlan::ActivePeriod(span) => ProjectDates::ActivePeriod {
            start: span.start(),
            through: span.through(),
        },
        ProjectPlan::Deadline(due) => ProjectDates::Deadline { due },
    };
    submit_write(
        paths,
        Request::CreatePlannedProject {
            project_id: id,
            title,
            dates,
        },
        |response| match response {
            Response::PlannedProjectCreated { project_id, synced } if project_id == id => {
                Some(synced)
            }
            _ => None,
        },
    )
}

pub fn create_all_day_event(
    paths: &WorkspacePaths,
    id: Id,
    title: String,
    span: DateSpan,
) -> Result<bool, WriteFailure> {
    submit_write(
        paths,
        Request::CreateAllDayEvent {
            event_id: id,
            title,
            start: span.start(),
            through: span.through(),
        },
        |response| match response {
            Response::AllDayEventCreated { event_id, synced } if event_id == id => Some(synced),
            _ => None,
        },
    )
}

pub fn create_reminder(
    paths: &WorkspacePaths,
    id: Id,
    target_id: Option<Id>,
    title: String,
    at: DateTime<FixedOffset>,
) -> Result<bool, WriteFailure> {
    submit_write(
        paths,
        Request::CreateReminder {
            reminder_id: id,
            target_id,
            title,
            at,
        },
        |response| match response {
            Response::ReminderCreated {
                reminder_id,
                synced,
            } if reminder_id == id => Some(synced),
            _ => None,
        },
    )
}

pub fn create_time_block(
    paths: &WorkspacePaths,
    id: Id,
    revision: String,
    when: DateTimeSpan,
) -> Result<bool, WriteFailure> {
    submit_write(
        paths,
        Request::CreateTimeBlock {
            work_unit_id: id,
            work_unit_revision: revision,
            start: when.start(),
            end: when.end(),
        },
        |response| match response {
            Response::TimeBlockCreated {
                work_unit_id,
                synced,
            } if work_unit_id == id => Some(synced),
            _ => None,
        },
    )
}

pub fn capture_task(
    paths: &WorkspacePaths,
    id: Id,
    project_id: Id,
    project_revision: String,
    title: String,
) -> Result<bool, WriteFailure> {
    submit_write(
        paths,
        Request::CaptureTask {
            task_id: id,
            project_id,
            project_revision,
            title,
        },
        |response| match response {
            Response::TaskCaptured { task_id, synced } if task_id == id => Some(synced),
            _ => None,
        },
    )
}

pub fn create_work_item(
    paths: &WorkspacePaths,
    id: Id,
    title: String,
    body: String,
    priority: Priority,
    tags: Vec<String>,
) -> Result<bool, WriteFailure> {
    submit_work_item(
        paths,
        id,
        Request::CreateWorkItem {
            item_id: id,
            title,
            body,
            priority,
            tags,
        },
    )
}

pub fn create_scoped_work_item(
    paths: &WorkspacePaths,
    item: WorkItem,
    title: String,
    body: String,
    placement: WorkItemPlacement,
    expected_revision: String,
) -> Result<bool, WriteFailure> {
    submit_work_item(
        paths,
        item.id,
        Request::CreateScopedWorkItem {
            item_id: item.id,
            title,
            body,
            priority: item.priority,
            tags: item.tags,
            placement,
            expected_revision,
        },
    )
}

pub fn set_work_item_status(
    paths: &WorkspacePaths,
    id: Id,
    revision: String,
    status: WorkItemStatus,
) -> Result<(String, bool), WriteFailure> {
    submit_write(
        paths,
        Request::SetWorkItemStatus {
            item_id: id,
            revision,
            status,
        },
        |response| match response {
            Response::WorkItemStatusSet {
                item_id,
                revision,
                synced,
            } if item_id == id => Some((revision, synced)),
            _ => None,
        },
    )
}

pub fn edit_work_item_planning(
    paths: &WorkspacePaths,
    id: Id,
    revision: String,
    edit: WorkItemPlanningEdit,
) -> Result<(String, bool), WriteFailure> {
    submit_write(
        paths,
        Request::EditWorkItemPlanning {
            item_id: id,
            revision,
            edit,
        },
        |response| match response {
            Response::WorkItemPlanningEdited {
                item_id,
                revision,
                synced,
            } if item_id == id => Some((revision, synced)),
            _ => None,
        },
    )
}

pub fn patch_work_item(
    paths: &WorkspacePaths,
    id: Id,
    revision: String,
    patch: WorkItemPatch,
) -> Result<(String, bool), WriteFailure> {
    submit_write(
        paths,
        Request::PatchWorkItem {
            item_id: id,
            revision,
            patch,
        },
        |response| match response {
            Response::WorkItemPatched {
                item_id,
                revision,
                synced,
            } if item_id == id => Some((revision, synced)),
            _ => None,
        },
    )
}

pub fn edit_work_item_dependency(
    paths: &WorkspacePaths,
    id: Id,
    revision: String,
    edit: WorkItemDependencyEdit,
) -> Result<(String, bool), WriteFailure> {
    submit_write(
        paths,
        Request::EditWorkItemDependency {
            item_id: id,
            revision,
            edit,
        },
        |response| match response {
            Response::WorkItemDependencyEdited {
                item_id,
                revision,
                synced,
            } if item_id == id => Some((revision, synced)),
            _ => None,
        },
    )
}

#[cfg(feature = "markdown-local")]
pub fn preview_work_item_batch(paths: &WorkspacePaths, selection: Selection) -> Result<Preview> {
    let expected: Vec<_> = selection.ids().collect();
    match send_command(
        paths,
        Request::PreviewWorkItemBatch {
            selection: serde_json::to_value(&selection)?,
        },
    )? {
        Response::WorkItemBatchPreview { preview } => {
            let preview: Preview = serde_json::from_value(preview)?;
            anyhow::ensure!(
                preview.selection == selection
                    && preview.review.rows.iter().map(|row| row.id).eq(expected),
                "Batch preview did not match the selection"
            );
            Ok(preview)
        }
        _ => bail!("unexpected daemon WorkItem batch preview"),
    }
}

#[cfg(feature = "markdown-local")]
pub fn commit_work_item_batch(
    paths: &WorkspacePaths,
    approval: Confirmation,
) -> Result<BatchCommit> {
    let expected: Vec<_> = approval.selection.ids().collect();
    let confirmation = serde_json::to_value(approval)?;
    submit_write(
        paths,
        Request::CommitWorkItemBatch { confirmation },
        |response| {
            let Response::WorkItemBatchCommitted { receipt } = response else {
                return None;
            };
            let receipt: BatchCommit = serde_json::from_value(receipt).ok()?;
            let matched = match &receipt {
                BatchCommit::Rejected { review, .. } => review
                    .rows
                    .iter()
                    .map(|row| row.id)
                    .eq(expected.iter().copied()),
                BatchCommit::Finished { outcomes } => outcomes
                    .iter()
                    .map(|(id, _)| *id)
                    .eq(expected.iter().copied()),
            };
            matched.then_some(receipt)
        },
    )
    .with_context(|| {
        format!(
            "Confirming WorkItems {}",
            expected
                .iter()
                .map(Id::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

pub fn work_item_evidence(paths: &WorkspacePaths, id: Id) -> Result<WorkItemEvidence> {
    match send_command(paths, Request::WorkItemEvidence { item_id: id })? {
        Response::WorkItemEvidence(item) if item.id == id => Ok(item),
        _ => bail!("unexpected response to WorkItem Evidence request"),
    }
}

pub fn work_item_history(paths: &WorkspacePaths, id: Id) -> Result<Vec<WorkItemCompletion>> {
    match send_command(paths, Request::WorkItemHistory { item_id: id })? {
        Response::WorkItemHistory {
            item_id,
            items,
            more: false,
        } if item_id == id => Ok(items),
        _ => bail!("unexpected response to WorkItem History request"),
    }
}

fn submit_work_item(
    paths: &WorkspacePaths,
    id: Id,
    request: Request,
) -> Result<bool, WriteFailure> {
    submit_write(paths, request, |response| match response {
        Response::WorkItemCreated { item_id, synced } if item_id == id => Some(synced),
        _ => None,
    })
}

pub fn vault_watch_status(paths: &WorkspacePaths) -> Result<VaultWatchStatus> {
    match send_command(paths, Request::VaultWatch)? {
        Response::VaultWatch(status) => Ok(status),
        _ => bail!("unexpected response to Vault watch request"),
    }
}

/// A background read can be discarded before touching the displayed cache.
pub struct ViewUpdate(Request, Response);

impl ViewUpdate {
    pub fn apply(self, cache: &mut ViewCache) -> Result<()> {
        Ok(cache.apply(&self.0, self.1)?)
    }
}

/// A snapshot of one cache's base, timezone and window. Only the SDK can
/// construct a request accepted by the asynchronous view transport.
#[derive(Clone)]
pub struct ViewRequest(Request);

pub fn view_request(cache: &ViewCache, timezone: &str, window: DateSpan) -> ViewRequest {
    ViewRequest(cache.request(timezone, window))
}

#[deprecated(note = "use view_request and fetch_view_update")]
pub fn fetch_views(paths: &WorkspacePaths, request: Request) -> Result<ViewUpdate> {
    legacy_views(paths, request, &AtomicBool::new(false))
}
#[deprecated(note = "use view_request and fetch_view_update_cancellable")]
pub fn fetch_views_cancellable(
    paths: &WorkspacePaths,
    request: Request,
    cancelled: &AtomicBool,
) -> Result<ViewUpdate> {
    legacy_views(paths, request, cancelled)
}
fn legacy_views(
    paths: &WorkspacePaths,
    request: Request,
    cancelled: &AtomicBool,
) -> Result<ViewUpdate> {
    if !matches!(request, Request::Views { .. }) {
        bail!("expected a views request");
    }
    fetch_view_update_cancellable(paths, ViewRequest(request), cancelled)
}

pub fn fetch_view_update(paths: &WorkspacePaths, request: ViewRequest) -> Result<ViewUpdate> {
    fetch_view_update_cancellable(paths, request, &AtomicBool::new(false))
}

/// Cancel a superseded calendar window without installing a partial view.
pub fn fetch_view_update_cancellable(
    paths: &WorkspacePaths,
    ViewRequest(request): ViewRequest,
    cancelled: &AtomicBool,
) -> Result<ViewUpdate> {
    let response = exchange_cancellable(paths, request.clone(), cancelled)?;
    Ok(ViewUpdate(request, response))
}

/// Publish all three projections together once the complete reply has been validated.
pub fn views(
    paths: &WorkspacePaths,
    window: DateSpan,
    timezone: Tz,
    cache: &mut ViewCache,
) -> Result<()> {
    let request = view_request(cache, timezone.name(), window);
    fetch_view_update(paths, request)?.apply(cache)
}

pub fn calendar(
    paths: &WorkspacePaths,
    window: DateSpan,
    timezone: Tz,
) -> Result<Vec<CalendarItem>> {
    let cancelled = AtomicBool::new(false);
    calendar_cancellable(paths, window, timezone, &cancelled)
}

pub fn calendar_cancellable(
    paths: &WorkspacePaths,
    window: DateSpan,
    timezone: Tz,
    cancelled: &AtomicBool,
) -> Result<Vec<CalendarItem>> {
    match exchange_cancellable(
        paths,
        Request::CalendarStream {
            start: window.start(),
            through: window.through(),
            timezone: timezone.name().into(),
        },
        cancelled,
    )? {
        Response::Calendar { items } => Ok(items),
        _ => bail!("unexpected response to calendar request"),
    }
}

/// Read the complete outline projection for a display timezone.
pub fn outline(paths: &WorkspacePaths, timezone: Tz) -> Result<Vec<OutlineItem>> {
    match send_command(
        paths,
        Request::Outline {
            timezone: timezone.name().into(),
        },
    )? {
        Response::Outline { items, more: false } => Ok(items),
        Response::Outline { more: true, .. } => bail!("daemon returned an incomplete outline"),
        _ => bail!("unexpected response to outline request"),
    }
}

/// The value and revision observed together when opening a deadline editor.
pub struct DeadlineContext {
    pub revision: String,
    pub deadline: Option<Deadline>,
}

pub fn deadline_context(paths: &WorkspacePaths, id: Id) -> Result<DeadlineContext> {
    match send_command(paths, Request::DeadlineContext { id })? {
        Response::DeadlineContext { revision, deadline } => {
            Ok(DeadlineContext { revision, deadline })
        }
        _ => bail!("unexpected response to deadline context request"),
    }
}

/// Set or clear the deadline using the revision the user reviewed.
/// On success, the returned flag indicates whether directory sync was confirmed.
pub fn set_deadline(
    paths: &WorkspacePaths,
    id: Id,
    revision: String,
    deadline: Option<Deadline>,
) -> Result<bool, WriteFailure> {
    submit_write(
        paths,
        Request::SetDeadline {
            id,
            revision,
            deadline,
        },
        |response| match response {
            Response::DeadlineSet { synced } => Some(synced),
            _ => None,
        },
    )
}

pub fn inbox(paths: &WorkspacePaths) -> Result<Vec<InboxSummary>> {
    match send_command(paths, Request::Inbox)? {
        Response::Inbox { items, more: false } => Ok(items),
        _ => bail!("unexpected response to Inbox request"),
    }
}

pub fn triage_inbox(
    paths: &WorkspacePaths,
    inbox_id: Id,
    project_id: Id,
    inbox_revision: String,
) -> Result<bool, WriteFailure> {
    submit_write(
        paths,
        Request::TriageInbox {
            inbox_id,
            project_id,
            inbox_revision,
        },
        |response| match response {
            Response::InboxTriaged { synced } => Some(synced),
            _ => None,
        },
    )
}

pub fn work_unit_graph(paths: &WorkspacePaths, timezone: Tz) -> Result<Vec<WorkUnitGraphNode>> {
    match send_command(
        paths,
        Request::WorkUnitGraph {
            timezone: timezone.name().into(),
        },
    )? {
        Response::WorkUnitGraph { items, more: false } => Ok(items),
        _ => bail!("unexpected response to WorkUnit graph request"),
    }
}

pub fn preview_work_unit_dependencies(
    paths: &WorkspacePaths,
    target: Id,
    sources: &BTreeSet<Id>,
    operation: DependencyOperation,
    timezone: Tz,
) -> Result<WorkUnitDependencyPreview> {
    match send_command(
        paths,
        Request::PreviewWorkUnitDependencyChange {
            target,
            sources: sources.clone(),
            operation,
            timezone: timezone.name().into(),
        },
    )? {
        Response::WorkUnitDependencyPreview(edit) => Ok(edit),
        _ => bail!("unexpected response to dependency preview"),
    }
}

pub fn set_work_unit_dependencies(
    paths: &WorkspacePaths,
    target: Id,
    prerequisites: Vec<Id>,
    revision: String,
) -> Result<bool, WriteFailure> {
    submit_write(
        paths,
        Request::SetWorkUnitDependencies {
            target,
            prerequisites,
            revision,
        },
        |response| match response {
            Response::WorkUnitDependenciesSet { synced } => Some(synced),
            _ => None,
        },
    )
}

pub fn document_source(paths: &WorkspacePaths, id: Id) -> Result<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};

        match send_command(paths, Request::DocumentSource { id })? {
            Response::DocumentSource { unix_path } => Ok(OsString::from_vec(unix_path).into()),
            _ => bail!("unexpected response to document source request"),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (paths, id);
        bail!("local daemon document lookup is unavailable on this platform")
    }
}

/// Compatibility with clients that already own a protocol request.
#[deprecated(note = "use typed daemon_client operations instead")]
pub fn exchange(paths: &WorkspacePaths, operation: Request) -> Result<Response> {
    send_command(paths, operation)
}

fn send_command(paths: &WorkspacePaths, operation: Request) -> Result<Response> {
    let cancelled = AtomicBool::new(false);
    exchange_cancellable(paths, operation, &cancelled)
}

fn exchange_cancellable(
    paths: &WorkspacePaths,
    operation: Request,
    cancelled: &AtomicBool,
) -> Result<Response> {
    exchange_at(&paths.socket_path(), operation, cancelled)
}

fn exchange_at(socket: &Path, operation: Request, cancelled: &AtomicBool) -> Result<Response> {
    let exchange = request_cancellable(socket, operation, cancelled);
    if let Err(ProtocolError::Io(error)) = &exchange
        && matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        )
    {
        return exchange.context("Start mcbtodo serve and try again");
    }
    match exchange.with_context(|| format!("contacting mcbtodo service at {}", socket.display()))? {
        Response::Error { code, message } => Err(RemoteError { code, message }.into()),
        response => Ok(response),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum WriteFailure {
    StaleRevision,
    Rejected(String),
    /// The daemon may have acted, but no recognized confirmation arrived.
    Unknown,
}

impl std::fmt::Display for WriteFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::StaleRevision => formatter.write_str("Revision changed"),
            Self::Rejected(message) => formatter.write_str(message),
            Self::Unknown => formatter.write_str("Write status unknown. Inspect before retrying."),
        }
    }
}

impl std::error::Error for WriteFailure {}

pub fn owns_vault(paths: &WorkspacePaths, root: &Path) -> Result<bool> {
    if cfg!(target_os = "linux") {
        paths.is_default_vault(root)
    } else {
        Ok(false)
    }
}

fn submit_write<T>(
    paths: &WorkspacePaths,
    operation: Request,
    confirmation: impl FnOnce(Response) -> Option<T>,
) -> Result<T, WriteFailure> {
    match request(paths.socket_path(), operation) {
        Ok(Response::Error {
            code: ErrorCode::StaleRevision,
            ..
        }) => Err(WriteFailure::StaleRevision),
        Ok(Response::Error {
            code: ErrorCode::Internal | ErrorCode::OutcomeUnknown,
            ..
        }) => Err(WriteFailure::Unknown),
        Ok(Response::Error { message, .. }) => Err(WriteFailure::Rejected(message)),
        Ok(response) => confirmation(response).ok_or(WriteFailure::Unknown),
        Err(ProtocolError::Io(error))
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            Err(WriteFailure::Rejected(
                "Start mcbtodo serve and try again".into(),
            ))
        }
        Err(ProtocolError::Io(error)) if error.kind() == io::ErrorKind::Unsupported => {
            Err(WriteFailure::Rejected(error.to_string()))
        }
        Err(_) => Err(WriteFailure::Unknown),
    }
}
