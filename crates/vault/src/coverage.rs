//! One inventory for validation, backup inspection, projection and migration.
//! Only migration preview may inspect v1 alongside occupied v2 destinations.
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use serde::{Deserialize, Serialize};

use crate::{Documents, GRAPH_STAGE_PREFIX, Kind, Revision, Vault, document, projection};

#[derive(Default, Serialize)]
pub struct VaultCoverage {
    pub complete: bool,
    pub root_schema: Option<String>,
    pub document_count: usize,
    pub vault_id: Option<String>,
    pub documents: Vec<String>,
    pub unsupported: Vec<String>,
    pub ignored: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Default, Debug, Clone, Serialize)]
pub struct CaptureTimings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch: Option<Box<crate::PlanTimings>>,
    /// Nested in write_ns. Publication includes journal prepare/commit,
    /// exact source guards, atomic replacement and directory sync.
    pub completion_ns: u64,
    /// Non-overlapping parts of completion_ns. Preparation includes opening
    /// a new journal if needed. Finalization includes commit or abort.
    pub prepare_ns: u64,
    pub replace_ns: u64,
    pub finalize_ns: u64,
    /// Final byte comparison for single-document replacements in this session.
    /// Excludes prerequisite checks and the separate plan/batch protocol.
    pub target_guard_reads: usize,
    pub guard_reads: usize,
    pub guard_ns: u64,
    pub target_guard_ns: u64,
    pub prerequisite_checks: usize,
    pub prerequisite_ns: u64,
    pub feedback_ns: u64,
    /// Nested cold recovery stages. Absent on ordinary incremental reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache: Option<Box<crate::CacheTimings>>,
    pub scans: usize,
    /// Completed writer preflights reusing a continuous local baseline.
    pub incremental_checks: usize,
    /// File stamps checked during preflight. Time is included in read_ns.
    pub metadata_checks: usize,
    pub metadata_ns: u64,
    pub directory_checks: usize,
    pub directory_entries: usize,
    /// Sum of enumeration time across workers, which may overlap.
    pub enumeration_ns: u64,
    pub watch_ns: u64,
    pub hints: usize,
    /// Markdown files read by coverage scans and by path notifications, respectively.
    pub scan_reads: usize,
    pub path_reads: usize,
    /// Exactly one expected atomic replacement, already observed from a
    /// locked receipt, with no concurrent activity on the published name.
    pub echoes: usize,
    pub reused_edits: usize,
    pub patched_documents: usize,
    pub read_ns: u64,
    pub reuse_ns: u64,
    pub parsed: usize,
    pub parse_ns: u64,
    pub validation_ns: u64,
    /// Runs of complete or incremental Vault validation. This excludes
    /// command-specific checks, publication guards and response projection.
    pub validations: usize,
    pub patched_units: usize,
    pub graph_reused: usize,
    pub graph_builds: usize,
    pub graph_splices: usize,
    /// DAG comparison and repair work, excluding initial construction.
    pub dag_visited: usize,
    pub dag_traversed: usize,
    pub dag_compared: usize,
    pub dag_moved: usize,
    pub edge_edits: usize,
    pub dag_ns: u64,
    pub encoded: usize,
    pub encode_ns: u64,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Input {
    pub(super) files: BTreeMap<PathBuf, (Kind, Revision)>,
    pub(super) vault_id: Option<String>,
}

impl Vault {
    /// Load a complete independent snapshot and report its nested stages.
    pub fn load_profiled(root: &Path, timezone: Tz) -> Result<(Self, CaptureTimings)> {
        let mut timings = CaptureTimings::default();
        let input = read_inventory(root, &mut Default::default(), Mode::Local, &mut timings)?;
        let vault = input.parse(timezone, None, &mut timings)?;
        Ok((vault, timings))
    }

    /// Refresh a local watcher's last good view. A failed read leaves the
    /// caller's snapshot intact. This does not consume graph change batches.
    pub fn refresh_local(&mut self, root: &Path, timezone: Tz) -> Result<CaptureTimings> {
        let mut timings = CaptureTimings::default();
        let mut input = read_inventory(root, &mut Default::default(), Mode::Local, &mut timings)?;
        let start = Instant::now();
        if self.timezone == timezone && self.vault_id == input.vault_id && input.matches(self) {
            timings.reuse_ns += start.elapsed().as_nanos() as u64;
            return Ok(timings);
        }
        let mut touched = Vec::new();
        let docs = input.reuse_borrowed(self, &mut touched);
        timings.reuse_ns += start.elapsed().as_nanos() as u64;
        *self = input.finish(
            timezone,
            docs,
            &mut timings,
            &mut touched,
            Default::default(),
        )?;
        Ok(timings)
    }

    pub fn coverage(root: &Path, timezone: Tz) -> Result<VaultCoverage> {
        let mut report = VaultCoverage::default();
        let input = read_inventory(
            root,
            &mut report,
            Mode::Report,
            &mut CaptureTimings::default(),
        )?;
        report.document_count = report.documents.len();
        let mut documents = Documents::default();
        for (path, (kind, revision)) in input.files {
            if let Err(error) = documents.read(&path, kind, revision) {
                report.errors.push(format!("{error:#}"));
            }
        }
        if report.errors.is_empty()
            && let Err(error) = documents.build(timezone, input.vault_id)
        {
            report.errors.push(format!("{error:#}"));
        }
        report.complete = report.errors.is_empty() && report.unsupported.is_empty();
        Ok(report)
    }
}

pub(super) fn preview_input(
    root: &Path,
    timezone: Tz,
) -> Result<(Vault, Vec<String>, Option<String>)> {
    let mut report = VaultCoverage::default();
    let input = read_inventory(
        root,
        &mut report,
        Mode::Preview,
        &mut CaptureTimings::default(),
    )?;
    let (targets, unsupported) = report.unsupported.into_iter().partition(|p| {
        let (dir, name) = p.split_once('/').unwrap_or((p, ""));
        dir.eq_ignore_ascii_case("work-items") && !name.contains('/')
    });
    report.unsupported = unsupported;
    report.check()?;
    Ok((
        input.parse(timezone, None, &mut CaptureTimings::default())?,
        targets,
        report.vault_id,
    ))
}

impl VaultCoverage {
    fn check(&self) -> Result<()> {
        ensure!(self.errors.is_empty(), "{}", self.errors.join("\n"));
        ensure!(
            self.unsupported.is_empty(),
            "unsupported Vault documents: {}",
            self.unsupported.join(", ")
        );
        Ok(())
    }
}

pub(super) fn load(root: &Path, timezone: Tz) -> Result<Vault> {
    load_timed(root, timezone, &mut CaptureTimings::default())
}

pub(super) fn load_timed(root: &Path, timezone: Tz, timings: &mut CaptureTimings) -> Result<Vault> {
    scan_local(root, timings)?.parse(timezone, None, timings)
}

pub(super) fn scan_local(root: &Path, timings: &mut CaptureTimings) -> Result<Input> {
    scan_mode(root, timings, Mode::Local)
}

pub(super) fn scan(root: &Path, timings: &mut CaptureTimings) -> Result<Input> {
    scan_mode(root, timings, Mode::Portable)
}
// Native reads participate in the publication barrier too. Writers and
// recovery already hold the exclusive lock and use scan_local directly.
fn read_inventory(
    root: &Path,
    report: &mut VaultCoverage,
    mode: Mode,
    timings: &mut CaptureTimings,
) -> Result<Input> {
    let root = root
        .canonicalize()
        .with_context(|| format!("opening vault {}", root.display()))?;
    let lock = projection::read_lock(&root, false)?;
    let input = if mode == Mode::Local {
        scan_local(&root, timings)?
    } else {
        inspect(&root, report, mode, timings)?
    };
    projection::verify_read_lock(&root, lock.as_ref())?;
    Ok(input)
}

fn scan_mode(root: &Path, timings: &mut CaptureTimings, mode: Mode) -> Result<Input> {
    let start = Instant::now();
    let mut report = VaultCoverage::default();
    let input = inspect(root, &mut report, mode, timings)?;
    report.check()?;
    timings.read_ns += start.elapsed().as_nanos() as u64;
    timings.scans += 1;
    Ok(input)
}

impl Input {
    pub(super) fn matches(&self, vault: &Vault) -> bool {
        self.files.len() == vault.revisions.len()
            && vault.revisions.iter().all(|(&id, revision)| {
                vault
                    .source(id)
                    .and_then(|path| self.files.get(path))
                    .is_some_and(|(_, current)| current == revision)
            })
    }

    // Move unchanged documents out of the previous observation. Remove every
    // changed/deleted ID before admitting any new ID, including swaps and moves.
    fn reuse(&mut self, previous: Vault, touched: &mut Vec<crate::Id>) -> Documents {
        let mut documents = Documents::default();
        let mut unchanged = |id: &crate::Id, path: &Path| {
            if self
                .files
                .get(path)
                .is_none_or(|(_, current)| previous.revisions.get(id) != Some(current))
            {
                touched.push(*id);
                return false;
            }
            let (path, (_, revision)) = self.files.remove_entry(path).expect("matched path");
            documents.paths.insert(*id, path);
            documents.revisions.insert(*id, revision);
            true
        };
        documents.projects = previous.projects;
        documents.tasks = previous.tasks;
        documents.units = previous.units;
        documents.events = previous.events;
        documents.reminders = previous.reminders;
        documents.inbox = previous.inbox;
        documents.work_items = previous.work_items;
        documents
            .work_items
            .retain(|id, doc| unchanged(id, &doc.path));
        documents.time_blocks = previous.time_blocks;
        documents
            .time_blocks
            .retain(|id, doc| unchanged(id, &doc.path));
        documents.work_schedule = previous
            .work_schedule
            .filter(|doc| unchanged(&doc.data.id, &doc.path));
        documents
            .projects
            .retain(|id, doc| unchanged(id, &doc.path));
        documents.tasks.retain(|id, doc| unchanged(id, &doc.path));
        documents.units.retain(|id, doc| unchanged(id, &doc.path));
        documents.events.retain(|id, doc| unchanged(id, &doc.path));
        documents
            .reminders
            .retain(|id, doc| unchanged(id, &doc.path));
        documents.inbox.retain(|id, doc| unchanged(id, &doc.path));
        documents
    }

    // The last good view can still be in use. Clone only unchanged typed
    // documents, retaining shared revision bytes. Never clone the old DAG.
    fn reuse_borrowed(&mut self, previous: &Vault, touched: &mut Vec<crate::Id>) -> Documents {
        let mut docs = Documents::default();
        for (&id, revision) in &previous.revisions {
            let path = previous.source(id).expect("validated document");
            let Some((kind, current)) = self.files.get(path).filter(|(_, r)| r == revision) else {
                touched.push(id);
                continue;
            };
            docs.paths.insert(id, path.to_owned());
            docs.revisions.insert(id, current.clone());
            match kind {
                Kind::WorkItem => {
                    docs.work_items.insert(id, previous.work_items[&id].clone());
                }
                Kind::TimeBlock => {
                    docs.time_blocks
                        .insert(id, previous.time_blocks[&id].clone());
                }
                Kind::WorkSchedule => {
                    docs.work_schedule = previous.work_schedule.clone();
                }
                Kind::Project => {
                    docs.projects.insert(id, previous.projects[&id].clone());
                }
                Kind::Task => {
                    docs.tasks.insert(id, previous.tasks[&id].clone());
                }
                Kind::Unit => {
                    docs.units.insert(id, previous.units[&id].clone());
                }
                Kind::Event => {
                    docs.events.insert(id, previous.events[&id].clone());
                }
                Kind::Reminder => {
                    docs.reminders.insert(id, previous.reminders[&id].clone());
                }
                Kind::Inbox => {
                    docs.inbox.insert(id, previous.inbox[&id].clone());
                }
            }
            self.files.remove(path);
        }
        docs
    }

    pub(super) fn parse(
        self,
        timezone: Tz,
        previous: Option<Vault>,
        timings: &mut CaptureTimings,
    ) -> Result<Vault> {
        self.parse_with_changes(
            timezone,
            previous.map(std::sync::Arc::new),
            timings,
            &mut Vec::new(),
            Default::default(),
        )
    }

    pub(super) fn parse_with_changes(
        mut self,
        timezone: Tz,
        previous: Option<std::sync::Arc<Vault>>,
        timings: &mut CaptureTimings,
        touched: &mut Vec<crate::Id>,
        prepared: BTreeMap<PathBuf, document::Parsed>,
    ) -> Result<Vault> {
        let start = Instant::now();
        let documents = previous
            .map(|vault| match std::sync::Arc::try_unwrap(vault) {
                Ok(vault) => self.reuse(vault, touched),
                Err(vault) => self.reuse_borrowed(&vault, touched),
            })
            .unwrap_or_default();
        timings.reuse_ns += start.elapsed().as_nanos() as u64;
        self.finish(timezone, documents, timings, touched, prepared)
    }

    fn finish(
        self,
        timezone: Tz,
        mut documents: Documents,
        timings: &mut CaptureTimings,
        touched: &mut Vec<crate::Id>,
        mut prepared: BTreeMap<PathBuf, document::Parsed>,
    ) -> Result<Vault> {
        let start = Instant::now();
        for (path, (kind, revision)) in self.files {
            if let Some(parsed) = prepared.remove(&path) {
                touched.push(documents.insert(&path, kind, revision, parsed)?);
            } else {
                touched.push(documents.read(&path, kind, revision)?);
                timings.parsed += 1;
            }
        }
        timings.parse_ns += start.elapsed().as_nanos() as u64;
        let start = Instant::now();
        timings.graph_builds += 1;
        timings.validations += 1;
        let vault = documents.build(timezone, self.vault_id)?;
        timings.validation_ns += start.elapsed().as_nanos() as u64;
        Ok(vault)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Local,
    Portable,
    Preview,
    Report,
}

fn inspect(
    root: &Path,
    report: &mut VaultCoverage,
    mode: Mode,
    timings: &mut CaptureTimings,
) -> Result<Input> {
    let root = root
        .canonicalize()
        .with_context(|| format!("opening vault {}", root.display()))?;
    ensure!(
        root.is_dir(),
        "expected a vault directory at {}",
        root.display()
    );
    let before = crate::migration::read_generation(&root)?;
    let work_items = root.join("work-items");
    let generation = crate::logical_sync::DirectoryGeneration::open(&work_items)?;
    #[cfg(unix)]
    let before_blocks = crate::scheduling::block_directory_identity(&root)?;
    match projection::inspect_vault_id(&root, &mut report.root_schema) {
        Ok(id) => report.vault_id = id,
        Err(error) => report.errors.push(format!("{error:#}")),
    }
    let mut input = Input {
        vault_id: report.vault_id.clone(),
        ..Input::default()
    };
    let mut dirs = vec![root.clone()];
    while let Some(dir) = dirs.pop() {
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(error) => {
                report
                    .errors
                    .push(format!("reading {}: {error}", dir.display()));
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    report
                        .errors
                        .push(format!("enumerating {}: {error}", dir.display()));
                    continue;
                }
            };
            let path = entry.path();
            if path.file_name().is_some_and(crate::workspace_marker) {
                return Err(crate::workspace_boundary(&path));
            }
            let rel = path.strip_prefix(&root)?;
            // Only ASCII path components determine layout. Always open files
            // using the original PathBuf, including raw Unix filename bytes.
            let name = relative_name(rel);
            let mut components = [""; 5];
            let parts = layout(&name, &mut components);
            let markdown = name
                .as_bytes()
                .last_chunk::<3>()
                .is_some_and(|s| s.eq_ignore_ascii_case(b".md"));
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(error) => {
                    report.errors.push(format!("reading {name}: {error}"));
                    continue;
                }
            };
            if kind.is_symlink() {
                report
                    .errors
                    .push(format!("symbolic links are unsupported at {name}"));
                continue;
            }
            let expected = expected_kind(parts);
            if mode != Mode::Local && markdown && (rel.to_str().is_none() || name.contains('\\')) {
                report
                    .errors
                    .push(format!("unrepresentable Vault source path {rel:?}"));
                continue;
            }
            // A v2 destination must not acquire a second spelling when
            // restored on a case-insensitive filesystem, even if empty.
            if mode == Mode::Preview
                && name != "work-items"
                && name.eq_ignore_ascii_case("work-items")
            {
                report.unsupported.push(name.to_string());
            }
            if (markdown
                && matches!(parts, [dir,_] if dir.eq_ignore_ascii_case("work-items"))
                && (mode == Mode::Preview || expected != Some(Kind::WorkItem)))
                || (mode == Mode::Portable
                    && matches!(
                        expected,
                        Some(Kind::WorkItem | Kind::WorkSchedule | Kind::TimeBlock)
                    ))
            {
                report.unsupported.push(name.into_owned());
                if kind.is_dir() {
                    dirs.push(path);
                }
                continue;
            }
            if kind.is_dir() {
                if name == crate::migration::LEDGER
                    || matches!(parts, ["projects", _, p] if p.starts_with(GRAPH_STAGE_PREFIX))
                    || matches!(parts,[p] if p.starts_with(crate::MIGRATION_STAGE_PREFIX) || p.starts_with(crate::SCHEDULE_STAGE_PREFIX) || p.starts_with(crate::logical_sync::STAGE_PREFIX))
                {
                    if mode == Mode::Report {
                        report.ignored.push(name.into_owned());
                    }
                    continue;
                }
                if expected.is_some() {
                    report.errors.push(format!("expected file at {name}"));
                }
                if matches!(parts, ["projects", _])
                    && fs::symlink_metadata(path.join("project.md")).is_err()
                {
                    report.errors.push(format!("missing {name}/project.md"));
                }
                dirs.push(path);
                continue;
            }
            if !kind.is_file() {
                report
                    .errors
                    .push(format!("expected regular file at {name}"));
            } else if matches!(
                parts,
                ["projects" | "calendar" | "reminders" | "inbox" | "work-items" | "time-blocks"]
                    | ["projects", _, "tasks" | "units"]
            ) {
                report.errors.push(format!("expected directory at {name}"));
            } else if markdown {
                if mode == Mode::Report && expected.is_some() {
                    report.documents.push(name.to_string());
                }
                timings.scan_reads += 1;
                match fs::read_to_string(&path) {
                    Ok(source) => {
                        if let Some(kind) = expected {
                            input
                                .files
                                .insert(path, (kind, Revision::from_source(source)));
                        } else if business_header(&source) {
                            report.unsupported.push(name.into_owned());
                        } else if mode == Mode::Report {
                            report.ignored.push(name.into_owned());
                        }
                    }
                    Err(error) => report.errors.push(format!("reading {name}: {error}")),
                }
            } else if mode == Mode::Report && name != projection::VAULT_METADATA_FILE {
                report.ignored.push(name.into_owned());
            }
        }
    }
    ensure!(
        generation.is_current(&work_items)?,
        "WorkItem directory changed while reading the Vault; retry"
    );
    ensure!(
        before == crate::migration::read_generation(&root)?,
        "WorkItem migration changed the Vault while reading; retry"
    );
    #[cfg(unix)]
    ensure!(
        before_blocks == crate::scheduling::block_directory_identity(&root)?,
        "TimeBlock publication changed the Vault while reading; retry"
    );
    report.documents.sort();
    report.ignored.sort();
    report.unsupported.sort();
    report.errors.sort();
    Ok(input)
}

pub(super) fn relative_name(rel: &Path) -> std::borrow::Cow<'_, str> {
    let name = rel.to_string_lossy();
    #[cfg(windows)]
    let name = std::borrow::Cow::Owned(name.replace('\\', "/"));
    name
}

// Recognised layouts have at most four components. A fifth records
// excess depth so a nested path cannot be mistaken for a known file.
pub(super) fn layout<'a, 'b>(name: &'a str, storage: &'b mut [&'a str; 5]) -> &'b [&'a str] {
    let mut count = 0;
    for component in name.splitn(5, '/') {
        storage[count] = component;
        count += 1;
    }
    &storage[..count]
}

pub(super) fn expected_kind(parts: &[&str]) -> Option<Kind> {
    match parts {
        ["work-items", p] if p.ends_with(".md") => Some(Kind::WorkItem),
        ["time-blocks", p] if p.ends_with(".md") => Some(Kind::TimeBlock),
        ["work-schedule.md"] => Some(Kind::WorkSchedule),
        ["projects", _, "project.md"] => Some(Kind::Project),
        ["projects", _, "tasks", p] if p.ends_with(".md") => Some(Kind::Task),
        ["projects", _, "units", p] if p.ends_with(".md") => Some(Kind::Unit),
        ["calendar", p] if p.ends_with(".md") => Some(Kind::Event),
        ["reminders", p] if p.ends_with(".md") => Some(Kind::Reminder),
        ["inbox", p] if p.ends_with(".md") => Some(Kind::Inbox),
        _ => None,
    }
}

fn business_header(source: &str) -> bool {
    #[derive(Deserialize)]
    struct Header {
        schema: Option<String>,
    }
    let source = source.trim_start_matches('\u{feff}');
    if source.lines().next().map(str::trim_end) != Some("---") {
        return false;
    }
    let header = document::split(source).map_or(source, |(_, header, _, _)| header);
    match serde_saphyr::from_str::<Header>(header) {
        Ok(value) => value.schema.is_some_and(|s| s.starts_with("mcbtodo.")),
        Err(_) => header.contains("schema") && header.contains("mcbtodo."),
    }
}
