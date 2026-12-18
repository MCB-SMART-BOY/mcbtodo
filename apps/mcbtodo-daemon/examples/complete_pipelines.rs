//! Linux release probe: complete_pipelines <daemon> <mcb> [32,256,1024,2048] [5]
//! To include the TUI at widths >1500, set MCB_BENCH_WIDE_VIEWS=1.
//! One new HOME and daemon per sample. Timings include process launch, IPC and
//! stdout collection, excluding setup and verification. Pipe cases include BOTH
//! processes. Serial cases launch the same producer, then one show per UUID.
//! Views report socket + decoding and local apply separately. Bytes are stdout
//! (views: reassembled JSON), rows are unlocks, UUIDs, pages or changed rows.
use std::{
    env, fs,
    io::ErrorKind,
    path::Path,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use chrono_tz::Tz;
use mcbtodo_application::{project_calendar, project_outline, project_work_unit_graph};
use mcbtodo_domain::{WorkUnitStatus, time::DateSpan};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{
    DailyPage, DailyResult, DoneReceipt, ProtocolError, Request, Response, ViewCache, request,
};
use mcbtodo_vault::{Vault, VaultStore, projection::initialize_vault_id};
use serde_json::json;
use uuid::Uuid;

const PROJECT: Uuid = Uuid::from_u128(u128::MAX);
const TASK: Uuid = Uuid::from_u128(u128::MAX - 1);
const LAST: Uuid = Uuid::from_u128(u128::MAX - 2);
const COLD: Uuid = Uuid::from_u128(1);
const SINGLE: Uuid = Uuid::from_u128(2);
const CHILD: Uuid = Uuid::from_u128(3);
const HUB: Uuid = Uuid::from_u128(4);
const GATE: Uuid = Uuid::from_u128(5);
const JOIN: Uuid = Uuid::from_u128(6);
const SINK: Uuid = Uuid::from_u128(7);

fn leaf(i: usize) -> Uuid {
    Uuid::from_u128(100 + i as u128)
}

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Sample<'a> {
    paths: WorkspacePaths,
    mcb: &'a Path,
    zone: Tz,
    window: DateSpan,
    width: usize,
    active: bool,
    sample: usize,
}

fn checked(output: Output) -> Result<Vec<u8>> {
    ensure!(
        output.status.success(),
        "mcb {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

fn ids(bytes: &[u8]) -> Result<Vec<Uuid>> {
    std::str::from_utf8(bytes)?
        .lines()
        .map(|s| Ok(s.parse()?))
        .collect()
}

impl<'a> Sample<'a> {
    fn new(home: &Path, mcb: &'a Path, width: usize, sample: usize) -> Result<Self> {
        ensure!(width >= 2);
        let paths = WorkspacePaths::from_home(home.to_owned());
        let zone = paths.initialize_config()?.timezone;
        let root = paths.vault_root();
        initialize_vault_id(&root)?;
        let project = root.join("projects/example");
        let units = project.join("units");
        fs::create_dir_all(&units)?;
        fs::create_dir_all(project.join("tasks"))?;
        fs::write(
            project.join("project.md"),
            format!("---\nschema: mcbtodo.project/v1\nid: {PROJECT}\n---\n# Project\n"),
        )?;
        fs::write(
            project.join("tasks/task.md"),
            format!(
                "---\nschema: mcbtodo.task/v1\nid: {TASK}\nproject_id: {PROJECT}\n---\n# Task\n"
            ),
        )?;
        let day = "2026-12-18".parse()?;
        let unit = |id: Uuid, status: &str, deps: &[Uuid]| {
            let deps = deps
                .iter()
                .map(Uuid::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let deadline = if [HUB, LAST, SINGLE].contains(&id) {
                format!("{{kind: date, value: {day}}}")
            } else {
                "null".to_owned()
            };
            fs::write(
                units.join(format!("{id}.md")),
                format!(
                    "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {PROJECT}\nparent_task_id: {TASK}\nstatus: {status}\ndeadline: {deadline}\ndepends_on: [{deps}]\n---\n# 工作 {}\n",
                    id.as_u128()
                ),
            )
        };
        for id in [COLD, SINGLE, HUB, GATE, LAST] {
            unit(id, "todo", &[])?;
        }
        unit(CHILD, "todo", &[SINGLE])?;
        // Neither the grandchild nor the two non-actionable units may be reported.
        unit(Uuid::from_u128(8), "todo", &[leaf(0)])?;
        unit(Uuid::from_u128(9), "waiting_review", &[HUB])?;
        unit(Uuid::from_u128(10), "cancelled", &[HUB])?;
        let mut incoming = vec![LAST];
        let mut chain = Vec::new();
        for i in 0..width {
            unit(leaf(i), "todo", &[HUB, GATE][..1 + i % 2])?;
            let unrelated = leaf(width + i);
            unit(unrelated, "todo", &chain)?;
            chain = vec![unrelated];
            if i > 0 {
                let finished = leaf(2 * width + i);
                unit(finished, "completed", &[])?;
                incoming.push(finished);
            }
        }
        unit(JOIN, "todo", &incoming)?;
        unit(SINK, "todo", &(0..width).map(leaf).collect::<Vec<_>>())?;
        Ok(Self {
            paths,
            mcb,
            zone,
            window: DateSpan::new(day, day)?,
            width,
            active: width <= 1500 || env::var("MCB_BENCH_WIDE_VIEWS").as_deref() == Ok("1"),
            sample,
        })
    }

    fn command(&self, path: &Path) -> Command {
        let mut cmd = Command::new(path);
        cmd.env("HOME", self.paths.home_dir())
            .env_remove("DBUS_SESSION_BUS_ADDRESS");
        cmd
    }

    fn start(&self, bin: &Path) -> Result<Daemon> {
        let mut daemon = Daemon(self.command(bin).spawn()?);
        let started = Instant::now();
        loop {
            if let Some(status) = daemon.0.try_wait()? {
                bail!("daemon exited: {status}");
            }
            match request(self.paths.socket_path(), Request::VaultWatch) {
                Ok(Response::VaultWatch(s)) if s.watching => return Ok(daemon),
                Ok(other) => bail!("expected an active Vault watcher: {other:?}"),
                Err(ProtocolError::Io(e))
                    if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
                Err(err) => return Err(err.into()),
            }
            ensure!(
                started.elapsed() < Duration::from_secs(30),
                "daemon startup timed out"
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn record(&self, case: &str, elapsed: Duration, bytes: usize, rows: usize) {
        println!(
            "{}",
            json!({
                "sample":self.sample, "width":self.width, "nodes":3*self.width+10,
                "views":self.active && case != "done_first",
                "case":case, "ns":elapsed.as_nanos(), "bytes":bytes, "rows":rows
            })
        );
    }

    fn cli(&self, args: &[&str]) -> Result<Vec<u8>> {
        checked(self.command(self.mcb).args(args).output()?)
            .with_context(|| format!("mcb {args:?}"))
    }

    fn done(&self, case: &str, id: Uuid, expected: &[Uuid]) -> Result<DoneReceipt> {
        let start = Instant::now();
        let out = self.cli(&["done", &id.to_string(), "--json"])?;
        let duration = start.elapsed();
        let value: serde_json::Value = serde_json::from_slice(&out)?;
        ensure!(value["schema"] == "mcb.done/v1");
        let receipt: DoneReceipt = serde_json::from_value(value)?;
        ensure!(receipt.id == id && receipt.title == format!("工作 {}", id.as_u128()));
        ensure!(receipt.completed == (case != "retry"));
        ensure!(receipt.event_id.is_some() == receipt.completed && receipt.projection_updated);
        ensure!(
            receipt
                .unlocked
                .iter()
                .map(|u| u.id)
                .eq(expected.iter().copied()),
            "incorrect direct unlocks for {case}"
        );
        ensure!(
            receipt
                .unlocked
                .iter()
                .all(|u| u.title == format!("工作 {}", u.id.as_u128()))
        );
        self.record(case, duration, out.len(), expected.len());
        Ok(receipt)
    }

    fn views(&self, cache: &mut ViewCache, case: &str) -> Result<()> {
        let req = cache.request(self.zone.name(), self.window);
        let path = self.paths.socket_path();
        let start = Instant::now();
        let reply = request(path, req.clone())?;
        let elapsed = start.elapsed();
        let Response::Views { base, rows, .. } = &reply else {
            bail!("unexpected views reply: {reply:?}");
        };
        ensure!(
            *base == cache.version() && !rows.is_empty(),
            "lost view patch for {case}"
        );
        let count = rows.len();
        self.record(case, elapsed, serde_json::to_vec(&reply)?.len(), count);
        let start = Instant::now();
        cache.apply(&req, reply)?;
        self.record(&format!("{case}_apply"), start.elapsed(), 0, count);
        Ok(())
    }

    fn reload(&self, cache: &ViewCache) -> Result<Vault> {
        let vault = Vault::load(&self.paths.vault_root(), self.zone)?;
        if cache.version().is_some() {
            ensure!(cache.graph() == project_work_unit_graph(&vault).nodes);
            ensure!(cache.outline() == project_outline(&vault));
            ensure!(cache.calendar() == project_calendar(&vault, self.window)?);
        }
        Ok(vault)
    }

    // Connect stdout directly to stdin so both processes can run concurrently.
    // Drain the consumer before waiting on the producer, including large pipes.
    fn pipe(&self, from: &[&str], to: &[&str]) -> Result<Vec<u8>> {
        let mut producer = self
            .command(self.mcb)
            .args(from)
            .stdout(Stdio::piped())
            .spawn()?;
        let input = producer.stdout.take().context("expected pipe")?;
        let result = self.command(self.mcb).args(to).stdin(input).output();
        let status = producer.wait()?;
        let out = checked(result?)?;
        ensure!(status.success(), "mcb {from:?} failed: {status}");
        Ok(out)
    }

    fn read(&self, case: &str, from: &[&str], to: &[&str], rows: usize) -> Result<Vec<u8>> {
        let start = Instant::now();
        let out = if to.is_empty() {
            self.cli(from)?
        } else {
            self.pipe(from, to)?
        };
        self.record(case, start.elapsed(), out.len(), rows);
        Ok(out)
    }

    fn compare_pipes(&self, rows: usize) -> Result<()> {
        let from = ["next", "--ids", "--limit", "32"];
        let mut serial = Vec::new();
        let mut batch = Vec::new();
        for single in [
            self.sample.is_multiple_of(2),
            !self.sample.is_multiple_of(2),
        ] {
            if single {
                let start = Instant::now();
                let input = self.cli(&from)?;
                for id in std::str::from_utf8(&input)?.lines() {
                    serial.extend(self.cli(&["show", id, "--json"])?);
                }
                self.record("serial_show_32", start.elapsed(), serial.len(), rows);
            } else {
                batch = self.read("pipe_show_32", &from, &["show", "--stdin", "--json"], rows)?;
            }
        }
        ensure!(
            serial == batch && std::str::from_utf8(&batch)?.lines().count() == rows,
            "serial and batched output differ"
        );
        Ok(())
    }

    /// Replay against the identical settled Vault after the live probe.
    /// Separate nested owner work from local frame encoding and decoding.
    #[cfg(feature = "meros-graph")]
    fn replay_batch(&self, ready: &[Uuid]) -> Result<()> {
        use mcbtodo_application::{MerosWorkUnitGraph, meros_graph::DailyRequest};
        use mcbtodo_domain::{DailyBatchKind, DailyQuery};
        use mcbtodo_protocol::wire;
        use mcbtodo_vault::{CaptureMode, WatchChange};

        let root = self.paths.vault_root();
        let service = MerosWorkUnitGraph::local_incremental()?;
        let published = service
            .reminders(&root, self.zone, CaptureMode::Verify)?
            .source_revision;
        for (case, kind) in [
            ("owner_show", DailyBatchKind::Show),
            ("owner_summary", DailyBatchKind::Summary),
            ("owner_why", DailyBatchKind::Why),
        ] {
            let (mut calls, mut produced, mut received, mut bytes) = (0, 0, 0, 0);
            let (mut capture, mut query_ns, mut encode, mut decode) = (0, 0, 0, 0);
            let mut version = None;
            let start = Instant::now();
            for chunk in ready.chunks(100) {
                let query = DailyQuery::Batch {
                    kind,
                    targets: chunk.iter().map(ToString::to_string).collect(),
                    limit: 50,
                    offset: 0,
                };
                let mut offset = 0;
                loop {
                    calls += 1;
                    let answer = service
                        .submit_daily(
                            &root,
                            self.zone,
                            CaptureMode::Watch(WatchChange::Paths(Default::default())),
                            DailyRequest {
                                query: query.clone(),
                                offset,
                                limit: chunk.len() as u16,
                                version,
                            },
                            Some(published),
                            None,
                        )?
                        .wait()??;
                    ensure!(
                        answer.capture.scans == 0
                            && answer.capture.parsed == 0
                            && answer.subscribers.is_none()
                    );
                    capture += answer.capture_ns;
                    query_ns += answer.query_ns;
                    let page = answer.page?;
                    produced += page.data.rows();
                    let mut frames = vec![];
                    let lap = Instant::now();
                    wire::write_daily(&mut frames, page)?;
                    encode += lap.elapsed().as_nanos();
                    bytes += frames.len();
                    let lap = Instant::now();
                    let mut reader = frames.as_slice();
                    let Response::Daily(page) = wire::read_reply(&mut reader)? else {
                        bail!("bad batch")
                    };
                    ensure!(reader.is_empty());
                    decode += lap.elapsed().as_nanos();
                    version = Some(page.version);
                    received += page.data.rows();
                    let Some(next) = page.next_offset else { break };
                    offset = next;
                }
            }
            let ns = start.elapsed().as_nanos();
            ensure!(received == ready.len());
            println!(
                "{}",
                json!({"case":case,"width":self.width,"sample":self.sample,"nodes":3*self.width+10,
                "views":false,"ns":ns,"requests":calls,"produced":produced,"rows":received,"bytes":bytes,
                "capture_ns":capture,"query_ns":query_ns,"encode_ns":encode,"decode_ns":decode})
            );
        }
        Ok(())
    }

    fn run(&self, daemon: &Path) -> Result<()> {
        let child = self.start(daemon)?;
        let cold = self.done("done_first", COLD, &[])?;
        let mut cache = ViewCache::default();
        // Above ~1.6k links one graph row exceeds a 64 KiB frame. Opt in
        // to those rows separately to measure the cost of fragmentation.
        if self.active {
            self.views(&mut cache, "reset")?;
        }
        let next = ["next", "--ids"];
        let ready = ids(&self.cli(&next)?)?;
        ensure!(ready == [SINGLE, HUB, GATE, leaf(self.width), LAST]);
        let single = self.done("done_single", SINGLE, &[CHILD])?;
        if self.active {
            self.views(&mut cache, "patch_single")?;
        }
        let why = ["why", "--stdin", "--json"];
        let join = JOIN.to_string();
        let before = self.read("why_fanin", &["why", &join, "--ids"], &[], 1)?;
        ensure!(ids(&before)? == [LAST]);
        let last = self.done("done_fanin", LAST, &[JOIN])?;
        if self.active {
            self.views(&mut cache, "patch_fanin")?;
        }
        ensure!(self.cli(&["why", &join, "--ids"])?.is_empty());
        let even: Vec<_> = (0..self.width).step_by(2).map(leaf).collect();
        let hub = self.done("done_fanout", HUB, &even)?;
        if self.active {
            self.views(&mut cache, "patch_fanout")?;
        }
        let retry = self.done("retry", HUB, &[])?;
        ensure!(hub.revision == retry.revision);
        let vault = self.reload(&cache)?;
        for receipt in [&cold, &single, &last, &hub] {
            ensure!(
                vault
                    .revision(receipt.id)
                    .context("missing revision")?
                    .digest()
                    == receipt.revision
            );
        }
        let leaves: Vec<_> = (0..self.width).map(leaf).collect();
        let blocked = self.read(
            "pipe_why_blocked",
            &["why", &SINK.to_string(), "--ids"],
            &why,
            self.width,
        )?;
        verify(&blocked, &leaves, &vault, "why")?;

        let odd: Vec<_> = (1..self.width).step_by(2).map(leaf).collect();
        let gate = GATE.to_string();
        let unlocked = self.read("done_ids", &["done", &gate, "--ids"], &[], odd.len())?;
        ensure!(ids(&unlocked)? == odd);
        if self.active {
            self.views(&mut cache, "patch_gate")?;
        }
        ensure!(self.cli(&["done", &gate, "--ids"])?.is_empty());
        let vault = self.reload(&cache)?;
        let ready: Vec<_> = vault.task_graph().actionable_units().collect();
        ensure!(ready.len() == self.width + 3);
        let output = self.read("next_ids", &next, &[], ready.len())?;
        ensure!(ids(&output)? == ready);
        for (case, action, to) in [
            ("pipe_show", "show", &["show", "--stdin", "--json"][..]),
            (
                "pipe_summary",
                "summary",
                &["show", "--stdin", "--summary", "--json"][..],
            ),
            ("pipe_why", "why", &why[..]),
        ] {
            let out = self.read(case, &next, to, ready.len())?;
            verify(&out, &ready, &vault, action)?;
        }
        self.compare_pipes(ready.len().min(32))?;
        drop(child);
        #[cfg(feature = "meros-graph")]
        self.replay_batch(&ready)?;
        let events =
            VaultStore::new(self.paths.vault_root(), self.zone).work_unit_completed_events()?;
        ensure!(
            events
                .iter()
                .map(|e| e.work_unit_id)
                .eq([COLD, SINGLE, LAST, HUB, GATE])
        );
        for (receipt, event) in [cold, single, last, hub].iter().zip(events) {
            ensure!(receipt.event_id == Some(event.event_id));
        }
        Ok(())
    }
}

fn verify(bytes: &[u8], expected: &[Uuid], vault: &Vault, action: &str) -> Result<()> {
    let graph = vault.task_graph();
    let mut lines = std::str::from_utf8(bytes)?.lines();
    let mut version = None;
    for &id in expected {
        let line = lines.next().context("missing batch row")?;
        let page: DailyPage = serde_json::from_str(line)?;
        ensure!(*version.get_or_insert(page.version) == page.version);
        let unit = vault.work_unit(id).context("missing unit")?;
        let incoming = graph.prerequisites(id).context("missing prerequisites")?;
        let (item, total) = match (action, page.data) {
            ("why", DailyResult::Why { item, blockers }) => {
                let unmet: Vec<_> = incoming
                    .iter()
                    .copied()
                    .filter(|dep| {
                        vault.work_unit(*dep).unwrap().data.status != WorkUnitStatus::Completed
                    })
                    .collect();
                ensure!(
                    blockers
                        .iter()
                        .map(|b| b.id)
                        .eq(unmet.iter().take(50).copied())
                );
                (item, unmet.len())
            }
            (
                "show",
                DailyResult::Show {
                    item,
                    revision,
                    blocks,
                    prerequisites,
                    dependents,
                },
            ) => {
                ensure!(blocks.is_empty() && revision == vault.revision(id).unwrap().digest());
                let outgoing = graph.dependents(id);
                ensure!(
                    prerequisites
                        .iter()
                        .map(|u| u.id)
                        .eq(incoming.iter().take(50).copied())
                );
                ensure!(
                    dependents
                        .iter()
                        .map(|u| u.id)
                        .eq(outgoing.iter().take(50 - prerequisites.len()).copied())
                );
                (item, incoming.len() + outgoing.len())
            }
            ("summary", DailyResult::Summary { item }) => (item, 1),
            _ => bail!("unexpected page for {action}"),
        };
        ensure!(page.total as usize == total && page.next_offset == (total > 50).then_some(50));
        ensure!(item.id == id && item.title == unit.title && item.status == unit.data.status);
        ensure!(item.blocked == graph.blocked(id) && item.deadline == unit.data.deadline);
    }
    ensure!(lines.next().is_none(), "extra batch rows");
    Ok(())
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let daemon = args.next().context("expected path to mcbtodo-daemon")?;
    let mcb = args.next().context("expected path to mcb")?;
    let widths = args.next().unwrap_or_else(|| "32,256,1024,2048".into());
    let samples: usize = args.next().as_deref().unwrap_or("5").parse()?;
    ensure!(samples > 0 && args.next().is_none());
    for width in widths.split(',') {
        let width = width.parse()?;
        for sample in 0..samples {
            let home = tempfile::tempdir()?;
            Sample::new(home.path(), Path::new(&mcb), width, sample)?
                .run(Path::new(&daemon))
                .with_context(|| format!("width {width}, sample {sample}"))?;
        }
    }
    Ok(())
}
