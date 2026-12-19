//! Compatibility adapter for the existing Workflow wire protocol.

use anyhow::{Context, Result};
use mcbtodo_application::workflow_runtime::{
    MAX_WORKFLOW_TRACE_BYTES, WorkflowCommand, WorkflowCommandError, WorkflowCommandResult,
};
use mcbtodo_protocol::{
    ErrorCode, Response, wire,
    workflow::{WorkflowRequest, WorkflowResponse},
};

const _: () = assert!(MAX_WORKFLOW_TRACE_BYTES + 512 <= wire::MAX_FRAME_BYTES as usize);

pub(super) fn requires_automation(request: &WorkflowRequest) -> bool {
    use WorkflowRequest::*;
    match request {
        Enqueue { .. } | AddSchedule { .. } | Decide { approved: true, .. } => true,
        Inspect { .. }
        | List { .. }
        | Step { .. }
        | Artifact { .. }
        | Cancel { .. }
        | Decide {
            approved: false, ..
        }
        | ResolveUnknown { .. }
        | AuthorizeScript { .. }
        | InspectSchedule { .. }
        | DisableSchedule { .. } => false,
    }
}

pub(super) fn command(request: WorkflowRequest) -> WorkflowCommand {
    match request {
        WorkflowRequest::Enqueue {
            run_id,
            revision,
            due_at,
        } => WorkflowCommand::Enqueue {
            run_id,
            revision,
            due_at,
        },
        WorkflowRequest::Inspect { run_id } => WorkflowCommand::Inspect { run_id },
        WorkflowRequest::List { before } => WorkflowCommand::List { before },
        WorkflowRequest::Step { run_id, index } => WorkflowCommand::Step { run_id, index },
        WorkflowRequest::Artifact {
            run_id,
            index,
            offset,
        } => WorkflowCommand::Artifact {
            run_id,
            index,
            offset,
        },
        WorkflowRequest::Decide {
            run_id,
            node,
            approved,
            review,
        } => WorkflowCommand::Decide {
            run_id,
            node,
            approved,
            review,
        },
        WorkflowRequest::Cancel { run_id } => WorkflowCommand::Cancel { run_id },
        WorkflowRequest::ResolveUnknown {
            run_id,
            outcome,
            note,
        } => WorkflowCommand::ResolveUnknown {
            run_id,
            outcome,
            note,
        },
        WorkflowRequest::AuthorizeScript {
            revision,
            node,
            granted,
        } => WorkflowCommand::AuthorizeScript {
            revision,
            node,
            granted,
        },
        WorkflowRequest::AddSchedule {
            id,
            revision,
            trigger,
            missed,
            overlap,
        } => WorkflowCommand::AddSchedule {
            id,
            revision,
            trigger,
            missed,
            overlap,
        },
        WorkflowRequest::InspectSchedule { id } => WorkflowCommand::InspectSchedule { id },
        WorkflowRequest::DisableSchedule { id } => WorkflowCommand::DisableSchedule { id },
    }
}

pub(super) fn response(result: WorkflowCommandResult) -> Result<WorkflowResponse> {
    use WorkflowCommandResult::*;
    Ok(match result {
        Run(run) => WorkflowResponse::Run(run),
        Runs { runs, next_before } => WorkflowResponse::Runs { runs, next_before },
        Step(step) => WorkflowResponse::Step {
            step: serde_json::to_value(step).context("Encoding recorded workflow step")?,
        },
        Artifact(chunk) => WorkflowResponse::Artifact {
            bytes: chunk.bytes,
            next_offset: chunk.next_offset,
        },
        ScriptAuthorization {
            revision,
            node,
            granted,
        } => WorkflowResponse::ScriptAuthorization {
            revision,
            node,
            granted,
        },
        Schedule(schedule) | CompletionScheduleRegistered(schedule) => {
            WorkflowResponse::Schedule(schedule)
        }
        Resolution(resolution) => WorkflowResponse::Resolution(resolution),
    })
}

pub(super) fn error_response(error: WorkflowCommandError) -> Response {
    use WorkflowCommandError::*;
    let code = match &error {
        UnknownRun(_) | UnknownSchedule(_) | MissingStep(_) | MissingArtifact => {
            ErrorCode::NotFound
        }
        RunIdConflict
        | ScheduleIdConflict
        | NotWaitingForApproval
        | ReviewChanged
        | ReviewRequired
        | RunFinished
        | RunNotUncertain
        | AlreadyResolved
        | CompletionJournalBusy
        | CompletionJournalUnavailable(_) => ErrorCode::Conflict,
        InvalidResolutionNote
        | NotScript
        | InvalidEventPolicy
        | NoFutureOccurrence
        | InvalidClockRule(_)
        | InvalidRevision(_)
        | InvalidDependency(_) => ErrorCode::InvalidRequest,
        Internal(source) => {
            eprintln!("mcbtodo-daemon: workflow request: {source:#}");
            ErrorCode::Internal
        }
    };
    Response::Error {
        code,
        message: error.to_string(),
    }
}
