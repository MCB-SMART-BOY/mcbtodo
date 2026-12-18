//! Linux release probe. Run daily_queries <daemon> <mcb> [128,1024,10000] [12].
//! Both binaries use a new private HOME per size. Socket timings include connection
//! and decoding. CLI timings include process launch through collecting stdout.
//! Socket bytes measure the reassembled response JSON, excluding wire framing.
//! Verification, external edits and two warmup rounds are outside repeated timings.
//! Startup and each action’s first request have one sample each per daemon
//! process. Pass --allow-uncached as the last argument for a baseline build.
use std::{
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use chrono_tz::Tz;
use mcbtodo_application::{project_calendar, project_outline, project_work_unit_graph};
use mcbtodo_domain::{WorkUnitStatus, time::DateSpan};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{
    DailyPage, DailyQuery, DailyResult, ProtocolError, Request, Response, ViewCache, request,
};
use mcbtodo_vault::{Vault, projection::initialize_vault_id};
use serde_json::json;
use uuid::Uuid;

const PROJECT: Uuid = Uuid::from_u128(u128::MAX);
const TASK: Uuid = Uuid::from_u128(u128::MAX - 1);
const ROOT: Uuid = Uuid::from_u128(1);
const TARGET: Uuid = Uuid::from_u128(2);
const TITLE: &str = "实现集合交集";
const DATE: &str = "2026-12-18";

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(bin: &Path, paths: &WorkspacePaths) -> Result<Daemon> {
    let mut daemon = Daemon(
        Command::new(bin)
            .env("HOME", paths.home_dir())
            .env_remove("DBUS_SESSION_BUS_ADDRESS")
            .spawn()?,
    );
    let started = Instant::now();
    // A killed process can leave a stale socket. Wait for a real response,
    // including startup work after bind(), instead of just checking existence.
    loop {
        if let Some(status) = daemon.0.try_wait()? {
            bail!("daemon exited: {status}");
        }
        match request(paths.socket_path(), Request::VaultWatch) {
            Ok(Response::VaultWatch(s)) if s.watching => return Ok(daemon),
            Ok(other) => bail!("expected an active Vault watcher: {other:?}"),
            Err(ProtocolError::Io(e))
                if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
            Err(err) => return Err(err.into()),
        }
        ensure!(
            started.elapsed() < Duration::from_secs(15),
            "daemon startup timed out"
        );
        thread::sleep(Duration::from_micros(500));
    }
}

struct Fixture {
    paths: WorkspacePaths,
    mcb: PathBuf,
    nodes: usize,
    zone: Tz,
    window: DateSpan,
    root_title: String,
    target_revision: String,
}

fn unit(n: u128, title: &str) -> String {
    let id = Uuid::from_u128(n);
    let (before, deadline) = if n == 1 {
        (String::new(), format!("{{kind: date, value: {DATE}}}"))
    } else {
        (Uuid::from_u128(n / 2).to_string(), "null".to_owned())
    };
    format!(
        "---\nschema: mcbtodo.work-unit/v1\nid: {id}\nproject_id: {PROJECT}\nparent_task_id: {TASK}\nstatus: todo\ndeadline: {deadline}\ndepends_on: [{before}]\n---\n# {title}\n"
    )
}

impl Fixture {
    fn create(home: &Path, mcb: &Path, nodes: usize) -> Result<Self> {
        ensure!(nodes >= 5, "the target requires two children");
        let paths = WorkspacePaths::from_home(home.to_owned());
        let zone = paths.initialize_config()?.timezone;
        let root = paths.vault_root();
        initialize_vault_id(&root)?;
        let dir = root.join("projects/test");
        fs::create_dir_all(dir.join("tasks"))?;
        fs::create_dir_all(dir.join("units"))?;
        fs::write(
            dir.join("project.md"),
            format!("---\nschema: mcbtodo.project/v1\nid: {PROJECT}\n---\n# Project\n"),
        )?;
        fs::write(
            dir.join("tasks/task.md"),
            format!(
                "---\nschema: mcbtodo.task/v1\nid: {TASK}\nproject_id: {PROJECT}\n---\n# Task\n"
            ),
        )?;
        let root_title = "Root 000000".to_owned();
        fs::write(dir.join("units/1.md"), unit(1, &root_title))?;
        fs::write(dir.join("units/2.md"), unit(2, TITLE))?;
        for n in 3..=nodes as u128 {
            fs::write(
                dir.join(format!("units/{n}.md")),
                unit(n, &format!("Unit {n}")),
            )?;
        }
        let vault = Vault::load(&root, zone)?;
        let target_revision = vault.revision(TARGET).context("missing target")?.digest();
        let day = DATE.parse()?;
        Ok(Self {
            paths,
            mcb: mcb.to_owned(),
            nodes,
            zone,
            window: DateSpan::new(day, day)?,
            root_title,
            target_revision,
        })
    }

    fn check(&self, cache: &ViewCache) -> Result<()> {
        let vault = Vault::load(&self.paths.vault_root(), self.zone)?;
        ensure!(cache.graph() == project_work_unit_graph(&vault).nodes);
        ensure!(cache.outline() == project_outline(&vault));
        ensure!(cache.calendar() == project_calendar(&vault, self.window)?);
        Ok(())
    }

    fn edit(&mut self, seq: usize) -> Result<()> {
        let dir = self.paths.vault_root().join("projects/test/units");
        self.root_title = format!("Root {seq:06}");
        let tmp = dir.join("root.tmp");
        fs::write(&tmp, unit(1, &self.root_title))?;
        fs::rename(tmp, dir.join("1.md"))?;
        Ok(())
    }

    fn views(&self, cache: &mut ViewCache, case: &str, sample: Option<usize>) -> Result<()> {
        let req = cache.request(self.zone.name(), self.window);
        let (elapsed, reply) = self.socket(req.clone())?;
        let Response::Views { base, rows, .. } = &reply else {
            bail!("unexpected views response: {reply:?}");
        };
        ensure!(*base == cache.version(), "lost the active view baseline");
        ensure!(!rows.is_empty());
        if let Some(i) = sample {
            self.record(
                i,
                "socket",
                case,
                elapsed,
                serde_json::to_vec(&reply)?.len(),
                rows.len(),
            );
        }
        cache.apply(&req, reply)?;
        ensure!(cache.graph().len() == self.nodes);
        ensure!(cache.graph()[0].id == ROOT && cache.graph()[0].title == self.root_title);
        ensure!(cache.calendar().len() == 1 && cache.calendar()[0].title == self.root_title);
        Ok(())
    }

    fn socket(&self, req: Request) -> Result<(Duration, Response)> {
        let path = self.paths.socket_path();
        let start = Instant::now();
        let reply = request(path, req)?;
        Ok((start.elapsed(), reply))
    }

    fn daily(&self, action: &str, case: &str, sample: Option<usize>) -> Result<DailyPage> {
        let target = TARGET.to_string();
        let query = match action {
            "today" => DailyQuery::Today {
                date: Some(self.window.start()),
            },
            "next" => DailyQuery::Next,
            "show" => DailyQuery::Show { target },
            "why" => DailyQuery::Why { target },
            "why_title" => DailyQuery::Why {
                target: TITLE.into(),
            },
            _ => unreachable!(),
        };
        let (elapsed, response) = self.socket(Request::Daily {
            query,
            limit: 50,
            offset: 0,
            version: None,
        })?;
        let bytes = sample
            .map(|_| serde_json::to_vec(&response).map(|v| v.len()))
            .transpose()?;
        let Response::Daily(page) = response else {
            bail!("unexpected daily response: {response:?}");
        };
        self.validate(action, &page)?;
        if let Some((i, bytes)) = sample.zip(bytes) {
            self.record(i, "socket", case, elapsed, bytes, page.total as usize);
        }
        Ok(*page)
    }

    fn validate(&self, action: &str, page: &DailyPage) -> Result<()> {
        ensure!(page.timezone == self.zone.name() && page.next_offset.is_none());
        ensure!(page.total == if action == "show" { 3 } else { 1 });
        match (action, &page.data) {
            ("today", DailyResult::Today { date, items }) => {
                ensure!(*date == self.window.start());
                ensure!(
                    items.len() == 1
                        && items[0].id == ROOT
                        && items[0].title == self.root_title
                        && items[0].on_day(*date, self.zone)
                );
            }
            ("next", DailyResult::Next { items }) => {
                ensure!(
                    items.len() == 1 && items[0].id == ROOT && items[0].title == self.root_title
                );
                ensure!(!items[0].blocked && items[0].status == WorkUnitStatus::Todo);
            }
            (
                "show",
                DailyResult::Show {
                    item,
                    revision,
                    prerequisites,
                    dependents,
                    blocks,
                },
            ) => {
                ensure!(item.id == TARGET && item.title == TITLE && item.blocked);
                ensure!(item.project == "Project" && item.task == "Task" && blocks.is_empty());
                ensure!(*revision == self.target_revision);
                ensure!(
                    prerequisites.len() == 1
                        && prerequisites[0].id == ROOT
                        && prerequisites[0].title == self.root_title
                );
                ensure!(dependents.iter().map(|v| v.id.as_u128()).eq([4, 5]));
            }
            ("why" | "why_title", DailyResult::Why { item, blockers }) => {
                ensure!(item.id == TARGET && item.title == TITLE && item.blocked);
                ensure!(
                    blockers.len() == 1
                        && blockers[0].id == ROOT
                        && blockers[0].title == self.root_title
                );
            }
            _ => bail!("wrong daily reply for {action}: {page:?}"),
        }
        Ok(())
    }

    fn cli(&self, action: &str, case: &str, sample: Option<usize>) -> Result<DailyPage> {
        let mut cmd = Command::new(&self.mcb);
        cmd.env("HOME", self.paths.home_dir())
            .env_remove("DBUS_SESSION_BUS_ADDRESS");
        match action {
            "today" => cmd.args(["today", "--date", DATE]),
            "next" => cmd.arg("next"),
            "show" | "why" => cmd.arg(action).arg(TARGET.to_string()),
            "why_title" => cmd.args(["why", TITLE]),
            _ => unreachable!(),
        };
        cmd.arg("--json");
        let start = Instant::now();
        let out = cmd.output()?;
        let elapsed = start.elapsed();
        ensure!(
            out.status.success(),
            "mcb {action}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let value: serde_json::Value = serde_json::from_slice(&out.stdout)?;
        ensure!(value["schema"] == "mcb.daily/v1" && value["offset"] == 0);
        let page: DailyPage = serde_json::from_value(value)?;
        self.validate(action, &page)?;
        if let Some(i) = sample {
            self.record(
                i,
                "cli",
                case,
                elapsed,
                out.stdout.len(),
                page.total as usize,
            );
        }
        Ok(page)
    }

    fn record(
        &self,
        sample: usize,
        transport: &str,
        case: &str,
        elapsed: Duration,
        bytes: usize,
        rows: usize,
    ) {
        println!(
            "{}",
            json!({"nodes":self.nodes,"sample":sample,"transport":transport,"case":case,"ns":elapsed.as_nanos(),"bytes":bytes,"rows":rows})
        );
    }

    fn same_version(&self, i: usize, expected: Uuid, suffix: &str) -> Result<()> {
        let sample = i.checked_sub(2);
        let mut actions = ["today", "next", "show", "why", "why_title"];
        actions.rotate_left(i % 5);
        for action in actions {
            let case = format!("{action}{suffix}");
            let (first, second) = if i.is_multiple_of(2) {
                (
                    self.daily(action, &case, sample)?,
                    self.cli(action, &case, sample)?,
                )
            } else {
                (
                    self.cli(action, &case, sample)?,
                    self.daily(action, &case, sample)?,
                )
            };
            ensure!(
                first == second && first.version == expected,
                "unchanged results diverged: {case}"
            );
        }
        Ok(())
    }

    fn run(&mut self, samples: usize, mut previous: Uuid) -> Result<Uuid> {
        // Start without an interactive subscriber. Then repeat after attaching
        // a combined view, with two edit/patch cycles for each full reset.
        for active in [false, true] {
            let suffix = if active { "" } else { "_headless" };
            for i in 0..samples + 2 {
                let sample = i.checked_sub(2);
                let mut cache = ViewCache::default();
                if active {
                    self.views(&mut cache, "reset", sample)?;
                    if i == 0 {
                        self.check(&cache)?;
                    }
                }
                self.same_version(i, previous, suffix)?;
                let case = format!("external{suffix}");
                for pass in 0..2 {
                    let seq = usize::from(active) * (samples + 2) + i;
                    self.edit(2 * seq + pass + 1)?;
                    let page = if pass == i % 2 {
                        self.daily("why", &case, sample)?
                    } else {
                        self.cli("why", &case, sample)?
                    };
                    ensure!(page.version != previous, "stale daily version after edit");
                    previous = page.version;
                    if active {
                        self.views(&mut cache, "patch", sample)?;
                    }
                }
                if active && i == samples + 1 {
                    self.check(&cache)?;
                }
            }
        }
        Ok(previous)
    }

    fn probe(&mut self, bin: &Path, samples: usize, allow_uncached: bool) -> Result<()> {
        let cache = self.paths.cache_dir().join("parsed/documents.bin");
        ensure!(!cache.try_exists()?);
        // Every child stops before the next iteration. Recheck identical
        // data, an offline edit of the prerequisite, and a torn cache.
        let mut previous = None;
        for phase in ["startup", "restart", "restart_edited", "restart_corrupt"] {
            if phase == "restart_edited" {
                self.edit(999_999)?;
            }
            if phase == "restart_corrupt" {
                if allow_uncached && !cache.try_exists()? {
                    continue;
                }
                fs::OpenOptions::new()
                    .write(true)
                    .open(&cache)?
                    .set_len(7)?;
            }
            let start_time = Instant::now();
            let _child = start(bin, &self.paths)?;
            let ready = start_time.elapsed();
            let prefix = if phase == "startup" { "first" } else { phase };
            let version = self
                .daily("why", &format!("{prefix}_why"), Some(0))?
                .version;
            ensure!(
                Some(version) != previous,
                "obsolete version reused after restart"
            );
            // Each lazy index is first touched here, separately from warm reads.
            for action in ["today", "next", "show", "why_title"] {
                let page = self.daily(action, &format!("{prefix}_{action}"), Some(0))?;
                ensure!(page.version == version);
            }
            let bytes = match fs::metadata(&cache) {
                Ok(m) if m.is_file() && m.len() > 7 => m.len(),
                Err(e) if allow_uncached && e.kind() == ErrorKind::NotFound => 0,
                _ => bail!("missing or empty parse cache: {}", cache.display()),
            };
            println!(
                "{}",
                json!({"nodes":self.nodes,"sample":0,"transport":"daemon","case":phase,"ns":ready.as_nanos(),"cache_bytes":bytes})
            );
            previous = Some(if phase == "restart_edited" {
                self.run(samples, version)?
            } else {
                self.same_version(0, version, "")?;
                version
            });
        }
        Ok(())
    }
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let daemon = args
        .next()
        .context("expected path to release mcbtodo-daemon")?;
    let mcb = args.next().context("expected path to release mcb")?;
    let sizes = args.next().unwrap_or_else(|| "128,1024,10000".into());
    let samples: usize = args.next().as_deref().unwrap_or("12").parse()?;
    let allow_uncached = match args.next().as_deref() {
        Some("--allow-uncached") => true,
        None => false,
        _ => bail!("unexpected argument"),
    };
    ensure!(samples > 0 && args.next().is_none());
    for size in sizes.split(',') {
        let home = tempfile::tempdir()?;
        let mut fixture = Fixture::create(home.path(), Path::new(&mcb), size.parse()?)?;
        fixture
            .probe(Path::new(&daemon), samples, allow_uncached)
            .with_context(|| format!("daily queries for {size} nodes"))?;
    }
    Ok(())
}
