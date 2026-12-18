//! Explicit Workflow v2 types, closed versioned Record schemas, value bounds,
//! and reference types.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const V2_TYPE_SYSTEM_VERSION: u32 = 1;
pub const MIN_YEAR: i32 = 1;
pub const MAX_YEAR: i32 = 9999;
/// ±100 Julian years in milliseconds; safely bounded away from `i64` overflow.
pub const MAX_DURATION_MS: i64 = 3_155_760_000_000;
/// Matches the bounded Worker wire frame size (8 MiB).
pub const MAX_ARTIFACT_BYTES: u64 = 8 * 1024 * 1024;
pub const MAX_MEDIA_TYPE_BYTES: usize = 128;
pub const MAX_SCHEMA_NAME_BYTES: usize = 64;
pub const MAX_FIELD_NAME_BYTES: usize = 64;

/// Configurable validation and encoding budgets for v2 values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValueBudget {
    pub max_depth: usize,
    pub max_list_len: usize,
    pub max_record_fields: usize,
    pub max_string_bytes: usize,
    pub max_encoded_bytes: usize,
    pub max_nodes: usize,
}

impl Default for ValueBudget {
    fn default() -> Self {
        Self {
            max_depth: 16,
            max_list_len: 200,
            max_record_fields: 64,
            max_string_bytes: 16 * 1024,
            max_encoded_bytes: 128 * 1024,
            max_nodes: 8192,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TypeError {
    #[error("invalid schema identifier `{0}`")]
    InvalidSchemaId(String),
    #[error("invalid field name `{0}`")]
    InvalidFieldName(String),
    #[error("duplicate schema `{0}`")]
    DuplicateSchema(SchemaId),
    #[error("unknown record schema `{0}`")]
    UnknownSchema(SchemaId),
    #[error("recursive record schema cycle involving `{0}`")]
    SchemaCycle(SchemaId),
    #[error("record schema `{schema}` has mismatched field key `{key}` vs `{field_name}`")]
    MismatchedFieldKey {
        schema: SchemaId,
        key: String,
        field_name: String,
    },
    #[error("type mismatch at `{path}`: expected {expected}, got {actual}")]
    TypeMismatch {
        path: String,
        expected: String,
        actual: String,
    },
    #[error("record schema mismatch at `{path}`: expected `{expected}`, got `{actual}`")]
    SchemaMismatch {
        path: String,
        expected: SchemaId,
        actual: SchemaId,
    },
    #[error("unknown field `{field}` in closed record `{schema}` at `{path}`")]
    UnknownField {
        path: String,
        schema: SchemaId,
        field: String,
    },
    #[error("missing required field `{field}` in closed record `{schema}` at `{path}`")]
    MissingField {
        path: String,
        schema: SchemaId,
        field: String,
    },
    #[error("value depth {depth} exceeds limit {limit} at `{path}`")]
    DepthLimitExceeded {
        path: String,
        depth: usize,
        limit: usize,
    },
    #[error("value node count exceeds limit {limit} at `{path}`")]
    NodeLimitExceeded { path: String, limit: usize },
    #[error("list length {len} exceeds limit {limit} at `{path}`")]
    ListLengthExceeded {
        path: String,
        len: usize,
        limit: usize,
    },
    #[error("record field count {len} exceeds limit {limit} at `{path}`")]
    RecordFieldLimitExceeded {
        path: String,
        len: usize,
        limit: usize,
    },
    #[error("string byte length {len} exceeds limit {limit} at `{path}`")]
    StringBytesExceeded {
        path: String,
        len: usize,
        limit: usize,
    },
    #[error("scalar out of bounds at `{path}`: {detail}")]
    ScalarOutOfBounds { path: String, detail: String },
    #[error("invalid reference at `{path}`: {detail}")]
    InvalidReference { path: String, detail: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Project,
    Task,
    WorkUnit,
    WorkItem,
    InboxEntry,
    CalendarEvent,
    Reminder,
}

impl EntityKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::Task => "task",
            Self::WorkUnit => "work_unit",
            Self::WorkItem => "work_item",
            Self::InboxEntry => "inbox_entry",
            Self::CalendarEvent => "calendar_event",
            Self::Reminder => "reminder",
        }
    }
}

impl fmt::Display for EntityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Identifies a closed record schema by name and strictly positive version.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchemaId {
    pub name: String,
    pub version: u32,
}

impl SchemaId {
    pub fn new(name: impl Into<String>, version: u32) -> Self {
        Self {
            name: name.into(),
            version,
        }
    }

    pub fn validate(&self) -> Result<(), TypeError> {
        let mut bytes = self.name.bytes();
        let valid_name = !self.name.is_empty()
            && self.name.len() <= MAX_SCHEMA_NAME_BYTES
            && bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
            && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'));
        if !valid_name || self.version == 0 {
            return Err(TypeError::InvalidSchemaId(self.to_string()));
        }
        Ok(())
    }
}

impl fmt::Display for SchemaId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}@{}", self.name, self.version)
    }
}

/// Explicit Workflow v2 type algebra.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Type {
    Bool,
    I64,
    String,
    Uuid,
    Date,
    Instant,
    Duration,
    Option { inner: Box<Type> },
    List { item: Box<Type> },
    Record { schema: SchemaId },
    EntityRef { entity_kind: EntityKind },
    ArtifactRef,
}

impl Type {
    pub fn option(inner: Self) -> Self {
        Self::Option {
            inner: Box::new(inner),
        }
    }

    pub fn list(item: Self) -> Self {
        Self::List {
            item: Box::new(item),
        }
    }

    pub fn record(name: impl Into<String>, version: u32) -> Self {
        Self::Record {
            schema: SchemaId::new(name, version),
        }
    }

    pub fn entity_ref(entity_kind: EntityKind) -> Self {
        Self::EntityRef { entity_kind }
    }

    pub fn is_ordered_scalar(&self) -> bool {
        matches!(
            self,
            Self::I64 | Self::String | Self::Date | Self::Instant | Self::Duration
        )
    }
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool => f.write_str("bool"),
            Self::I64 => f.write_str("i64"),
            Self::String => f.write_str("string"),
            Self::Uuid => f.write_str("uuid"),
            Self::Date => f.write_str("date"),
            Self::Instant => f.write_str("instant"),
            Self::Duration => f.write_str("duration"),
            Self::Option { inner } => write!(f, "Option<{inner}>"),
            Self::List { item } => write!(f, "List<{item}>"),
            Self::Record { schema } => write!(f, "Record<{schema}>"),
            Self::EntityRef { entity_kind } => write!(f, "EntityRef<{entity_kind}>"),
            Self::ArtifactRef => f.write_str("ArtifactRef"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordField {
    pub name: String,
    pub ty: Type,
    #[serde(default)]
    pub sensitive: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordSchema {
    pub id: SchemaId,
    pub fields: BTreeMap<String, RecordField>,
}

impl RecordSchema {
    pub fn new(
        id: SchemaId,
        fields: impl IntoIterator<Item = RecordField>,
    ) -> Result<Self, TypeError> {
        id.validate()?;
        let mut map = BTreeMap::new();
        for field in fields {
            if !valid_field_name(&field.name) {
                return Err(TypeError::InvalidFieldName(field.name));
            }
            if map.insert(field.name.clone(), field).is_some() {
                return Err(TypeError::InvalidFieldName(format!(
                    "duplicate field in `{id}`"
                )));
            }
        }
        Ok(Self { id, fields: map })
    }
}

/// Registry of closed versioned Record schemas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SchemaRegistry {
    schemas: BTreeMap<SchemaId, RecordSchema>,
}

impl SchemaRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry populated with built-in schemas for Workflow v2 and `work.query@1`.
    pub fn builtin() -> Self {
        let mut registry = Self::new();
        for schema in builtin_schemas() {
            registry
                .register(schema)
                .expect("built-in v2 schemas must be valid");
        }
        registry
            .validate_all()
            .expect("built-in v2 schemas must form a valid acyclic registry");
        registry
    }

    pub fn register(&mut self, schema: RecordSchema) -> Result<(), TypeError> {
        schema.id.validate()?;
        for (key, field) in &schema.fields {
            if key != &field.name {
                return Err(TypeError::MismatchedFieldKey {
                    schema: schema.id.clone(),
                    key: key.clone(),
                    field_name: field.name.clone(),
                });
            }
            if !valid_field_name(&field.name) {
                return Err(TypeError::InvalidFieldName(field.name.clone()));
            }
        }
        if self.schemas.contains_key(&schema.id) {
            return Err(TypeError::DuplicateSchema(schema.id));
        }
        self.schemas.insert(schema.id.clone(), schema);
        Ok(())
    }

    pub fn get(&self, id: &SchemaId) -> Option<&RecordSchema> {
        self.schemas.get(id)
    }

    pub fn schemas(&self) -> &BTreeMap<SchemaId, RecordSchema> {
        &self.schemas
    }

    /// Ensures all referenced `Record` schemas exist and are acyclic.
    pub fn validate_all(&self) -> Result<(), TypeError> {
        let mut visited = BTreeSet::new();
        let mut visiting = BTreeSet::new();
        for id in self.schemas.keys() {
            self.validate_schema_node(id, &mut visiting, &mut visited)?;
        }
        Ok(())
    }

    /// Validates that a single type references only known, acyclic schemas.
    pub fn validate_type(&self, ty: &Type) -> Result<(), TypeError> {
        let mut refs = BTreeSet::new();
        collect_type_schemas(ty, &mut refs);
        let mut visited = BTreeSet::new();
        let mut visiting = BTreeSet::new();
        for id in refs {
            self.validate_schema_node(&id, &mut visiting, &mut visited)?;
        }
        Ok(())
    }

    /// Deterministic SHA-256 digest of the closed schema closure for publication pinning.
    pub fn type_closure_digest(&self, ty: &Type) -> Result<String, TypeError> {
        let mut closure = BTreeMap::new();
        self.collect_type_closure(ty, &mut closure)?;
        let bytes = serde_json::to_vec(&(ty, closure)).expect("schemas serialize canonically");
        Ok(hex::encode(Sha256::digest(bytes)))
    }

    fn collect_type_closure(
        &self,
        ty: &Type,
        out: &mut BTreeMap<String, RecordSchema>,
    ) -> Result<(), TypeError> {
        let mut pending = BTreeSet::new();
        collect_type_schemas(ty, &mut pending);
        let mut visited = BTreeSet::new();
        let mut visiting = BTreeSet::new();
        while let Some(id) = pending.pop_first() {
            self.validate_schema_node(&id, &mut visiting, &mut visited)?;
            let key = id.to_string();
            if out.contains_key(&key) {
                continue;
            }
            let schema = self
                .schemas
                .get(&id)
                .ok_or_else(|| TypeError::UnknownSchema(id.clone()))?;
            for field in schema.fields.values() {
                collect_type_schemas(&field.ty, &mut pending);
            }
            out.insert(key, schema.clone());
        }
        Ok(())
    }

    fn validate_schema_node(
        &self,
        id: &SchemaId,
        visiting: &mut BTreeSet<SchemaId>,
        visited: &mut BTreeSet<SchemaId>,
    ) -> Result<(), TypeError> {
        id.validate()?;
        if visited.contains(id) {
            return Ok(());
        }
        if !visiting.insert(id.clone()) {
            return Err(TypeError::SchemaCycle(id.clone()));
        }
        let schema = self
            .schemas
            .get(id)
            .ok_or_else(|| TypeError::UnknownSchema(id.clone()))?;
        let mut referenced = BTreeSet::new();
        for field in schema.fields.values() {
            collect_type_schemas(&field.ty, &mut referenced);
        }
        for child in referenced {
            self.validate_schema_node(&child, visiting, visited)?;
        }
        visiting.remove(id);
        visited.insert(id.clone());
        Ok(())
    }
}

fn collect_type_schemas(ty: &Type, out: &mut BTreeSet<SchemaId>) {
    match ty {
        Type::Option { inner } => collect_type_schemas(inner, out),
        Type::List { item } => collect_type_schemas(item, out),
        Type::Record { schema } => {
            out.insert(schema.clone());
        }
        _ => {}
    }
}

fn valid_field_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    !name.is_empty()
        && name.len() <= MAX_FIELD_NAME_BYTES
        && bytes.next().is_some_and(|b| b.is_ascii_lowercase())
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Bounded signed millisecond duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DurationValue(i64);

impl DurationValue {
    pub fn from_millis(milliseconds: i64) -> Result<Self, TypeError> {
        if !(-MAX_DURATION_MS..=MAX_DURATION_MS).contains(&milliseconds) {
            return Err(TypeError::ScalarOutOfBounds {
                path: "<duration>".to_owned(),
                detail: format!("duration {milliseconds} ms exceeds ±{MAX_DURATION_MS} ms bound"),
            });
        }
        Ok(Self(milliseconds))
    }

    pub const fn as_millis(self) -> i64 {
        self.0
    }
}

/// Typed reference to a domain entity carrying UUID, kind, and optional observed revision digest.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityRef {
    pub kind: EntityKind,
    pub id: Uuid,
    pub revision: Option<String>,
}

/// Typed reference to a content-addressed artifact carrying digest, media type, and byte size.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ArtifactRef {
    pub digest: String,
    pub media_type: String,
    pub size_bytes: u64,
}

/// Closed typed Record instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordValue {
    pub schema: SchemaId,
    pub fields: BTreeMap<String, Value>,
}

/// Runtime value in the explicit Workflow v2 type system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Bool(bool),
    I64(i64),
    String(String),
    Uuid(Uuid),
    Date(NaiveDate),
    Instant(DateTime<Utc>),
    Duration(DurationValue),
    Option(Option<Box<Value>>),
    List(Vec<Value>),
    Record(RecordValue),
    EntityRef(EntityRef),
    ArtifactRef(ArtifactRef),
}

impl Value {
    pub fn some(value: Self) -> Self {
        Self::Option(Some(Box::new(value)))
    }

    pub fn none() -> Self {
        Self::Option(None)
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            Self::Bool(_) => "bool",
            Self::I64(_) => "i64",
            Self::String(_) => "string",
            Self::Uuid(_) => "uuid",
            Self::Date(_) => "date",
            Self::Instant(_) => "instant",
            Self::Duration(_) => "duration",
            Self::Option(_) => "option",
            Self::List(_) => "list",
            Self::Record(_) => "record",
            Self::EntityRef(_) => "entity_ref",
            Self::ArtifactRef(_) => "artifact_ref",
        }
    }

    /// Rough in-memory byte estimate used by expression memory budgets.
    pub fn approx_memory_bytes(&self) -> usize {
        match self {
            Self::Bool(_)
            | Self::I64(_)
            | Self::Uuid(_)
            | Self::Date(_)
            | Self::Instant(_)
            | Self::Duration(_) => 16,
            Self::String(s) => 24 + s.len(),
            Self::Option(None) => 8,
            Self::Option(Some(inner)) => 16 + inner.approx_memory_bytes(),
            Self::List(items) => 24 + items.iter().map(Self::approx_memory_bytes).sum::<usize>(),
            Self::Record(record) => {
                32 + record.schema.name.len()
                    + record
                        .fields
                        .iter()
                        .map(|(k, v)| 24 + k.len() + v.approx_memory_bytes())
                        .sum::<usize>()
            }
            Self::EntityRef(eref) => 32 + eref.revision.as_ref().map_or(0, String::len),
            Self::ArtifactRef(aref) => 32 + aref.digest.len() + aref.media_type.len(),
        }
    }
}

pub fn is_valid_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn is_valid_media_type(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_MEDIA_TYPE_BYTES
        && value.contains('/')
        && value
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b.is_ascii_control())
}

/// Validates a value against an explicit v2 type, closed record registry, and value budget.
pub fn validate_value(
    value: &Value,
    expected: &Type,
    registry: &SchemaRegistry,
    budget: &ValueBudget,
) -> Result<(), TypeError> {
    let mut nodes = 0usize;
    validate_value_at(value, expected, registry, budget, 1, &mut nodes, "$")
}

fn validate_value_at(
    value: &Value,
    expected: &Type,
    registry: &SchemaRegistry,
    budget: &ValueBudget,
    depth: usize,
    nodes: &mut usize,
    path: &str,
) -> Result<(), TypeError> {
    if depth > budget.max_depth {
        return Err(TypeError::DepthLimitExceeded {
            path: path.to_owned(),
            depth,
            limit: budget.max_depth,
        });
    }
    *nodes += 1;
    if *nodes > budget.max_nodes {
        return Err(TypeError::NodeLimitExceeded {
            path: path.to_owned(),
            limit: budget.max_nodes,
        });
    }

    match (value, expected) {
        (Value::Bool(_), Type::Bool)
        | (Value::I64(_), Type::I64)
        | (Value::Uuid(_), Type::Uuid) => Ok(()),
        (Value::String(s), Type::String) => {
            if s.len() > budget.max_string_bytes {
                return Err(TypeError::StringBytesExceeded {
                    path: path.to_owned(),
                    len: s.len(),
                    limit: budget.max_string_bytes,
                });
            }
            Ok(())
        }
        (Value::Date(date), Type::Date) => {
            if !(MIN_YEAR..=MAX_YEAR).contains(&date.year()) {
                return Err(TypeError::ScalarOutOfBounds {
                    path: path.to_owned(),
                    detail: format!("date year {} outside {MIN_YEAR}..={MAX_YEAR}", date.year()),
                });
            }
            Ok(())
        }
        (Value::Instant(instant), Type::Instant) => {
            if !(MIN_YEAR..=MAX_YEAR).contains(&instant.year()) {
                return Err(TypeError::ScalarOutOfBounds {
                    path: path.to_owned(),
                    detail: format!(
                        "instant year {} outside {MIN_YEAR}..={MAX_YEAR}",
                        instant.year()
                    ),
                });
            }
            Ok(())
        }
        (Value::Duration(duration), Type::Duration) => {
            if !(-MAX_DURATION_MS..=MAX_DURATION_MS).contains(&duration.as_millis()) {
                return Err(TypeError::ScalarOutOfBounds {
                    path: path.to_owned(),
                    detail: format!(
                        "duration {} ms exceeds ±{MAX_DURATION_MS} ms bound",
                        duration.as_millis()
                    ),
                });
            }
            Ok(())
        }
        (Value::Option(None), Type::Option { .. }) => Ok(()),
        (
            Value::Option(Some(inner)),
            Type::Option {
                inner: expected_inner,
            },
        ) => validate_value_at(
            inner,
            expected_inner,
            registry,
            budget,
            depth + 1,
            nodes,
            &format!("{path}?"),
        ),
        (
            Value::List(items),
            Type::List {
                item: expected_item,
            },
        ) => {
            if items.len() > budget.max_list_len {
                return Err(TypeError::ListLengthExceeded {
                    path: path.to_owned(),
                    len: items.len(),
                    limit: budget.max_list_len,
                });
            }
            for (index, item) in items.iter().enumerate() {
                validate_value_at(
                    item,
                    expected_item,
                    registry,
                    budget,
                    depth + 1,
                    nodes,
                    &format!("{path}[{index}]"),
                )?;
            }
            Ok(())
        }
        (
            Value::Record(record),
            Type::Record {
                schema: expected_schema,
            },
        ) => {
            expected_schema.validate()?;
            record.schema.validate()?;
            if record.schema != *expected_schema {
                return Err(TypeError::SchemaMismatch {
                    path: path.to_owned(),
                    expected: expected_schema.clone(),
                    actual: record.schema.clone(),
                });
            }
            let schema = registry
                .get(expected_schema)
                .ok_or_else(|| TypeError::UnknownSchema(expected_schema.clone()))?;
            if record.fields.len() > budget.max_record_fields {
                return Err(TypeError::RecordFieldLimitExceeded {
                    path: path.to_owned(),
                    len: record.fields.len(),
                    limit: budget.max_record_fields,
                });
            }
            for field_name in record.fields.keys() {
                if !schema.fields.contains_key(field_name) {
                    return Err(TypeError::UnknownField {
                        path: path.to_owned(),
                        schema: expected_schema.clone(),
                        field: field_name.clone(),
                    });
                }
            }
            for (field_name, field_def) in &schema.fields {
                let Some(field_value) = record.fields.get(field_name) else {
                    return Err(TypeError::MissingField {
                        path: path.to_owned(),
                        schema: expected_schema.clone(),
                        field: field_name.clone(),
                    });
                };
                validate_value_at(
                    field_value,
                    &field_def.ty,
                    registry,
                    budget,
                    depth + 1,
                    nodes,
                    &format!("{path}.{field_name}"),
                )?;
            }
            Ok(())
        }
        (Value::EntityRef(eref), Type::EntityRef { entity_kind }) => {
            if eref.kind != *entity_kind {
                return Err(TypeError::TypeMismatch {
                    path: path.to_owned(),
                    expected: expected.to_string(),
                    actual: format!("EntityRef<{}>", eref.kind),
                });
            }
            if let Some(rev) = &eref.revision
                && !is_valid_sha256_hex(rev)
            {
                return Err(TypeError::InvalidReference {
                    path: path.to_owned(),
                    detail: format!(
                        "entity revision `{rev}` must be 64 lowercase hexadecimal digits"
                    ),
                });
            }
            Ok(())
        }
        (Value::ArtifactRef(aref), Type::ArtifactRef) => {
            if !is_valid_sha256_hex(&aref.digest) {
                return Err(TypeError::InvalidReference {
                    path: path.to_owned(),
                    detail: format!(
                        "artifact digest `{}` must be 64 lowercase hexadecimal digits",
                        aref.digest
                    ),
                });
            }
            if !is_valid_media_type(&aref.media_type) {
                return Err(TypeError::InvalidReference {
                    path: path.to_owned(),
                    detail: format!("invalid artifact media_type `{}`", aref.media_type),
                });
            }
            if aref.size_bytes > MAX_ARTIFACT_BYTES {
                return Err(TypeError::InvalidReference {
                    path: path.to_owned(),
                    detail: format!(
                        "artifact size {} exceeds limit {MAX_ARTIFACT_BYTES}",
                        aref.size_bytes
                    ),
                });
            }
            Ok(())
        }
        (actual, expected) => Err(TypeError::TypeMismatch {
            path: path.to_owned(),
            expected: expected.to_string(),
            actual: actual.kind_name().to_owned(),
        }),
    }
}

fn field(name: &str, ty: Type) -> RecordField {
    RecordField {
        name: name.to_owned(),
        ty,
        sensitive: false,
    }
}

/// Built-in closed schemas aligned with the #16 design report and Phase 2 WorkItem Query.
fn builtin_schemas() -> Vec<RecordSchema> {
    vec![
        RecordSchema::new(
            SchemaId::new("WorkQuery", 1),
            [
                field("preset", Type::option(Type::String)),
                field("query_json", Type::option(Type::String)),
                field("project_id", Type::option(Type::Uuid)),
                field("limit", Type::option(Type::I64)),
            ],
        )
        .expect("WorkQuery@1"),
        RecordSchema::new(
            SchemaId::new("Deadline", 1),
            [
                field("kind", Type::String),
                field("date", Type::option(Type::Date)),
                field("instant", Type::option(Type::Instant)),
                field("timezone", Type::option(Type::String)),
            ],
        )
        .expect("Deadline@1"),
        RecordSchema::new(
            SchemaId::new("WorkItemRow", 1),
            [
                field("item", Type::entity_ref(EntityKind::WorkItem)),
                field("source", Type::String),
                field("title", Type::String),
                field("status", Type::String),
                field("priority", Type::String),
                field("readiness", Type::String),
                field(
                    "blocked_by",
                    Type::list(Type::entity_ref(EntityKind::WorkItem)),
                ),
                field(
                    "effective_project",
                    Type::option(Type::entity_ref(EntityKind::Project)),
                ),
                field(
                    "parent",
                    Type::option(Type::entity_ref(EntityKind::WorkItem)),
                ),
                field("tags", Type::list(Type::String)),
                field("estimated_minutes", Type::option(Type::I64)),
                field("deadline", Type::option(Type::record("Deadline", 1))),
                field("planned_start", Type::option(Type::Instant)),
                field("planned_end", Type::option(Type::Instant)),
            ],
        )
        .expect("WorkItemRow@1"),
        RecordSchema::new(
            SchemaId::new("SnapshotRef", 1),
            [
                field("source", Type::String),
                field("query_digest", Type::String),
                field("page_digest", Type::String),
                field("vault_fingerprint", Type::String),
            ],
        )
        .expect("SnapshotRef@1"),
        RecordSchema::new(
            SchemaId::new("QueryPage", 1),
            [
                field("rows", Type::list(Type::record("WorkItemRow", 1))),
                field("as_of", Type::Instant),
                field("timezone", Type::String),
                field("has_more", Type::Bool),
                field("snapshot_ref", Type::record("SnapshotRef", 1)),
            ],
        )
        .expect("QueryPage@1"),
        RecordSchema::new(
            SchemaId::new("Assessment", 1),
            [
                field("item", Type::entity_ref(EntityKind::WorkItem)),
                field("readiness", Type::String),
                field("blocker_count", Type::I64),
                field("recommendation", Type::String),
            ],
        )
        .expect("Assessment@1"),
    ]
}
