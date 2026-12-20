//! Mutating workflow operations and paged artifact delivery.
use super::{checked_workflow_run, send_workflow};
use anyhow::{Result, bail, ensure};
use chrono::{DateTime, Utc};
use mcbtodo_domain::Id;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::workflow::{WorkflowRequest, WorkflowResponse};
pub use mcbtodo_workflow::{
    run::{ObservedOutcome, RunResolution, RunSummary},
    schedule::{Missed, Overlap, ScheduleSummary, Trigger},
};
use std::io::Write;

pub fn enqueue(
    paths: &WorkspacePaths,
    run_id: Id,
    revision: String,
    due_at: Option<DateTime<Utc>>,
) -> Result<RunSummary> {
    checked_workflow_run(
        run_id,
        send_workflow(
            paths,
            WorkflowRequest::Enqueue {
                run_id,
                revision,
                due_at,
            },
        )?,
    )
}

pub fn cancel(paths: &WorkspacePaths, run_id: Id) -> Result<RunSummary> {
    checked_workflow_run(
        run_id,
        send_workflow(paths, WorkflowRequest::Cancel { run_id })?,
    )
}

pub fn resolve(
    paths: &WorkspacePaths,
    run_id: Id,
    outcome: ObservedOutcome,
    note: String,
) -> Result<RunResolution> {
    let WorkflowResponse::Resolution(resolution) = send_workflow(
        paths,
        WorkflowRequest::ResolveUnknown {
            run_id,
            outcome,
            note,
        },
    )?
    else {
        bail!("unexpected workflow resolution")
    };
    Ok(resolution)
}

pub fn authorize_script(
    paths: &WorkspacePaths,
    revision: &str,
    node: &str,
    granted: bool,
) -> Result<()> {
    let request = WorkflowRequest::AuthorizeScript {
        revision: revision.into(),
        node: node.into(),
        granted,
    };
    let WorkflowResponse::ScriptAuthorization {
        revision: actual,
        node: target,
        granted: status,
    } = send_workflow(paths, request)?
    else {
        bail!("unexpected workflow authorization")
    };
    ensure!(
        actual == revision && target == node && status == granted,
        "mismatched workflow authorization"
    );
    Ok(())
}

pub struct Schedule {
    pub id: Id,
    pub revision: String,
    pub trigger: Trigger,
    pub missed: Missed,
    pub overlap: Overlap,
}

pub fn add_schedule(paths: &WorkspacePaths, schedule: Schedule) -> Result<ScheduleSummary> {
    let Schedule {
        id,
        revision,
        trigger,
        missed,
        overlap,
    } = schedule;
    checked_schedule(
        paths,
        id,
        WorkflowRequest::AddSchedule {
            id,
            revision,
            trigger,
            missed,
            overlap,
        },
    )
}

pub fn inspect_schedule(paths: &WorkspacePaths, id: Id) -> Result<ScheduleSummary> {
    checked_schedule(paths, id, WorkflowRequest::InspectSchedule { id })
}

pub fn disable_schedule(paths: &WorkspacePaths, id: Id) -> Result<ScheduleSummary> {
    checked_schedule(paths, id, WorkflowRequest::DisableSchedule { id })
}

fn checked_schedule(
    paths: &WorkspacePaths,
    id: Id,
    command: WorkflowRequest,
) -> Result<ScheduleSummary> {
    match send_workflow(paths, command)? {
        WorkflowResponse::Schedule(schedule) if schedule.id == id => Ok(schedule),
        _ => bail!("unexpected workflow response for schedule {id}"),
    }
}

/// Stream an artifact in order. Refuse a repeated or backwards offset.
pub fn artifact(
    paths: &WorkspacePaths,
    run_id: Id,
    index: u32,
    out: &mut impl Write,
) -> Result<()> {
    let mut offset = 0;
    loop {
        let WorkflowResponse::Artifact { bytes, next_offset } = send_workflow(
            paths,
            WorkflowRequest::Artifact {
                run_id,
                index,
                offset,
            },
        )?
        else {
            bail!("unexpected response to artifact request");
        };
        out.write_all(&bytes)?;
        match next_offset {
            Some(next) if next > offset => offset = next,
            Some(_) => bail!("daemon returned an invalid artifact offset"),
            None => return Ok(out.flush()?),
        }
    }
}
