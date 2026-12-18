//! Owns durable workflow state on the daemon loop.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
#[cfg(test)]
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

#[cfg(test)]
use std::collections::BTreeMap;

use anyhow::{Context, Result, ensure};
#[cfg(test)]
use chrono::Utc;
#[cfg(test)]
use mcbtodo_application::{workflow_execution::worker_claim, workflow_runtime::encode_trace};
use mcbtodo_application::{
    workflow_execution::{
        IsolatedScriptRunner, JobResult, PreparedRun, WorkerDispatch, WorkerResult,
        WorkflowExecution,
    },
    workflow_runtime::{WorkflowCommandError, WorkflowCommandResult, WorkflowRunCommands},
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_ports::process::ProcessLauncher;
#[cfg(test)]
use mcbtodo_ports::process::{ProcessController, WorkerExit, WorkerInput};
use mcbtodo_ports::workflow::{
    AgentAttemptClaim, WorkflowArtifact as Artifact, WorkflowAttempt as WorkerAttempt,
    WorkflowRepository, WorkflowStorageCapabilities,
};
#[cfg(test)]
use mcbtodo_ports::workflow::{AttemptResult, ClaimAttempt, WorkflowRunStore};
use mcbtodo_protocol::{
    Response,
    worker::{ScriptRunner as WorkerScriptRunner, WorkerArtifact, WorkerJob, WorkerOutcome},
    workflow::{WorkflowRequest, WorkflowResponse},
};
#[cfg(test)]
use mcbtodo_vault::VaultStore;
#[cfg(test)]
use mcbtodo_workflow::{
    JobKind, NodeStatus, Progress, Scalar, ScriptRunner, WorkflowRevision, advance,
};
use mcbtodo_workflow::{NodeJob, NodeOutcome, RevisionStore};
#[cfg(test)]
use serde_json::json;
use uuid::Uuid;

#[path = "completion_poller.rs"]
mod completion_poller;

use completion_poller::CompletionPoller;

use mcbtodo_ports::notifications::NotificationStore;
#[cfg(test)]
use mcbtodo_protocol::worker::{DaemonMessage, WorkerMessage};
#[cfg(test)]
use mcbtodo_protocol::workflow::{Overlap, ScheduleSummary};
use mcbtodo_workflow::run::{RunState, RunSummary};
#[cfg(test)]
use mcbtodo_workflow::schedule::{Missed, Trigger};

#[path = "workflow_ipc.rs"]
mod workflow_ipc;

use crate::scheduler::Scheduler;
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

use mcbtodo_application::{ReminderSummary, VaultCommands, project_reminders};
#[cfg(any(test, feature = "meros-graph"))]
use mcbtodo_protocol::wire;
use mcbtodo_protocol::{ErrorCode, VaultWatchStatus};
use mcbtodo_vault::{Vault, VaultWatcher, WriteError};
use std::sync::Arc;
pub(crate) mod views;

const VAULT_AUDIT: Duration = Duration::from_secs(30);

const VAULT_WATCH_POLL: Duration = Duration::from_secs(1);

fn load_vault_snapshot(
    paths: &WorkspacePaths,
    current: &mut Option<Vault>,
) -> Result<Vec<ReminderSummary>> {
    let config = paths
        .load_config()
        .context("loading workspace configuration")?;
    let root = paths.vault_root();
    let context = || format!("loading Vault at {}", root.display());
    let vault = if let Some(vault) = current {
        vault
            .refresh_local(&root, config.timezone)
            .with_context(context)?;
        vault
    } else {
        current.insert(Vault::load(&root, config.timezone).with_context(context)?)
    };
    Ok(project_reminders(vault))
}

#[derive(Clone, Copy)]
pub(crate) struct RuntimeOptions {
    pub worker_slots: u8,
    #[cfg(feature = "meros-graph")]
    pub managed_writes: bool,
}

#[cfg(feature = "meros-graph")]
impl RuntimeOptions {
    fn open_graph(self, paths: &WorkspacePaths) -> Option<mcbtodo_application::MerosWorkUnitGraph> {
        use mcbtodo_application::MerosWorkUnitGraph;
        use mcbtodo_vault::VaultSession;
        let session = if self.managed_writes {
            VaultSession::managed()
        } else {
            VaultSession::local_incremental()
        };
        let session = match parse_checkpoint(paths) {
            Ok((directory, key)) => session.with_parse_cache(directory, key),
            Err(error) => {
                eprintln!("mcbtodo-daemon: parse cache unavailable: {error:#}");
                session
            }
        };
        let service = MerosWorkUnitGraph::start_live(session.with_history(paths.state_dir()));
        service
            .inspect_err(|error| {
                eprintln!("mcbtodo-daemon: starting Meros WorkUnit graph service: {error}");
            })
            .ok()
    }
}

// Local authentication material lives outside both the writable Markdown
// tree and disposable cache. A new installation can discard both files.
#[cfg(feature = "meros-graph")]
fn parse_checkpoint(paths: &WorkspacePaths) -> Result<(PathBuf, [u8; 32])> {
    let directory = paths.prepare_cache_directory(Path::new("parsed"))?;
    let key_path = paths.state_dir().join("parse-cache.key");
    let key = if key_path.try_exists()? {
        paths.read_state_file(&key_path)?
    } else {
        let key = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        paths.write_state_file(&key_path, key.as_bytes())?;
        key
    };
    let mut bytes = [0; 32];
    ensure!(key.len() == 64 && key.is_ascii(), "invalid parse cache key");
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&key[2 * i..2 * i + 2], 16)?;
    }
    Ok((directory, bytes))
}

pub struct Runtime {
    #[cfg(feature = "meros-graph")]
    pub(super) work_unit_graph: Option<mcbtodo_application::MerosWorkUnitGraph>,
    store: Box<dyn WorkflowRepository + Send>,
    revisions: RevisionStore,
    paths: WorkspacePaths,
    scheduler: Scheduler,
    workers: WorkerSupervisor,
    #[cfg(feature = "meros-graph")]
    options: RuntimeOptions,
    completions: CompletionPoller,
    #[cfg(feature = "meros-graph")]
    active_views: Option<views::Active>,
    audited: Instant,
    vault_watcher: Option<VaultWatcher>,
    vault_watch_version: Uuid,
    // Used only when the graph service is unavailable.
    fallback_vault: Option<Vault>,
    source_revision: Option<u64>,
    reminders: Arc<Vec<ReminderSummary>>,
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
            crate::TEST_OPTIONS,
        )
    }

    pub(crate) fn new(
        state_dir: &Path,
        paths: WorkspacePaths,
        store: impl WorkflowRepository + Send + 'static,
        worker_launcher: impl ProcessLauncher + 'static,
        options: RuntimeOptions,
    ) -> Result<Self> {
        require_workflow_storage(store.capabilities())?;
        #[cfg(feature = "meros-graph")]
        if paths.vault_root().is_dir() {
            let recovery =
                mcbtodo_vault::VaultStore::new(paths.vault_root(), paths.load_config()?.timezone)
                    .with_session(
                        mcbtodo_vault::VaultSession::default().with_history(paths.state_dir()),
                    );
            if let Err(error) = recovery.recover_day_plan() {
                eprintln!(
                    "mcbtodo-daemon: unfinished day plan, check the conflicting files before recovery: {error:#}"
                );
            }
        }
        let vault_watcher = match VaultWatcher::new(&paths.vault_root()) {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                eprintln!("mcbtodo-daemon: Vault auto-validation unavailable: {error:#}");
                None
            }
        };
        let mut runtime = Self {
            #[cfg(feature = "meros-graph")]
            work_unit_graph: options.open_graph(&paths),
            store: Box::new(store),
            revisions: RevisionStore::new(state_dir),
            scheduler: Scheduler::default(),
            workers: WorkerSupervisor::new(worker_launcher, options.worker_slots),
            #[cfg(feature = "meros-graph")]
            options,
            completions: CompletionPoller::new(paths.clone()),
            #[cfg(feature = "meros-graph")]
            active_views: None,
            audited: Instant::now(),
            vault_watcher,
            vault_watch_version: Uuid::new_v4(),
            fallback_vault: None,
            source_revision: None,
            reminders: Arc::default(),
            vault_generation: 0,
            last_vault_error: None,
            paths,
        };
        if let Err(error) = runtime.refresh_reminders(mcbtodo_vault::CaptureMode::Verify) {
            eprintln!("mcbtodo-daemon: validating Vault: {error:#}");
            if runtime.paths.vault_root().exists() {
                runtime.last_vault_error = Some(format!("{error:#}"));
            }
        }
        Ok(runtime)
    }

    fn refresh_reminders(&mut self, mode: mcbtodo_vault::CaptureMode) -> Result<()> {
        #[cfg(feature = "meros-graph")]
        if let Some(service) = &self.work_unit_graph {
            let config = self.paths.load_config()?;
            let update = service.reminders(self.paths.vault_root(), config.timezone, mode)?;
            self.publish_snapshot(Some(update.source_revision), Some(update.reminders));
            return Ok(());
        }
        #[cfg(not(feature = "meros-graph"))]
        let _ = mode;
        let reminders = load_vault_snapshot(&self.paths, &mut self.fallback_vault)?;
        self.publish_snapshot(None, Some(reminders));
        Ok(())
    }

    fn publish_snapshot(&mut self, source: Option<u64>, reminders: Option<Vec<ReminderSummary>>) {
        let recovered = self.last_vault_error.take().is_some();
        if recovered || source.is_none() || source != self.source_revision {
            self.vault_watch_version = Uuid::new_v4();
        }
        self.source_revision = source;
        if let Some(reminders) = reminders
            && reminders != *self.reminders
        {
            self.reminders = Arc::new(reminders);
            self.vault_generation = self.vault_generation.wrapping_add(1);
        }
    }

    pub fn reminder_snapshot(&self) -> (u64, &Arc<Vec<ReminderSummary>>) {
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

    #[cfg(test)]
    pub fn wait_timeout(&self) -> Result<Option<Duration>> {
        self.next_timeout(false)
    }

    pub fn next_timeout(&self, busy: bool) -> Result<Option<Duration>> {
        let timed_wait = self
            .scheduler
            .wait_timeout(self.store.as_ref(), !busy && self.workers.has_capacity())?;
        let now = Instant::now();
        let worker_wait = self.workers.wait_timeout(now);
        let audit = self.fallback_vault.is_some()
            || self.source_revision.is_some()
            || self.last_vault_error.is_some();
        Ok(timed_wait
            .into_iter()
            .chain(worker_wait)
            .chain(self.completions.wait_timeout(self.store.as_ref())?)
            .chain(self.vault_watcher.as_ref().map(|_| VAULT_WATCH_POLL))
            .chain((audit && !busy).then(|| VAULT_AUDIT.saturating_sub(self.audited.elapsed())))
            .min())
    }

    #[cfg(test)]
    pub fn tick(&mut self) -> Result<()> {
        self.tick_with_vault(false)
    }

    pub fn tick_with_vault(&mut self, busy: bool) -> Result<()> {
        self.poll_workers_and_triggers()?;
        if busy {
            return Ok(());
        }
        self.refresh_vault_snapshot();
        self.advance_pending()
    }
    fn refresh_vault_snapshot(&mut self) {
        let due = self.audited.elapsed() >= VAULT_AUDIT;
        let change = self.watch_changes(false);
        if !due && change.is_none() {
            return;
        }
        if due {
            self.audited = Instant::now();
        }
        let mode = if due {
            mcbtodo_vault::CaptureMode::Verify
        } else {
            mcbtodo_vault::CaptureMode::Watch(change.expect("pending watch event"))
        };
        #[cfg(feature = "meros-graph")]
        if self.active_views.is_some() {
            if self.refresh_active(mode) {
                return;
            }
            // The configured timezone no longer matches the active window.
            self.refresh_background(mcbtodo_vault::CaptureMode::Verify);
            return;
        }
        self.refresh_background(mode);
    }

    fn refresh_background(&mut self, mode: mcbtodo_vault::CaptureMode) {
        if let Err(error) = self.refresh_reminders(mode) {
            self.failed_view(error);
        }
    }

    pub fn poll_workers_and_triggers(&mut self) -> Result<()> {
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
        self.scheduler.dispatch_clock(self.store.as_mut())?;
        self.completions.tick(self.store.as_ref())
    }

    pub fn advance_pending(&mut self) -> Result<()> {
        // Worker polling handles Ready and restores its slot before admission.
        if let Some(run) = self.scheduler.admit(
            self.store.as_ref(),
            &self.revisions,
            self.workers.has_capacity(),
        )? {
            self.advance_run(run)
                .context("advancing pending workflow run")?;
        }
        Ok(())
    }

    pub fn handle(&mut self, request: WorkflowRequest) -> Response {
        match self.command(request) {
            Ok(response) => Response::Workflow(response),
            Err(error) => workflow_ipc::error_response(error),
        }
    }

    fn commands<'a>(
        &'a self,
        wall_now: &'a dyn Fn() -> chrono::DateTime<chrono::Utc>,
    ) -> WorkflowRunCommands<'a> {
        WorkflowRunCommands {
            store: self.store.as_ref(),
            revisions: &self.revisions,
            completion_events: self.completions.events(),
            wall_now,
        }
    }

    fn command(
        &mut self,
        request: WorkflowRequest,
    ) -> Result<WorkflowResponse, WorkflowCommandError> {
        let result = self
            .commands(&|| self.scheduler.now())
            .execute(workflow_ipc::command(request))?;
        if matches!(
            result,
            WorkflowCommandResult::CompletionScheduleRegistered(_)
        ) {
            self.completions.wake();
        }
        Ok(workflow_ipc::response(result)?)
    }

    fn run(&self, id: Uuid) -> Result<RunSummary> {
        self.store
            .get(id)?
            .context("Known workflow run missing from database")
    }

    #[cfg(test)]
    fn progress(&self, run: &RunSummary, revision: &WorkflowRevision) -> Result<Progress> {
        Ok(advance(revision.plan(), &self.store.history(run.id)?)?)
    }

    fn execution(&self) -> WorkflowExecution<'_> {
        WorkflowExecution {
            store: self.store.as_ref(),
        }
    }

    fn advance_run(&mut self, prepared: PreparedRun) -> Result<()> {
        let dispatch = self.execution().advance_run(prepared, || {
            Ok((self.paths.vault_root(), self.paths.load_config()?.timezone))
        })?;
        match dispatch {
            Some(WorkerDispatch::Agent {
                run,
                job,
                capability,
                has_prior_agent_step,
            }) => self.start_agent(&run, job, capability, has_prior_agent_step),
            Some(WorkerDispatch::Script {
                run,
                job,
                source,
                runner,
                timeout_seconds,
                executable,
            }) => {
                let runner = match runner {
                    IsolatedScriptRunner::Bash => WorkerScriptRunner::Bash,
                    IsolatedScriptRunner::Nushell => WorkerScriptRunner::Nushell,
                };
                let worker_job = WorkerJob::Script {
                    source,
                    runner,
                    timeout_seconds,
                    inputs: worker_inputs(&job)?,
                    executable,
                };
                self.spawn_worker(&run, job, worker_job)
            }
            None => Ok(()),
        }
    }

    fn start_agent(
        &mut self,
        run: &RunSummary,
        job: NodeJob,
        capability: String,
        has_prior_agent_step: bool,
    ) -> Result<()> {
        let inputs = worker_inputs(&job)?;
        ensure!(
            self.workers.has_capacity(),
            "Agent dispatch requires a Worker slot"
        );
        let Some(AgentAttemptClaim {
            attempt,
            execution_window: window,
        }) = self
            .execution()
            .claim_agent(run, &job.node, has_prior_agent_step)?
        else {
            return Ok(());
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

    fn spawn_worker(
        &mut self,
        run: &RunSummary,
        job: NodeJob,
        worker_job: WorkerJob,
    ) -> Result<()> {
        let binary = match worker_binary_path() {
            Ok(binary) => binary,
            Err(error) => {
                return self
                    .execution()
                    .fail(run, &format!("Could not locate mcbtodo-worker: {error}"));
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
        ensure!(
            self.workers.has_capacity(),
            "Script dispatch requires a Worker slot"
        );
        let attempt = self.execution().claim_script(run, &job.node)?;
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
        let finished_at = Instant::now();
        let agent_unused = if let WorkerDeadline::Agent(deadline) = worker.deadline {
            deadline.saturating_duration_since(finished_at)
        } else {
            Duration::ZERO
        };
        if let Some(provider_id) = self.execution().finish_worker(
            &worker.attempt,
            &worker.job,
            decode_worker_result(result.outcome, result.artifact),
            worker.deadline.elapsed_reason(finished_at),
            agent_unused,
        )? {
            eprintln!(
                "mcbtodo-daemon: run_id={} attempt_id={} provider_id={provider_id} outcome=outcome_unknown",
                worker.run_id, worker.attempt.id
            );
        }
        Ok(())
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

fn decode_worker_result(
    outcome: WorkerOutcome,
    artifact: Option<WorkerArtifact>,
) -> Result<WorkerResult> {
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
            return Ok(WorkerResult::AgentOutcomeUnknown { provider_id });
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
    Ok(WorkerResult::Finished(JobResult { outcome, artifact }))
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

#[cfg(test)]
#[path = "scheduler_tests.rs"]
mod scheduler_tests;
