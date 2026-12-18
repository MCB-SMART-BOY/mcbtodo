mod cache;
mod coverage;
pub use cache::CacheTimings;
mod session;
pub use session::{CaptureMode, ChangeBatch, DocumentChange, VaultObservation, VaultSession};
mod document;
mod migration_preview;
mod persistence;
pub mod projection;
mod watch;

pub use coverage::VaultCoverage;
pub use mcbtodo_storage_sqlite::completion_journal::CompletionEventRecord;
pub use migration_preview::{WorkItemMigrationPreview, WorkItemRehearsal};
pub use persistence::{
    AddWorkUnitGraph, BindWorkflow, CaptureInboxEntry, CaptureTask, CompleteWorkUnit, CreateEvent,
    CreateProject, CreateReminder, CreateTimeBlock, CreateWorkUnit, DailyEdit, GRAPH_STAGE_PREFIX,
    MaterializeTaskOccurrences, NewWorkUnit, PersistedDocument, PlanChange, PlanEdit,
    PlanPublication, PlanResult, PlanTimings, Revision, SetDeadline, SetWorkUnitDependencies,
    TriageInboxEntry, VaultStore, WriteError,
};
pub use watch::{VaultWatcher, WatchChange};

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use chrono_tz::Tz;
use document::Metadata;
use mcbtodo_domain::{
    CalendarEntry, CalendarEvent, GraphError, Id, InboxEntry, Project, Task, TaskGraph, TaskStatus,
    WorkUnit, recurrence::Reminder, time::DateSpan,
};

#[derive(Debug, Clone)]
pub struct Document<T> {
    pub path: PathBuf,
    pub title: String,
    pub data: T,
}

#[derive(Debug)]
pub struct Vault {
    timezone: Tz,
    projects: BTreeMap<Id, Document<Project>>,
    tasks: BTreeMap<Id, Document<Task>>,
    units: BTreeMap<Id, Document<WorkUnit>>,
    events: BTreeMap<Id, Document<CalendarEvent>>,
    reminders: BTreeMap<Id, Document<Reminder>>,
    inbox: BTreeMap<Id, Document<InboxEntry>>,
    graph: TaskGraph,
    revisions: BTreeMap<Id, Revision>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Project,
    Task,
    Unit,
    Event,
    Reminder,
    Inbox,
}

#[derive(Debug)]
pub struct OutlineRow<'a> {
    pub id: Id,
    pub depth: usize,
    pub title: &'a str,
    pub path: &'a Path,
    pub blocked: bool,
}

impl Vault {
    pub fn load(root: &Path, timezone: Tz) -> Result<Self> {
        Self::load_profiled(root, timezone).map(|(vault, _)| vault)
    }

    pub fn timezone(&self) -> Tz {
        self.timezone
    }

    /// Reminder definitions whose optional Task or WorkUnit is still active.
    pub fn reminders(&self) -> impl Iterator<Item = &Document<Reminder>> {
        self.reminder_definitions().filter(|doc| {
            doc.data
                .target_id
                .is_none_or(|id| self.reminder_target_active(id))
        })
    }

    /// Include inactive definitions so reopening a target can restore its reminders.
    pub fn reminder_definitions(&self) -> impl Iterator<Item = &Document<Reminder>> {
        self.reminders.values()
    }

    pub fn reminder_definition(&self, id: Id) -> Option<&Document<Reminder>> {
        self.reminders.get(&id)
    }

    pub fn reminder_target_active(&self, id: Id) -> bool {
        self.tasks
            .get(&id)
            .is_some_and(|doc| doc.data.status.is_active())
            || self
                .units
                .get(&id)
                .is_some_and(|doc| TaskStatus::from(doc.data.status).is_active())
    }

    pub fn calendar(&self) -> Vec<CalendarEntry<'_>> {
        let mut entries = Vec::new();
        for doc in self.projects.values() {
            append_project(&mut entries, doc);
        }
        for doc in self.tasks.values() {
            append_task(&mut entries, doc);
        }
        for doc in self.units.values() {
            append_unit(&mut entries, doc);
        }
        for (id, doc) in &self.events {
            if doc.data.recurrence.is_some() {
                continue;
            }
            entries.push(CalendarEntry::event(
                *id,
                &doc.title,
                doc.data.when,
                doc.data.availability,
            ));
        }
        entries
    }

    /// Project calendar entries intersecting an inclusive date window of at most 366 days.
    pub fn calendar_between(&self, window: DateSpan) -> Result<Vec<CalendarEntry<'_>>> {
        validate_calendar_window(window)?;
        let mut entries: Vec<_> = self
            .calendar()
            .into_iter()
            .filter(|entry| entry.in_range(window, self.timezone))
            .collect();
        for doc in self.events.values() {
            append_recurring(&mut entries, doc, window, self.timezone)?;
        }
        Ok(entries)
    }

    /// The contiguous part of `calendar_between` contributed by one document.
    pub fn calendar_for(&self, id: Id, window: DateSpan) -> Result<Vec<CalendarEntry<'_>>> {
        validate_calendar_window(window)?;
        let mut entries = Vec::new();
        if let Some(doc) = self.units.get(&id) {
            append_unit(&mut entries, doc);
        } else if let Some(doc) = self.tasks.get(&id) {
            append_task(&mut entries, doc);
        } else if let Some(doc) = self.projects.get(&id) {
            append_project(&mut entries, doc);
        } else if let Some(doc) = self.events.get(&id) {
            if doc.data.recurrence.is_some() {
                append_recurring(&mut entries, doc, window, self.timezone)?;
                return Ok(entries);
            }
            entries.push(CalendarEntry::event(
                id,
                &doc.title,
                doc.data.when,
                doc.data.availability,
            ));
        }
        entries.retain(|entry| entry.in_range(window, self.timezone));
        Ok(entries)
    }

    /// Recurring events occupy a separate section after all one-off events.
    pub fn is_recurring_event(&self, id: Id) -> bool {
        self.events
            .get(&id)
            .is_some_and(|doc| doc.data.recurrence.is_some())
    }

    /// One outline row and its enclosing Project and optional Task IDs.
    pub fn outline_entry(&self, id: Id) -> Option<(OutlineRow<'_>, Id, Option<Id>)> {
        if let Some(doc) = self.units.get(&id) {
            Some((
                row(doc, id, 2, self.graph.blocked(id)),
                doc.data.project_id,
                Some(doc.data.parent_task_id),
            ))
        } else if let Some(doc) = self.tasks.get(&id) {
            Some((row(doc, id, 1, false), doc.data.project_id, Some(id)))
        } else {
            self.projects
                .get(&id)
                .map(|doc| (row(doc, id, 0, false), id, None))
        }
    }

    pub fn outline(&self) -> Vec<OutlineRow<'_>> {
        let mut tasks = BTreeMap::<Id, Vec<_>>::new();
        let mut units = BTreeMap::<Id, Vec<_>>::new();
        for doc in self.tasks.values() {
            tasks.entry(doc.data.project_id).or_default().push(doc);
        }
        for doc in self.units.values() {
            units.entry(doc.data.parent_task_id).or_default().push(doc);
        }
        let mut rows = Vec::new();
        for project in self.projects.values() {
            rows.push(row(project, project.data.id, 0, false));
            for task in tasks.remove(&project.data.id).into_iter().flatten() {
                rows.push(row(task, task.data.id, 1, false));
                for unit in units.remove(&task.data.id).into_iter().flatten() {
                    rows.push(row(unit, unit.data.id, 2, self.graph.blocked(unit.data.id)));
                }
            }
        }
        rows
    }

    pub fn source(&self, id: Id) -> Option<&Path> {
        self.projects
            .get(&id)
            .map(|doc| doc.path.as_path())
            .or_else(|| self.tasks.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.units.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.events.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.reminders.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.inbox.get(&id).map(|doc| doc.path.as_path()))
    }

    /// Inbox entries in stable UUID order.
    pub fn inbox_entries(&self) -> impl Iterator<Item = &Document<InboxEntry>> {
        self.inbox.values()
    }

    /// The exact document revision observed when this snapshot was loaded.
    pub fn revision(&self, id: Id) -> Option<&Revision> {
        self.revisions.get(&id)
    }

    /// Compare exact source revisions and paths, including documents omitted from projections.
    pub fn has_same_documents(&self, other: &Self) -> bool {
        self.revisions == other.revisions
            && self
                .revisions
                .keys()
                .all(|&id| self.source(id) == other.source(id))
    }

    pub fn is_work_unit(&self, id: Id) -> bool {
        self.units.contains_key(&id)
    }

    pub fn is_reminder_target(&self, id: Id) -> bool {
        self.tasks.contains_key(&id) || self.units.contains_key(&id)
    }

    pub fn work_unit(&self, id: Id) -> Option<&Document<WorkUnit>> {
        self.units.get(&id)
    }

    pub fn tasks(&self) -> impl Iterator<Item = &Document<Task>> {
        self.tasks.values()
    }

    pub fn work_units(&self) -> impl Iterator<Item = &Document<WorkUnit>> {
        self.units.values()
    }

    /// Deadline of a Project, Task or WorkUnit; outer `None` means the ID is
    /// not a deadline-capable document.
    pub fn deadline(&self, id: Id) -> Option<Option<mcbtodo_domain::time::Deadline>> {
        self.projects
            .get(&id)
            .map(|doc| doc.data.deadline)
            .or_else(|| self.tasks.get(&id).map(|doc| doc.data.deadline))
            .or_else(|| self.units.get(&id).map(|doc| doc.data.deadline))
    }

    /// The validated WorkUnit dependency graph for this snapshot.
    pub fn task_graph(&self) -> &TaskGraph {
        &self.graph
    }

    pub fn graph_mermaid(&self) -> String {
        let mut output = String::from("flowchart LR\n");
        for &id in self.graph.order() {
            let title = mermaid_label(&self.units[&id].title);
            writeln!(output, "  u{}[\"{}\"]", id.simple(), title).expect("writing to String");
        }
        for (before, after) in self.graph.edges() {
            writeln!(output, "  u{} --> u{}", before.simple(), after.simple())
                .expect("writing to String");
        }
        output
    }
}

fn validate_calendar_window(window: DateSpan) -> Result<()> {
    ensure!(
        (window.through() - window.start()).num_days() <= 366,
        "calendar query window must span no more than 366 days"
    );
    Ok(())
}

fn validate_filing(entry: &InboxEntry, units: &BTreeMap<Id, Document<WorkUnit>>) -> Result<()> {
    if let Some(id) = entry.filed_work_id {
        ensure!(
            entry.work_item_id() == id
                && units
                    .get(&id)
                    .is_some_and(|unit| Some(unit.data.project_id) == entry.project_id),
            "Inbox entry {} does not match its filed work {id}",
            entry.id
        );
    }
    Ok(())
}

fn append_project<'a>(entries: &mut Vec<CalendarEntry<'a>>, doc: &'a Document<Project>) {
    append_plan(
        entries,
        doc.data.id,
        &doc.title,
        doc.data.active_period,
        doc.data.deadline,
    );
}

fn append_task<'a>(entries: &mut Vec<CalendarEntry<'a>>, doc: &'a Document<Task>) {
    let task = &doc.data;
    append_plan(
        entries,
        task.id,
        &doc.title,
        task.active_period,
        if task.occurrence.is_some() {
            None
        } else {
            task.deadline
        },
    );
    if let Some(occurrence) = task.occurrence {
        entries.push(CalendarEntry::task_occurrence(
            task.id,
            &doc.title,
            occurrence.date,
        ));
    }
}

fn append_unit<'a>(entries: &mut Vec<CalendarEntry<'a>>, doc: &'a Document<WorkUnit>) {
    append_plan(entries, doc.data.id, &doc.title, None, doc.data.deadline);
    entries.extend(doc.data.time_blocks.iter().map(|block| {
        CalendarEntry::time_block(doc.data.id, &doc.title, block.when, block.availability)
    }));
}

fn append_recurring<'a>(
    entries: &mut Vec<CalendarEntry<'a>>,
    doc: &'a Document<CalendarEvent>,
    window: DateSpan,
    timezone: Tz,
) -> Result<()> {
    if let Some(rule) = doc.data.recurrence {
        for occurrence in rule
            .overlapping_events(doc.data.when, window, timezone)
            .with_context(|| format!("projecting recurring event {}", doc.path.display()))?
        {
            entries.push(CalendarEntry::event(
                doc.data.id,
                &doc.title,
                occurrence,
                doc.data.availability,
            ));
        }
    }
    Ok(())
}

fn append_plan<'a>(
    entries: &mut Vec<CalendarEntry<'a>>,
    id: Id,
    title: &'a str,
    active: Option<mcbtodo_domain::time::Span>,
    deadline: Option<mcbtodo_domain::time::Deadline>,
) {
    if let Some(span) = active {
        entries.push(CalendarEntry::active(id, title, span));
    }
    if let Some(deadline) = deadline {
        entries.push(CalendarEntry::deadline(id, title, deadline));
    }
}

fn row<T>(doc: &Document<T>, id: Id, depth: usize, blocked: bool) -> OutlineRow<'_> {
    OutlineRow {
        id,
        depth,
        title: &doc.title,
        path: &doc.path,
        blocked,
    }
}

fn mermaid_label(title: &str) -> String {
    let mut result = String::new();
    for character in title.chars() {
        if character.is_alphanumeric() || character == ' ' {
            result.push(character);
        } else {
            write!(result, "#{};", u32::from(character)).expect("writing to String");
        }
    }
    result
}

#[derive(Default)]
struct Documents {
    paths: BTreeMap<Id, PathBuf>,
    revisions: BTreeMap<Id, Revision>,
    projects: BTreeMap<Id, Document<Project>>,
    tasks: BTreeMap<Id, Document<Task>>,
    units: BTreeMap<Id, Document<WorkUnit>>,
    events: BTreeMap<Id, Document<CalendarEvent>>,
    reminders: BTreeMap<Id, Document<Reminder>>,
    inbox: BTreeMap<Id, Document<InboxEntry>>,
}

impl Metadata {
    fn identity(&self) -> (Id, Kind) {
        match self {
            Metadata::Project(data) => (data.id, Kind::Project),
            Metadata::Task(data) => (data.id, Kind::Task),
            Metadata::Unit(data) => (data.id, Kind::Unit),
            Metadata::Event(data) => (data.id, Kind::Event),
            Metadata::Reminder(data) => (data.id, Kind::Reminder),
            Metadata::Inbox(data) => (data.id, Kind::Inbox),
        }
    }
}

impl Documents {
    fn read(&mut self, path: &Path, expected: Kind, source: Revision) -> Result<Id> {
        let (title, metadata) = document::parse(source.source_bytes())
            .with_context(|| format!("parsing {}", path.display()))?;
        self.insert(path, expected, source, (title, metadata))
    }

    fn insert(
        &mut self,
        path: &Path,
        expected: Kind,
        source: Revision,
        (title, metadata): document::Parsed,
    ) -> Result<Id> {
        let (id, kind) = metadata.identity();
        ensure!(
            kind == expected,
            "{} has {kind:?} schema, expected {expected:?}",
            path.display()
        );
        if let Some(first) = self.paths.insert(id, path.to_owned()) {
            bail!(
                "duplicate ID {id} in {} and {}",
                first.display(),
                path.display()
            );
        }
        self.revisions.insert(id, source);
        let path = path.to_owned();
        match metadata {
            Metadata::Project(data) => {
                self.projects.insert(id, Document { path, title, data });
            }
            Metadata::Task(data) => {
                self.tasks.insert(id, Document { path, title, data });
            }
            Metadata::Unit(data) => {
                self.units.insert(id, Document { path, title, data });
            }
            Metadata::Event(data) => {
                self.events.insert(id, Document { path, title, data });
            }
            Metadata::Reminder(data) => {
                self.reminders.insert(id, Document { path, title, data });
            }
            Metadata::Inbox(data) => {
                self.inbox.insert(id, Document { path, title, data });
            }
        }
        Ok(id)
    }

    fn build(self, timezone: Tz) -> Result<Vault> {
        for entry in self.inbox.values() {
            validate_filing(&entry.data, &self.units)?;
            if let Some(project_id) = entry.data.project_id {
                ensure!(
                    self.projects.contains_key(&project_id),
                    "{} references missing project {project_id}",
                    entry.path.display()
                );
            }
        }
        for event in self.events.values() {
            if let Some(rule) = event.data.recurrence {
                rule.validate_event(event.data.when).with_context(|| {
                    format!("validating recurring event {}", event.path.display())
                })?;
            }
        }
        for task in self.tasks.values() {
            ensure!(
                self.projects.contains_key(&task.data.project_id),
                "{} references missing project {}",
                task.path.display(),
                task.data.project_id
            );
        }
        for task in self.tasks.values() {
            match (task.data.recurrence, task.data.occurrence) {
                (Some(_), None) => {}
                (None, Some(occurrence)) => {
                    let template = self.tasks.get(&occurrence.template_id).with_context(|| {
                        format!(
                            "{} references missing recurring Task template {}",
                            task.path.display(),
                            occurrence.template_id
                        )
                    })?;
                    ensure!(
                        template.data.recurrence.is_some(),
                        "{} references a Task without a recurrence rule",
                        task.path.display()
                    );
                    let rule = template.data.recurrence.expect("checked above");
                    let occurrence_window = DateSpan::new(occurrence.date, occurrence.date)?;
                    ensure!(
                        rule.occurrence_dates(occurrence_window)?
                            .contains(&occurrence.date),
                        "{} date is not included by its recurring Task template",
                        task.path.display()
                    );
                    ensure!(
                        occurrence.id() == task.data.id,
                        "{} has a Task occurrence ID that does not match its template and date",
                        task.path.display()
                    );
                    ensure!(
                        task.data.project_id == template.data.project_id,
                        "{} and its recurring Task template belong to different projects",
                        task.path.display()
                    );
                }
                (None, None) => {}
                (Some(_), Some(_)) => bail!(
                    "{} cannot be both a recurring Task template and an occurrence",
                    task.path.display()
                ),
            }
        }
        for unit in self.units.values() {
            let parent = self.tasks.get(&unit.data.parent_task_id).with_context(|| {
                format!(
                    "{} references missing task {}",
                    unit.path.display(),
                    unit.data.parent_task_id
                )
            })?;
            ensure!(
                parent.data.project_id == unit.data.project_id,
                "{} has a different project from its parent task {}",
                unit.path.display(),
                parent.path.display()
            );
        }
        for reminder in self.reminders.values() {
            if let Some(target_id) = reminder.data.target_id {
                ensure!(
                    self.tasks.contains_key(&target_id) || self.units.contains_key(&target_id),
                    "{} references missing Task or WorkUnit {target_id}",
                    reminder.path.display()
                );
            }
        }
        let graph = build_graph(&self.units)?;
        Ok(Vault {
            timezone,
            projects: self.projects,
            tasks: self.tasks,
            units: self.units,
            events: self.events,
            reminders: self.reminders,
            inbox: self.inbox,
            graph,
            revisions: self.revisions,
        })
    }
}

fn build_graph(units: &BTreeMap<Id, Document<WorkUnit>>) -> Result<TaskGraph> {
    TaskGraph::build(units.values().map(|doc| &doc.data)).map_err(|error| {
        let id = match error {
            GraphError::DuplicateUnit(id)
            | GraphError::Cycle(id)
            | GraphError::MissingOverride(id) => id,
            GraphError::Missing { unit, .. } | GraphError::DuplicateEdge { unit, .. } => unit,
        };
        anyhow::Error::new(error).context(units[&id].path.display().to_string())
    })
}

fn is_kind(path: &Path, check: impl FnOnce(&fs::FileType) -> bool) -> Result<bool> {
    let kind = fs::symlink_metadata(path)
        .with_context(|| format!("reading {}", path.display()))?
        .file_type();
    ensure!(
        !kind.is_symlink(),
        "symbolic links are unsupported at {}",
        path.display()
    );
    Ok(check(&kind))
}
