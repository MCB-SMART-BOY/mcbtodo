#[cfg(all(test, unix))]
mod authority;
mod cache;
mod coverage;
#[cfg(unix)]
pub mod location;
#[cfg(unix)]
pub mod workspace;
pub use cache::CacheTimings;
mod session;
pub use session::{
    CaptureMode, ChangeBatch, DependencyDelta, DocumentChange, VaultObservation, VaultSession,
};
mod document;
pub mod logical_sync;
mod migration;
mod migration_preview;
mod persistence;
pub mod projection;
mod reviewed_migration_preview;
mod scheduling;
mod watch;

pub use coverage::VaultCoverage;
pub use mcbtodo_storage_sqlite::completion_journal::CompletionEventRecord;
pub use migration::{
    MIGRATION_STAGE_PREFIX, MigrationResult, MigrationState, ReviewedWorkItemMigration,
};
pub use migration_preview::{WorkItemMigrationPreview, WorkItemRehearsal};
#[cfg(unix)]
pub use persistence::daily_state::{export_daily_state, import_daily_state, validate_daily_state};
pub use persistence::{
    AddWorkUnitGraph, BatchCommit, BatchDisposition, BatchReview, BatchRow, BatchTarget,
    BatchValues, BindWorkflow, CaptureInboxEntry, CaptureTask, CompleteWorkUnit, CreateEvent,
    CreateProject, CreateReminder, CreateTimeBlock, CreateWorkItem, CreateWorkUnit,
    GRAPH_STAGE_PREFIX, MaterializeTaskOccurrences, NewWorkUnit, PersistedDocument, Revision,
    SCHEDULE_STAGE_PREFIX, ScheduleBlockChange, ScheduleDraft, ScheduleReview, SetDeadline,
    SetWorkUnitDependencies, TaskEffectEvent, TaskEffectObservation, TaskEffectTarget,
    TriageInboxEntry, VaultStore, WriteError,
};
pub use persistence::{
    CommitReceipt, DailyEdit, PlanChange, PlanEdit, PlanPublication, PlanResult, PlanTimings,
};
pub use reviewed_migration_preview::ReviewedMigrationPreview;
pub use scheduling::WorkScheduleRecord;
pub use watch::{VaultWatcher, WatchChange};

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail, ensure};
use chrono_tz::Tz;
use document::Metadata;
use mcbtodo_domain::{
    CalendarEntry, CalendarEvent, GraphError, Id, InboxEntry, Priority, Project, Task, TaskGraph,
    TaskStatus, WorkItem, WorkItemCompletion, WorkItemFieldAvailability, WorkItemFieldCapabilities,
    WorkItemFieldCapability, WorkItemFieldWriteSupport, WorkItemLinks, WorkItemLocation,
    WorkItemOutline, WorkItemReadiness, WorkItemSource, WorkItemStatus, WorkUnit,
    recurrence::Reminder,
    resolve_work_item_locations,
    time::{DateSpan, DateTimeSpan, date_window},
    validate_work_item_dependencies,
};

pub(crate) const WORKSPACE_DIR: &str = ".mcb";
pub(crate) const WORKSPACE_INIT: &str = ".mcb-init";
pub const BACKUP_MANIFEST: &str = "mcbtodo-workspace.json";

/// Entry names a Markdown scanner must reject before inspecting or copying it.
pub fn workspace_marker(name: &OsStr) -> bool {
    name == WORKSPACE_INIT || name == WORKSPACE_DIR || name == BACKUP_MANIFEST
}

fn workspace_boundary(path: &Path) -> anyhow::Error {
    anyhow::anyhow!(
        "Markdown Vault access refused at workspace boundary {}",
        path.display()
    )
}

/// Refuse managed roots before opening Markdown state or creating a writer
/// lock. Even an interrupted creation or dangling link reserves the root.
/// This checks the format boundary only, not the validity of either format.
pub fn require_markdown(root: &Path) -> Result<()> {
    if root.iter().any(workspace_marker) {
        return Err(workspace_boundary(root));
    }
    if let Some(marker) = reserved_entry(root)? {
        return Err(workspace_boundary(&root.join(marker)));
    }
    Ok(())
}

/// A pending or damaged root belongs to the single-root reader as well.
/// Probing never opens the store or validates its contents.
pub fn is_workspace(root: &Path) -> Result<bool> {
    Ok(reserved_entry(root)?.is_some())
}

fn reserved_entry(root: &Path) -> Result<Option<&'static str>> {
    // Check the staging name first so a concurrent rename to the final name
    // cannot move a pre-existing marker past both probes.
    for name in [WORKSPACE_INIT, WORKSPACE_DIR, BACKUP_MANIFEST] {
        let path = root.join(name);
        match fs::symlink_metadata(&path) {
            Ok(_) => return Ok(Some(name)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| format!("checking {}", path.display()));
            }
        }
    }
    Ok(None)
}

#[derive(Debug, Clone)]
pub struct Document<T> {
    pub path: PathBuf,
    pub title: String,
    pub data: T,
}

#[derive(Debug)]
pub struct Vault {
    // Identity inventoried with these revisions, before any candidate is staged.
    vault_id: Option<String>,
    timezone: Tz,
    projects: BTreeMap<Id, Document<Project>>,
    tasks: BTreeMap<Id, Document<Task>>,
    work_items: BTreeMap<Id, Document<WorkItem>>,
    work_item_locations: BTreeMap<Id, WorkItemLocation>,
    units: BTreeMap<Id, Document<WorkUnit>>,
    events: BTreeMap<Id, Document<CalendarEvent>>,
    reminders: BTreeMap<Id, Document<Reminder>>,
    inbox: BTreeMap<Id, Document<InboxEntry>>,
    work_schedule: Option<Document<WorkScheduleRecord>>,
    time_blocks: BTreeMap<Id, Document<mcbtodo_domain::scheduling::StandaloneTimeBlock>>,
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
    WorkItem,
    WorkSchedule,
    TimeBlock,
}

#[derive(Debug)]
pub struct OutlineRow<'a> {
    pub id: Id,
    pub depth: usize,
    pub title: &'a str,
    pub path: &'a Path,
    pub blocked: bool,
    pub project_id: Option<Id>,
    pub task_id: Option<Id>,
    pub work_item: Option<WorkItemOutline>,
}

/// The fields needed by the bounded WorkItem query, borrowed from one snapshot.
pub struct WorkItemQueryRow<'a> {
    pub id: Id,
    pub title: &'a str,
    pub revision: &'a Revision,
    pub project_id: Option<Id>,
    pub parent_id: Option<Id>,
    pub source: WorkItemSource,
    pub status: WorkItemStatus,
    pub readiness: WorkItemReadiness,
    pub priority: Priority,
    pub tags: &'a [String],
    pub estimated_minutes: Option<u32>,
    pub planned_start: Option<chrono::DateTime<chrono::FixedOffset>>,
    pub planned_end: Option<chrono::DateTime<chrono::FixedOffset>>,
    pub deadline: Option<mcbtodo_domain::time::Deadline>,
}

fn field_capabilities(item: &WorkItemOutline) -> WorkItemFieldCapabilities {
    use WorkItemFieldAvailability::{Default, NoCorrespondingField, Present};
    use WorkItemFieldWriteSupport::{Supported, Unsupported};

    let native = item.source == WorkItemSource::Native;
    let legacy_unit = item.source == WorkItemSource::LegacyWorkUnit;
    let field = |exists, present, writable| WorkItemFieldCapability {
        availability: match (exists, present) {
            (false, _) => NoCorrespondingField,
            (true, false) => Default,
            (true, true) => Present,
        },
        native_command_write: if writable { Supported } else { Unsupported },
    };
    WorkItemFieldCapabilities {
        estimated_minutes: field(
            native || legacy_unit,
            item.estimated_minutes.is_some(),
            native,
        ),
        planned_time: field(native, item.planned_time.is_some(), native),
        active_period: field(!legacy_unit, item.active_period.is_some(), false),
        deadline: field(true, item.deadline.is_some(), false),
        time_blocks: field(native || legacy_unit, !item.time_blocks.is_empty(), false),
        depends_on: field(native || legacy_unit, !item.depends_on.is_empty(), native),
        workflow_revision: field(
            native || legacy_unit,
            item.workflow_revision.is_some(),
            false,
        ),
        evidence: field(native || legacy_unit, !item.evidence.is_empty(), false),
    }
}

fn outline_item(
    source: WorkItemSource,
    parent_id: Option<Id>,
    status: WorkItemStatus,
    readiness: WorkItemReadiness,
) -> WorkItemOutline {
    WorkItemOutline {
        source,
        parent_id,
        status,
        readiness: Some(readiness),
        estimated_minutes: None,
        planned_time: None,
        active_period: None,
        deadline: None,
        time_blocks: Vec::new(),
        depends_on: Vec::new(),
        workflow_revision: None,
        evidence: Vec::new(),
        field_capabilities: None,
    }
}

impl Vault {
    pub fn load(root: &Path, timezone: Tz) -> Result<Self> {
        Self::load_profiled(root, timezone).map(|(vault, _)| vault)
    }

    fn load_with_work_item_paths(
        root: &Path,
        timezone: Tz,
    ) -> Result<(Self, PathBuf, Vec<PathBuf>)> {
        let root = root
            .canonicalize()
            .with_context(|| format!("opening vault {}", root.display()))?;
        ensure!(
            root.is_dir(),
            "expected a vault directory at {}",
            root.display()
        );
        let before = migration::read_generation(&root)?;
        #[cfg(unix)]
        let before_blocks = scheduling::block_directory_identity(&root)?;
        let work_items = root.join("work-items");
        let generation = logical_sync::DirectoryGeneration::open(&work_items)?;
        let result =
            Self::load_documents(&root, &BTreeMap::new()).and_then(|(documents, paths)| {
                Ok((
                    documents.build(timezone, projection::read_optional_vault_id(&root)?)?,
                    root.clone(),
                    paths,
                ))
            });
        ensure!(
            generation.is_current(&work_items)?,
            "WorkItem directory changed while reading the Vault; retry"
        );
        ensure!(
            before == migration::read_generation(&root)?,
            "WorkItem migration changed the Vault while reading; retry"
        );
        #[cfg(unix)]
        ensure!(
            before_blocks == scheduling::block_directory_identity(&root)?,
            "TimeBlock publication changed the Vault while reading; retry"
        );
        result
    }

    fn load_documents(
        root: &Path,
        overlay: &BTreeMap<PathBuf, (Kind, Option<String>)>,
    ) -> Result<(Documents, Vec<PathBuf>)> {
        let mut documents = Documents::default();
        for entry in entries(&root.join("projects"))? {
            if !is_kind(&entry, fs::FileType::is_dir)? {
                continue;
            }
            documents.read_file(&entry.join("project.md"), Kind::Project)?;
            for (subdir, kind) in [("tasks", Kind::Task), ("units", Kind::Unit)] {
                documents.read_markdown_paths(&entries(&entry.join(subdir))?, kind, overlay)?;
            }
        }
        let work_item_paths = entries(&root.join("work-items"))?;
        documents.read_markdown_paths(&work_item_paths, Kind::WorkItem, overlay)?;
        for (subdir, kind) in [
            ("calendar", Kind::Event),
            ("reminders", Kind::Reminder),
            ("inbox", Kind::Inbox),
            ("time-blocks", Kind::TimeBlock),
        ] {
            documents.read_markdown_paths(&entries(&root.join(subdir))?, kind, overlay)?;
        }
        let schedule_path = root.join("work-schedule.md");
        if !overlay.contains_key(&schedule_path) {
            match fs::symlink_metadata(&schedule_path) {
                Ok(_) => documents.read_file(&schedule_path, Kind::WorkSchedule)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("inspecting {}", schedule_path.display()));
                }
            }
        }
        for (path, (kind, source)) in overlay {
            if let Some(source) = source {
                documents.read_source(path, *kind, source.clone())?;
            }
        }
        Ok((documents, work_item_paths))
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
        for doc in self.work_items.values() {
            append_native(&mut entries, doc);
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
        entries.extend(self.time_blocks.values().filter_map(|doc| {
            let block = &doc.data;
            (block.is_active() && block.recurrence().is_none()).then(|| {
                CalendarEntry::time_block(
                    block.id(),
                    &doc.title,
                    block.span(),
                    block.availability(),
                )
            })
        }));
        entries
    }

    /// Project calendar entries intersecting an inclusive date window of at most 366 days.
    pub fn calendar_between(&self, window: DateSpan) -> Result<Vec<CalendarEntry<'_>>> {
        self.calendar_between_in_timezone(window, self.timezone)
    }

    /// Project a date window in a caller's display timezone.
    pub fn calendar_between_in_timezone(
        &self,
        window: DateSpan,
        timezone: Tz,
    ) -> Result<Vec<CalendarEntry<'_>>> {
        validate_calendar_window(window)?;
        let mut entries: Vec<_> = self
            .calendar()
            .into_iter()
            .filter(|entry| entry.in_range(window, timezone))
            .collect();
        for doc in self.events.values() {
            append_recurring(&mut entries, doc, window, timezone)?;
        }
        for doc in self
            .time_blocks
            .values()
            .filter(|doc| doc.data.is_active() && doc.data.recurrence().is_some())
        {
            append_recurring_block(&mut entries, doc, window, timezone)?;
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
        } else if let Some(doc) = self.work_items.get(&id) {
            append_native(&mut entries, doc);
        } else if let Some(doc) = self.time_blocks.get(&id).filter(|doc| doc.data.is_active()) {
            if doc.data.recurrence().is_some() {
                append_recurring_block(&mut entries, doc, window, self.timezone)?;
                return Ok(entries);
            }
            entries.push(CalendarEntry::time_block(
                id,
                &doc.title,
                doc.data.span(),
                doc.data.availability(),
            ));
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

    /// The section of a visible document in `calendar_between`. Within each
    /// section the Vault emits documents in UUID order and preserves the
    /// original order of all entries belonging to one document.
    pub fn calendar_order(&self, id: Id) -> usize {
        if self.projects.contains_key(&id) {
            0
        } else if self.tasks.contains_key(&id) {
            1
        } else if self.units.contains_key(&id) {
            2
        } else if self.work_items.contains_key(&id) {
            3
        } else if let Some(doc) = self.events.get(&id) {
            if doc.data.recurrence.is_some() { 6 } else { 4 }
        } else if let Some(doc) = self.time_blocks.get(&id) {
            if doc.data.recurrence().is_some() {
                7
            } else {
                5
            }
        } else {
            usize::MAX
        }
    }

    /// Recurring events occupy a separate section after all one-off events.
    pub fn is_recurring_event(&self, id: Id) -> bool {
        self.events
            .get(&id)
            .is_some_and(|doc| doc.data.recurrence.is_some())
    }

    /// One compact row as emitted by [Self::outline], including WorkItems
    /// without a project. The row carries its own project and task IDs.
    /// For full planning, dependency and evidence fields use [Self::work_item_row].
    pub fn outline_entry(&self, id: Id) -> Option<OutlineRow<'_>> {
        self.outline_work_item_row(id).or_else(|| {
            self.projects.get(&id).map(|project| {
                row(
                    project,
                    id,
                    WorkItemLocation {
                        depth: 0,
                        project_id: Some(id),
                    },
                    false,
                    None,
                    None,
                )
            })
        })
    }

    pub fn outline(&self) -> Vec<OutlineRow<'_>> {
        let mut children = BTreeMap::<Option<Id>, Vec<_>>::new();
        for &id in self.work_item_locations.keys() {
            let row = self.outline_work_item_row(id).expect("validated WorkItem");
            let parent_id = row.work_item.as_ref().expect("WorkItem metadata").parent_id;
            children
                .entry(parent_id.or(row.project_id))
                .or_default()
                .push(row);
        }
        let mut rows = Vec::new();
        for project in self.projects.values() {
            rows.push(row(
                project,
                project.data.id,
                WorkItemLocation {
                    depth: 0,
                    project_id: Some(project.data.id),
                },
                false,
                None,
                None,
            ));
            append_work_item_tree(&mut rows, &mut children, Some(project.data.id));
        }
        append_work_item_tree(&mut rows, &mut children, None);
        rows
    }

    fn outline_work_item_row(&self, id: Id) -> Option<OutlineRow<'_>> {
        let location = *self.work_item_locations.get(&id)?;
        let readiness = self.work_item_readiness(id)?;
        let blocked = matches!(readiness, WorkItemReadiness::Blocked { .. });
        let row = if let Some(doc) = self.work_items.get(&id) {
            row(
                doc,
                id,
                location,
                blocked,
                None,
                Some(WorkItemOutline {
                    estimated_minutes: doc.data.estimated_minutes.map(u32::from),
                    planned_time: doc.data.planned_time,
                    ..outline_item(
                        WorkItemSource::Native,
                        doc.data.parent_id,
                        doc.data.status,
                        readiness,
                    )
                }),
            )
        } else if let Some(doc) = self.tasks.get(&id) {
            row(
                doc,
                id,
                location,
                false,
                Some(id),
                Some(outline_item(
                    WorkItemSource::LegacyTask,
                    None,
                    doc.data.status,
                    readiness,
                )),
            )
        } else {
            let doc = self.units.get(&id)?;
            row(
                doc,
                id,
                location,
                self.graph.blocked(id),
                Some(doc.data.parent_task_id),
                Some(outline_item(
                    WorkItemSource::LegacyWorkUnit,
                    Some(doc.data.parent_task_id),
                    doc.data.status.into(),
                    readiness,
                )),
            )
        };
        Some(row)
    }

    /// Returns WorkItem query rows in Outline order. Outline itself keeps the
    /// compact IPC shape so unbounded Evidence or block lists cannot grow its rows.
    pub fn work_item_rows(&self) -> impl Iterator<Item = OutlineRow<'_>> {
        self.outline().into_iter().filter_map(|mut row| {
            self.add_work_item_fields(row.id, row.work_item.as_mut()?);
            Some(row)
        })
    }

    /// Returns the same WorkItem query projection for a single UUID.
    pub fn work_item_row(&self, id: Id) -> Option<OutlineRow<'_>> {
        let mut row = self.outline_work_item_row(id)?;
        self.add_work_item_fields(id, row.work_item.as_mut()?);
        Some(row)
    }

    /// Iterates the unified UUID index without constructing an Outline or
    /// cloning body, graph, Evidence or reservation data for each candidate.
    pub fn work_item_query_rows(&self) -> impl Iterator<Item = WorkItemQueryRow<'_>> {
        self.work_item_locations.iter().map(|(&id, location)| {
            let (title, parent_id, source, status, priority, tags, estimate, plan, deadline) =
                if let Some(doc) = self.work_items.get(&id) {
                    let item = &doc.data;
                    (
                        doc.title.as_str(),
                        item.parent_id,
                        WorkItemSource::Native,
                        item.status,
                        item.priority,
                        item.tags.as_slice(),
                        item.estimated_minutes.map(u32::from),
                        item.planned_time,
                        item.deadline,
                    )
                } else if let Some(doc) = self.tasks.get(&id) {
                    let task = &doc.data;
                    (
                        doc.title.as_str(),
                        None,
                        WorkItemSource::LegacyTask,
                        task.status,
                        task.priority,
                        task.tags.as_slice(),
                        None,
                        None,
                        task.deadline,
                    )
                } else {
                    let doc = &self.units[&id];
                    let unit = &doc.data;
                    (
                        doc.title.as_str(),
                        Some(unit.parent_task_id),
                        WorkItemSource::LegacyWorkUnit,
                        unit.status.into(),
                        unit.priority,
                        unit.tags.as_slice(),
                        unit.estimated_minutes,
                        None,
                        unit.deadline,
                    )
                };
            WorkItemQueryRow {
                id,
                title,
                revision: &self.revisions[&id],
                project_id: location.project_id,
                parent_id,
                source,
                status,
                readiness: self.work_item_readiness(id).expect("validated WorkItem"),
                priority,
                tags,
                estimated_minutes: estimate,
                planned_start: plan.map(|span| span.start()),
                planned_end: plan.map(|span| span.end()),
                deadline,
            }
        })
    }

    fn add_work_item_fields(&self, id: Id, item: &mut WorkItemOutline) {
        match item.source {
            WorkItemSource::Native => {
                let native = &self.work_items[&id].data;
                item.active_period = native.active_period;
                item.deadline = native.deadline;
                item.time_blocks.clone_from(&native.time_blocks);
                item.depends_on.clone_from(&native.depends_on);
                item.workflow_revision.clone_from(&native.workflow_revision);
                item.evidence.clone_from(&native.evidence);
            }
            WorkItemSource::LegacyTask => {
                let task = &self.tasks[&id].data;
                item.active_period = task.active_period;
                item.deadline = task.deadline;
            }
            WorkItemSource::LegacyWorkUnit => {
                let unit = &self.units[&id].data;
                item.estimated_minutes = unit.estimated_minutes;
                item.deadline = unit.deadline;
                item.time_blocks.clone_from(&unit.time_blocks);
                item.depends_on.clone_from(&unit.depends_on);
                item.workflow_revision.clone_from(&unit.workflow_revision);
                item.evidence.clone_from(&unit.evidence);
            }
        }
        item.field_capabilities = Some(field_capabilities(item));
    }

    fn work_item_status(&self, id: Id) -> Option<WorkItemStatus> {
        self.work_items
            .get(&id)
            .map(|doc| doc.data.status)
            .or_else(|| self.tasks.get(&id).map(|doc| doc.data.status))
            .or_else(|| self.units.get(&id).map(|doc| doc.data.status.into()))
    }

    /// Readiness and prerequisite status come from this validated snapshot.
    pub fn work_item_readiness(&self, id: Id) -> Option<WorkItemReadiness> {
        let status = self.work_item_status(id)?;
        let prerequisites = self
            .work_items
            .get(&id)
            .map(|doc| doc.data.depends_on.as_slice())
            .or_else(|| {
                self.units
                    .get(&id)
                    .map(|doc| doc.data.depends_on.as_slice())
            })
            .unwrap_or_default();
        Some(self.readiness_for(status, prerequisites))
    }

    fn readiness_for(&self, status: WorkItemStatus, prerequisites: &[Id]) -> WorkItemReadiness {
        WorkItemReadiness::derive(
            status,
            prerequisites.iter().map(|&prerequisite| {
                (
                    prerequisite,
                    self.work_item_status(prerequisite)
                        .expect("validated prerequisite"),
                )
            }),
        )
    }

    pub fn task(&self, id: Id) -> Option<&Document<Task>> {
        self.tasks.get(&id)
    }

    pub fn source(&self, id: Id) -> Option<&Path> {
        self.projects
            .get(&id)
            .map(|doc| doc.path.as_path())
            .or_else(|| self.tasks.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.work_items.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.units.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.events.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.reminders.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.inbox.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| self.time_blocks.get(&id).map(|doc| doc.path.as_path()))
            .or_else(|| {
                self.work_schedule
                    .as_ref()
                    .filter(|doc| doc.data.id == id)
                    .map(|doc| doc.path.as_path())
            })
    }

    /// Inbox entries in stable UUID order.
    pub fn inbox_entries(&self) -> impl Iterator<Item = &Document<InboxEntry>> {
        self.inbox.values()
    }

    /// The exact document revision observed when this snapshot was loaded.
    pub fn revision(&self, id: Id) -> Option<&Revision> {
        self.revisions.get(&id)
    }

    /// Returns locally recorded history from the native document's exact snapshot.
    pub fn work_item_history(&self, id: Id) -> Result<Option<Vec<WorkItemCompletion>>> {
        self.work_item(id)
            .map(|_| {
                let revision = self.revision(id).expect("native WorkItem has a revision");
                document::work_item_history(revision.source_bytes())
            })
            .transpose()
    }

    /// Compare exact source revisions and paths, including documents omitted from projections.
    pub fn has_same_documents(&self, other: &Self) -> bool {
        self.revisions == other.revisions
            && self
                .revisions
                .keys()
                .all(|&id| self.source(id) == other.source(id))
    }

    pub fn has_native_work_items(&self) -> bool {
        !self.work_items.is_empty()
    }

    pub fn is_work_unit(&self, id: Id) -> bool {
        self.units.contains_key(&id)
    }

    pub fn is_project(&self, id: Id) -> bool {
        self.projects.contains_key(&id)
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

    pub fn work_item(&self, id: Id) -> Option<&Document<WorkItem>> {
        self.work_items.get(&id)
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

fn append_native<'a>(entries: &mut Vec<CalendarEntry<'a>>, doc: &'a Document<WorkItem>) {
    let id = doc.data.id;
    append_plan(
        entries,
        id,
        &doc.title,
        doc.data.active_period,
        doc.data.deadline,
    );
    if let Some(when) = doc.data.planned_time {
        entries.push(CalendarEntry::time_block(
            id,
            &doc.title,
            when,
            mcbtodo_domain::Availability::Busy,
        ));
    }
    entries.extend(
        doc.data
            .time_blocks
            .iter()
            .map(|block| CalendarEntry::time_block(id, &doc.title, block.when, block.availability)),
    );
}

fn append_recurring_block<'a>(
    entries: &mut Vec<CalendarEntry<'a>>,
    doc: &'a Document<mcbtodo_domain::scheduling::StandaloneTimeBlock>,
    window: DateSpan,
    timezone: Tz,
) -> Result<()> {
    if let Some((start, end)) = date_window(window, timezone) {
        // Calendar accepts up to 367 civil dates, while scheduling
        // expansion limits each window to 366 elapsed days.
        let mut cursor = start;
        let mut seen = std::collections::BTreeSet::new();
        while cursor < end {
            let next = cursor
                .checked_add_signed(chrono::TimeDelta::days(
                    mcbtodo_domain::scheduling::MAX_QUERY_DAYS,
                ))
                .unwrap_or(end)
                .min(end);
            let span = DateTimeSpan::from_utc(cursor, next, timezone)?;
            for block in doc.data.expand_in_window(span)? {
                if !seen.insert(block.identity) {
                    continue;
                }
                let mut entry = CalendarEntry::time_block(
                    block.block_id,
                    &doc.title,
                    block.span,
                    block.availability,
                );
                entry.occurrence_key = block.identity.occurrence_key();
                entries.push(entry);
            }
            cursor = next;
        }
    }

    Ok(())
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

fn row<T>(
    doc: &Document<T>,
    id: Id,
    location: WorkItemLocation,
    blocked: bool,
    task_id: Option<Id>,
    work_item: Option<WorkItemOutline>,
) -> OutlineRow<'_> {
    OutlineRow {
        id,
        depth: location.depth,
        title: &doc.title,
        path: &doc.path,
        blocked,
        project_id: location.project_id,
        task_id,
        work_item,
    }
}

fn append_work_item_tree<'a>(
    rows: &mut Vec<OutlineRow<'a>>,
    children: &mut BTreeMap<Option<Id>, Vec<OutlineRow<'a>>>,
    parent: Option<Id>,
) {
    let mut stack = children.remove(&parent).unwrap_or_default();
    stack.reverse();
    while let Some(row) = stack.pop() {
        stack.extend(children.remove(&Some(row.id)).into_iter().flatten().rev());
        rows.push(row);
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
    work_items: BTreeMap<Id, Document<WorkItem>>,
    units: BTreeMap<Id, Document<WorkUnit>>,
    events: BTreeMap<Id, Document<CalendarEvent>>,
    reminders: BTreeMap<Id, Document<Reminder>>,
    inbox: BTreeMap<Id, Document<InboxEntry>>,
    work_schedule: Option<Document<WorkScheduleRecord>>,
    time_blocks: BTreeMap<Id, Document<mcbtodo_domain::scheduling::StandaloneTimeBlock>>,
}

impl Documents {
    fn read_markdown_paths(
        &mut self,
        paths: &[PathBuf],
        kind: Kind,
        overlay: &BTreeMap<PathBuf, (Kind, Option<String>)>,
    ) -> Result<()> {
        for path in paths {
            if path.extension().is_some_and(|extension| extension == "md")
                && !overlay.contains_key(path)
            {
                self.read_file(path, kind)?;
            }
        }
        Ok(())
    }

    fn read_file(&mut self, path: &Path, expected: Kind) -> Result<()> {
        ensure!(
            is_kind(path, fs::FileType::is_file)?,
            "expected a file at {}",
            path.display()
        );
        let source =
            fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        self.read_source(path, expected, source)
    }

    fn read_source(&mut self, path: &Path, expected: Kind, source: String) -> Result<()> {
        self.read(path, expected, Revision::from_source(source))
            .map(drop)
    }
}

impl Metadata {
    fn identity(&self) -> (Id, Kind) {
        match self {
            Metadata::Project(data) => (data.id, Kind::Project),
            Metadata::Task(data) => (data.id, Kind::Task),
            Metadata::WorkItem(data) => (data.id, Kind::WorkItem),
            Metadata::Unit(data) => (data.id, Kind::Unit),
            Metadata::Event(data) => (data.id, Kind::Event),
            Metadata::Reminder(data) => (data.id, Kind::Reminder),
            Metadata::Inbox(data) => (data.id, Kind::Inbox),
            Metadata::WorkSchedule(data) => (data.id, Kind::WorkSchedule),
            Metadata::TimeBlock(data) => (data.id(), Kind::TimeBlock),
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
            Metadata::WorkItem(data) => {
                self.work_items.insert(id, Document { path, title, data });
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
            Metadata::WorkSchedule(data) => {
                ensure!(
                    self.work_schedule.is_none(),
                    "multiple WorkSchedule documents"
                );
                self.work_schedule = Some(Document { path, title, data });
            }
            Metadata::TimeBlock(data) => {
                self.time_blocks.insert(id, Document { path, title, data });
            }
        }
        Ok(id)
    }

    fn work_item_locations(&self) -> Result<BTreeMap<Id, WorkItemLocation>> {
        let mut links = BTreeMap::new();
        links.extend(self.tasks.values().map(|doc| {
            (
                doc.data.id,
                WorkItemLinks {
                    parent_id: None,
                    project_id: Some(doc.data.project_id),
                },
            )
        }));
        links.extend(self.units.values().map(|doc| {
            (
                doc.data.id,
                WorkItemLinks {
                    parent_id: Some(doc.data.parent_task_id),
                    project_id: Some(doc.data.project_id),
                },
            )
        }));
        links.extend(
            self.work_items
                .values()
                .map(|doc| (doc.data.id, doc.data.links())),
        );
        // Include every decoded containment edge in cycle detection. The v1-specific
        // validation below additionally requires each WorkUnit's parent to be a v1 Task.
        resolve_work_item_locations(&links).map_err(|error| {
            let path = self.paths[&error.id].display().to_string();
            anyhow::Error::new(error).context(path)
        })
    }

    fn build(self, timezone: Tz, vault_id: Option<String>) -> Result<Vault> {
        for item in self.work_items.values() {
            if let Some(project_id) = item.data.project_id {
                ensure!(
                    self.projects.contains_key(&project_id),
                    "{} references missing project {project_id}",
                    item.path.display()
                );
            }
        }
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
        let work_item_locations = self.work_item_locations()?;
        for block in self.time_blocks.values() {
            if let Some(id) = block.data.target() {
                ensure!(
                    work_item_locations.contains_key(&id),
                    "{} references missing WorkItem {id}",
                    block.path.display()
                );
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
        if self
            .work_items
            .values()
            .any(|doc| !doc.data.depends_on.is_empty())
        {
            check_work_item_dependencies(
                self.work_items.values().map(|doc| &doc.data),
                self.tasks.keys().copied(),
                self.units.values().map(|doc| &doc.data),
                |id| self.paths.get(&id).map(PathBuf::as_path),
            )?;
        }
        Ok(Vault {
            vault_id,
            timezone,
            projects: self.projects,
            tasks: self.tasks,
            work_items: self.work_items,
            work_item_locations,
            units: self.units,
            events: self.events,
            reminders: self.reminders,
            inbox: self.inbox,
            work_schedule: self.work_schedule,
            time_blocks: self.time_blocks,
            graph,
            revisions: self.revisions,
        })
    }
}

fn build_graph(units: &BTreeMap<Id, Document<WorkUnit>>) -> Result<TaskGraph> {
    TaskGraph::build(units.values().map(|doc| &doc.data))
        .map_err(|error| graph_error(error, |id| &units[&id].path))
}

fn graph_error<'a>(error: GraphError, path: impl FnOnce(Id) -> &'a Path) -> anyhow::Error {
    let id = match error {
        GraphError::DuplicateUnit(id) | GraphError::Cycle(id) | GraphError::MissingOverride(id) => {
            id
        }
        GraphError::Missing { unit, .. } | GraphError::DuplicateEdge { unit, .. } => unit,
    };
    anyhow::Error::new(error).context(path(id).display().to_string())
}

fn check_work_item_dependencies<'a>(
    items: impl Iterator<Item = &'a WorkItem>,
    tasks: impl Iterator<Item = Id>,
    units: impl Iterator<Item = &'a WorkUnit>,
    path: impl Fn(Id) -> Option<&'a Path>,
) -> Result<()> {
    validate_work_item_dependencies(
        items
            .map(|item| (item.id, item.depends_on.clone()))
            .chain(tasks.map(|id| (id, Vec::new())))
            .chain(units.map(|unit| (unit.id, unit.depends_on.clone()))),
    )
    .map_err(|error| {
        let (id, problem) = match error {
            GraphError::Missing { unit, prerequisite } => (
                unit,
                format!("references missing WorkItem prerequisite {prerequisite}"),
            ),
            GraphError::DuplicateEdge { unit, prerequisite } => (
                unit,
                format!("lists WorkItem prerequisite {prerequisite} more than once"),
            ),
            GraphError::Cycle(id) => (id, "dependency cycle (including self-dependencies)".into()),
            GraphError::DuplicateUnit(id) => (id, "duplicate identity".into()),
            GraphError::MissingOverride(_) => unreachable!("no dependency override"),
        };
        let source = path(id)
            .map(|path| format!("{}: ", path.display()))
            .unwrap_or_default();
        anyhow::anyhow!("{source}WorkItem {id}: {problem}")
    })
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let metadata = match fs::symlink_metadata(dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", dir.display())),
    };
    ensure!(metadata.is_dir(), "expected directory at {}", dir.display());
    let mut paths = fs::read_dir(dir)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<io::Result<Vec<_>>>()
        })
        .with_context(|| format!("listing {}", dir.display()))?;
    paths.sort_unstable();
    Ok(paths)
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
