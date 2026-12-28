//! Linux release probe, one JSON line per validated response. All modes use
//! independent scratch copies. Timings include real response frames in memory,
//! excluding socket transport, debounce, test edits and reference assertions.
use anyhow::{Context, Result, ensure};
use chrono_tz::Asia::Shanghai;
use mcbtodo_application::{
    MerosWorkUnitGraph, ReminderSummary, meros_graph::GraphTimings, project_calendar,
    project_outline, project_reminders, project_work_unit_graph, work_unit_completion_context,
};
use mcbtodo_domain::{
    CalendarItem, Id, OutlineItem, WorkUnitGraphNode,
    time::{DateSpan, Deadline},
};
use mcbtodo_protocol::{Response, ViewCache, view_patch, wire};
use mcbtodo_vault::{
    CaptureMode, PlanChange, PlanEdit, PlanTimings, Vault, VaultWatcher, WatchChange, projection,
};
use serde::Serialize;
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

const MODES: [&str; 4] = ["independent", "shared", "verified_delta", "delta"];
const FIXTURES: [(&str, usize); 4] = [
    ("demo", 0),
    ("rust-os", 0),
    ("synthetic-128", 126),
    ("synthetic-1024", 1022),
];
const FIRST: &str = "30000000-0000-4000-8000-000000000001";
const SECOND: &str = "30000000-0000-4000-8000-000000000002";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let trials: usize = args.next().unwrap_or_else(|| "5".into()).parse()?;
    let mode = args.next().unwrap_or_else(|| "all".into());
    let fixture = args.next().unwrap_or_else(|| "all".into());
    ensure!(
        trials > 0
            && args.next().is_none()
            && (mode == "all" || MODES.contains(&mode.as_str()))
            && (fixture == "all" || FIXTURES.iter().any(|(name, _)| *name == fixture)),
        "usage: vault_views [trials] [all|independent|shared|verified_delta|delta] [all|demo|rust-os|synthetic-128|synthetic-1024]"
    );
    for trial in 0..trials {
        for (name, extra) in FIXTURES {
            if fixture != "all" && fixture != name {
                continue;
            }
            // Rotate order to avoid always measuring one implementation first.
            for i in 0..MODES.len() {
                let selected = MODES[(i + trial) % MODES.len()];
                if mode == "all" || mode == selected {
                    run(trial, name, extra, selected)
                        .with_context(|| format!("{name}/{selected}/{trial}"))?;
                }
            }
        }
    }
    Ok(())
}

fn copy_dir(src: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let path = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &path)?;
        } else {
            fs::copy(entry.path(), path)?;
        }
    }
    Ok(())
}

fn unit(i: usize, task: &str) -> String {
    let dep = if i <= 2 {
        FIRST.to_owned()
    } else {
        format!("31000000-0000-4000-8000-{:012}", i / 2)
    };
    format!(
        "---\nschema: mcbtodo.work-unit/v1\nid: 31000000-0000-4000-8000-{i:012}\nproject_id: 10000000-0000-4000-8000-000000000001\nparent_task_id: {task}\nstatus: todo\npriority: normal\ndepends_on: [{dep}]\n---\n# Generated {i}\n"
    )
}

fn run(trial: usize, name: &str, extra: usize, mode: &str) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let (fixture, project, second_file, task) = if name == "rust-os" {
        (
            "vault",
            "rust-os",
            "mapping.md",
            "20000000-0000-4000-8000-000000000001",
        )
    } else {
        (
            "projection-vault",
            "demo",
            "implement.md",
            "02051d37-d7d9-4331-88f5-ce38a1a36f05",
        )
    };
    copy_dir(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(fixture),
        root,
    )?;
    projection::initialize_vault_id(root)?;
    let units = root.join("projects").join(project).join("units");
    let generated = |i| units.join(format!("generated-{i}.md"));
    for i in 1..=extra {
        fs::write(generated(i), unit(i, task))?;
    }
    let start = Instant::now();
    let watcher = VaultWatcher::new(root)?;
    let register_ns = ns(start);
    let mut probe = Probe {
        root,
        mode,
        name,
        trial,
        watcher,
        register_ns,
        window: DateSpan::new("2026-11-01".parse()?, "2026-12-31".parse()?)?,
        service: MerosWorkUnitGraph::new()?,
        cache: ViewCache::default(),
        legacy: Legacy::default(),
        reminders: vec![],
    };
    let first = FIRST.parse::<Id>()?;
    let second = SECOND.parse::<Id>()?;
    let commands = probe.service.commands(root, Shanghai);
    probe.measure("cold", 0, 0)?;
    let vault = probe.measure("quiet", 0, 0)?;
    let deadline = Some(Deadline::Date {
        value: "2026-12-18".parse()?,
    });
    let rev = vault.revision(first).unwrap().clone();
    let start = Instant::now();
    commands.set_deadline(first, deadline, rev)?;
    probe.measure("app_deadline", 1, ns(start))?;
    let vault = probe.measure("deadline_echo", 0, 0)?;
    ensure!(vault.deadline(first) == Some(deadline));
    let rev = vault.revision(second).unwrap().clone();
    let start = Instant::now();
    let edited = commands.set_deadline(second, deadline, rev)?;
    commands.set_deadline(second, None, edited.revision)?;
    probe.measure("app_twice", 1, ns(start))?;
    probe.measure("twice_echo", 0, 0)?;

    let first_file = units.join("read-spec.md");
    let before = fs::read_to_string(&first_file)?;
    let after = before
        .replace("Read Specification", "Test Specification")
        .replace("阅读", "温习");
    ensure!(before != after && before.len() == after.len());
    let mtime = fs::metadata(&first_file)?.modified()?;
    fs::write(&first_file, &after)?;
    fs::File::options()
        .write(true)
        .open(&first_file)?
        .set_modified(mtime)?;
    ensure!(fs::metadata(&first_file)?.modified()? == mtime);
    probe.measure("external_title", 1, 0)?;
    fs::write(
        &first_file,
        after.replace("status: completed", "status: todo"),
    )?;
    let vault = probe.measure("external_reopen", 1, 0)?;
    ensure!(vault.task_graph().blocked(second));
    let context = work_unit_completion_context(&vault, first).context("missing first unit")?;
    let start = Instant::now();
    commands.complete_work_unit(context, &[], |_, _| Ok(()))?;
    let vault = probe.measure("app_complete", 1, ns(start))?;
    ensure!(!vault.task_graph().blocked(second));
    probe.measure("complete_echo", 0, 0)?;

    let second_file = units.join(second_file);
    let before = fs::read_to_string(&second_file)?;
    let after = before.replace("status: in_progress", "status: completed");
    ensure!(before != after);
    fs::write(&second_file, &after)?;
    fs::write(&second_file, format!("{after}\nFollow-up notes.\n"))?;
    probe.measure("external_twice", 1, 0)?;
    let count = (extra + 2) / 10;
    if count > 0 {
        for i in 1..=count {
            fs::write(
                generated(i),
                unit(i, task).replace("status: todo", "status: completed"),
            )?;
        }
        probe.measure("batch", count, 0)?;
    }
    let removed = after.replace(&format!("[{FIRST}]"), "[]");
    ensure!(removed != after);
    fs::write(&second_file, &removed)?;
    probe.measure("edge_remove", 1, 0)?;
    fs::write(generated(0), unit(0, task))?;
    probe.measure("add", 1, 0)?;
    let alternate = if name == "rust-os" {
        "02051d37-d7d9-4331-88f5-ce38a1a36f05"
    } else {
        "f9ecb4cd-b6d7-5f33-b4fa-c7a9d22d066a"
    };
    fs::write(generated(0), unit(0, alternate))?;
    probe.measure("reparent", 1, 0)?;
    let renamed = units.join("renamed.md");
    fs::rename(generated(0), &renamed)?;
    probe.measure("rename", 1, 0)?;
    fs::remove_file(renamed)?;
    probe.measure("delete", 1, 0)?;

    // Reject a malformed edit, then recover after the file is repaired.
    fs::write(&second_file, "invalid")?;
    probe.reject_invalid()?;
    fs::write(&second_file, &before)?;
    probe.measure("recover", 1, 0)?;

    // Include a real creation, its echo and a content-only edit of a
    // non-graph document in the same continuous session.
    let reminder = Id::from_u128(0x50000000_0000_4000_8000_000000000099);
    let start = Instant::now();
    let created = commands.try_create_one_time_reminder(
        reminder,
        Some(second),
        "2026-12-26T09:00:00+08:00".parse()?,
        "One reminder".into(),
    )?;
    probe.measure("app_reminder", 1, ns(start))?;
    probe.measure("reminder_echo", 0, 0)?;
    let text = fs::read_to_string(&created.path)?;
    fs::write(&created.path, text.replace("One reminder", "New reminder"))?;
    let mut vault = probe.measure("external_reminder", 1, 0)?;
    // Compare identical end states. Restore the exact original Markdown
    // between runs, including formatting, before timing the next method.
    let mut targets = vec![first, second];
    for i in 1..=extra.min(14) {
        targets.push(format!("31000000-0000-4000-8000-{i:012}").parse()?);
    }
    let due = Some(Deadline::Date {
        value: "2026-12-29".parse()?,
    });
    let mut sizes = vec![2];
    if targets.len() == 16 {
        sizes.push(16);
    }
    for size in sizes {
        let targets = &targets[..size];
        let originals = targets
            .iter()
            .map(|&id| {
                let path = vault.source(id).unwrap();
                Ok((path.to_owned(), fs::read(path)?))
            })
            .collect::<Result<Vec<_>>>()?;
        for batch in [trial.is_multiple_of(2), !trial.is_multiple_of(2)] {
            let edits = targets
                .iter()
                .map(|&id| PlanEdit {
                    id,
                    expected_revision: vault.revision(id).unwrap().digest(),
                    changes: vec![PlanChange::Deadline(due)],
                })
                .collect::<Vec<_>>();
            let start = Instant::now();
            let mut stages = Vec::new();
            if batch {
                stages.push(commands.apply_plan(edits)?.timings);
            } else {
                for edit in edits {
                    stages.push(commands.apply_plan(vec![edit])?.timings);
                }
            }
            let elapsed = ns(start);
            let label = if batch { "plan" } else { "separate" };
            let changed = probe.measured(&format!("app_{label}_{size}"), size, elapsed, stages)?;
            ensure!(targets.iter().all(|&id| changed.deadline(id) == Some(due)));
            probe.measure(&format!("{label}_{size}_echo"), 0, 0)?;
            for (path, bytes) in &originals {
                fs::write(path, bytes)?;
            }
            let original = probe.measure(&format!("{label}_{size}_restore"), size, 0)?;
            ensure!(original.has_same_documents(&vault));
            vault = original;
        }
    }
    // Reversing this edge in input order would transiently create a cycle.
    let edits = vec![
        PlanEdit {
            id: first,
            expected_revision: vault.revision(first).unwrap().digest(),
            changes: vec![
                PlanChange::DependsOn(vec![second]),
                PlanChange::Deadline(due),
            ],
        },
        PlanEdit {
            id: second,
            expected_revision: vault.revision(second).unwrap().digest(),
            changes: vec![
                PlanChange::DependsOn(vec![]),
                PlanChange::ParentTask(alternate.parse()?),
            ],
        },
    ];
    let start = Instant::now();
    let plan = commands.apply_plan(edits)?;
    let elapsed = ns(start);
    ensure!(
        plan.timings.candidates == 2
            && plan.timings.graph_builds == 0
            && plan.timings.edge_edits == 2
    );
    let changed = probe.measured("app_edge_flip", 2, elapsed, vec![plan.timings])?;
    ensure!(changed.work_unit(first).unwrap().data.depends_on == [second]);
    ensure!(changed.work_unit(second).unwrap().data.parent_task_id == alternate.parse::<Id>()?);
    probe.measure("edge_flip_echo", 0, 0)?;
    Ok(())
}

#[derive(Default)]
struct Legacy {
    watched: Option<Vault>,
    graph: Vec<WorkUnitGraphNode>,
    outline: Vec<OutlineItem>,
    calendar: Vec<CalendarItem>,
}

struct Probe<'a> {
    root: &'a Path,
    mode: &'a str,
    name: &'a str,
    trial: usize,
    window: DateSpan,
    watcher: VaultWatcher,
    register_ns: u64,
    service: MerosWorkUnitGraph,
    cache: ViewCache,
    legacy: Legacy,
    reminders: Vec<ReminderSummary>,
}

#[derive(Default, Serialize)]
struct Sample {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    plans: Vec<PlanTimings>,
    watch_ns: u64,
    watch_paths: usize,
    rescan: bool,
    server_ns: u64,
    outline_load_ns: u64,
    calendar_load_ns: u64,
    refresh_ns: u64,
    encode_ns: u64,
    decode_apply_ns: u64,
    search_ns: u64,
    graph_rows: usize,
    outline_rows: usize,
    calendar_rows: usize,
    reminder_rows: usize,
    wire_rows: usize,
    wire_bytes: usize,
    reset: bool,
    stages: GraphTimings,
    outline_load: projection::CaptureTimings,
    calendar_load: projection::CaptureTimings,
    watch_load: projection::CaptureTimings,
}

fn ns(start: Instant) -> u64 {
    start.elapsed().as_nanos() as u64
}

// A fixed client-side substring query on the delivered outline. The TUI's
// interactive fuzzy ranker is outside this protocol probe.
fn search(rows: &[OutlineItem]) -> Vec<Id> {
    rows.iter()
        .filter(|row| row.title.to_lowercase().contains("test"))
        .map(|row| row.id)
        .collect()
}

impl Probe<'_> {
    fn capture_mode(&mut self, case: &str, sample: &mut Sample) -> Result<CaptureMode> {
        if case == "cold" {
            return Ok(CaptureMode::Verify);
        }
        if case.starts_with("app_") {
            return Ok(if self.mode == "delta" {
                CaptureMode::Committed
            } else {
                CaptureMode::Verify
            });
        }
        let start = Instant::now();
        let changes = self.watcher.drain_changes()?;
        sample.watch_ns = ns(start);
        ensure!(
            case == "quiet" || changes.is_some(),
            "watcher missed {case}"
        );
        let changes = changes.unwrap_or_else(|| WatchChange::Paths(Default::default()));
        match &changes {
            WatchChange::Paths(paths) => sample.watch_paths = paths.len(),
            WatchChange::Rescan => sample.rescan = true,
        }
        Ok(if self.mode == "delta" {
            CaptureMode::Watch(changes)
        } else {
            CaptureMode::Verify
        })
    }

    fn reject_invalid(&mut self) -> Result<()> {
        ensure!(Vault::load(self.root, Shanghai).is_err());
        let mode = self.capture_mode("invalid", &mut Sample::default())?;
        if self.mode == "independent" {
            ensure!(self.service.query_profiled(self.root, Shanghai).is_err());
            ensure!(
                self.legacy
                    .watched
                    .as_mut()
                    .unwrap()
                    .refresh_local(self.root, Shanghai)
                    .is_err()
            );
        } else {
            ensure!(
                self.service
                    .views(self.root, Shanghai, self.window, self.cache.version(), mode)
                    .is_err()
            );
        }
        Ok(())
    }

    fn measure(&mut self, case: &str, changed: usize, write_ns: u64) -> Result<Vault> {
        self.measured(case, changed, write_ns, vec![])
    }
    fn measured(
        &mut self,
        case: &str,
        changed: usize,
        write_ns: u64,
        plans: Vec<PlanTimings>,
    ) -> Result<Vault> {
        let start = Instant::now();
        let mut sample = Sample {
            plans,
            ..Default::default()
        };
        let mode = self.capture_mode(case, &mut sample)?;
        let (graph, outline, calendar) = if self.mode == "independent" {
            self.independent(&mut sample)?;
            (
                self.legacy.graph.as_slice(),
                self.legacy.outline.as_slice(),
                self.legacy.calendar.as_slice(),
            )
        } else {
            self.combined(&mut sample, mode)?;
            (
                self.cache.graph(),
                self.cache.outline(),
                self.cache.calendar(),
            )
        };
        let search_start = Instant::now();
        let hits = search(outline);
        sample.search_ns = ns(search_start);
        let query_ns = ns(start);

        // All parity checks run after stopping timers, against a fresh native load.
        let vault = Vault::load(self.root, Shanghai)?;
        ensure!(
            graph == project_work_unit_graph(&vault).nodes,
            "graph mismatch: {case}"
        );
        let expected = project_outline(&vault);
        ensure!(outline == expected, "outline mismatch: {case}");
        ensure!(hits == search(&expected), "search mismatch: {case}");
        ensure!(
            calendar == project_calendar(&vault, self.window)?,
            "calendar mismatch: {case}"
        );
        ensure!(
            self.reminders == project_reminders(&vault),
            "reminder mismatch: {case}"
        );
        if let Some(watched) = &self.legacy.watched {
            ensure!(watched.has_same_documents(&vault));
        }
        let all = [
            &sample.stages.writes,
            &sample.stages.vault,
            &sample.outline_load,
            &sample.calendar_load,
            &sample.watch_load,
        ];
        let reads: usize = all.iter().map(|t| t.scan_reads + t.path_reads).sum();
        let parsed: usize = all.iter().map(|t| t.parsed).sum();
        let guards: usize = sample.plans.iter().map(|p| p.guard_reads).sum();
        let candidates: usize = sample.plans.iter().map(|p| p.candidates).sum();
        if !sample.plans.is_empty() && self.mode == "delta" {
            ensure!(sample.stages.writes.scans == sample.plans.len());
            ensure!(sample.stages.publications == sample.plans.len());
            ensure!(
                sample.stages.writes.reused_edits + sample.stages.vault.reused_edits == changed
            );
            ensure!(sample.stages.vault.scans == 0 && parsed == 0 && candidates == changed);
            if case == "app_edge_flip" {
                ensure!(
                    sample.stages.vault.graph_reused == 1 && sample.stages.vault.graph_builds == 0
                );
            }
        }
        let mut output = serde_json::to_value(&sample)?;
        output.as_object_mut().unwrap().extend(json!({
            "plan_guard_reads":guards,"plan_candidates":candidates,"capture_reads":reads,"capture_parsed":parsed,"trial":self.trial,"fixture":self.name,"case":case,"mode":self.mode,
            "nodes":graph.len(),"outline":outline.len(),"calendar":calendar.len(),"reminders":self.reminders.len(),
            "hits":hits.len(),"changed":changed,"write_ns":write_ns,"query_ns":query_ns,
            "total_ns":write_ns+query_ns,"register_ns":if case=="cold"{self.register_ns}else{0},
            "capture_ns":sample.stages.capture_ns+sample.outline_load_ns+sample.calendar_load_ns+sample.refresh_ns,
        }).as_object().unwrap().clone());
        println!("{output}");
        Ok(vault)
    }

    fn independent(&mut self, s: &mut Sample) -> Result<()> {
        let start = Instant::now();
        let (query, timings) = self.service.query_profiled(self.root, Shanghai)?;
        s.stages = timings.context("unexpected Vault fallback")?;
        let t = Instant::now();
        let (outline_source, stats) = Vault::load_profiled(self.root, Shanghai)?;
        s.outline_load = stats;
        s.outline_load_ns = ns(t);
        let t = Instant::now();
        let outline = project_outline(&outline_source);
        s.stages.outline_ns = ns(t);
        let t = Instant::now();
        let (calendar_source, stats) = Vault::load_profiled(self.root, Shanghai)?;
        s.calendar_load = stats;
        s.calendar_load_ns = ns(t);
        let t = Instant::now();
        let calendar = project_calendar(&calendar_source, self.window)?;
        s.stages.calendar_ns = ns(t);
        let t = Instant::now();
        if let Some(vault) = &mut self.legacy.watched {
            s.watch_load = vault.refresh_local(self.root, Shanghai)?;
        } else {
            let (watched, stats) = Vault::load_profiled(self.root, Shanghai)?;
            self.legacy.watched = Some(watched);
            s.watch_load = stats;
        }
        s.refresh_ns = ns(t);
        let t = Instant::now();
        self.reminders = project_reminders(self.legacy.watched.as_ref().unwrap());
        s.stages.reminders_ns = ns(t);
        s.server_ns = ns(start);
        s.reset = true;
        s.graph_rows = query.graph.nodes.len();
        s.outline_rows = outline.len();
        s.calendar_rows = calendar.len();
        s.reminder_rows = self.reminders.len();
        s.wire_rows = s.graph_rows + s.outline_rows + s.calendar_rows;
        let t = Instant::now();
        let mut bytes = Vec::new();
        wire::write_work_unit_graph(&mut bytes, query.graph.nodes)?;
        wire::write_outline(&mut bytes, outline)?;
        wire::write(&mut bytes, &Response::Calendar { items: calendar })?;
        s.encode_ns = ns(t);
        s.wire_bytes = bytes.len();

        let t = Instant::now();
        let mut read = bytes.as_slice();
        let mut graph = Vec::new();
        loop {
            let Response::WorkUnitGraph { items, more } = wire::read(&mut read)? else {
                anyhow::bail!("missing graph")
            };
            graph.extend(items);
            if !more {
                break;
            }
        }
        let mut outline = Vec::new();
        loop {
            let Response::Outline { items, more } = wire::read(&mut read)? else {
                anyhow::bail!("missing outline")
            };
            outline.extend(items);
            if !more {
                break;
            }
        }
        let Response::Calendar { items } = wire::read(&mut read)? else {
            anyhow::bail!("missing calendar")
        };
        ensure!(read.is_empty());
        self.legacy.graph = graph;
        self.legacy.outline = outline;
        self.legacy.calendar = items;
        s.decode_apply_ns = ns(t);
        Ok(())
    }

    fn combined(&mut self, s: &mut Sample, mode: CaptureMode) -> Result<()> {
        let request = self.cache.request(Shanghai.name(), self.window);
        let base = if self.mode != "shared" {
            self.cache.version()
        } else {
            None
        };
        let start = Instant::now();
        let update = self
            .service
            .views(self.root, Shanghai, self.window, base, mode)?;
        s.server_ns = ns(start);
        s.stages = update.timings;
        s.reset = update.base.is_none();
        s.graph_rows = update.graph.len() + update.graph_state.len();
        s.outline_rows = update.outline.len();
        s.calendar_rows = update.calendar.as_ref().map_or(0, Vec::len) + update.calendar_rows.len();
        if let Some(reminders) = update.reminders {
            s.reminder_rows = reminders.len();
            self.reminders = reminders;
        }
        let t = Instant::now();
        let rows = view_patch(
            (
                update.graph,
                update.graph_removed,
                update.graph_inserted,
                update.graph_state,
            ),
            (
                update.outline,
                update.outline_removed,
                update.outline_inserted,
            ),
            update.calendar,
            update.calendar_rows,
        )?;
        s.wire_rows = rows.len();
        let mut bytes = Vec::new();
        wire::write_views(&mut bytes, update.base, update.version, rows)?;
        s.encode_ns = ns(t);
        s.wire_bytes = bytes.len();
        let t = Instant::now();
        let mut read = bytes.as_slice();
        self.cache.apply(&request, wire::read_views(&mut read)?)?;
        ensure!(read.is_empty());
        s.decode_apply_ns = ns(t);
        Ok(())
    }
}
