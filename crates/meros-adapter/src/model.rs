//! Adapter-owned payload types, contract kinds and relation schemas.
//!
//! Payloads carry raw validated contract attributes and contain no Meros
//! `ObjectId`s. Business UUIDs live in the adapter's external identity map.

use meros::{
    MerosError, Multiplicity::ExactlyOne, ObjectId, RoleTarget, StoreRead, StoreWrite, TypeKey,
    query::Query,
};

pub const KIND_PROJECT: &str = "mcbtodo.project/v1";
pub const KIND_TASK: &str = "mcbtodo.task/v1";
pub const KIND_WORK_UNIT: &str = "mcbtodo.work-unit/v1";
pub const KIND_CALENDAR_EVENT: &str = "mcbtodo.calendar-event/v1";
pub const KIND_REMINDER: &str = "mcbtodo.reminder/v1";
pub const KIND_INBOX_ENTRY: &str = "mcbtodo.inbox-entry/v1";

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

    pub fn schema_key(self) -> &'static str {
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
    store.register_type::<ProjectPayload>(KIND_PROJECT)?;
    store.register_type::<TaskPayload>(KIND_TASK)?;
    store.register_type::<WorkUnitPayload>(KIND_WORK_UNIT)?;
    store.register_type::<CalendarEventPayload>(KIND_CALENDAR_EVENT)?;
    store.register_type::<ReminderPayload>(KIND_REMINDER)?;
    store.register_type::<InboxEntryPayload>(KIND_INBOX_ENTRY)?;

    let data = |kind: &str| RoleTarget::Data(TypeKey::from(kind));
    for (schema, source, target) in [
        (SCHEMA_REF_PROJECT, RoleTarget::Any, data(KIND_PROJECT)),
        (
            SCHEMA_REF_PARENT_TASK,
            data(KIND_WORK_UNIT),
            data(KIND_TASK),
        ),
        (
            SCHEMA_REF_DEPENDS_ON,
            data(KIND_WORK_UNIT),
            data(KIND_WORK_UNIT),
        ),
        (SCHEMA_REF_TEMPLATE, data(KIND_TASK), data(KIND_TASK)),
        (SCHEMA_REF_TARGET, data(KIND_REMINDER), RoleTarget::Any),
    ] {
        store.register_schema(
            schema,
            [
                ("source", source, ExactlyOne),
                ("target", target, ExactlyOne),
            ],
        )?;
    }
    Ok(())
}

/// Decode a binary reference returned by the source-role index, regardless of binding order.
pub(crate) fn relation_target<S: StoreRead>(
    store: &S,
    schema: &str,
    relation: ObjectId,
) -> Result<ObjectId, MerosError> {
    Query::new(store)
        .binding_pair(relation, "source", "target")?
        .map(|(_, target)| target)
        .ok_or_else(|| MerosError::MissingRole {
            schema: schema.to_owned(),
            role: "target".to_owned(),
        })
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
