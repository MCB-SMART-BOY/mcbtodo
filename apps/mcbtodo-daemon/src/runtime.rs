//! Owns durable workflow state on the daemon loop.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
#[cfg(test)]
use std::{sync::mpsc, thread};

#[cfg(test)]
use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
use chrono::Utc;
use mcbtodo_application::{ReminderSummary, VaultCommands, VaultQueries, project_reminders};
use mcbtodo_domain::Task;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_ports::process::ProcessLauncher;
#[cfg(test)]
use mcbtodo_ports::process::{ProcessController, WorkerExit, WorkerInput};
#[cfg(test)]
use mcbtodo_ports::workflow::WorkflowRunStore;
use mcbtodo_ports::workflow::{
    AgentAttemptClaim, AgentBudgetDenied, AttemptResult, ClaimAttempt, InvalidDependency,
    WorkflowArtifact as Artifact, WorkflowAttempt as WorkerAttempt, WorkflowRepository,
    WorkflowStorageCapabilities,
};
use mcbtodo_protocol::{
    ErrorCode, Response, VaultWatchStatus, wire,
    worker::{ScriptRunner as WorkerScriptRunner, WorkerArtifact, WorkerJob, WorkerOutcome},
    workflow::{Overlap, ScheduleSummary, WorkflowRequest, WorkflowResponse},
};
#[cfg(test)]
use mcbtodo_vault::VaultStore;
use mcbtodo_vault::WriteError;
use mcbtodo_vault::{Vault, VaultWatcher};
use mcbtodo_workflow::{
    JobKind, NodeJob, NodeOutcome, NodeStatus, Progress, RevisionStore, Scalar, ScriptRunner,
    StepTrace, WorkflowRevision, WorkflowStatus, advance,
};
use serde_json::json;
use uuid::Uuid;

#[path = "completion_poller.rs"]
mod completion_poller;

use completion_poller::CompletionPoller;

use mcbtodo_ports::notifications::NotificationStore;
#[cfg(test)]
use mcbtodo_protocol::worker::{DaemonMessage, WorkerMessage};
use mcbtodo_workflow::run::{RunState, RunSummary};
use mcbtodo_workflow::schedule::{Missed, Trigger};

use crate::worker_supervisor::{
    ActiveWorker, AdmittedWorkerResult, SupervisorEvent, WORKER_POLL, WorkerDeadline,
    WorkerSupervisor,
};
#[cfg(test)]
use crate::worker_supervisor::{
    ObservedWorkerExit, ReadyWorker, StartingWorker, WORKER_CANCEL_GRACE,
    WORKER_CONTROL_DELIVERY_TIMEOUT, WORKER_RESULT_DRAIN_GRACE, WORKER_START_TIMEOUT, WorkerSlot,
    attempt_identity, read_worker_messages, release_worker,
};
// Recheck wall-clock deadlines periodically to account for clock steps and suspend.
const CLOCK_CHECK: Duration = Duration::from_secs(1);
const VAULT_WATCH_POLL: Duration = Duration::from_secs(1);

fn load_vault_snapshot(paths: &WorkspacePaths) -> Result<Vault> {
    let config = paths
        .load_config()
        .context("loading workspace configuration")?;
    let root = paths.vault_root();
    Vault::load(&root, config.timezone)
        .with_context(|| format!("loading Vault at {}", root.display()))
}

pub struct Runtime {
    store: Box<dyn WorkflowRepository + Send>,
    revisions: RevisionStore,
    paths: WorkspacePaths,
    workers: WorkerSupervisor,
    completions: CompletionPoller,
    vault_watcher: Option<VaultWatcher>,
    vault_watch_version: Uuid,
    validated_vault: Option<Vault>,
    reminders: Vec<ReminderSummary>,
    vault_generation: u64,
    last_vault_error: Option<String>,
}

fn require_workflow_storage(capabilities: WorkflowStorageCapabilities) -> Result<()> {
    ensure!(
        capabilities.atomic_batches,
        "Workflow storage backend `{}` does not guarantee atomic batches",
        capabilities.backend_id
    );
    ensure!(
        capabilities.durable_cursor,
        "Workflow storage backend `{}` does not guarantee a durable completion cursor",
        capabilities.backend_id
    );
    Ok(())
}

struct JobResult {
    outcome: NodeOutcome,
    artifact: Option<Artifact>,
}

#[derive(Debug, thiserror::Error)]
#[error("Vault write was published before durability could be confirmed: {0}")]
struct UncertainWrite(#[source] WriteError);

impl Runtime {
    pub(super) fn paths(&self) -> &WorkspacePaths {
        &self.paths
    }

    #[cfg(test)]
    pub(super) fn open_for_test(state_dir: &Path) -> Result<Self> {
        Self::open_with_paths(state_dir, WorkspacePaths::from_home(state_dir.to_owned()))
    }

    #[cfg(test)]
    pub(super) fn open_with_paths(state_dir: &Path, paths: WorkspacePaths) -> Result<Self> {
        let store =
            mcbtodo_storage_sqlite::run_store::RunStore::open(&state_dir.join("workflow.sqlite3"))?;
        Self::new(
            state_dir,
            paths,
            store,
            crate::worker_process::LinuxWorkerLauncher,
            crate::DEFAULT_WORKER_SLOTS,
        )
    }

    pub(crate) fn new(
        state_dir: &Path,
        paths: WorkspacePaths,
        store: impl WorkflowRepository + Send + 'static,
        worker_launcher: impl ProcessLauncher + 'static,
        worker_slots: u8,
    ) -> Result<Self> {
        require_workflow_storage(store.capabilities())?;
        let vault_watcher = match VaultWatcher::new(&paths.vault_root()) {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                eprintln!("mcbtodo-daemon: Vault auto-validation unavailable: {error:#}");
                None
            }
        };
        let (validated_vault, reminders) = match load_vault_snapshot(&paths) {
            Ok(vault) => {
                let reminders = project_reminders(&vault);
                (Some(vault), reminders)
            }
            Err(error) => {
                eprintln!("mcbtodo-daemon: validating Vault: {error:#}");
                (None, Vec::new())
            }
        };
        Ok(Self {
            store: Box::new(store),
            revisions: RevisionStore::new(state_dir),
            workers: WorkerSupervisor::new(worker_launcher, worker_slots),
            completions: CompletionPoller::new(paths.clone()),
            vault_watcher,
            vault_watch_version: Uuid::new_v4(),
            validated_vault,
            reminders,
            vault_generation: 0,
            last_vault_error: None,
            paths,
        })
    }

    pub fn reminder_snapshot(&self) -> (u64, &[ReminderSummary]) {
        (self.vault_generation, &self.reminders)
    }

    pub fn vault_watch_status(&self) -> VaultWatchStatus {
        VaultWatchStatus {
            version: self.vault_watch_version,
            watching: self.vault_watcher.is_some(),
        }
    }

    pub fn notifications(&self) -> &dyn NotificationStore {
        self.store.as_ref()
    }

    fn has_worker_capacity(&self) -> bool {
        self.workers.has_capacity()
    }

    pub fn wait_timeout(&self) -> Result<Option<Duration>> {
        let timed_wait = self
            .store
            .next_wake_at(self.has_worker_capacity())?
            .map(|due| {
                (due - Utc::now())
                    .to_std()
                    .unwrap_or_default()
                    .min(CLOCK_CHECK)
            });
        let now = Instant::now();
        let worker_wait = self.workers.wait_timeout(now);
        Ok(timed_wait
            .into_iter()
            .chain(worker_wait)
            .chain(self.completions.wait_timeout(self.store.as_ref())?)
            .chain(self.vault_watcher.as_ref().map(|_| VAULT_WATCH_POLL))
            .min())
    }

    pub fn tick(&mut self) -> Result<()> {
        let cancelling: HashSet<_> = self
            .workers
            .run_ids()
            .filter(|run_id| {
                matches!(
                    self.run(*run_id),
                    Ok(run) if run.state == RunState::Cancelling
                )
            })
            .collect();
        for event in self.workers.poll(&cancelling)? {
            self.handle_supervisor_event(event)?;
        }
        self.store.dispatch_due_schedule(Utc::now())?;
        self.completions.tick(self.store.as_ref())?;
        self.refresh_vault_snapshot();
        // Advance one run per tick so timers and IPC get a turn between admissions.
        if self.has_worker_capacity()
            && let Some(run) = self.store.next_pending_at(Utc::now())?
        {
            self.advance_run(run)
                .context("advancing pending workflow run")?;
        }
        Ok(())
    }

    fn refresh_vault_snapshot(&mut self) {
        let changed = match self.vault_watcher.as_mut() {
            Some(watcher) => match watcher.changed() {
                Ok(changed) => changed,
                Err(error) => {
                    eprintln!("mcbtodo-daemon: Vault watcher stopped: {error:#}");
                    self.vault_watcher = None;
                    false
                }
            },
            None => false,
        };
        if !changed {
            return;
        }
        // Projections also need to see a failed validation and the subsequent repair.
        self.vault_watch_version = Uuid::new_v4();
        match load_vault_snapshot(&self.paths) {
            Ok(vault) => {
                self.reminders = project_reminders(&vault);
                self.validated_vault = Some(vault);
                self.vault_generation = self.vault_generation.wrapping_add(1);
                self.last_vault_error = None;
            }
            Err(error) => {
                let message = format!("{error:#}");
                if self.last_vault_error.as_ref() != Some(&message) {
                    eprintln!(
                        "mcbtodo-daemon: Vault reload rejected; retaining last valid snapshot: {message}"
                    );
                    self.last_vault_error = Some(message);
                }
            }
        }
    }

    pub fn handle(&mut self, request: WorkflowRequest) -> Response {
        match self.command(request) {
            Ok(response) => Response::Workflow(response),
            Err(error) => {
                if error.code == ErrorCode::Internal {
                    eprintln!("mcbtodo-daemon: workflow request: {:#}", error.source);
                }
                Response::Error {
                    code: error.code,
                    message: if error.code == ErrorCode::Internal {
                        "Could not process workflow request".into()
                    } else {
                        error.source.to_string()
                    },
                }
            }
        }
    }

    fn command(&mut self, request: WorkflowRequest) -> Result<WorkflowResponse, CommandError> {
        use WorkflowRequest::*;
        match request {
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
                    return Err(CommandError::new(
                        ErrorCode::Conflict,
                        "Run ID already belongs to different parameters",
                    ));
                }
                Ok(WorkflowResponse::Run(run))
            }
            Inspect { run_id } => Ok(WorkflowResponse::Run(self.lookup(run_id)?)),
            List { before } => {
                if let Some(id) = before {
                    self.lookup(id)?;
                }
                let (runs, next_before) = self.store.list(before)?;
                Ok(WorkflowResponse::Runs { runs, next_before })
            }
            Step { run_id, index } => {
                self.lookup(run_id)?;
                let step = self.store.recorded_step(run_id, index)?.ok_or_else(|| {
                    CommandError::new(
                        ErrorCode::NotFound,
                        format!("No recorded step at index {index}"),
                    )
                })?;
                Ok(WorkflowResponse::Step {
                    step: serde_json::to_value(step).context("Encoding recorded workflow step")?,
                })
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
                    .ok_or_else(|| {
                        CommandError::new(
                            ErrorCode::NotFound,
                            "No artifact at the requested position",
                        )
                    })?;
                Ok(WorkflowResponse::Artifact {
                    bytes: chunk.bytes,
                    next_offset: chunk.next_offset,
                })
            }
            Decide {
                run_id,
                node,
                approved,
                review,
            } => {
                let run = self.lookup(run_id)?;
                if run.state != RunState::Waiting || run.current_node.as_deref() != Some(&node) {
                    return Err(CommandError::new(
                        ErrorCode::Conflict,
                        "Run is not waiting for this approval",
                    ));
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
                    return Err(CommandError::new(
                        ErrorCode::Conflict,
                        "Approval review changed. Inspect the run before approving again.",
                    ));
                }
                if approved && (review.is_none() || review != run.approval_review()) {
                    return Err(CommandError::new(
                        ErrorCode::Conflict,
                        "Approval requires the current review. Inspect the run before approving.",
                    ));
                }
                let outcome = if approved {
                    NodeOutcome::Approved
                } else {
                    NodeOutcome::Rejected
                };
                let step = job
                    .complete(outcome)
                    .context("Recording approval decision")?;
                self.record(&run, &step)?;
                Ok(WorkflowResponse::Run(self.run(run_id)?))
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
                        return Err(CommandError::new(
                            ErrorCode::Conflict,
                            "Run already finished",
                        ));
                    }
                }
                Ok(WorkflowResponse::Run(self.run(run_id)?))
            }
            ResolveUnknown {
                run_id,
                outcome,
                note,
            } => {
                let run = self.lookup(run_id)?;
                if run.state != RunState::OutcomeUnknown {
                    return Err(CommandError::new(
                        ErrorCode::Conflict,
                        "Only an outcome_unknown run can be resolved",
                    ));
                }
                if run.resolution.is_some() {
                    return Err(CommandError::new(
                        ErrorCode::Conflict,
                        "This run already has an operator resolution",
                    ));
                }
                if note.trim().is_empty()
                    || note.len() > 4096
                    || note
                        .chars()
                        .any(|ch| ch.is_control() && ch != '\n' && ch != '\t')
                {
                    return Err(CommandError::new(
                        ErrorCode::InvalidRequest,
                        "Resolution note must contain 1-4096 bytes and no control characters",
                    ));
                }
                let resolution = self.store.resolve_unknown(run_id, outcome, &note)?;
                Ok(WorkflowResponse::Resolution(resolution))
            }
            AuthorizeScript {
                revision,
                node,
                granted,
            } => {
                let published = self.published(&revision)?;
                if !published.plan().is_script(&node) {
                    return Err(CommandError::new(
                        ErrorCode::InvalidRequest,
                        "Published node is not a script",
                    ));
                }
                self.store.set_authorization(&revision, &node, granted)?;
                Ok(WorkflowResponse::ScriptAuthorization {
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
                        return Err(CommandError::new(
                            ErrorCode::Conflict,
                            "Schedule ID already belongs to different parameters",
                        ));
                    }
                    return Ok(WorkflowResponse::Schedule(existing));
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
                        let cursor = self.completions.watermark().map_err(|error| {
                            let message = match error {
                                mcbtodo_ports::CompletionReadError::Busy => {
                                    "Default Vault is busy. Retry schedule registration.".into()
                                }
                                error => error.to_string(),
                            };
                            CommandError::new(ErrorCode::Conflict, message)
                        })?;
                        (None, Some(cursor))
                    }
                    Trigger::Interval { .. } | Trigger::Cron { .. } => {
                        let (calculator, _) = trigger
                            .clock_schedule(missed)
                            .map_err(|error| CommandError::new(ErrorCode::InvalidRequest, error))?;
                        let next_at = calculator.next_after(Utc::now()).ok_or_else(|| {
                            CommandError::new(
                                ErrorCode::InvalidRequest,
                                "Schedule has no future occurrence",
                            )
                        })?;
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
                    .map_err(|error| {
                        if error.is::<InvalidDependency>() {
                            CommandError {
                                code: ErrorCode::InvalidRequest,
                                source: error,
                            }
                        } else {
                            error.into()
                        }
                    })?;
                if completion_cursor.is_some() {
                    self.completions.wake();
                }
                Ok(WorkflowResponse::Schedule(summary))
            }
            InspectSchedule { id } | DisableSchedule { id } => {
                let schedule = if matches!(request, DisableSchedule { .. }) {
                    self.store.disable_schedule(id)?
                } else {
                    self.store.schedule(id)?
                };
                let schedule = schedule.ok_or_else(|| {
                    CommandError::new(ErrorCode::NotFound, format!("Unknown schedule {id}"))
                })?;
                Ok(WorkflowResponse::Schedule(schedule))
            }
        }
    }

    fn lookup(&self, id: Uuid) -> Result<RunSummary, CommandError> {
        self.store
            .get(id)?
            .ok_or_else(|| CommandError::new(ErrorCode::NotFound, format!("Unknown run {id}")))
    }

    fn run(&self, id: Uuid) -> Result<RunSummary> {
        self.store
            .get(id)?
            .context("Known workflow run missing from database")
    }

    fn published(&self, hash: &str) -> Result<WorkflowRevision, CommandError> {
        self.revisions
            .load(hash)
            .map_err(|error| CommandError::new(ErrorCode::InvalidRequest, error))
    }

    fn progress(&self, run: &RunSummary, revision: &WorkflowRevision) -> Result<Progress> {
        Ok(advance(revision.plan(), &self.store.history(run.id)?)?)
    }

    fn advance_run(&mut self, mut run: RunSummary) -> Result<()> {
        let revision = match self.revisions.load(&run.revision) {
            Ok(revision) => revision,
            Err(error) => {
                return self.fail(&run, &format!("Could not load published revision: {error}"));
            }
        };
        let progress = self.store.history(run.id).and_then(|history| {
            advance(revision.plan(), &history)
                .map(|progress| (progress, history))
                .map_err(Into::into)
        });
        let (steps, next, history) = match progress {
            Ok((Progress::Complete(trace), _)) => {
                let state = match trace.status {
                    WorkflowStatus::Succeeded => RunState::Succeeded,
                    WorkflowStatus::Failed => RunState::Failed,
                };
                let remaining = &trace.steps[run.step_count as usize..];
                self.record_automatic(&mut run, remaining)?;
                if run.state == RunState::Failed {
                    return Ok(());
                }
                return self.store.transition(&run, state, None, None);
            }
            Ok((Progress::Next { job, steps }, history)) => (steps, job, history),
            Err(error) => return self.fail(&run, &format!("Could not evaluate workflow: {error}")),
        };
        self.record_automatic(&mut run, &steps)?;
        if run.state == RunState::Failed {
            return Ok(());
        }
        match &next.kind {
            JobKind::Approval { prompt } => {
                self.store
                    .transition(&run, RunState::Waiting, Some(&next.node), Some(prompt))
            }
            JobKind::Action {
                action: "report.create",
            } => {
                let content = &next.inputs["summary"];
                let Scalar::String(summary) = content else {
                    return self.fail(&run, "Invalid report summary");
                };
                self.finish_job(
                    &run,
                    &next,
                    JobResult {
                        outcome: NodeOutcome::Succeeded {
                            outputs: Default::default(),
                        },
                        artifact: Some(Artifact {
                            media_type: "text/markdown",
                            bytes: summary.as_bytes().to_vec(),
                        }),
                    },
                )
            }
            JobKind::Action {
                action: "task.create",
            } => self.run_task_create(&run, next),
            JobKind::Action { action } => self.fail(
                &run,
                &format!("Action `{action}` is unavailable for this run"),
            ),
            JobKind::Agent { .. } => {
                let has_prior_agent_step = history.iter().any(|step| {
                    step.status != NodeStatus::Skipped && revision.plan().is_agent(&step.node)
                });
                self.start_agent(&run, next, has_prior_agent_step)
            }
            JobKind::Script { .. } => self.start_script(&run, next, &revision),
        }
    }

    fn record_automatic<'a>(
        &mut self,
        run: &mut RunSummary,
        steps: impl IntoIterator<Item = &'a StepTrace>,
    ) -> Result<()> {
        for step in steps {
            if !self.finish_step(run, step, None)? {
                run.state = RunState::Failed;
                break;
            }
            run.step_count += 1;
        }
        Ok(())
    }

    fn start_agent(
        &mut self,
        run: &RunSummary,
        job: NodeJob,
        has_prior_agent_step: bool,
    ) -> Result<()> {
        let JobKind::Agent { capability } = &job.kind else {
            unreachable!()
        };
        let capability = capability.clone();
        let inputs = worker_inputs(&job)?;
        let AgentAttemptClaim {
            attempt,
            execution_window: window,
        } = match self
            .store
            .claim_agent(worker_claim(run, &job.node)?, has_prior_agent_step)
        {
            Ok(reservation) => reservation,
            Err(error) if error.is::<AgentBudgetDenied>() => {
                return self.fail(run, &format!("Agent node `{}` denied: {error}", job.node));
            }
            Err(error) => return Err(error),
        };
        let timeout_seconds = agent_worker_timeout_seconds(window)?;
        self.launch_claimed_worker(
            attempt,
            job,
            WorkerJob::Agent {
                capability,
                timeout_seconds,
                inputs,
            },
            Some(window),
            worker_binary_path(),
        )
    }

    fn run_task_create(&mut self, run: &RunSummary, job: NodeJob) -> Result<()> {
        self.store
            .transition(run, RunState::Running, Some(&job.node), None)?;
        let result = execute_task_create(&self.paths, &job, &AtomicBool::new(false));
        let active = self.run(run.id)?;
        match result {
            Ok(Some(result)) => self.finish_job(&active, &job, result),
            Ok(None) => self.store.transition(
                &active,
                RunState::OutcomeUnknown,
                active.current_node.as_deref(),
                Some("Daemon stopped before the Action outcome was committed"),
            ),
            Err(error) if error.is::<UncertainWrite>() => self.store.transition(
                &active,
                RunState::OutcomeUnknown,
                active.current_node.as_deref(),
                Some("Vault publication may have completed but durability is uncertain"),
            ),
            Err(error) => self.fail(&active, &format!("Action `{}` failed: {error}", job.node)),
        }
    }

    fn start_script(
        &mut self,
        run: &RunSummary,
        job: NodeJob,
        revision: &WorkflowRevision,
    ) -> Result<()> {
        if !self.store.authorized(&run.revision, &job.node)? {
            return self.fail(
                run,
                &format!(
                    "Script `{}` requires authorization for revision {}",
                    job.node, run.revision
                ),
            );
        }
        let JobKind::Script {
            source,
            runner,
            timeout_seconds,
            capabilities,
        } = &job.kind
        else {
            unreachable!()
        };
        let executable = match capabilities.as_slice() {
            [] => None,
            [capability] if capability.kind == "process.exec" => {
                let Some(executable) = revision.script_sources().get(&capability.scope) else {
                    return self.fail(run, "Published executable bytes are missing");
                };
                Some(executable.clone())
            }
            _ => return self.fail(run, "Sandbox cannot enforce the requested capabilities"),
        };
        let Some(bytes) = revision.script_sources().get(source).cloned() else {
            return self.fail(run, "Published script bytes are missing");
        };
        let runner = match runner {
            ScriptRunner::Bash => WorkerScriptRunner::Bash,
            ScriptRunner::Nushell => WorkerScriptRunner::Nushell,
            ScriptRunner::Python => {
                return self.fail(
                    run,
                    "Python runner is not available in the isolation profile",
                );
            }
        };
        self.spawn_worker(
            run,
            job.clone(),
            WorkerJob::Script {
                source: bytes,
                runner,
                timeout_seconds: *timeout_seconds,
                inputs: worker_inputs(&job)?,
                executable,
            },
        )
    }

    fn spawn_worker(
        &mut self,
        run: &RunSummary,
        job: NodeJob,
        worker_job: WorkerJob,
    ) -> Result<()> {
        let binary = match worker_binary_path() {
            Ok(binary) => binary,
            Err(error) => {
                return self.fail(run, &format!("Could not locate mcbtodo-worker: {error}"));
            }
        };
        self.spawn_worker_at(run, job, worker_job, binary)
    }

    fn spawn_worker_at(
        &mut self,
        run: &RunSummary,
        job: NodeJob,
        worker_job: WorkerJob,
        binary: PathBuf,
    ) -> Result<()> {
        let attempt = self.store.claim_attempt(worker_claim(run, &job.node)?)?;
        self.launch_claimed_worker(attempt, job, worker_job, None, Ok(binary))
    }

    fn launch_claimed_worker(
        &mut self,
        attempt: WorkerAttempt,
        job: NodeJob,
        worker_job: WorkerJob,
        agent_budget: Option<Duration>,
        binary: Result<PathBuf>,
    ) -> Result<()> {
        let binary = match binary {
            Ok(binary) => binary,
            Err(error) => {
                self.store.fail_attempt(
                    &attempt,
                    &format!("Could not locate mcbtodo-worker: {error}"),
                )?;
                return Ok(());
            }
        };
        match self.workers.launch(
            attempt,
            job,
            worker_job,
            agent_budget,
            binary,
            self.paths.home_dir(),
        ) {
            crate::worker_supervisor::LaunchOutcome::Started => Ok(()),
            crate::worker_supervisor::LaunchOutcome::Failed { attempt, detail } => {
                self.store.fail_attempt(&attempt, &detail)?;
                Ok(())
            }
        }
    }

    fn handle_supervisor_event(&mut self, event: SupervisorEvent) -> Result<()> {
        match event {
            SupervisorEvent::PrepareFailed { attempt, detail } => {
                self.store.fail_attempt(&attempt, &detail)?;
            }
            SupervisorEvent::CancelledBeforeStart { attempt } => {
                self.store.cancel_claimed_attempt(&attempt)?;
            }
            SupervisorEvent::Ready(prepared) => {
                let attempt = &prepared.attempt;
                if let Err(error) = self.store.mark_started(attempt) {
                    self.store.fail_attempt(
                        attempt,
                        &format!("Could not persist workflow worker start: {error}"),
                    )?;
                    self.workers.reject_prepared(prepared);
                } else if let Err(error) = self.workers.release(prepared) {
                    self.store.mark_unknown(&error.attempt, &error.detail)?;
                }
            }
            SupervisorEvent::OutcomeUnknown { attempt, detail } => {
                self.store.mark_unknown(&attempt, &detail)?;
            }
            SupervisorEvent::Result { worker, result } => {
                self.finish_worker(worker, result)
                    .context("committing supervised worker result")?;
            }
        }
        Ok(())
    }

    #[cfg(test)]
    fn poll_worker_start(&mut self, worker: StartingWorker) -> Result<Option<WorkerSlot>> {
        if self.run(worker.attempt.run_id)?.state == RunState::Cancelling {
            self.store.cancel_claimed_attempt(&worker.attempt)?;
            return Ok(None);
        }
        let Some(prepared) = self.workers.poll_worker_start_for_test(worker)? else {
            return Ok(None);
        };
        let attempt = prepared.attempt.clone();
        if let Err(error) = self.store.mark_started(&attempt) {
            self.store.fail_attempt(
                &attempt,
                &format!("Could not persist workflow worker start: {error}"),
            )?;
            self.workers.reject_prepared(prepared);
            return Ok(None);
        }
        match self.workers.release_for_test(prepared) {
            Ok(worker) => Ok(Some(WorkerSlot::Active(worker))),
            Err(error) => {
                self.store.mark_unknown(&error.attempt, &error.detail)?;
                Ok(None)
            }
        }
    }

    #[cfg(test)]
    fn poll_worker(&mut self, worker: ActiveWorker) -> Result<Option<WorkerSlot>> {
        let cancelling = self.run(worker.run_id)?.state == RunState::Cancelling;
        let (slot, event) = self.workers.poll_worker_for_test(worker, cancelling)?;
        if let Some(event) = event {
            self.handle_supervisor_event(event)?;
        }
        Ok(slot)
    }

    fn finish_worker(&mut self, worker: ActiveWorker, result: AdmittedWorkerResult) -> Result<()> {
        let run = self.run(worker.run_id)?;
        if run.state == RunState::Cancelling {
            return self.store.mark_unknown(
                &worker.attempt,
                "Cancellation raced with active work; side effects may have occurred",
            );
        }
        let finished_at = Instant::now();
        if let Some(reason) = worker.deadline.elapsed_reason(finished_at) {
            return self.store.mark_unknown(&worker.attempt, reason);
        }
        let result = match decode_worker_result(result.outcome, result.artifact) {
            Ok(DecodedWorkerResult::Finished(result)) => result,
            Ok(DecodedWorkerResult::AgentOutcomeUnknown { provider_id }) => {
                if !matches!(worker.job.kind, JobKind::Agent { .. }) {
                    return self.store.mark_unknown(
                        &worker.attempt,
                        "Worker reported an Agent outcome for a non-Agent job",
                    );
                }
                self.store.mark_unknown(
                    &worker.attempt,
                    &format!("Agent provider {provider_id} did not yield a trustworthy result"),
                )?;
                eprintln!(
                    "mcbtodo-daemon: run_id={} attempt_id={} provider_id={provider_id} outcome=outcome_unknown",
                    worker.run_id, worker.attempt.id
                );
                return Ok(());
            }
            Err(error) => {
                return self.store.mark_unknown(
                    &worker.attempt,
                    &format!("Worker result failed validation: {error}"),
                );
            }
        };
        let agent_unused = if let WorkerDeadline::Agent(deadline) = worker.deadline {
            deadline.duration_since(finished_at)
        } else {
            Duration::ZERO
        };
        self.finish_worker_job(&worker, result, agent_unused)
    }

    fn finish_worker_job(
        &mut self,
        worker: &ActiveWorker,
        result: JobResult,
        agent_unused: Duration,
    ) -> Result<()> {
        let step = match worker.job.complete(result.outcome) {
            Ok(step) => step,
            Err(error) if matches!(worker.job.kind, JobKind::Agent { .. }) => {
                return self.store.mark_unknown(
                    &worker.attempt,
                    &format!("Agent output failed validation: {error}"),
                );
            }
            Err(error) => worker.job.complete(NodeOutcome::Failed {
                message: error.to_string(),
            })?,
        };
        let trace = match encode_trace(&step) {
            Ok(trace) => trace,
            Err(_) => {
                let detail = format!("Node `{}` exceeded the trace size limit", step.node);
                self.store.fail_attempt(&worker.attempt, &detail)?;
                return Ok(());
            }
        };
        match self.store.commit_result(AttemptResult {
            attempt: &worker.attempt,
            trace: &trace,
            artifact: result.artifact.as_ref(),
            agent_unused,
        }) {
            Ok(()) => Ok(()),
            Err(error) => {
                let current = self.run(worker.run_id)?;
                if current.state == RunState::Running {
                    self.store.mark_unknown(
                        &worker.attempt,
                        "Worker result could not be durably committed; the external outcome is uncertain.",
                    )?;
                    Ok(())
                } else {
                    Err(error)
                }
            }
        }
    }

    fn finish_job(&mut self, run: &RunSummary, job: &NodeJob, result: JobResult) -> Result<()> {
        let step = match job.complete(result.outcome) {
            Ok(step) => step,
            Err(error) => job.complete(NodeOutcome::Failed {
                message: error.to_string(),
            })?,
        };
        self.finish_step(run, &step, result.artifact.as_ref())?;
        Ok(())
    }

    fn finish_step(
        &mut self,
        run: &RunSummary,
        trace: &StepTrace,
        artifact: Option<&Artifact>,
    ) -> Result<bool> {
        // Leave room in the frame for the trace envelope and artifact metadata.
        let encoded = match encode_trace(trace) {
            Ok(encoded) => encoded,
            Err(_) => {
                self.fail(
                    run,
                    &format!("Node `{}` exceeded the trace size limit", trace.node),
                )?;
                return Ok(false);
            }
        };
        self.store.append_host_step(run, &encoded, artifact)?;
        Ok(true)
    }

    fn record(&self, run: &RunSummary, trace: &StepTrace) -> Result<()> {
        let encoded = encode_trace(trace)?;
        self.store.append_host_step(run, &encoded, None)
    }

    fn fail(&self, run: &RunSummary, message: &str) -> Result<()> {
        // Bound the inspect frame even when an invalid definition has a very long diagnostic.
        let detail: String = message.chars().take(512).collect();
        self.store
            .transition(run, RunState::Failed, None, Some(&detail))
    }
}

fn encode_trace(trace: &StepTrace) -> Result<String> {
    let encoded = serde_json::to_string(trace)?;
    ensure!(
        encoded.len() <= wire::MAX_FRAME_BYTES as usize - 512,
        "step trace exceeds the size limit"
    );
    Ok(encoded)
}

fn execute_task_create(
    paths: &WorkspacePaths,
    job: &NodeJob,
    cancel: &AtomicBool,
) -> Result<Option<JobResult>> {
    let (Some(Scalar::String(project_id)), Some(Scalar::String(title))) =
        (job.inputs.get("project_id"), job.inputs.get("title"))
    else {
        anyhow::bail!("Task action requires a project UUID and a title");
    };
    let project_id = project_id.parse().context("Invalid project UUID")?;
    let timezone = paths.load_config()?.timezone;
    let root = paths.vault_root();
    let expected_revision = VaultQueries::new(&root, timezone)
        .project_revision(project_id)?
        .context("Task action project is missing")?;
    if cancel.load(Ordering::Acquire) {
        return Ok(None);
    }
    let id = Uuid::new_v4();
    let result = VaultCommands::new(&root, timezone).capture_task(
        Task::new(id, project_id),
        title.clone(),
        String::new(),
        expected_revision,
    );
    match result {
        Ok(_) => Ok(Some(JobResult {
            outcome: NodeOutcome::Succeeded {
                outputs: Default::default(),
            },
            artifact: Some(Artifact {
                media_type: "application/json",
                bytes: serde_json::to_vec(&json!({"task_id": id, "project_id": project_id}))?,
            }),
        })),
        Err(error @ WriteError::PublishedButNotSynced { .. }) => Err(UncertainWrite(error).into()),
        Err(error) => Ok(Some(JobResult {
            outcome: NodeOutcome::Failed {
                message: error.to_string().chars().take(1024).collect(),
            },
            artifact: None,
        })),
    }
}

fn agent_worker_timeout_seconds(window: Duration) -> Result<u32> {
    let seconds = window
        .as_secs()
        .saturating_add(u64::from(window.subsec_nanos() != 0))
        .max(1);
    u32::try_from(seconds).context("Agent execution timeout exceeds worker protocol limits")
}

fn worker_inputs(job: &NodeJob) -> Result<serde_json::Map<String, serde_json::Value>> {
    job.inputs
        .iter()
        .map(|(name, value)| Ok((name.clone(), serde_json::to_value(value)?)))
        .collect()
}

fn worker_claim<'a>(run: &'a RunSummary, node: &'a str) -> Result<ClaimAttempt<'a>> {
    Ok(ClaimAttempt {
        run_id: run.id,
        revision: &run.revision,
        node,
        expected_steps: run
            .step_count
            .checked_add(1)
            .context("workflow step count overflow")?,
    })
}

fn worker_binary_path() -> Result<PathBuf> {
    let current = std::env::current_exe().context("locating daemon executable")?;
    let mut parent = current
        .parent()
        .context("daemon executable has no parent")?;
    for _ in 0..8 {
        let candidate = parent.join("mcbtodo-worker");
        if candidate.is_file() {
            return Ok(candidate);
        }
        parent = parent
            .parent()
            .context("could not locate worker binary directory")?;
    }
    anyhow::bail!("mcbtodo-worker is missing beside {}", current.display())
}

enum DecodedWorkerResult {
    Finished(JobResult),
    AgentOutcomeUnknown { provider_id: String },
}

fn decode_worker_result(
    outcome: WorkerOutcome,
    artifact: Option<WorkerArtifact>,
) -> Result<DecodedWorkerResult> {
    let outcome = match outcome {
        WorkerOutcome::Succeeded { outputs } => NodeOutcome::Succeeded {
            outputs: outputs
                .into_iter()
                .map(|(name, value)| {
                    serde_json::from_value(value)
                        .map(|value| (name.clone(), value))
                        .with_context(|| format!("invalid Worker output `{name}`"))
                })
                .collect::<Result<_>>()?,
        },
        WorkerOutcome::Failed { message } => NodeOutcome::Failed {
            message: message.chars().take(1024).collect(),
        },
        WorkerOutcome::AgentOutcomeUnknown { provider_id } => {
            ensure!(
                artifact.is_none(),
                "uncertain Agent outcome included an artifact"
            );
            return Ok(DecodedWorkerResult::AgentOutcomeUnknown { provider_id });
        }
    };
    let artifact = artifact
        .map(|artifact| {
            ensure!(
                artifact.media_type == "application/json",
                "unsupported Worker artifact media type"
            );
            Ok(Artifact {
                media_type: "application/json",
                bytes: artifact.bytes,
            })
        })
        .transpose()?;
    Ok(DecodedWorkerResult::Finished(JobResult {
        outcome,
        artifact,
    }))
}

fn validate_event_policy(missed: Missed, overlap: Overlap) -> Result<(), CommandError> {
    if missed != Missed::Skip || overlap != Overlap::Queue {
        return Err(CommandError::new(
            ErrorCode::InvalidRequest,
            "Event triggers require missed=skip and overlap=queue",
        ));
    }
    Ok(())
}

struct CommandError {
    code: ErrorCode,
    source: anyhow::Error,
}

impl CommandError {
    fn new(
        code: ErrorCode,
        message: impl std::fmt::Display + std::fmt::Debug + Send + Sync + 'static,
    ) -> Self {
        Self {
            code,
            source: anyhow::Error::msg(message),
        }
    }
}

impl From<anyhow::Error> for CommandError {
    fn from(source: anyhow::Error) -> Self {
        Self {
            code: ErrorCode::Internal,
            source,
        }
    }
}

#[cfg(test)]
#[path = "runtime_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "agent_budget_tests.rs"]
mod agent_budget_tests;

#[cfg(test)]
#[path = "dependency_tests.rs"]
mod dependency_tests;

#[cfg(test)]
#[path = "completion_trigger_tests.rs"]
mod completion_trigger_tests;
