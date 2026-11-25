//! Process and protocol supervision for one-shot workflow Workers.
//!
//! The supervisor owns process lifetime, protocol I/O and bounded result
//! draining. The Runtime owns durable attempt state and interprets the events
//! returned here.

use std::{
    collections::{HashSet, VecDeque},
    io::{BufReader, BufWriter},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use mcbtodo_ports::process::{
    LaunchedWorker, ProcessController, ProcessLauncher, WorkerExit, WorkerInput,
};
use mcbtodo_ports::workflow::WorkflowAttempt as WorkerAttempt;
use mcbtodo_protocol::worker::{
    AttemptIdentity, DaemonMessage, WorkerJob, WorkerMessage, WorkerOutcome, WorkerProtocolError,
};
use mcbtodo_workflow::NodeJob;
use uuid::Uuid;

pub(crate) const WORKER_POLL: Duration = Duration::from_millis(50);
pub(crate) const WORKER_RESULT_DRAIN_GRACE: Duration = Duration::from_millis(100);
pub(crate) const WORKER_START_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const WORKER_CONTROL_DELIVERY_TIMEOUT: Duration = Duration::from_millis(100);
pub(crate) const WORKER_CANCEL_GRACE: Duration = Duration::from_secs(2);
const SCRIPT_WORKER_REPORT_GRACE: Duration = Duration::from_secs(2);

pub(crate) trait Clock: Send {
    fn now(&self) -> Instant;
}

struct MonotonicClock;

impl Clock for MonotonicClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

pub(crate) enum WorkerDeadline {
    Agent(Instant),
    Script(Instant),
}

impl WorkerDeadline {
    pub(crate) fn at(&self) -> Instant {
        match *self {
            Self::Agent(at) | Self::Script(at) => at,
        }
    }

    pub(crate) fn elapsed_reason(&self, now: Instant) -> Option<&'static str> {
        match *self {
            Self::Agent(at) if now >= at => Some("Worker exceeded its Agent execution budget"),
            Self::Script(at) if now >= at => {
                Some("Worker exceeded its script supervision deadline")
            }
            _ => None,
        }
    }
}

pub(crate) enum WorkerSlot {
    Starting(StartingWorker),
    Active(ActiveWorker),
}

impl WorkerSlot {
    fn wait_timeout(&self, now: Instant) -> Duration {
        let deadline = match self {
            Self::Starting(worker) => worker.startup_deadline,
            Self::Active(worker) => match (worker.exit, worker.cancel_sent_at) {
                (Some(exit), _) => exit.drain_until.min(worker.deadline.at()),
                (_, Some(sent)) => sent + WORKER_CANCEL_GRACE,
                _ => worker.deadline.at(),
            },
        };
        deadline.saturating_duration_since(now).min(WORKER_POLL)
    }
}

pub(crate) struct StartingWorker {
    pub(crate) job: NodeJob,
    pub(crate) attempt: WorkerAttempt,
    pub(crate) child: Box<dyn ProcessController>,
    pub(crate) startup_deadline: Instant,
    pub(crate) execution_window: Duration,
    pub(crate) execution_deadline: fn(Instant) -> WorkerDeadline,
    pub(crate) handshake: Receiver<Result<ReadyWorker>>,
}

pub(crate) struct ReadyWorker {
    pub(crate) identity: AttemptIdentity,
    pub(crate) stdin: Box<dyn WorkerInput>,
    pub(crate) receiver: Receiver<Result<WorkerMessage>>,
}

pub(crate) struct ActiveWorker {
    pub(crate) run_id: Uuid,
    pub(crate) job: NodeJob,
    pub(crate) attempt: WorkerAttempt,
    pub(crate) deadline: WorkerDeadline,
    pub(crate) child: Box<dyn ProcessController>,
    pub(crate) stdin: Option<Box<dyn WorkerInput>>,
    pub(crate) receiver: Receiver<Result<WorkerMessage>>,
    pub(crate) result: Option<Box<AdmittedWorkerResult>>,
    pub(crate) cancel_sent_at: Option<Instant>,
    pub(crate) exit: Option<ObservedWorkerExit>,
}

pub(crate) struct AdmittedWorkerResult {
    pub(crate) outcome: WorkerOutcome,
    pub(crate) artifact: Option<mcbtodo_protocol::worker::WorkerArtifact>,
}

#[derive(Clone, Copy)]
pub(crate) struct ObservedWorkerExit {
    pub(crate) status: WorkerExit,
    pub(crate) drain_until: Instant,
}

pub(crate) struct PreparedWorker {
    pub(crate) job: NodeJob,
    pub(crate) attempt: WorkerAttempt,
    pub(crate) child: Box<dyn ProcessController>,
    pub(crate) startup_deadline: Instant,
    pub(crate) execution_window: Duration,
    pub(crate) execution_deadline: fn(Instant) -> WorkerDeadline,
    pub(crate) ready: ReadyWorker,
}

pub(crate) enum LaunchOutcome {
    Started,
    Failed {
        attempt: WorkerAttempt,
        detail: String,
    },
}

pub(crate) enum SupervisorEvent {
    PrepareFailed {
        attempt: WorkerAttempt,
        detail: String,
    },
    CancelledBeforeStart {
        attempt: WorkerAttempt,
    },
    Ready(PreparedWorker),
    OutcomeUnknown {
        attempt: WorkerAttempt,
        detail: String,
    },
    Result {
        worker: ActiveWorker,
        result: AdmittedWorkerResult,
    },
}

pub(crate) struct StartDeliveryError {
    pub(crate) attempt: WorkerAttempt,
    pub(crate) detail: String,
}

pub(crate) struct WorkerSupervisor {
    launcher: Box<dyn ProcessLauncher>,
    pub(crate) workers: VecDeque<WorkerSlot>,
    worker_limit: usize,
    clock: Box<dyn Clock>,
}

impl WorkerSupervisor {
    pub(crate) fn new(launcher: impl ProcessLauncher + 'static, worker_slots: u8) -> Self {
        Self::with_clock(launcher, worker_slots, Box::new(MonotonicClock))
    }

    pub(crate) fn with_clock(
        launcher: impl ProcessLauncher + 'static,
        worker_slots: u8,
        clock: Box<dyn Clock>,
    ) -> Self {
        Self {
            launcher: Box::new(launcher),
            workers: VecDeque::with_capacity(usize::from(worker_slots)),
            worker_limit: usize::from(worker_slots),
            clock,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.workers.len()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.workers.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn front(&self) -> Option<&WorkerSlot> {
        self.workers.front()
    }

    #[cfg(test)]
    pub(crate) fn front_mut(&mut self) -> Option<&mut WorkerSlot> {
        self.workers.front_mut()
    }

    #[cfg(test)]
    pub(crate) fn push_back(&mut self, worker: WorkerSlot) {
        self.workers.push_back(worker);
    }

    #[cfg(test)]
    pub(crate) fn pop_front(&mut self) -> Option<WorkerSlot> {
        self.workers.pop_front()
    }

    pub(crate) fn has_capacity(&self) -> bool {
        self.len() < self.worker_limit
    }

    pub(crate) fn wait_timeout(&self, now: Instant) -> impl Iterator<Item = Duration> + '_ {
        self.workers
            .iter()
            .map(move |worker| worker.wait_timeout(now))
    }

    pub(crate) fn run_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.workers.iter().map(|worker| match worker {
            WorkerSlot::Starting(worker) => worker.attempt.run_id,
            WorkerSlot::Active(worker) => worker.run_id,
        })
    }

    pub(crate) fn launch(
        &mut self,
        attempt: WorkerAttempt,
        job: NodeJob,
        worker_job: WorkerJob,
        agent_budget: Option<Duration>,
        binary: PathBuf,
        home: &Path,
    ) -> LaunchOutcome {
        let identity = match attempt_identity(&attempt) {
            Ok(identity) => identity,
            Err(error) => {
                return LaunchOutcome::Failed {
                    attempt,
                    detail: format!("Could not encode Worker identity: {error}"),
                };
            }
        };
        let (window, deadline_kind): (Duration, fn(Instant) -> WorkerDeadline) =
            match (&worker_job, agent_budget) {
                (
                    WorkerJob::Script {
                        timeout_seconds, ..
                    },
                    None,
                ) => (
                    Duration::from_secs(u64::from(*timeout_seconds)) + SCRIPT_WORKER_REPORT_GRACE,
                    WorkerDeadline::Script,
                ),
                (WorkerJob::Agent { .. }, Some(window)) => (window, WorkerDeadline::Agent),
                _ => {
                    return LaunchOutcome::Failed {
                        attempt,
                        detail: "Worker job and execution budget do not match".into(),
                    };
                }
            };
        let LaunchedWorker {
            process: child,
            stdin,
            stdout,
        } = match self.launcher.launch_worker(&binary, home) {
            Ok(worker) => worker,
            Err(error) => {
                return LaunchOutcome::Failed {
                    attempt,
                    detail: format!("Could not start mcbtodo-worker: {error}"),
                };
            }
        };
        let (sender, receiver) = mpsc::sync_channel(2);
        if let Err(error) = thread::Builder::new()
            .name("mcbtodo-worker-reader".into())
            .spawn(move || read_worker_messages(stdout, sender))
        {
            return LaunchOutcome::Failed {
                attempt,
                detail: format!("Could not start worker protocol reader: {error}"),
            };
        }
        let startup_deadline = self.clock.now() + WORKER_START_TIMEOUT;
        let (ready_sender, handshake) = mpsc::sync_channel(1);
        if let Err(error) = thread::Builder::new()
            .name("mcbtodo-worker-prepare".into())
            .spawn(move || {
                let _ = ready_sender.send(prepare_worker(
                    stdin,
                    receiver,
                    identity,
                    worker_job,
                    startup_deadline,
                ));
            })
        {
            return LaunchOutcome::Failed {
                attempt,
                detail: format!("Could not start Worker handshake: {error}"),
            };
        }
        self.workers.push_back(WorkerSlot::Starting(StartingWorker {
            job,
            attempt,
            child,
            startup_deadline,
            execution_window: window,
            execution_deadline: deadline_kind,
            handshake,
        }));
        LaunchOutcome::Started
    }

    pub(crate) fn poll(&mut self, cancelling: &HashSet<Uuid>) -> Result<Vec<SupervisorEvent>> {
        let mut events = Vec::new();
        for _ in 0..self.workers.len() {
            let worker = self.workers.pop_front().expect("occupied Worker slot");
            match worker {
                WorkerSlot::Starting(worker) => {
                    if let Some(event) = self.poll_start(worker, cancelling)? {
                        events.push(event);
                    }
                }
                WorkerSlot::Active(worker) => {
                    if let Some((slot, event)) = self.poll_active(worker, cancelling)? {
                        if let Some(slot) = slot {
                            self.workers.push_back(slot);
                        }
                        if let Some(event) = event {
                            events.push(event);
                        }
                    }
                }
            }
        }
        Ok(events)
    }

    fn poll_start(
        &mut self,
        mut worker: StartingWorker,
        cancelling: &HashSet<Uuid>,
    ) -> Result<Option<SupervisorEvent>> {
        if cancelling.contains(&worker.attempt.run_id) {
            return Ok(Some(SupervisorEvent::CancelledBeforeStart {
                attempt: worker.attempt,
            }));
        }
        let now = self.clock.now();
        if now >= worker.startup_deadline {
            return Ok(Some(SupervisorEvent::PrepareFailed {
                attempt: worker.attempt,
                detail: "Worker startup deadline elapsed before Start".into(),
            }));
        }
        let ready = match worker.handshake.try_recv() {
            Ok(Ok(ready)) => Some(ready),
            Ok(Err(error)) => {
                return Ok(Some(SupervisorEvent::PrepareFailed {
                    attempt: worker.attempt,
                    detail: error.to_string(),
                }));
            }
            Err(TryRecvError::Disconnected) => {
                return Ok(Some(SupervisorEvent::PrepareFailed {
                    attempt: worker.attempt,
                    detail: "Worker handshake thread exited without reporting readiness".into(),
                }));
            }
            Err(TryRecvError::Empty) => None,
        };
        match worker.child.try_wait() {
            Ok(Some(_)) => {
                return Ok(Some(SupervisorEvent::PrepareFailed {
                    attempt: worker.attempt,
                    detail: "Worker exited before Start".into(),
                }));
            }
            Err(error) => {
                return Ok(Some(SupervisorEvent::PrepareFailed {
                    attempt: worker.attempt,
                    detail: format!("Worker liveness could not be confirmed before Start: {error}"),
                }));
            }
            Ok(None) => {}
        }
        let Some(ready) = ready else {
            self.workers.push_back(WorkerSlot::Starting(worker));
            return Ok(None);
        };
        Ok(Some(SupervisorEvent::Ready(PreparedWorker {
            job: worker.job,
            attempt: worker.attempt,
            child: worker.child,
            startup_deadline: worker.startup_deadline,
            execution_window: worker.execution_window,
            execution_deadline: worker.execution_deadline,
            ready,
        })))
    }

    pub(crate) fn release(
        &mut self,
        prepared: PreparedWorker,
    ) -> std::result::Result<Instant, StartDeliveryError> {
        let (active, released_at) = self.release_unqueued(prepared)?;
        self.workers.push_back(WorkerSlot::Active(active));
        Ok(released_at)
    }

    fn release_unqueued(
        &mut self,
        prepared: PreparedWorker,
    ) -> std::result::Result<(ActiveWorker, Instant), StartDeliveryError> {
        let PreparedWorker {
            job,
            attempt,
            child,
            startup_deadline,
            execution_window,
            execution_deadline,
            ready:
                ReadyWorker {
                    identity,
                    mut stdin,
                    receiver,
                },
        } = prepared;
        let released_at = self.clock.now();
        stdin.set_deadline(
            startup_deadline
                .min(released_at + execution_window.min(WORKER_CONTROL_DELIVERY_TIMEOUT)),
        );
        let mut writer = BufWriter::new(stdin);
        let delivery =
            mcbtodo_protocol::worker::write(&mut writer, &DaemonMessage::Start { identity });
        let stdin = writer.into_parts().0;
        if let Err(error) = delivery {
            drop(stdin);
            drop(child);
            return Err(StartDeliveryError {
                attempt,
                detail: format!("Worker start was persisted but Start delivery failed: {error}"),
            });
        }
        Ok((
            ActiveWorker {
                run_id: attempt.run_id,
                job,
                attempt,
                deadline: execution_deadline(released_at + execution_window),
                child,
                stdin: Some(stdin),
                receiver,
                result: None,
                cancel_sent_at: None,
                exit: None,
            },
            released_at,
        ))
    }

    #[cfg(test)]
    pub(crate) fn release_for_test(
        &mut self,
        prepared: PreparedWorker,
    ) -> std::result::Result<ActiveWorker, StartDeliveryError> {
        self.release_unqueued(prepared).map(|(worker, _)| worker)
    }

    pub(crate) fn reject_prepared(&self, prepared: PreparedWorker) {
        drop(prepared);
    }

    #[cfg(test)]
    pub(crate) fn poll_worker_start_for_test(
        &mut self,
        worker: StartingWorker,
    ) -> Result<Option<PreparedWorker>> {
        match self.poll_start(worker, &HashSet::new())? {
            Some(SupervisorEvent::Ready(prepared)) => Ok(Some(prepared)),
            Some(SupervisorEvent::PrepareFailed { .. })
            | Some(SupervisorEvent::CancelledBeforeStart { .. })
            | Some(SupervisorEvent::OutcomeUnknown { .. })
            | Some(SupervisorEvent::Result { .. })
            | None => Ok(None),
        }
    }

    #[cfg(test)]
    pub(crate) fn poll_worker_for_test(
        &self,
        worker: ActiveWorker,
        cancelling: bool,
    ) -> Result<(Option<WorkerSlot>, Option<SupervisorEvent>)> {
        let cancelling_ids = if cancelling {
            HashSet::from([worker.run_id])
        } else {
            HashSet::new()
        };
        Ok(self
            .poll_active(worker, &cancelling_ids)?
            .unwrap_or((None, None)))
    }

    fn poll_active(
        &self,
        mut worker: ActiveWorker,
        cancelling: &HashSet<Uuid>,
    ) -> Result<Option<(Option<WorkerSlot>, Option<SupervisorEvent>)>> {
        if let Some(exit) = worker.exit {
            return self.poll_exited_worker(worker, exit, cancelling);
        }
        let now = self.clock.now();
        let deadline_exceeded = worker.deadline.elapsed_reason(now);
        if cancelling.contains(&worker.run_id) || deadline_exceeded.is_some() {
            if worker.cancel_sent_at.is_none()
                && let Err(error) = send_worker_cancel(&mut worker, now)
            {
                let termination = worker.child.terminate();
                let detail = if let Some(reason) = deadline_exceeded {
                    format!("{reason}; cancellation could not be delivered: {error}")
                } else {
                    format!("Worker cancellation could not be delivered: {error}")
                };
                termination?;
                return Ok(Some((
                    None,
                    Some(SupervisorEvent::OutcomeUnknown {
                        attempt: worker.attempt,
                        detail,
                    }),
                )));
            }
            if worker
                .cancel_sent_at
                .is_some_and(|sent| now.saturating_duration_since(sent) >= WORKER_CANCEL_GRACE)
            {
                let reason = deadline_exceeded.unwrap_or("Worker cancellation did not complete");
                worker.child.terminate()?;
                return Ok(Some((
                    None,
                    Some(SupervisorEvent::OutcomeUnknown {
                        attempt: worker.attempt,
                        detail: reason.into(),
                    }),
                )));
            }
        }
        if let Ok(message) = worker.receiver.try_recv()
            && let Some(event) = self.accept_worker_message(&mut worker, message)?
        {
            return Ok(Some((None, Some(event))));
        }
        let status = worker.child.try_wait()?;
        if let Some(status) = status {
            let exit = ObservedWorkerExit {
                status,
                drain_until: now + WORKER_RESULT_DRAIN_GRACE,
            };
            return self.poll_exited_worker(worker, exit, cancelling);
        }
        Ok(Some((Some(WorkerSlot::Active(worker)), None)))
    }

    fn poll_exited_worker(
        &self,
        mut worker: ActiveWorker,
        exit: ObservedWorkerExit,
        cancelling: &HashSet<Uuid>,
    ) -> Result<Option<(Option<WorkerSlot>, Option<SupervisorEvent>)>> {
        let now = self.clock.now();
        let deadline_exceeded = worker.deadline.elapsed_reason(now);
        let is_cancelling = cancelling.contains(&worker.run_id);
        if worker.result.is_none() && now < exit.drain_until {
            match worker.receiver.try_recv() {
                Ok(message) => {
                    if let Some(event) = self.accept_worker_message(&mut worker, message)? {
                        return Ok(Some((None, Some(event))));
                    }
                }
                Err(TryRecvError::Empty) if !is_cancelling && deadline_exceeded.is_none() => {
                    worker.exit = Some(exit);
                    return Ok(Some((Some(WorkerSlot::Active(worker)), None)));
                }
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => {}
            }
        }
        if exit.status == WorkerExit::Success
            && !is_cancelling
            && deadline_exceeded.is_none()
            && let Some(result) = worker.result.take()
        {
            return Ok(Some((
                None,
                Some(SupervisorEvent::Result {
                    worker,
                    result: *result,
                }),
            )));
        }
        Ok(Some((
            None,
            Some(SupervisorEvent::OutcomeUnknown {
                attempt: worker.attempt,
                detail: if let Some(reason) = deadline_exceeded {
                    reason.into()
                } else if is_cancelling {
                    "Cancellation raced with active work; side effects may have occurred".into()
                } else {
                    "Worker exited unsuccessfully or without a valid result".into()
                },
            }),
        )))
    }

    fn accept_worker_message(
        &self,
        worker: &mut ActiveWorker,
        message: Result<WorkerMessage>,
    ) -> Result<Option<SupervisorEvent>> {
        match message {
            Ok(WorkerMessage::Result {
                identity,
                outcome,
                artifact,
            }) if identity == attempt_identity(&worker.attempt)? => {
                worker.result = Some(Box::new(AdmittedWorkerResult { outcome, artifact }));
                Ok(None)
            }
            Ok(_) => {
                worker.child.terminate()?;
                Ok(Some(SupervisorEvent::OutcomeUnknown {
                    attempt: worker.attempt.clone(),
                    detail: "Worker returned a mismatched protocol message".into(),
                }))
            }
            Err(error) => {
                worker.child.terminate()?;
                let detail = if let Some(reason) = worker.deadline.elapsed_reason(self.clock.now())
                {
                    format!("{reason}; protocol failed: {error}")
                } else {
                    format!("Worker protocol failed: {error}")
                };
                Ok(Some(SupervisorEvent::OutcomeUnknown {
                    attempt: worker.attempt.clone(),
                    detail,
                }))
            }
        }
    }
}

pub(crate) fn attempt_identity(attempt: &WorkerAttempt) -> Result<AttemptIdentity> {
    Ok(AttemptIdentity {
        run_id: attempt.run_id,
        revision: attempt.revision.clone(),
        node: attempt.node.clone(),
        attempt_id: attempt.id,
        epoch: u64::try_from(attempt.epoch)?,
        expected_step: attempt.expected_steps,
    })
}

#[cfg(test)]
pub(crate) fn release_worker(
    store: &dyn mcbtodo_ports::workflow::WorkflowRunStore,
    attempt: &WorkerAttempt,
    identity: AttemptIdentity,
    stdin: &mut dyn WorkerInput,
    startup_deadline: Instant,
    execution_window: Duration,
) -> Result<Option<Instant>> {
    if let Err(error) = store.mark_started(attempt) {
        store.fail_attempt(
            attempt,
            &format!("Could not persist workflow worker start: {error}"),
        )?;
        return Ok(None);
    }
    let released_at = Instant::now();
    stdin.set_deadline(
        startup_deadline.min(released_at + execution_window.min(WORKER_CONTROL_DELIVERY_TIMEOUT)),
    );
    let mut writer = BufWriter::new(stdin);
    let delivery = mcbtodo_protocol::worker::write(&mut writer, &DaemonMessage::Start { identity });
    let _ = writer.into_parts();
    if let Err(error) = delivery {
        store.mark_unknown(
            attempt,
            &format!("Worker start was persisted but Start delivery failed: {error}"),
        )?;
        return Ok(None);
    }
    Ok(Some(released_at))
}

pub(crate) fn read_worker_messages(
    reader: impl std::io::Read,
    sender: SyncSender<Result<WorkerMessage>>,
) {
    let mut reader = BufReader::new(reader);
    loop {
        match mcbtodo_protocol::worker::read::<WorkerMessage>(&mut reader) {
            Ok(message) => {
                let terminal = matches!(message, WorkerMessage::Result { .. });
                if sender.send(Ok(message)).is_err() || terminal {
                    return;
                }
            }
            Err(error) => {
                let _ = sender.send(Err(error.into()));
                return;
            }
        }
    }
}

fn prepare_worker(
    mut stdin: Box<dyn WorkerInput>,
    receiver: Receiver<Result<WorkerMessage>>,
    identity: AttemptIdentity,
    job: WorkerJob,
    deadline: Instant,
) -> Result<ReadyWorker> {
    stdin.set_deadline(deadline);
    let prepare = DaemonMessage::Prepare {
        identity: identity.clone(),
        job,
    };
    match mcbtodo_protocol::worker::write(&mut stdin, &prepare) {
        Ok(()) => {}
        Err(WorkerProtocolError::Io(error)) if error.kind() == std::io::ErrorKind::TimedOut => {
            anyhow::bail!("Worker startup deadline elapsed while delivering Prepare");
        }
        Err(error) => anyhow::bail!("Could not prepare mcbtodo-worker: {error}"),
    }
    match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(Ok(WorkerMessage::Ready { identity: ready })) if ready == identity => Ok(ReadyWorker {
            identity,
            stdin,
            receiver,
        }),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            anyhow::bail!("Worker startup deadline elapsed before Start")
        }
        result => anyhow::bail!("Worker failed readiness handshake: {result:?}"),
    }
}

fn send_worker_cancel(worker: &mut ActiveWorker, now: Instant) -> Result<()> {
    let identity = attempt_identity(&worker.attempt)?;
    if let Some(stdin) = worker.stdin.as_mut() {
        stdin.set_deadline(now + WORKER_CONTROL_DELIVERY_TIMEOUT);
        mcbtodo_protocol::worker::write(stdin, &DaemonMessage::Cancel { identity })
            .context("sending worker cancellation")?;
    }
    worker.cancel_sent_at = Some(now);
    Ok(())
}
