//! Linux release probe against an independently built daemon with meros-graph.
//! daemon_views <daemon> [bursts=32] [nodes=128] [rounds=1] [cases=quiet,replay,write,external,reset]
//! Uses the normal same-user IPC client, one new connection per request. Only
//! writes to a private test HOME, which is removed after the child exits.
use std::{
    fs,
    path::Path,
    process::{Child, Command},
    sync::{Barrier, mpsc},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use chrono_tz::Tz;
use mcbtodo_application::{project_calendar, project_outline, project_work_unit_graph};
use mcbtodo_domain::time::{DateSpan, Deadline};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{Request, Response, ViewCache, request};
use mcbtodo_vault::{Vault, projection::initialize_vault_id};
use serde_json::json;
use uuid::Uuid;

const PROJECT: Uuid = Uuid::from_u128(u128::MAX);
const UNIT: Uuid = Uuid::from_u128(1);
const CASES: &str = "quiet,replay,write,external,reset";

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn project(title: &str) -> String {
    format!("---\nschema: mcbtodo.project/v1\nid: {PROJECT}\n---\n# {title}\n")
}

fn start(bin: &Path, paths: &WorkspacePaths, nodes: usize) -> Result<Daemon> {
    paths.initialize()?;
    initialize_vault_id(&paths.vault_root())?;
    let dir = paths.vault_root().join("projects/test");
    fs::create_dir_all(dir.join("tasks"))?;
    fs::create_dir_all(dir.join("units"))?;
    fs::write(dir.join("project.md"), project("Test"))?;
    let task = Uuid::from_u128(u128::MAX - 1);
    fs::write(
        dir.join("tasks/task.md"),
        format!("---\nschema: mcbtodo.task/v1\nid: {task}\nproject_id: {PROJECT}\n---\n# Task\n"),
    )?;
    for i in 1..=nodes as u128 {
        let id = Uuid::from_u128(i);
        let parent = if i == 1 {
            String::new()
        } else {
            Uuid::from_u128(i / 2).to_string()
        };
        fs::write(
            dir.join(format!("units/{i}.md")),
            format!(
                "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {PROJECT}\nparent_task_id: {task}\nstatus: todo\ndeadline: null\ndepends_on: [{parent}]\n---\n# Unit {id}\n"
            ),
        )?;
    }
    let mut daemon = Daemon(
        Command::new(bin)
            .arg("serve")
            .env("HOME", paths.home_dir())
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .spawn()?,
    );
    let started = Instant::now();
    while !paths.socket_path().exists() {
        if let Some(status) = daemon.0.try_wait()? {
            bail!("daemon exited: {status}");
        }
        ensure!(
            started.elapsed() < Duration::from_secs(5),
            "daemon startup timed out"
        );
        thread::sleep(Duration::from_millis(5));
    }
    let Response::VaultWatch(status) = request(paths.socket_path(), Request::VaultWatch)? else {
        bail!("no watcher status");
    };
    ensure!(
        status.watching,
        "the probe requires a working Vault watcher"
    );
    Ok(daemon)
}

struct Fixture {
    paths: WorkspacePaths,
    zone: Tz,
    window: DateSpan,
    nodes: usize,
}

impl Fixture {
    fn check(&self, cache: &ViewCache) -> Result<()> {
        let vault = Vault::load(&self.paths.vault_root(), self.zone)?;
        ensure!(cache.graph().len() == self.nodes);
        ensure!(cache.graph() == project_work_unit_graph(&vault).nodes);
        ensure!(cache.outline() == project_outline(&vault));
        ensure!(cache.calendar() == project_calendar(&vault, self.window)?);
        Ok(())
    }

    fn write(&self, cache: &ViewCache) -> Result<u64> {
        let revision = cache
            .outline()
            .iter()
            .find(|row| row.id == UNIT)
            .context("missing unit")?
            .revision
            .clone();
        let deadline = cache.calendar().is_empty().then_some(Deadline::Date {
            value: self.window.start(),
        });
        let command = Request::SetDeadline {
            id: UNIT,
            revision,
            deadline,
        };
        let socket = self.paths.socket_path();
        let start = Instant::now();
        let response = request(socket, command)?;
        let elapsed = ns(start.elapsed());
        ensure!(
            response == Response::DeadlineSet { synced: true },
            "write failed: {response:?}"
        );
        Ok(elapsed)
    }

    fn run(&self, round: usize, case: &str, readers: usize, bursts: usize) -> Result<()> {
        let socket = self.paths.socket_path();
        let mut cache = ViewCache::default();
        let initial = cache.request(self.zone.name(), self.window);
        cache.apply(&initial, request(&socket, initial.clone())?)?;
        self.check(&cache)?;
        let original = cache.request(self.zone.name(), self.window);
        let replay = if case == "replay" {
            self.write(&cache)?;
            let response = request(&socket, original.clone())?;
            cache.apply(&original, response.clone())?;
            self.check(&cache)?;
            Some(response)
        } else {
            None
        };
        let mut stats = Stats::default();
        let barrier = Barrier::new(readers + 1);
        thread::scope(|scope| -> Result<()> {
            let (done, replies) = mpsc::channel();
            let clients: Vec<_> = (0..readers)
                .map(|_| {
                    let (tx, rx) = mpsc::sync_channel(1);
                    let (done, barrier, socket) = (done.clone(), &barrier, &socket);
                    scope.spawn(move || {
                        for command in rx {
                            barrier.wait();
                            let start = Instant::now();
                            let reply = request(socket, command);
                            let _ = done.send((start, Instant::now(), reply));
                        }
                    });
                    tx
                })
                .collect();
            drop(done);
            for i in 0..bursts + 3 {
                let command = match case {
                    "reset" => initial.clone(),
                    "replay" => original.clone(),
                    _ => cache.request(self.zone.name(), self.window),
                };
                let has_date = !cache.calendar().is_empty();
                if case == "external" {
                    let dir = self.paths.vault_root().join("projects/test");
                    fs::write(dir.join("new.tmp"), project(&format!("Edit {i}")))?;
                    fs::rename(dir.join("new.tmp"), dir.join("project.md"))?;
                }
                let write = if case == "write" {
                    self.write(&cache)?
                } else {
                    0
                };
                for client in &clients {
                    client.send(command.clone())?;
                }
                barrier.wait();
                let mut batch = Vec::with_capacity(readers);
                for _ in 0..readers {
                    let (start, end, reply) = replies.recv()?;
                    batch.push((start, end, reply?));
                }
                let response = &batch[0].2;
                let Response::Views {
                    base,
                    version,
                    rows,
                    ..
                } = response
                else {
                    bail!("invalid views response: {response:?}");
                };
                let Request::Views { base: expected, .. } = &command else {
                    unreachable!()
                };
                ensure!(base == expected && rows.is_empty() == (case == "quiet"));
                ensure!(rows.is_empty() == (*base == Some(*version)));
                ensure!(
                    batch.iter().all(|(_, _, r)| r == response),
                    "readers diverged"
                );
                if i >= 3 {
                    stats.record(&batch, write, rows.len());
                }
                if let Some(replay) = &replay {
                    ensure!(response == replay, "previous transition lost");
                } else {
                    if case == "reset" {
                        cache = ViewCache::default();
                    }
                    cache.apply(&command, batch.swap_remove(0).2)?;
                }
                if case == "write" {
                    ensure!(cache.calendar().is_empty() == has_date);
                } else if case == "external" {
                    ensure!(cache.outline()[0].title == format!("Edit {i}"));
                }
            }
            Ok(())
        })?;
        self.check(&cache)?;
        stats.print(round, case, readers, self.nodes);
        Ok(())
    }
}

fn ns(duration: Duration) -> u64 {
    duration.as_nanos() as u64
}

#[derive(Default)]
struct Stats {
    calls: Vec<u64>,
    bursts: Vec<u64>,
    writes: Vec<u64>,
    total: Vec<u64>,
    rows: usize,
}

impl Stats {
    fn record(&mut self, batch: &[(Instant, Instant, Response)], write: u64, rows: usize) {
        self.rows += rows;
        let mut first = batch[0].0;
        let mut last = batch[0].1;
        for (start, end, _) in batch {
            first = first.min(*start);
            last = last.max(*end);
            self.calls.push(ns(*end - *start));
        }
        let burst = ns(last - first);
        self.bursts.push(burst);
        self.writes.push(write);
        self.total.push(write + burst);
    }

    fn print(mut self, round: usize, case: &str, readers: usize, nodes: usize) {
        let pct = |values: &mut [u64]| {
            values.sort_unstable();
            [50, 95].map(|p| values[(values.len() * p).div_ceil(100) - 1])
        };
        let [p50, p95] = pct(&mut self.calls);
        let [b50, b95] = pct(&mut self.bursts);
        let [w50, w95] = pct(&mut self.writes);
        let [t50, t95] = pct(&mut self.total);
        println!(
            "{}",
            json!({
                "round":round, "case":case, "readers":readers, "nodes":nodes,
                "bursts":self.bursts.len(), "rows_per_reader":self.rows, "calls":self.calls.len(),
                "p50_ns":p50, "p95_ns":p95, "burst_p50_ns":b50, "burst_p95_ns":b95,
                "write_p50_ns":w50, "write_p95_ns":w95, "total_p50_ns":t50, "total_p95_ns":t95,
                "reads_per_sec": self.calls.len() as u64 * 1_000_000_000 / self.bursts.iter().sum::<u64>(),
            })
        );
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let binary = args.next().context("expected path to mcbtodo")?;
    let bursts = args.next().as_deref().unwrap_or("32").parse()?;
    let nodes = args.next().as_deref().unwrap_or("128").parse()?;
    let rounds = args.next().as_deref().unwrap_or("1").parse()?;
    let cases = args.next().unwrap_or_else(|| CASES.to_owned());
    ensure!(args.next().is_none() && nodes > 0 && bursts > 0 && rounds > 0);
    for case in cases.split(',') {
        ensure!(CASES.split(',').any(|c| c == case), "unknown case {case}");
    }
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let _daemon = start(Path::new(&binary), &paths, nodes)?;
    let zone = paths.load_config()?.timezone;
    let day = "2026-12-18".parse()?;
    let fixture = Fixture {
        paths,
        zone,
        window: DateSpan::new(day, day)?,
        nodes,
    };
    for round in 1..=rounds {
        for case in cases.split(',') {
            for readers in [1, 4, 8] {
                fixture
                    .run(round, case, readers, bursts)
                    .with_context(|| format!("{case} with {readers} readers, round {round}"))?;
            }
        }
    }
    Ok(())
}
