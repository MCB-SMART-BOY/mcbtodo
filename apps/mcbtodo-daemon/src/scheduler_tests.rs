use std::{
    fs, io,
    sync::{Arc, Mutex},
};

use chrono::{DateTime, TimeDelta};
use mcbtodo_ports::process::LaunchedWorker;
use mcbtodo_storage_sqlite::run_store::RunStore;
use rusqlite::Connection;

use super::*;
use crate::scheduler::PAGE_SIZE;
use tests::{APPROVAL_GRAPH, SCRIPT_GRAPH, publish};

const AGENT_GRAPH: &str = r#"
schema: mcbtodo.workflow/v1
id: scheduler-agent
name: Scheduler Agent
entry: choose
capabilities:
  - {kind: agent.invoke, scope: summarize}
nodes:
  choose: {kind: condition, equals: true}
  call: {kind: agent, capability: summarize, outputs: {}}
  skip: {kind: action, action: report.create}
edges:
  - {from: choose, to: call, when: "true"}
  - {from: choose, to: skip, when: "false"}
literals:
  - {to: {node: choose, port: value}, value: true}
  - {to: {node: skip, port: summary}, value: skipped}
"#;

struct NoWorkerLaunch;

impl ProcessLauncher for NoWorkerLaunch {
    fn launch_worker(&self, _: &Path, _: &Path) -> io::Result<LaunchedWorker> {
        Err(io::Error::other("scheduler fixture stops after Claim"))
    }
}

struct Fixture {
    _home: tempfile::TempDir,
    paths: WorkspacePaths,
    clock: Arc<Mutex<DateTime<Utc>>>,
    script: String,
    agent: String,
    approval: String,
}

impl Fixture {
    fn new() -> Result<Self> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.initialize()?;
        let state = paths.state_dir();
        fs::write(state.join("script.sh"), "exit 0\n")?;
        let script = publish(&state, SCRIPT_GRAPH)?;
        let agent = publish(&state, AGENT_GRAPH)?;
        let approval = publish(&state, APPROVAL_GRAPH)?;
        Ok(Self {
            _home: home,
            paths,
            clock: Arc::new(Mutex::new(
                DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
            )),
            script,
            agent,
            approval,
        })
    }

    fn open(&self) -> Result<Runtime> {
        let mut runtime = Runtime::new(
            &self.paths.state_dir(),
            self.paths.clone(),
            RunStore::open(&self.paths.workflow_database_path())?,
            NoWorkerLaunch,
            crate::TEST_OPTIONS,
        )?;
        let clock = self.clock.clone();
        runtime.scheduler = Scheduler::with_clock(move || *clock.lock().unwrap());
        Ok(runtime)
    }

    fn counts(&self, run_id: Uuid) -> Result<(u32, u32)> {
        Ok(
            Connection::open(self.paths.workflow_database_path())?.query_row(
                "SELECT (SELECT count(*) FROM workflow_attempts WHERE run_id=?1),
                    coalesce((SELECT attempts FROM workflow_agent_budgets WHERE run_id=?1), 0)",
                [run_id.to_string()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?,
        )
    }
}

fn enqueue(runtime: &mut Runtime, revision: &str, due: DateTime<Utc>) -> Result<RunSummary> {
    send_enqueue(runtime, Uuid::new_v4(), revision, due)
}

fn send_enqueue(
    runtime: &mut Runtime,
    id: Uuid,
    revision: &str,
    due: DateTime<Utc>,
) -> Result<RunSummary> {
    match runtime.handle(WorkflowRequest::Enqueue {
        run_id: id,
        revision: revision.into(),
        due_at: Some(due),
    }) {
        Response::Workflow(WorkflowResponse::Run(run)) => Ok(run),
        response => anyhow::bail!("expected enqueued run, got {response:?}"),
    }
}

struct HeldProcess(Arc<AtomicBool>);

impl ProcessController for HeldProcess {
    fn id(&self) -> u32 {
        0
    }

    fn try_wait(&mut self) -> io::Result<Option<WorkerExit>> {
        Ok(self
            .0
            .load(Ordering::Relaxed)
            .then_some(WorkerExit::Success))
    }

    fn terminate(&mut self) -> io::Result<()> {
        self.0.store(true, Ordering::Relaxed);
        Ok(())
    }
}

struct Sink;

impl io::Write for Sink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl WorkerInput for Sink {
    fn set_deadline(&mut self, _: Instant) {}
}

#[test]
fn full_slot_admits_only_host_across_pages_and_poll_release_admits_one_worker() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut runtime = fixture.open()?;
    let due = runtime.scheduler.now();
    let running = enqueue(&mut runtime, &fixture.script, due)?;
    let revision = runtime.revisions.load(&running.revision)?;
    let Progress::Next { job, .. } = runtime.progress(&running, &revision)? else {
        anyhow::bail!("expected script job");
    };
    let attempt = runtime
        .store
        .claim_attempt(worker_claim(&running, &job.node)?)?;
    let identity = attempt_identity(&attempt)?;
    let (result, receiver) = mpsc::sync_channel(1);
    let (ready, handshake) = mpsc::sync_channel(1);
    ready
        .send(Ok(ReadyWorker {
            identity: identity.clone(),
            stdin: Box::new(Sink),
            receiver,
        }))
        .unwrap();
    let exited = Arc::new(AtomicBool::new(false));
    runtime
        .workers
        .push_back(WorkerSlot::Starting(StartingWorker {
            job,
            attempt,
            child: Box::new(HeldProcess(exited.clone())),
            startup_deadline: Instant::now() + Duration::from_secs(60),
            execution_window: Duration::from_secs(60),
            execution_deadline: WorkerDeadline::Script,
            handshake,
        }));

    let agent = enqueue(&mut runtime, &fixture.agent, due)?;
    let script = enqueue(&mut runtime, &fixture.script, due)?;
    for _ in 2..(2 * PAGE_SIZE) {
        enqueue(&mut runtime, &fixture.agent, due)?;
    }
    let approval = enqueue(&mut runtime, &fixture.approval, due)?;
    assert_eq!(runtime.wait_timeout()?, Some(WORKER_POLL));
    // Poll consumes Ready and restores the same slot before Scheduler admission.
    for _ in 0..2 {
        runtime.tick()?;
        assert_eq!(runtime.run(approval.id)?.state, RunState::Pending);
        assert_eq!(fixture.counts(agent.id)?, (0, 0));
    }
    runtime.tick()?;
    assert_eq!(runtime.run(approval.id)?.state, RunState::Waiting);
    assert!(runtime.store.history(approval.id)?.is_empty());
    assert_eq!(runtime.run(script.id)?, script);
    assert_eq!(fixture.counts(script.id)?, (0, 0));
    assert_eq!(runtime.run(agent.id)?, agent);
    assert!(runtime.store.history(agent.id)?.is_empty());
    assert_eq!(fixture.counts(agent.id)?, (0, 0));

    result
        .send(Ok(WorkerMessage::Result {
            identity,
            outcome: WorkerOutcome::Succeeded {
                outputs: Default::default(),
            },
            artifact: None,
        }))
        .unwrap();
    exited.store(true, Ordering::Relaxed);
    runtime.tick()?;
    // The completed Script's Host transition is ahead of the remaining queue.
    assert_eq!(runtime.run(running.id)?.state, RunState::Succeeded);
    assert_eq!(fixture.counts(agent.id)?, (0, 0));
    runtime.tick()?;
    assert_eq!(
        runtime.run(script.id)?.state,
        RunState::Failed,
        "Script still needs authorization"
    );
    assert_eq!(fixture.counts(agent.id)?, (0, 0));
    runtime.tick()?;
    assert_eq!(fixture.counts(agent.id)?, (1, 1));
    assert_eq!(runtime.store.history(agent.id)?.len(), 1);
    assert_eq!(fixture.counts(script.id)?, (0, 0));
    assert_eq!(runtime.run(approval.id)?.state, RunState::Waiting);
    drop(runtime);

    let mut recovered = fixture.open()?;
    let replay = send_enqueue(&mut recovered, agent.id, &fixture.agent, due)?;
    assert_eq!(replay.state, RunState::Failed);
    recovered.tick()?;
    assert_eq!(fixture.counts(agent.id)?, (1, 1));
    assert_eq!(recovered.run(approval.id)?.state, RunState::Waiting);
    assert_eq!(fixture.counts(running.id)?, (1, 0));
    Ok(())
}

#[test]
fn script_and_agent_keep_their_turn_across_host_backlog_and_saturated_turns() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut runtime = fixture.open()?;
    let due = runtime.scheduler.now();
    for _ in 0..(PAGE_SIZE * 2 + 12) {
        enqueue(&mut runtime, &fixture.approval, due)?;
    }
    let script = enqueue(&mut runtime, &fixture.script, due)?;
    let agent = enqueue(&mut runtime, &fixture.agent, due)?;

    let take = |runtime: &mut Runtime, capacity| -> Result<Uuid> {
        let prepared = runtime
            .scheduler
            .admit(runtime.store.as_ref(), &runtime.revisions, capacity)?
            .context("expected due work")?;
        let id = prepared.id();
        runtime
            .store
            .transition(&runtime.run(id)?, RunState::Cancelled, None, None)?;
        Ok(id)
    };

    // Host has the first turn. The two Worker classes then take turns over
    // separate sweeps of the same queue, despite a supply of older Host work.
    let host = take(&mut runtime, true)?;
    assert_ne!(host, script.id);
    assert_ne!(host, agent.id);
    for expected in [script.id, agent.id] {
        for _ in 0..2 {
            let host = take(&mut runtime, false)?;
            assert_ne!(host, script.id);
            assert_ne!(host, agent.id);
            enqueue(&mut runtime, &fixture.approval, due - TimeDelta::seconds(1))?;
            let next = take(&mut runtime, true)?;
            assert_ne!(next, script.id);
            assert_ne!(next, agent.id);
        }
        assert_eq!(take(&mut runtime, true)?, expected);
    }
    Ok(())
}

#[test]
fn automation_hold_freezes_clock_and_queue_but_allows_review_and_cleanup() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut runtime = fixture.open()?;
    let now = runtime.scheduler.now();
    let waiting = enqueue(&mut runtime, &fixture.approval, now)?;
    runtime.tick()?;
    let pending = enqueue(&mut runtime, &fixture.approval, now)?;
    let id = Uuid::new_v4();
    let schedule = WorkflowRequest::AddSchedule {
        id,
        revision: fixture.approval.clone(),
        trigger: Trigger::Interval {
            anchor: now + TimeDelta::seconds(1),
            seconds: 60,
        },
        missed: Missed::RunOnce,
        overlap: Overlap::Queue,
    };
    assert!(matches!(
        runtime.handle(schedule.clone()),
        Response::Workflow(WorkflowResponse::Schedule(_))
    ));
    drop(runtime);

    *fixture.clock.lock().unwrap() = now + TimeDelta::minutes(1);
    let marker = fixture.paths.automation_hold_path();
    fs::write(&marker, b"")?;
    let mut held = fixture.open()?;
    assert_eq!(held.automation_timeout(false)?, None);
    held.tick_with_vault(true)?;
    held.tick()?;
    assert_eq!(held.store.list(None)?.0.len(), 2);
    assert_eq!(held.run(pending.id)?.state, RunState::Pending);
    assert!(matches!(
        held.handle(WorkflowRequest::Inspect { run_id: waiting.id }),
        Response::Workflow(WorkflowResponse::Run(run)) if run.state == RunState::Waiting
    ));
    let decide = |approved| WorkflowRequest::Decide {
        run_id: waiting.id,
        node: "review".into(),
        approved,
        review: None,
    };
    for request in [
        WorkflowRequest::Enqueue {
            run_id: Uuid::new_v4(),
            revision: fixture.approval.clone(),
            due_at: None,
        },
        schedule,
        decide(true),
    ] {
        assert!(matches!(
            held.handle(request),
            Response::Error { code: ErrorCode::Conflict, message }
                if message.contains("mcbtodo resume-automation --confirm")
        ));
    }
    assert!(matches!(
        held.handle(WorkflowRequest::DisableSchedule { id }),
        Response::Workflow(WorkflowResponse::Schedule(rule)) if !rule.enabled
    ));
    assert!(matches!(
        held.handle(WorkflowRequest::Cancel { run_id: pending.id }),
        Response::Workflow(WorkflowResponse::Run(run)) if run.state == RunState::Cancelled
    ));
    assert!(matches!(
        held.handle(WorkflowRequest::AuthorizeScript {
            revision: fixture.script.clone(),
            node: "run".into(),
            granted: true,
        }),
        Response::Workflow(WorkflowResponse::ScriptAuthorization { granted: true, .. })
    ));
    assert!(matches!(
        held.handle(decide(false)),
        Response::Workflow(WorkflowResponse::Run(run)) if run.state == RunState::Pending
    ));
    held.tick()?;
    assert_eq!(held.run(waiting.id)?.state, RunState::Pending);
    drop(held);

    fs::remove_file(marker)?;
    let mut resumed = fixture.open()?;
    resumed.tick()?;
    resumed.tick()?;
    assert_eq!(resumed.run(waiting.id)?.state, RunState::Succeeded);
    assert_eq!(resumed.store.list(None)?.0.len(), 2);
    Ok(())
}

#[test]
fn injected_clock_drives_due_boundary_and_recovery_keeps_clock_occurrence_unique() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut runtime = fixture.open()?;
    let now = runtime.scheduler.now();
    let due = now + TimeDelta::milliseconds(1);
    let schedule = Uuid::new_v4();
    let response = runtime.handle(WorkflowRequest::AddSchedule {
        id: schedule,
        revision: fixture.approval.clone(),
        trigger: Trigger::Interval {
            anchor: due,
            seconds: 60,
        },
        missed: Missed::RunOnce,
        overlap: Overlap::Queue,
    });
    assert!(
        matches!(response, Response::Workflow(WorkflowResponse::Schedule(summary)) if summary.next_at == Some(due))
    );
    assert_eq!(runtime.wait_timeout()?, Some(Duration::from_millis(1)));
    runtime.tick()?;
    assert!(runtime.store.list(None)?.0.is_empty());
    *fixture.clock.lock().unwrap() = due + TimeDelta::minutes(2);
    runtime.tick()?;
    let (before, _) = runtime.store.list(None)?;
    assert_eq!(before.len(), 2, "one catch-up and the timely occurrence");
    assert_eq!(before[0].due_at, Some(due + TimeDelta::minutes(2)));
    assert_eq!(before[1].due_at, Some(due + TimeDelta::minutes(1)));
    assert!(before.iter().all(|run| run.schedule_id == Some(schedule)));
    drop(runtime);

    let mut recovered = fixture.open()?;
    recovered.tick()?;
    recovered.tick()?;
    let (after, _) = recovered.store.list(None)?;
    assert_eq!(
        after.iter().map(|run| run.id).collect::<Vec<_>>(),
        [before[0].id, before[1].id]
    );
    assert!(
        after
            .iter()
            .all(|run| run.state == RunState::Waiting && run.step_count == 0)
    );
    Ok(())
}
