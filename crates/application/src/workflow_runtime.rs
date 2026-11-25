//! Use cases for a published Workflow's durable runtime state.

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use mcbtodo_ports::{
    CompletionEventStore, CompletionReadError,
    workflow::{ArtifactChunk, InvalidDependency, RecordedStep, WorkflowRepository},
};
use mcbtodo_workflow::{
    JobKind, NodeOutcome, Progress, RevisionStore, StepTrace, WorkflowRevision, advance,
    run::{ObservedOutcome, RunResolution, RunState, RunSummary},
    schedule::{ClockScheduleError, Missed, Overlap, ScheduleSummary, Trigger},
};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowCommand {
    Enqueue {
        run_id: Uuid,
        revision: String,
        due_at: Option<DateTime<Utc>>,
    },
    Inspect {
        run_id: Uuid,
    },
    List {
        before: Option<Uuid>,
    },
    Step {
        run_id: Uuid,
        index: u32,
    },
    Artifact {
        run_id: Uuid,
        index: u32,
        offset: u32,
    },
    Decide {
        run_id: Uuid,
        node: String,
        approved: bool,
        /// Required for approval. Older clients that omit it cannot approve.
        review: Option<String>,
    },
    Cancel {
        run_id: Uuid,
    },
    ResolveUnknown {
        run_id: Uuid,
        outcome: ObservedOutcome,
        note: String,
    },
    AuthorizeScript {
        revision: String,
        node: String,
        granted: bool,
    },
    AddSchedule {
        id: Uuid,
        revision: String,
        trigger: Trigger,
        missed: Missed,
        overlap: Overlap,
    },
    InspectSchedule {
        id: Uuid,
    },
    DisableSchedule {
        id: Uuid,
    },
}

#[derive(Debug)]
pub enum WorkflowCommandResult {
    Run(RunSummary),
    Runs {
        runs: Vec<RunSummary>,
        next_before: Option<Uuid>,
    },
    Step(RecordedStep),
    Artifact(ArtifactChunk),
    ScriptAuthorization {
        revision: String,
        node: String,
        granted: bool,
    },
    Schedule(ScheduleSummary),
    /// A newly committed completion rule needs an immediate journal poll.
    CompletionScheduleRegistered(ScheduleSummary),
    Resolution(RunResolution),
}

#[derive(Debug, thiserror::Error)]
pub enum WorkflowCommandError {
    #[error("Unknown run {0}")]
    UnknownRun(Uuid),
    #[error("Unknown schedule {0}")]
    UnknownSchedule(Uuid),
    #[error("No recorded step at index {0}")]
    MissingStep(u32),
    #[error("No artifact at the requested position")]
    MissingArtifact,
    #[error("Run ID already belongs to different parameters")]
    RunIdConflict,
    #[error("Schedule ID already belongs to different parameters")]
    ScheduleIdConflict,
    #[error("Run is not waiting for this approval")]
    NotWaitingForApproval,
    #[error("Approval review changed. Inspect the run before approving again.")]
    ReviewChanged,
    #[error("Approval requires the current review. Inspect the run before approving.")]
    ReviewRequired,
    #[error("Run already finished")]
    RunFinished,
    #[error("Only an outcome_unknown run can be resolved")]
    RunNotUncertain,
    #[error("This run already has an operator resolution")]
    AlreadyResolved,
    #[error("Resolution note must contain 1-4096 bytes and no control characters")]
    InvalidResolutionNote,
    #[error("Published node is not a script")]
    NotScript,
    #[error("Event triggers require missed=skip and overlap=queue")]
    InvalidEventPolicy,
    #[error("Schedule has no future occurrence")]
    NoFutureOccurrence,
    #[error("{0}")]
    InvalidClockRule(#[source] ClockScheduleError),
    #[error("{0}")]
    InvalidRevision(#[source] mcbtodo_workflow::PublicationError),
    #[error("{0}")]
    InvalidDependency(#[source] InvalidDependency),
    #[error("Default Vault is busy. Retry schedule registration.")]
    CompletionJournalBusy,
    #[error("{0}")]
    CompletionJournalUnavailable(#[source] CompletionReadError),
    #[error("Could not process workflow request")]
    Internal(#[from] anyhow::Error),
}

/// Business commands on the serialized workflow loop. Persistence owns atomic
/// compare-and-write, attempt fences, delivery cursors and ordered history.
pub struct WorkflowRunCommands<'a> {
    pub store: &'a dyn WorkflowRepository,
    pub revisions: &'a RevisionStore,
    pub completion_events: &'a dyn CompletionEventStore,
    pub wall_now: &'a dyn Fn() -> DateTime<Utc>,
}

impl WorkflowRunCommands<'_> {
    pub fn execute(
        &self,
        command: WorkflowCommand,
    ) -> Result<WorkflowCommandResult, WorkflowCommandError> {
        use WorkflowCommand::*;
        match command {
            Enqueue {
                run_id,
                revision,
                due_at,
            } => {
                let run = match self.store.get(run_id)? {
                    Some(existing) => existing,
                    None => {
                        self.published(&revision)?;
                        self.store.enqueue_if_absent(run_id, &revision, due_at)?
                    }
                };
                if run.revision != revision || run.due_at != due_at || run.schedule_id.is_some() {
                    return Err(WorkflowCommandError::RunIdConflict);
                }
                Ok(WorkflowCommandResult::Run(run))
            }
            Inspect { run_id } => Ok(WorkflowCommandResult::Run(self.lookup(run_id)?)),
            List { before } => {
                if let Some(id) = before {
                    self.lookup(id)?;
                }
                let (runs, next_before) = self.store.list(before)?;
                Ok(WorkflowCommandResult::Runs { runs, next_before })
            }
            Step { run_id, index } => {
                self.lookup(run_id)?;
                let step = self
                    .store
                    .recorded_step(run_id, index)?
                    .ok_or(WorkflowCommandError::MissingStep(index))?;
                Ok(WorkflowCommandResult::Step(step))
            }
            Artifact {
                run_id,
                index,
                offset,
            } => {
                self.lookup(run_id)?;
                let chunk = self
                    .store
                    .artifact_chunk(run_id, index, offset)?
                    .ok_or(WorkflowCommandError::MissingArtifact)?;
                Ok(WorkflowCommandResult::Artifact(chunk))
            }
            Decide {
                run_id,
                node,
                approved,
                review,
            } => {
                let run = self.lookup(run_id)?;
                if run.state != RunState::Waiting || run.current_node.as_deref() != Some(&node) {
                    return Err(WorkflowCommandError::NotWaitingForApproval);
                }
                let revision = self.published(&run.revision)?;
                let Progress::Next { job, steps } = self.progress(&run, &revision)? else {
                    return Err(anyhow::anyhow!("Approval is absent from the pending plan").into());
                };
                let JobKind::Approval { prompt } = &job.kind else {
                    return Err(anyhow::anyhow!("Pending node is not an approval").into());
                };
                if !steps.is_empty() || job.node != node {
                    return Err(anyhow::anyhow!(
                        "Pending plan does not match the recorded approval"
                    )
                    .into());
                }
                if approved && run.detail.as_deref() != Some(prompt) {
                    self.store
                        .transition(&run, RunState::Waiting, Some(&node), Some(prompt))?;
                    return Err(WorkflowCommandError::ReviewChanged);
                }
                if approved && (review.is_none() || review != run.approval_review()) {
                    return Err(WorkflowCommandError::ReviewRequired);
                }
                let outcome = if approved {
                    NodeOutcome::Approved
                } else {
                    NodeOutcome::Rejected
                };
                let step = job
                    .complete(outcome)
                    .context("Recording approval decision")?;
                self.store
                    .append_host_step(&run, &encode_trace(&step)?, None)?;
                Ok(WorkflowCommandResult::Run(self.run(run_id)?))
            }
            Cancel { run_id } => {
                let run = self.lookup(run_id)?;
                match run.state {
                    RunState::Pending | RunState::Waiting => self.store.transition(
                        &run,
                        RunState::Cancelled,
                        run.current_node.as_deref(),
                        Some("Cancelled by user"),
                    )?,
                    // The supervisor delivers Cancel and handles delivery failure.
                    RunState::Running => self.store.transition(
                        &run,
                        RunState::Cancelling,
                        run.current_node.as_deref(),
                        None,
                    )?,
                    RunState::Cancelling | RunState::Cancelled => (),
                    _ => {
                        return Err(WorkflowCommandError::RunFinished);
                    }
                }
                Ok(WorkflowCommandResult::Run(self.run(run_id)?))
            }
            ResolveUnknown {
                run_id,
                outcome,
                note,
            } => {
                let run = self.lookup(run_id)?;
                if run.state != RunState::OutcomeUnknown {
                    return Err(WorkflowCommandError::RunNotUncertain);
                }
                if run.resolution.is_some() {
                    return Err(WorkflowCommandError::AlreadyResolved);
                }
                if note.trim().is_empty()
                    || note.len() > 4096
                    || note
                        .chars()
                        .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
                {
                    return Err(WorkflowCommandError::InvalidResolutionNote);
                }
                let resolution = self.store.resolve_unknown(run_id, outcome, &note)?;
                Ok(WorkflowCommandResult::Resolution(resolution))
            }
            AuthorizeScript {
                revision,
                node,
                granted,
            } => {
                let published = self.published(&revision)?;
                if !published.plan().is_script(&node) {
                    return Err(WorkflowCommandError::NotScript);
                }
                self.store.set_authorization(&revision, &node, granted)?;
                Ok(WorkflowCommandResult::ScriptAuthorization {
                    revision,
                    node,
                    granted,
                })
            }
            AddSchedule {
                id,
                revision,
                trigger,
                missed,
                overlap,
            } => {
                if let Some(existing) = self.store.schedule(id)? {
                    if existing.revision != revision
                        || existing.trigger != trigger
                        || existing.missed != missed
                        || existing.overlap != overlap
                    {
                        return Err(WorkflowCommandError::ScheduleIdConflict);
                    }
                    return Ok(WorkflowCommandResult::Schedule(existing));
                }
                self.published(&revision)?;
                let (next_at, completion_cursor) = match &trigger {
                    Trigger::Dependency { upstream_revision } => {
                        self.published(upstream_revision)?;
                        validate_event_policy(missed, overlap)?;
                        (None, None)
                    }
                    Trigger::WorkUnitCompleted { .. } => {
                        validate_event_policy(missed, overlap)?;
                        let cursor =
                            self.completion_events
                                .watermark()
                                .map_err(|error| match error {
                                    CompletionReadError::Busy => {
                                        WorkflowCommandError::CompletionJournalBusy
                                    }
                                    error => {
                                        WorkflowCommandError::CompletionJournalUnavailable(error)
                                    }
                                })?;
                        (None, Some(cursor))
                    }
                    Trigger::Interval { .. } | Trigger::Cron { .. } => {
                        let (calculator, _) = trigger
                            .clock_schedule(missed)
                            .map_err(WorkflowCommandError::InvalidClockRule)?;
                        let next_at = calculator
                            .next_after((self.wall_now)())
                            .ok_or_else(|| WorkflowCommandError::NoFutureOccurrence)?;
                        (Some(next_at), None)
                    }
                };
                let summary = ScheduleSummary {
                    id,
                    revision,
                    trigger,
                    missed,
                    overlap,
                    next_at,
                    enabled: true,
                    missed_occurrences: 0,
                    overlap_skipped: 0,
                    cascade_skipped: 0,
                };
                self.store
                    .insert_schedule(&summary, completion_cursor)
                    .map_err(|error| match error.downcast::<InvalidDependency>() {
                        Ok(invalid) => WorkflowCommandError::InvalidDependency(invalid),
                        Err(error) => error.into(),
                    })?;
                if completion_cursor.is_some() {
                    Ok(WorkflowCommandResult::CompletionScheduleRegistered(summary))
                } else {
                    Ok(WorkflowCommandResult::Schedule(summary))
                }
            }
            InspectSchedule { id } | DisableSchedule { id } => {
                let schedule = if matches!(command, DisableSchedule { .. }) {
                    self.store.disable_schedule(id)?
                } else {
                    self.store.schedule(id)?
                };
                let schedule = schedule.ok_or(WorkflowCommandError::UnknownSchedule(id))?;
                Ok(WorkflowCommandResult::Schedule(schedule))
            }
        }
    }

    fn lookup(&self, id: Uuid) -> Result<RunSummary, WorkflowCommandError> {
        self.store
            .get(id)?
            .ok_or(WorkflowCommandError::UnknownRun(id))
    }

    fn run(&self, id: Uuid) -> Result<RunSummary> {
        self.store
            .get(id)?
            .context("Known workflow run missing from database")
    }

    fn published(&self, hash: &str) -> Result<WorkflowRevision, WorkflowCommandError> {
        self.revisions
            .load(hash)
            .map_err(WorkflowCommandError::InvalidRevision)
    }

    fn progress(&self, run: &RunSummary, revision: &WorkflowRevision) -> Result<Progress> {
        Ok(advance(revision.plan(), &self.store.history(run.id)?)?)
    }
}

fn validate_event_policy(missed: Missed, overlap: Overlap) -> Result<(), WorkflowCommandError> {
    if missed != Missed::Skip || overlap != Overlap::Queue {
        return Err(WorkflowCommandError::InvalidEventPolicy);
    }
    Ok(())
}

/// Bound the encoded trace, leaving envelope and artifact metadata headroom
/// for consumers of persisted traces.
pub const MAX_WORKFLOW_TRACE_BYTES: usize = 64 * 1024 - 512;

pub fn encode_trace(trace: &StepTrace) -> Result<String> {
    let encoded = serde_json::to_string(trace)?;
    ensure!(
        encoded.len() <= MAX_WORKFLOW_TRACE_BYTES,
        "step trace exceeds the size limit"
    );
    Ok(encoded)
}
