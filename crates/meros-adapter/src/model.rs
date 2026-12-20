//! Adapter-owned payload types, contract kinds and relation schemas.
//!
//! Payloads carry raw validated contract attributes and contain no Meros
//! `ObjectId`s. Business UUIDs live in the adapter's external identity map.

use meros::{Links, MerosError, Objects, RoleTarget, StoreWrite};

pub const KIND_PROJECT: &str = "mcbtodo.project/v1";
pub const KIND_TASK: &str = "mcbtodo.task/v1";
pub const KIND_WORK_UNIT: &str = "mcbtodo.work-unit/v1";
pub const KIND_CALENDAR_EVENT: &str = "mcbtodo.calendar-event/v1";
pub const KIND_REMINDER: &str = "mcbtodo.reminder/v1";
pub const KIND_INBOX_ENTRY: &str = "mcbtodo.inbox-entry/v1";

const PROJECTS: Objects<ProjectPayload> = Objects::new(KIND_PROJECT);
const TASKS: Objects<TaskPayload> = Objects::new(KIND_TASK);
pub(crate) const WORK_UNITS: Objects<WorkUnitPayload> = Objects::new(KIND_WORK_UNIT);
const CALENDAR_EVENTS: Objects<CalendarEventPayload> = Objects::new(KIND_CALENDAR_EVENT);
const REMINDERS: Objects<ReminderPayload> = Objects::new(KIND_REMINDER);
const INBOX_ENTRIES: Objects<InboxEntryPayload> = Objects::new(KIND_INBOX_ENTRY);

pub const SCHEMA_REF_PROJECT: &str = "mcbtodo.projection.ref.project";
pub const SCHEMA_REF_PARENT_TASK: &str = "mcbtodo.projection.ref.parent_task";
pub const SCHEMA_REF_DEPENDS_ON: &str = "mcbtodo.projection.ref.depends_on";
pub const SCHEMA_REF_TEMPLATE: &str = "mcbtodo.projection.ref.template";
pub const SCHEMA_REF_TARGET: &str = "mcbtodo.projection.ref.target";

pub const TYPE_KEYS: [&str; 6] = [
    KIND_PROJECT,
    KIND_TASK,
    KIND_WORK_UNIT,
    KIND_CALENDAR_EVENT,
    KIND_REMINDER,
    KIND_INBOX_ENTRY,
];

pub const SCHEMA_KEYS: [&str; 5] = [
    SCHEMA_REF_PROJECT,
    SCHEMA_REF_PARENT_TASK,
    SCHEMA_REF_DEPENDS_ON,
    SCHEMA_REF_TEMPLATE,
    SCHEMA_REF_TARGET,
];

/// One of the six projection v1 entity kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntityKind {
    Project,
    Task,
    WorkUnit,
    CalendarEvent,
    Reminder,
    InboxEntry,
}

impl EntityKind {
    pub fn from_contract(kind: &str) -> Option<Self> {
        match kind {
            KIND_PROJECT => Some(Self::Project),
            KIND_TASK => Some(Self::Task),
            KIND_WORK_UNIT => Some(Self::WorkUnit),
            KIND_CALENDAR_EVENT => Some(Self::CalendarEvent),
            KIND_REMINDER => Some(Self::Reminder),
            KIND_INBOX_ENTRY => Some(Self::InboxEntry),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => KIND_PROJECT,
            Self::Task => KIND_TASK,
            Self::WorkUnit => KIND_WORK_UNIT,
            Self::CalendarEvent => KIND_CALENDAR_EVENT,
            Self::Reminder => KIND_REMINDER,
            Self::InboxEntry => KIND_INBOX_ENTRY,
        }
    }
}

/// Closed set of projection v1 reference relations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RefRel {
    Project,
    ParentTask,
    DependsOn,
    Template,
    Target,
}

impl RefRel {
    pub fn from_contract(rel: &str) -> Option<Self> {
        match rel {
            "project" => Some(Self::Project),
            "parent_task" => Some(Self::ParentTask),
            "depends_on" => Some(Self::DependsOn),
            "template" => Some(Self::Template),
            "target" => Some(Self::Target),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::ParentTask => "parent_task",
            Self::DependsOn => "depends_on",
            Self::Template => "template",
            Self::Target => "target",
        }
    }

    pub(crate) const fn links(self) -> Links<'static> {
        Links::new(self.schema_key(), "source", "target")
    }

    pub const fn schema_key(self) -> &'static str {
        match self {
            Self::Project => SCHEMA_REF_PROJECT,
            Self::ParentTask => SCHEMA_REF_PARENT_TASK,
            Self::DependsOn => SCHEMA_REF_DEPENDS_ON,
            Self::Template => SCHEMA_REF_TEMPLATE,
            Self::Target => SCHEMA_REF_TARGET,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectPayload {
    pub attributes: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TaskPayload {
    pub attributes: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorkUnitPayload {
    pub status: String,
    pub attributes: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarEventPayload {
    pub attributes: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReminderPayload {
    pub attributes: serde_json::Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InboxEntryPayload {
    pub attributes: serde_json::Value,
}

/// Register the six adapter payload types and five relation schemas.
///
/// `project` and `target` use `RoleTarget::Any` for the source/target because
/// `RoleTarget` cannot express a union of allowed data types. The projection
/// contract validator checks the exact source/target kind pair.
pub fn register_adapter<S: StoreWrite>(store: &mut S) -> Result<(), MerosError> {
    PROJECTS.register(store)?;
    TASKS.register(store)?;
    WORK_UNITS.register(store)?;
    CALENDAR_EVENTS.register(store)?;
    REMINDERS.register(store)?;
    INBOX_ENTRIES.register(store)?;

    for (relation, source, target) in [
        (RefRel::Project, RoleTarget::Any, PROJECTS.role()),
        (RefRel::ParentTask, WORK_UNITS.role(), TASKS.role()),
        (RefRel::DependsOn, WORK_UNITS.role(), WORK_UNITS.role()),
        (RefRel::Template, TASKS.role(), TASKS.role()),
        (RefRel::Target, REMINDERS.role(), RoleTarget::Any),
    ] {
        relation.links().register_roles(store, source, target)?;
    }
    Ok(())
}

/// Map one stored relation schema key back to its contract relation.
pub fn rel_from_schema(schema_key: &str) -> Option<RefRel> {
    match schema_key {
        SCHEMA_REF_PROJECT => Some(RefRel::Project),
        SCHEMA_REF_PARENT_TASK => Some(RefRel::ParentTask),
        SCHEMA_REF_DEPENDS_ON => Some(RefRel::DependsOn),
        SCHEMA_REF_TEMPLATE => Some(RefRel::Template),
        SCHEMA_REF_TARGET => Some(RefRel::Target),
        _ => None,
    }
}
