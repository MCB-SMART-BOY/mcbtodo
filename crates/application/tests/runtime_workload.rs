//! Closed-loop comparison for the same public graph service across revisions.
//! Run with --release --test runtime_workload -- --ignored --nocapture on Linux.
//! Each client has one request in flight. No sockets or TUI. Only the mixed
//! command workload edits another document externally between requests.
#![cfg(all(feature = "meros-graph", target_os = "linux"))]

#[path = "runtime_workload/completion_stages.rs"]
mod completion_stages;
#[path = "runtime_workload/many.rs"]
mod many;

use std::{
    fs,
    sync::{Arc, Barrier, mpsc},
    thread,
    time::Instant,
};

use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_application::{
    MerosWorkUnitGraph, VaultCommands,
    meros_graph::{PublishedPlan, ViewUpdate},
    project_calendar, project_outline, project_reminders, project_work_unit_graph,
};
use mcbtodo_domain::{
    Id,
    time::{DateSpan, Deadline},
};
use mcbtodo_vault::{
    CaptureMode, PlanChange, PlanEdit, Vault, VaultWatcher, WatchChange,
    projection::initialize_vault_id,
};
use tempfile::TempDir;

const UNITS: usize = 128;
const ROOT: Id = Id::from_u128(1);
const CHILD: Id = Id::from_u128(2);

struct Partition {
    dir: TempDir,
    graph: MerosWorkUnitGraph,
    commands: VaultCommands,
    window: DateSpan,
    watcher: VaultWatcher,
}

impl Partition {
    fn new(index: usize) -> Result<Self> {
        Self::fixture(index, UNITS, MerosWorkUnitGraph::new()?)
    }

    fn fixture(index: usize, units: usize, graph: MerosWorkUnitGraph) -> Result<Self> {
        let dir = tempfile::tempdir()?;
        initialize_vault_id(dir.path())?;
        let docs = dir.path().join("projects/test");
        fs::create_dir_all(docs.join("tasks"))?;
        fs::create_dir_all(docs.join("units"))?;
        let project = Id::from_u128(100_000);
        let task = Id::from_u128(100_001);
        fs::write(
            docs.join("project.md"),
            format!("---\nschema: mcbtodo.project/v1\nid: {project}\n---\n# Project {index}\n"),
        )?;
        fs::write(
            docs.join("tasks/test.md"),
            format!(
                "---\nschema: mcbtodo.task/v1\nid: {task}\nproject_id: {project}\n---\n# Task {index}\n"
            ),
        )?;
        for i in 1..=units as u128 {
            let id = Id::from_u128(i);
            let dep = if i > 2 {
                Id::from_u128(i / 2).to_string()
            } else {
                String::new()
            };
            fs::write(
                docs.join(format!("units/{i}.md")),
                format!(
                    "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {project}\nparent_task_id: {task}\nstatus: todo\ndeadline: null\ndepends_on: [{dep}]\n---\n# Unit {index}/{id}\n"
                ),
            )?;
        }
        let day = "2026-12-18".parse()?;
        Ok(Self {
            window: DateSpan::new(day, day)?,
            commands: graph.commands(dir.path(), UTC),
            watcher: VaultWatcher::new(dir.path())?,
            dir,
            graph,
        })
    }

    fn read(&self, base: Option<Id>, mode: CaptureMode) -> Result<ViewUpdate> {
        Ok(self
            .graph
            .views(self.dir.path(), UTC, self.window, base, mode)?)
    }

    fn check(&self) -> Result<Id> {
        let full = self.read(None, CaptureMode::Verify)?;
        let vault = Vault::load(self.dir.path(), UTC)?;
        assert_eq!(full.base, None);
        assert!(
            full.graph.into_iter().eq(project_work_unit_graph(&vault)
                .nodes
                .into_iter()
                .enumerate())
        );
        assert!(
            full.outline
                .into_iter()
                .eq(project_outline(&vault).into_iter().enumerate())
        );
        assert_eq!(full.calendar, Some(project_calendar(&vault, self.window)?));
        assert_eq!(full.reminders, Some(project_reminders(&vault)));
        Ok(full.version)
    }

    // Toggle one edge and one calendar entry in the same two-file decision.
    // Both the reset and the patches use ascending UUID order for these rows.
    fn edits(&self, prior: &ViewUpdate, add: bool) -> Vec<PlanEdit> {
        let edit = |id, change| PlanEdit {
            id,
            expected_revision: prior
                .outline
                .iter()
                .find(|(_, item)| item.id == id)
                .unwrap()
                .1
                .revision
                .clone(),
            changes: vec![change],
        };
        let deadline = add.then_some(Deadline::Date {
            value: self.window.start(),
        });
        let deps = if add { vec![ROOT] } else { vec![] };
        vec![
            edit(ROOT, PlanChange::Deadline(deadline)),
            edit(CHILD, PlanChange::DependsOn(deps)),
        ]
    }

    fn commit(&self, prior: &ViewUpdate, add: bool) -> Result<()> {
        let result = self.commands.apply_plan(self.edits(prior, add))?;
        assert_eq!(
            (result.timings.candidates, result.timings.graph_builds),
            (2, 1)
        );
        Ok(())
    }

    fn warm(&mut self) -> Result<ViewUpdate> {
        let full = self.read(None, CaptureMode::Verify)?;
        self.commit(&full, true)?;
        let delta = self.read(Some(full.version), CaptureMode::Committed)?;
        assert_eq!(delta.base, Some(full.version));
        assert_eq!(delta.version, self.check()?);
        // No further writes in the read-only cases. Drain all setup events
        // before measuring the cost of an empty watcher hint.
        self.watcher.drain_changes()?;
        Ok(delta)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Quiet,
    Replay,
    Plan,
}

struct Sample {
    total: u64,
    view: u64,
    capture: u64,
    update: u64,
    projection: u64,
    response: u64,
}

fn client(
    p: &Partition,
    warm: &ViewUpdate,
    case: Case,
    start: &Barrier,
) -> Result<(Instant, Instant, Vec<Sample>)> {
    let count = if case == Case::Plan { 80 } else { 512 };
    let mut samples = Vec::with_capacity(count);
    let mut prior = None;
    start.wait();
    let first = Instant::now();
    for i in 0..count {
        let prev = prior.as_ref().unwrap_or(warm);
        let add = i % 2 == 1;
        let begin = Instant::now();
        let (base, mode) = if case == Case::Plan {
            p.commit(prev, add)?;
            (Some(prev.version), CaptureMode::Committed)
        } else {
            let base = if case == Case::Replay {
                warm.base
            } else {
                Some(warm.version)
            };
            (
                base,
                CaptureMode::Watch(WatchChange::Paths(Default::default())),
            )
        };
        let call = Instant::now();
        let delta = p.read(base, mode)?;
        let end = Instant::now();
        let t = &delta.timings;
        samples.push(Sample {
            total: (end - begin).as_nanos() as u64,
            view: (end - call).as_nanos() as u64,
            capture: t.capture_ns,
            update: t.mapping_ns + t.update_ns,
            projection: t.graph_ns + t.outline_ns + t.calendar_ns + t.reminders_ns,
            response: t.response_ns,
        });
        assert_eq!(delta.base, base);
        assert_eq!((t.vault.scans, t.vault.parsed), (0, 0));
        match case {
            Case::Quiet => {
                assert_eq!(delta.version, warm.version);
                assert!(
                    delta.graph.is_empty() && delta.outline.is_empty() && delta.calendar.is_none()
                );
            }
            Case::Replay => {
                assert_eq!(delta.version, warm.version);
                assert_eq!(delta.graph, warm.graph);
                assert_eq!(delta.outline, warm.outline);
                assert_eq!(delta.calendar, warm.calendar);
            }
            Case::Plan => {
                assert_ne!(delta.version, prev.version);
                assert_eq!((t.publications, t.committed, t.writes.scans), (1, 2, 1));
                assert_eq!((delta.graph.len(), delta.outline.len()), (2, 2));
                assert_eq!(delta.graph[1].1.id, CHILD);
                assert_eq!(delta.graph[1].1.blocked, add);
                assert_eq!(delta.calendar.as_ref().unwrap().len(), usize::from(add));
                prior = Some(delta);
            }
        }
    }
    Ok((first, Instant::now(), samples))
}

// Wall time spans the earliest start to the latest finish, including the
// checks between requests. Latencies stop before the per-response checks.
fn run(round: usize, case: Case, clients: usize, owners: usize) -> Result<()> {
    let mut partitions = (0..owners)
        .map(Partition::new)
        .collect::<Result<Vec<_>>>()?;
    let warm = partitions
        .iter_mut()
        .map(Partition::warm)
        .collect::<Result<Vec<_>>>()?;
    let start = Barrier::new(clients);
    let reports = thread::scope(|scope| {
        let workers = (0..clients)
            .map(|i| {
                let (p, v, start) = (&partitions[i % owners], &warm[i % owners], &start);
                scope.spawn(move || client(p, v, case, start))
            })
            .collect::<Vec<_>>();
        workers
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Result<Vec<_>>>()
    })?;
    for p in &partitions {
        p.check()?;
    }
    if round == 0 {
        return Ok(());
    }
    let first = reports.iter().map(|r| r.0).min().unwrap();
    let last = reports.iter().map(|r| r.1).max().unwrap();
    let samples: Vec<_> = reports.into_iter().flat_map(|r| r.2).collect();
    let n = samples.len();
    let elapsed = last - first;
    let mean = |key: fn(&Sample) -> u64| samples.iter().map(key).sum::<u64>() / n as u64;
    let percentiles = |key: fn(&Sample) -> u64| {
        let mut times = samples.iter().map(key).collect::<Vec<_>>();
        times.sort_unstable();
        [
            times[(n * 50).div_ceil(100) - 1],
            times[(n * 95).div_ceil(100) - 1],
        ]
    };
    let [p50, p95] = percentiles(|s| s.total);
    let [view50, view95] = percentiles(|s| s.view);
    let wall = elapsed.as_nanos();
    let rate = n as f64 / elapsed.as_secs_f64();
    println!(
        "{round},{case:?},{owners},{clients},{n},{wall},{rate:.2},{p50},{p95},{view50},{view95},{},{},{},{},{},{}",
        mean(|s| s.total - s.view),
        mean(|s| s.view),
        mean(|s| s.capture),
        mean(|s| s.update),
        mean(|s| s.projection),
        mean(|s| s.response)
    );
    Ok(())
}

#[test]
#[ignore = "release benchmark of graph service contention, emits CSV with --nocapture"]
fn runtime_workload() -> Result<()> {
    let rounds: usize = std::env::var("MCBTODO_RUNTIME_ROUNDS")
        .unwrap_or_else(|_| "1".into())
        .parse()?;
    assert!(rounds > 0);
    println!(
        "\nround,case,owners,clients,requests,wall_ns,ops_per_second,total_p50_ns,total_p95_ns,view_p50_ns,view_p95_ns,setup_mean_ns,view_mean_ns,capture_mean_ns,map_update_mean_ns,projection_mean_ns,response_mean_ns"
    );
    for round in 0..=rounds {
        for case in [Case::Quiet, Case::Replay, Case::Plan] {
            for clients in [1, 2, 4] {
                if case != Case::Plan && clients > 1 {
                    run(round, case, clients, 1)?;
                }
                run(round, case, clients, clients)?;
            }
        }
    }
    Ok(())
}

// The producer gets the first committed view in both cases. With four
// subscribers, one consumes that view and the others either request the
// same patch independently or consume the identical Arc. The next plan
// starts only after all subscribers have acknowledged the same version.
fn inspect_patch(view: &ViewUpdate, base: Id, add: bool) -> Id {
    assert_eq!(view.base, Some(base));
    assert_ne!(view.version, base);
    assert_eq!((view.graph.len(), view.outline.len()), (2, 2));
    assert_eq!(view.graph[1].1.id, CHILD);
    assert_eq!(view.graph[1].1.blocked, add);
    assert_eq!(view.calendar.as_ref().unwrap().len(), usize::from(add));
    assert_eq!(
        (view.timings.vault.scans, view.timings.vault.parsed),
        (0, 0)
    );
    view.version
}

fn delivery_run(round: usize, submit: bool, readers: usize) -> Result<()> {
    let mut partition = Partition::new(0)?;
    let warm = partition.warm()?;
    let p = &partition;
    let n = if round == 0 { 8 } else { 80 };
    let mut totals = Vec::with_capacity(n);
    let mut stages = [0u64; 9];
    let version = thread::scope(|scope| -> Result<Id> {
        let mut consumers = Vec::new();
        if readers == 4 {
            for _ in 0..readers {
                let (send, jobs) = mpsc::sync_channel::<(Option<Arc<PublishedPlan>>, Id, bool)>(1);
                let (ack, replies) = mpsc::sync_channel(1);
                consumers.push((send, replies));
                scope.spawn(move || {
                    for (shared, base, add) in jobs {
                        let replay;
                        let view = match &shared {
                            Some(published) => published.views.as_ref().unwrap(),
                            None => {
                                replay = p
                                    .read(
                                        Some(base),
                                        CaptureMode::Watch(WatchChange::Paths(Default::default())),
                                    )
                                    .unwrap();
                                assert_eq!(replay.timings.publications, 0);
                                &replay
                            }
                        };
                        ack.send(inspect_patch(view, base, add)).unwrap();
                    }
                });
            }
        }

        let mut base = warm.version;
        let mut edits = p.edits(&warm, false);
        for i in 0..n {
            let add = i % 2 == 1;
            let start = Instant::now();
            let published = if submit {
                p.graph
                    .submit_plan(p.dir.path(), UTC, p.window, Some(base), edits)?
                    .wait()??
            } else {
                // Same owned result and fan-out packaging as submit_plan.
                let plan = p.commands.apply_plan(edits)?;
                let view = p.read(Some(base), CaptureMode::Committed)?;
                Arc::new(PublishedPlan {
                    plan,
                    views: Ok(view),
                })
            };
            let first = Instant::now();
            let view = published.views.as_ref().unwrap();
            for (i, (send, _)) in consumers.iter().enumerate() {
                let shared = (submit || i == 0).then(|| Arc::clone(&published));
                send.send((shared, base, add)).unwrap();
            }
            for (_, replies) in &consumers {
                assert_eq!(replies.recv()?, view.version);
            }
            let end = if readers == 1 { first } else { Instant::now() };
            totals.push((end - start).as_nanos() as u64);

            let w = &published.plan.timings;
            let t = &view.timings;
            assert_eq!((w.candidates, w.graph_builds), (2, 1));
            assert_eq!((t.publications, t.committed, t.writes.scans), (1, 2, 1));
            base = inspect_patch(view, base, add);
            edits = p.edits(view, !add);

            // First observation only. Additional replay work is included in
            // end - first along with the channel handoffs, checks and acks.
            let times = [
                (first - start).as_nanos() as u64,
                w.preflight_ns,
                w.prepare_ns + w.graph_ns,
                w.stage_ns + w.intent_ns + w.guard_ns + w.replace_ns + w.sync_ns + w.finish_ns,
                t.owner_wait_ns,
                t.capture_ns + t.mapping_ns + t.update_ns,
                t.graph_ns + t.outline_ns + t.calendar_ns + t.reminders_ns,
                t.response_ns,
                (end - first).as_nanos() as u64,
            ];
            for (sum, sample) in stages.iter_mut().zip(times) {
                *sum += sample;
            }
        }
        Ok(base)
    })?;
    assert_eq!(version, p.check()?);
    if round != 0 {
        let route = if submit { "Submit" } else { "Split" };
        let mean = totals.iter().sum::<u64>() / n as u64;
        totals.sort_unstable();
        let p50 = totals[(n * 50).div_ceil(100) - 1];
        let p95 = totals[(n * 95).div_ceil(100) - 1];
        let [
            first,
            scan,
            prepare,
            publish,
            wait,
            update,
            project,
            response,
            delivery,
        ] = stages.map(|v| v / n as u64);
        println!(
            "{round},{route},{readers},{n},{mean},{p50},{p95},{first},{scan},{prepare},{publish},{wait},{update},{project},{response},{delivery}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "release benchmark of two-file plans and view delivery"]
fn plan_delivery() -> Result<()> {
    let rounds: usize = std::env::var("MCBTODO_RUNTIME_ROUNDS")
        .unwrap_or_else(|_| "1".into())
        .parse()?;
    assert!(rounds > 0);
    println!(
        "\nround,route,readers,plans,total_mean_ns,total_p50_ns,total_p95_ns,first_mean_ns,preflight_mean_ns,prepare_graph_mean_ns,publish_mean_ns,owner_wait_mean_ns,capture_map_update_mean_ns,project_mean_ns,response_mean_ns,delivery_mean_ns"
    );
    for round in 0..=rounds {
        for readers in [1, 4] {
            for submit in [round % 2 == 0, round % 2 == 1] {
                delivery_run(round, submit, readers)?;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum Command {
    Deadline,
    Mixed,
    Plan,
    Inactive,
}

// Same data, client and queue. Only the writer's evidence policy changes.
// All fixtures, external edits, assertions and JSON encoding are untimed.
fn run_commands(
    round: usize,
    units: usize,
    incremental: bool,
    case: Command,
    samples: usize,
) -> Result<()> {
    let graph = if incremental {
        MerosWorkUnitGraph::local_incremental()?
    } else {
        MerosWorkUnitGraph::new()?
    };
    let p = Partition::fixture(0, units, graph)?;
    let root = p.dir.path();
    let child = root.join("projects/test/units/2.md");
    let initial = fs::read_to_string(&child)?;
    let edited = initial.replace("Unit 0/", "Unit 1/");
    let revision =
        |id| -> Result<String> { Ok(Vault::load(root, UTC)?.revision(id).unwrap().digest()) };
    let mut digest = revision(ROOT)?;
    let mut base = (case != Command::Inactive)
        .then(|| p.read(None, CaptureMode::Verify))
        .transpose()?;
    let mut edits = (case == Command::Plan).then(|| p.edits(base.as_ref().unwrap(), true));
    let mut version = base.take().map(|view| view.version);
    // Warm up the command path and restore the initial toggle state.
    for step in 0..samples + 2 {
        let add = step % 2 == 0;
        if case == Command::Mixed {
            fs::write(&child, if add { &edited } else { &initial })?;
        }
        let plan;
        let command;
        let (elapsed, wait, write, writes, view, stages) = if let Some(next) = edits.take() {
            let start = Instant::now();
            plan = p
                .graph
                .submit_plan(root, UTC, p.window, version, next)?
                .wait()??;
            let elapsed = start.elapsed().as_nanos() as u64;
            let patch = plan.views.as_ref().unwrap();
            inspect_patch(patch, version.unwrap(), add);
            edits = Some(p.edits(patch, !add));
            digest = plan.plan.documents[0].revision.digest();
            (
                elapsed,
                patch.timings.owner_wait_ns,
                None,
                &patch.timings.writes,
                Some(patch),
                Some(&plan.plan.timings),
            )
        } else {
            let deadline = add.then_some(Deadline::Date {
                value: p.window.start(),
            });
            let active = version.map(|v| (p.window, v));
            let start = Instant::now();
            command = p
                .graph
                .submit_command(root, UTC, active, move |cmd| {
                    cmd.try_set_deadline(ROOT, deadline, &digest)
                })?
                .wait()??;
            let elapsed = start.elapsed().as_nanos() as u64;
            digest = command.feedback.revision.digest();
            let patch = command.views().unwrap();
            assert_eq!(patch.is_some(), active.is_some());
            if let Some(patch) = patch {
                assert_eq!(patch.base, version);
                assert_ne!(Some(patch.version), version);
                assert_eq!(patch.calendar.as_ref().unwrap().len(), usize::from(add));
                assert_eq!(patch.timings.committed, 1);
                assert_eq!(patch.timings.external, usize::from(case == Command::Mixed));
                if case == Command::Mixed {
                    assert_eq!(patch.graph[0].1.id, CHILD);
                    assert_eq!(
                        patch.graph[0].1.title,
                        format!("Unit {}/{CHILD}", usize::from(add))
                    );
                }
            }
            (
                elapsed,
                command.owner_wait_ns,
                Some(command.write_ns),
                &command.writes,
                patch,
                None,
            )
        };
        version = view.map(|v| v.version);
        if step >= 2 {
            let row = serde_json::json!({
                "round": round, "units": units, "incremental": incremental, "case": case,
                "sample": step - 2, "total_ns": elapsed, "owner_wait_ns": wait,
                "write_ns": write, "writes": writes, "plan": stages,
                "views": view.map(|v| &v.timings),
            });
            println!("{row}");
        }
    }
    assert_eq!(digest, revision(ROOT)?);
    let verified = p.check()?;
    if let Some(version) = version {
        assert_eq!(version, verified);
    }
    Ok(())
}

#[test]
#[ignore = "release benchmark of strict vs incremental writer preflight, emits JSON lines"]
fn command_stages() -> Result<()> {
    let rounds = std::env::var("MCBTODO_RUNTIME_ROUNDS")
        .unwrap_or_else(|_| "1".into())
        .parse::<usize>()?;
    let samples = std::env::var("MCBTODO_COMMAND_SAMPLES")
        .unwrap_or_else(|_| "16".into())
        .parse::<usize>()?;
    assert!(rounds > 0 && samples > 0);
    for round in 1..=rounds {
        for units in [128, 1024] {
            for case in [
                Command::Deadline,
                Command::Mixed,
                Command::Plan,
                Command::Inactive,
            ] {
                for incremental in [round % 2 == 0, round % 2 == 1] {
                    run_commands(round, units, incremental, case, samples)?;
                }
            }
        }
    }
    Ok(())
}

/// Compare the old headless refresh with the very same watcher hint on
/// the owner's session. Both readers observe the same bytes after each edit.
#[test]
#[ignore = "release timing of headless refresh, emits JSON lines"]
fn background_refresh() -> Result<()> {
    for units in [128, 1024] {
        let mut p = Partition::fixture(0, units, MerosWorkUnitGraph::local_incremental()?)?;
        let root = p.dir.path();
        let mut full = Vault::load(root, UTC)?;
        let first = p.graph.reminders(root, UTC, CaptureMode::Verify)?;
        assert_eq!(first.reminders, project_reminders(&full));
        let path = root.join("projects/test/units/2.md");
        let initial = fs::read_to_string(&path)?;
        let edited = initial.replace("Unit 0/", "Unit 1/");
        let mut last = first.source_revision;
        for step in 0..82 {
            fs::write(&path, if step % 2 == 0 { &edited } else { &initial })?;
            let change = p.watcher.drain_changes()?.unwrap();
            for owner in [step % 2 == 0, step % 2 != 0] {
                let mode = CaptureMode::Watch(change.clone());
                let start = Instant::now();
                let (ns, timings, reminders) = if owner {
                    let update = p.graph.reminders(root, UTC, mode)?;
                    let elapsed = start.elapsed().as_nanos();
                    assert_ne!(update.source_revision, last);
                    last = update.source_revision;
                    (elapsed, update.capture, update.reminders)
                } else {
                    let timings = full.refresh_local(root, UTC)?;
                    let reminders = project_reminders(&full);
                    (start.elapsed().as_nanos(), timings, reminders)
                };
                assert!(reminders.is_empty());
                if step >= 2 {
                    println!(
                        "{}",
                        serde_json::json!({"units":units,"owner":owner,"ns":ns,"timings":timings,"step":step-2})
                    );
                }
            }
        }
        p.check()?;
    }
    Ok(())
}

/// Measure owner round trip separately from capture and query work, without
/// IPC or combined views. The service starts from its usual reminder snapshot.
#[test]
#[ignore = "release timing of small daily queries, emits JSON lines"]
fn daily_stages() -> Result<()> {
    use mcbtodo_application::meros_graph::DailyRequest;
    use mcbtodo_domain::{DailyQuery, DailyResult};
    for units in [128, 1024, 4096] {
        let mut p = Partition::fixture(0, units, MerosWorkUnitGraph::local_incremental()?)?;
        let root = p.dir.path();
        let path = root.join("projects/test/units/2.md");
        let original = fs::read_to_string(&path)?.replace(
            "deadline: null",
            "deadline: {kind: date, value: 2026-12-18}",
        );
        let edited = original.replace("Unit 0/", "Unit 1/");
        fs::write(&path, &original)?;
        let mut published = p
            .graph
            .reminders(root, UTC, CaptureMode::Verify)?
            .source_revision;
        p.watcher.drain_changes()?;
        let target = Id::from_u128(4);
        let actions = [
            (
                "why",
                DailyQuery::Why {
                    target: target.to_string(),
                },
            ),
            (
                "today",
                DailyQuery::Today {
                    date: Some(p.window.start()),
                },
            ),
            ("next", DailyQuery::Next),
            (
                "show",
                DailyQuery::Show {
                    target: target.to_string(),
                },
            ),
            (
                "title",
                DailyQuery::Why {
                    target: format!("Unit 0/{target}"),
                },
            ),
            (
                "external",
                DailyQuery::Why {
                    target: target.to_string(),
                },
            ),
        ];
        for sample in 0..=64 {
            for (case, query) in &actions {
                let changed = *case == "external";
                if changed {
                    fs::write(&path, if sample % 2 == 0 { &edited } else { &original })?;
                }
                let request = DailyRequest {
                    query: query.clone(),
                    version: None,
                    offset: 0,
                    limit: 20,
                };
                let start = Instant::now();
                let hint = p
                    .watcher
                    .drain_changes()?
                    .unwrap_or_else(|| WatchChange::Paths(Default::default()));
                let watch_ns = start.elapsed().as_nanos();
                let update = p
                    .graph
                    .submit_daily(
                        root,
                        UTC,
                        CaptureMode::Watch(hint),
                        request,
                        Some(published),
                        None,
                    )?
                    .wait()??;
                let ns = start.elapsed().as_nanos();
                let page = update.page?;
                assert_eq!(update.subscribers.is_some(), changed);
                assert_eq!(published != update.source_revision, changed);
                published = update.source_revision;
                let current = if (sample % 2 == 0) == changed {
                    "Unit 1/"
                } else {
                    "Unit 0/"
                };
                match page.data {
                    DailyResult::Next { items } => assert!(items[1].title.starts_with(current)),
                    DailyResult::Today { items, .. } => {
                        assert!(items[0].title.starts_with(current))
                    }
                    DailyResult::Show { prerequisites, .. } => {
                        assert!(prerequisites[0].title.starts_with(current))
                    }
                    DailyResult::Why { blockers, .. } => {
                        assert!(blockers[0].title.starts_with(current))
                    }
                    _ => panic!("unexpected response for {case}"),
                }
                println!(
                    "{}",
                    serde_json::json!({"units":units,"case":case,"sample":sample,"ns":ns,"watch_ns":watch_ns,"capture_ns":update.capture_ns,"query_ns":update.query_ns,"parsed":update.capture.parsed,"reads":update.capture.path_reads,"scan_reads":update.capture.scan_reads})
                );
            }
        }
        p.check()?;
    }
    Ok(())
}

/// Page all direct blockers of a broad join, exercising the same target at
/// a single source version. Setup and Vault validation are outside the sample.
#[test]
#[ignore = "release timing of high-degree dependency queries, emits JSON lines"]
fn daily_fan_in() -> Result<()> {
    use mcbtodo_application::meros_graph::DailyRequest;
    use mcbtodo_domain::{DailyQuery, DailyResult};
    for units in [128, 1024, 4096] {
        let p = Partition::fixture(0, units, MerosWorkUnitGraph::local_incremental()?)?;
        let root = p.dir.path();
        let path = root.join(format!("projects/test/units/{units}.md"));
        let incoming = (1..units as u128)
            .map(|i| Id::from_u128(i).to_string())
            .collect::<Vec<_>>()
            .join(",");
        fs::write(
            &path,
            fs::read_to_string(&path)?.replace(
                &format!("depends_on: [{}]", Id::from_u128((units / 2) as u128)),
                &format!("depends_on: [{incoming}]"),
            ),
        )?;
        let published = Some(
            p.graph
                .reminders(root, UTC, CaptureMode::Verify)?
                .source_revision,
        );
        for sample in 0..8 {
            let mut version = None;
            let mut offset = 0;
            let mut query_ns = 0u64;
            let start = Instant::now();
            loop {
                let request = DailyRequest {
                    query: DailyQuery::Why {
                        target: Id::from_u128(units as u128).to_string(),
                    },
                    version,
                    offset,
                    limit: 100,
                };
                let r = p
                    .graph
                    .submit_daily(
                        root,
                        UTC,
                        CaptureMode::Watch(WatchChange::Paths(Default::default())),
                        request,
                        published,
                        None,
                    )?
                    .wait()??;
                let page = r.page?;
                query_ns += r.query_ns;
                version = Some(page.version);
                assert_eq!(page.total as usize, units - 1);
                let DailyResult::Why { blockers, .. } = page.data else {
                    unreachable!()
                };
                assert_eq!(blockers[0].id, Id::from_u128(u128::from(offset) + 1));
                let Some(next) = page.next_offset else {
                    break;
                };
                offset = next;
            }
            println!(
                "{}",
                serde_json::json!({"units":units,"sample":sample,"ns":start.elapsed().as_nanos(),"query_ns":query_ns})
            );
        }
    }
    Ok(())
}
