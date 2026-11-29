//! Application adapter and host read-dispatch seam for Workflow v2 typed Actions.
//!
//! Currently provides the executable read-only `work.query@1` adapter backed by
//! Phase 2 `work_query::query_work_items` on a validated read-only `Vault` snapshot.

use std::{collections::BTreeMap, path::Path};

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use mcbtodo_domain::{
    Id, Priority, WorkItemReadiness, WorkItemSource, WorkItemStatus, time::Deadline,
};
use mcbtodo_vault::Vault;
use mcbtodo_workflow::v2::{
    EntityKind, EntityRef, RecordValue, SchemaId, SchemaRegistry, Type, V2ActionCapability,
    V2ActionDescriptor, V2ActionError, V2ActionOutput, Value, ValueBudget, WORK_QUERY_V1_MAX_ITEMS,
    action::work_query_v1_descriptor, encode_canonical,
};
use sha2::{Digest, Sha256};

use crate::{
    VaultQueries,
    work_query::{self, QueryContext, QueryRow, ResultTooLarge, ValidatedQuery},
};

/// Host-provided read-only execution context for Workflow v2 read Actions.
///
/// Designed as the integration seam for formal v2 publication and runtime
/// execution (`task_43ff5085a901`): callers pass an already-validated `Vault`
/// snapshot, explicit granted capabilities, schema registry, and value budget.
pub struct V2ReadContext<'a> {
    pub vault: &'a Vault,
    pub granted_capabilities: &'a [V2ActionCapability],
    pub schemas: &'a SchemaRegistry,
    pub budget: &'a ValueBudget,
    /// When set (for `SnapshotReplay` retries), execution fails closed if the
    /// current snapshot fingerprint differs from the previously observed snapshot.
    pub expected_vault_fingerprint: Option<&'a str>,
}

/// Typed convenience builder for `work.query@1` inputs.
#[derive(Debug, Clone)]
pub struct WorkQueryV1Input {
    pub preset: Option<String>,
    pub query_json: Option<String>,
    pub project_id: Option<Id>,
    pub limit: Option<i64>,
    pub as_of: DateTime<Utc>,
    pub timezone: Tz,
}

impl WorkQueryV1Input {
    pub fn preset(preset: impl Into<String>, as_of: DateTime<Utc>, timezone: Tz) -> Self {
        Self {
            preset: Some(preset.into()),
            query_json: None,
            project_id: None,
            limit: None,
            as_of,
            timezone,
        }
    }

    pub fn query_json(query_json: impl Into<String>, as_of: DateTime<Utc>, timezone: Tz) -> Self {
        Self {
            preset: None,
            query_json: Some(query_json.into()),
            project_id: None,
            limit: None,
            as_of,
            timezone,
        }
    }

    pub fn with_project_id(mut self, project_id: Id) -> Self {
        self.project_id = Some(project_id);
        self
    }

    pub fn with_limit(mut self, limit: i64) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Converts into the explicit `work.query@1` typed port map.
    pub fn to_action_inputs(&self) -> BTreeMap<String, Value> {
        let query_record = Value::Record(RecordValue {
            schema: SchemaId::new("WorkQuery", 1),
            fields: BTreeMap::from([
                (
                    "preset".to_owned(),
                    match &self.preset {
                        Some(p) => Value::some(Value::String(p.clone())),
                        None => Value::none(),
                    },
                ),
                (
                    "query_json".to_owned(),
                    match &self.query_json {
                        Some(q) => Value::some(Value::String(q.clone())),
                        None => Value::none(),
                    },
                ),
                (
                    "project_id".to_owned(),
                    match self.project_id {
                        Some(id) => Value::some(Value::Uuid(id)),
                        None => Value::none(),
                    },
                ),
                (
                    "limit".to_owned(),
                    match self.limit {
                        Some(n) => Value::some(Value::I64(n)),
                        None => Value::none(),
                    },
                ),
            ]),
        });
        BTreeMap::from([
            ("query".to_owned(), query_record),
            ("as_of".to_owned(), Value::Instant(self.as_of)),
            (
                "timezone".to_owned(),
                Value::String(self.timezone.name().to_owned()),
            ),
        ])
    }
}

/// Complete verifiable result of executing `work.query@1`.
#[derive(Debug)]
pub struct WorkQueryExecution {
    pub output: V2ActionOutput,
    pub effective_query: ValidatedQuery,
    pub raw_page_json: Vec<u8>,
    pub vault_fingerprint: String,
}

/// Portable SHA-256 fingerprint of the validated Vault snapshot's WorkItem index.
///
/// Computed over sorted `(uuid, source_revision_sha256)` pairs without exposing
/// host filesystem paths.
pub fn vault_work_item_fingerprint(vault: &Vault) -> String {
    let mut entries: Vec<(String, String)> = vault
        .work_item_query_rows()
        .map(|row| (row.id.hyphenated().to_string(), row.revision.digest()))
        .collect();
    entries.sort_unstable();
    let canonical = serde_json::to_vec(&entries).expect("fingerprint entries serialize");
    sha256_hex(&canonical)
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex_lower(&Sha256::digest(bytes))
}

fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Dispatches a read-only Workflow v2 Action by exact contract equality.
pub fn execute_v2_read_action(
    descriptor: &V2ActionDescriptor,
    inputs: &BTreeMap<String, Value>,
    ctx: &V2ReadContext<'_>,
) -> Result<V2ActionOutput, V2ActionError> {
    if *descriptor == work_query_v1_descriptor() {
        return execute_work_query_v1(descriptor, inputs, ctx).map(|exec| exec.output);
    }
    Err(V2ActionError::UnknownAction {
        id: descriptor.id.clone(),
        version: descriptor.version,
    })
}

/// Convenience helper that loads one validated read-only snapshot from a Vault path
/// using `VaultQueries` and runs `work.query@1` against it.
pub fn execute_work_query_v1_from_vault_path(
    root: &Path,
    timezone: Tz,
    inputs: &BTreeMap<String, Value>,
    granted_capabilities: &[V2ActionCapability],
    schemas: &SchemaRegistry,
    budget: &ValueBudget,
) -> Result<WorkQueryExecution, V2ActionError> {
    let descriptor = work_query_v1_descriptor();
    descriptor.check_capabilities(granted_capabilities)?;
    let vault = VaultQueries::new(root, timezone)
        .snapshot()
        .map_err(|err| V2ActionError::QueryRejected {
            action: descriptor.key(),
            detail: err.to_string(),
        })?;
    let ctx = V2ReadContext {
        vault: &vault,
        granted_capabilities,
        schemas,
        budget,
        expected_vault_fingerprint: None,
    };
    execute_work_query_v1(&descriptor, inputs, &ctx)
}

/// Executes `work.query@1` against a single validated read-only `Vault` snapshot
/// through the shared Phase 2 `work_query::query_work_items` service.
pub fn execute_work_query_v1(
    descriptor: &V2ActionDescriptor,
    inputs: &BTreeMap<String, Value>,
    ctx: &V2ReadContext<'_>,
) -> Result<WorkQueryExecution, V2ActionError> {
    let expected_descriptor = work_query_v1_descriptor();
    if *descriptor != expected_descriptor {
        return Err(V2ActionError::InvalidContract {
            action: descriptor.key(),
            detail: "descriptor does not match built-in work.query@1 contract".to_owned(),
        });
    }
    descriptor.validate(ctx.schemas)?;
    descriptor.check_capabilities(ctx.granted_capabilities)?;
    descriptor.validate_inputs(inputs, ctx.schemas, ctx.budget)?;

    let vault_fingerprint = vault_work_item_fingerprint(ctx.vault);
    if let Some(expected) = ctx.expected_vault_fingerprint
        && expected != vault_fingerprint
    {
        return Err(V2ActionError::SnapshotMismatch {
            action: descriptor.key(),
            detail: format!(
                "expected snapshot fingerprint {expected}, observed {vault_fingerprint}"
            ),
        });
    }

    let query_val = inputs.get("query").expect("validated query input");
    let Value::Record(query_record) = query_val else {
        unreachable!("validated WorkQuery@1 record");
    };
    let as_of_val = inputs.get("as_of").expect("validated as_of input");
    let Value::Instant(as_of) = *as_of_val else {
        unreachable!("validated Instant as_of");
    };
    let tz_val = inputs.get("timezone").expect("validated timezone input");
    let Value::String(timezone_str) = tz_val else {
        unreachable!("validated String timezone");
    };
    let timezone: Tz = timezone_str
        .parse()
        .map_err(|_| V2ActionError::QueryRejected {
            action: descriptor.key(),
            detail: format!("invalid IANA timezone `{timezone_str}`"),
        })?;
    if timezone != ctx.vault.timezone() {
        return Err(V2ActionError::QueryRejected {
            action: descriptor.key(),
            detail: format!(
                "query timezone `{timezone}` does not match Vault snapshot timezone `{}`",
                ctx.vault.timezone()
            ),
        });
    }

    let preset = extract_opt_string(&query_record.fields["preset"]);
    let query_json = extract_opt_string(&query_record.fields["query_json"]);
    let project_id = extract_opt_uuid(&query_record.fields["project_id"]);
    let limit_override = match extract_opt_i64(&query_record.fields["limit"]) {
        None => None,
        Some(n) => {
            if !(1..=(WORK_QUERY_V1_MAX_ITEMS as i64)).contains(&n) {
                return Err(V2ActionError::BudgetExceeded {
                    action: descriptor.key(),
                    detail: format!("requested limit {n} is outside 1..={WORK_QUERY_V1_MAX_ITEMS}"),
                });
            }
            Some(n as u16)
        }
    };

    let parsed = work_query::parse(preset.as_deref(), query_json.as_deref()).map_err(|err| {
        V2ActionError::QueryRejected {
            action: descriptor.key(),
            detail: err.to_string(),
        }
    })?;
    let effective_query = parsed
        .into_workflow_query(project_id, limit_override, WORK_QUERY_V1_MAX_ITEMS as u16)
        .map_err(|err| {
            let detail = err.to_string();
            if detail.contains("limit must be") {
                V2ActionError::BudgetExceeded {
                    action: descriptor.key(),
                    detail,
                }
            } else {
                V2ActionError::QueryRejected {
                    action: descriptor.key(),
                    detail,
                }
            }
        })?;
    let query_ctx =
        QueryContext::new(timezone, as_of).map_err(|err| V2ActionError::QueryRejected {
            action: descriptor.key(),
            detail: err.to_string(),
        })?;

    // Compute canonical input digest before running the read.
    let query_bytes = encode_canonical(
        query_val,
        &Type::record("WorkQuery", 1),
        ctx.schemas,
        ctx.budget,
    )?;
    let as_of_bytes = encode_canonical(as_of_val, &Type::Instant, ctx.schemas, ctx.budget)?;
    let tz_bytes = encode_canonical(tz_val, &Type::String, ctx.schemas, ctx.budget)?;
    let mut query_hasher = Sha256::new();
    query_hasher.update((query_bytes.len() as u64).to_be_bytes());
    query_hasher.update(&query_bytes);
    query_hasher.update((as_of_bytes.len() as u64).to_be_bytes());
    query_hasher.update(&as_of_bytes);
    query_hasher.update((tz_bytes.len() as u64).to_be_bytes());
    query_hasher.update(&tz_bytes);
    let query_digest = hex_lower(&query_hasher.finalize());

    // Delegate strictly to Phase 2 shared WorkItem Query.
    let page =
        work_query::query_work_items(ctx.vault, &effective_query, query_ctx).map_err(|err| {
            if err.is::<ResultTooLarge>() {
                V2ActionError::BudgetExceeded {
                    action: descriptor.key(),
                    detail: err.to_string(),
                }
            } else {
                V2ActionError::QueryRejected {
                    action: descriptor.key(),
                    detail: err.to_string(),
                }
            }
        })?;

    let raw_page_json = page.json().to_vec();
    let page_digest = sha256_hex(&raw_page_json);
    let result = page
        .into_result()
        .map_err(|err| V2ActionError::QueryRejected {
            action: descriptor.key(),
            detail: format!("failed to decode Phase 2 query result: {err}"),
        })?;

    let mut rows = Vec::new();
    for group in result.groups {
        for row in group.rows {
            rows.push(project_work_item_row(row));
        }
    }

    let snapshot_ref = Value::Record(RecordValue {
        schema: SchemaId::new("SnapshotRef", 1),
        fields: BTreeMap::from([
            (
                "source".to_owned(),
                Value::String("vault_snapshot".to_owned()),
            ),
            ("query_digest".to_owned(), Value::String(query_digest)),
            ("page_digest".to_owned(), Value::String(page_digest)),
            (
                "vault_fingerprint".to_owned(),
                Value::String(vault_fingerprint.clone()),
            ),
        ]),
    });

    let page_value = Value::Record(RecordValue {
        schema: SchemaId::new("QueryPage", 1),
        fields: BTreeMap::from([
            ("rows".to_owned(), Value::List(rows)),
            ("as_of".to_owned(), Value::Instant(result.as_of)),
            (
                "timezone".to_owned(),
                Value::String(result.timezone.name().to_owned()),
            ),
            ("has_more".to_owned(), Value::Bool(result.has_more)),
            ("snapshot_ref".to_owned(), snapshot_ref),
        ]),
    });

    let output = descriptor.finalize_outputs(
        BTreeMap::from([("page".to_owned(), page_value)]),
        ctx.schemas,
        ctx.budget,
    )?;

    Ok(WorkQueryExecution {
        output,
        effective_query,
        raw_page_json,
        vault_fingerprint,
    })
}

fn project_work_item_row(row: QueryRow) -> Value {
    let (readiness_label, blocked_by) = match row.readiness {
        WorkItemReadiness::Ready => ("ready", Vec::new()),
        WorkItemReadiness::Blocked { prerequisite_ids } => (
            "blocked",
            prerequisite_ids
                .into_iter()
                .map(|id| {
                    Value::EntityRef(EntityRef {
                        kind: EntityKind::WorkItem,
                        id,
                        revision: None,
                    })
                })
                .collect(),
        ),
        WorkItemReadiness::NotApplicable => ("not_applicable", Vec::new()),
    };

    let effective_project = match row.project_id {
        Some(project_id) => Value::some(Value::EntityRef(EntityRef {
            kind: EntityKind::Project,
            id: project_id,
            revision: None,
        })),
        None => Value::none(),
    };

    let parent = match row.parent_id {
        Some(parent_id) => Value::some(Value::EntityRef(EntityRef {
            kind: EntityKind::WorkItem,
            id: parent_id,
            revision: None,
        })),
        None => Value::none(),
    };

    let deadline = match row.deadline {
        None => Value::none(),
        Some(Deadline::Date { value }) => Value::some(Value::Record(RecordValue {
            schema: SchemaId::new("Deadline", 1),
            fields: BTreeMap::from([
                ("kind".to_owned(), Value::String("date".to_owned())),
                ("date".to_owned(), Value::some(Value::Date(value))),
                ("instant".to_owned(), Value::none()),
                ("timezone".to_owned(), Value::none()),
            ]),
        })),
        Some(Deadline::DateTime(moment)) => Value::some(Value::Record(RecordValue {
            schema: SchemaId::new("Deadline", 1),
            fields: BTreeMap::from([
                ("kind".to_owned(), Value::String("date_time".to_owned())),
                ("date".to_owned(), Value::none()),
                (
                    "instant".to_owned(),
                    Value::some(Value::Instant(moment.instant())),
                ),
                (
                    "timezone".to_owned(),
                    Value::some(Value::String(moment.timezone().name().to_owned())),
                ),
            ]),
        })),
    };

    let planned_start = match row.planned_start {
        Some(dt) => Value::some(Value::Instant(dt.to_utc())),
        None => Value::none(),
    };
    let planned_end = match row.planned_end {
        Some(dt) => Value::some(Value::Instant(dt.to_utc())),
        None => Value::none(),
    };
    let estimated_minutes = match row.estimated_minutes {
        Some(m) => Value::some(Value::I64(i64::from(m))),
        None => Value::none(),
    };

    Value::Record(RecordValue {
        schema: SchemaId::new("WorkItemRow", 1),
        fields: BTreeMap::from([
            (
                "item".to_owned(),
                Value::EntityRef(EntityRef {
                    kind: EntityKind::WorkItem,
                    id: row.id,
                    revision: Some(row.revision),
                }),
            ),
            (
                "source".to_owned(),
                Value::String(source_str(row.source).to_owned()),
            ),
            ("title".to_owned(), Value::String(row.title)),
            (
                "status".to_owned(),
                Value::String(status_str(row.status).to_owned()),
            ),
            (
                "priority".to_owned(),
                Value::String(priority_str(row.priority).to_owned()),
            ),
            (
                "readiness".to_owned(),
                Value::String(readiness_label.to_owned()),
            ),
            ("blocked_by".to_owned(), Value::List(blocked_by)),
            ("effective_project".to_owned(), effective_project),
            ("parent".to_owned(), parent),
            (
                "tags".to_owned(),
                Value::List(row.tags.into_iter().map(Value::String).collect()),
            ),
            ("estimated_minutes".to_owned(), estimated_minutes),
            ("deadline".to_owned(), deadline),
            ("planned_start".to_owned(), planned_start),
            ("planned_end".to_owned(), planned_end),
        ]),
    })
}

fn source_str(source: WorkItemSource) -> &'static str {
    match source {
        WorkItemSource::Native => "native",
        WorkItemSource::LegacyTask => "legacy_task",
        WorkItemSource::LegacyWorkUnit => "legacy_work_unit",
    }
}

fn status_str(status: WorkItemStatus) -> &'static str {
    status.as_str()
}

fn priority_str(priority: Priority) -> &'static str {
    match priority {
        Priority::Low => "low",
        Priority::Normal => "normal",
        Priority::High => "high",
        Priority::Urgent => "urgent",
    }
}

fn extract_opt_string(value: &Value) -> Option<String> {
    match value {
        Value::Option(Some(inner)) => match inner.as_ref() {
            Value::String(s) => Some(s.clone()),
            _ => unreachable!("validated Option<String>"),
        },
        Value::Option(None) => None,
        _ => unreachable!("validated Option<String>"),
    }
}

fn extract_opt_uuid(value: &Value) -> Option<Id> {
    match value {
        Value::Option(Some(inner)) => match inner.as_ref() {
            Value::Uuid(id) => Some(*id),
            _ => unreachable!("validated Option<Uuid>"),
        },
        Value::Option(None) => None,
        _ => unreachable!("validated Option<Uuid>"),
    }
}

fn extract_opt_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Option(Some(inner)) => match inner.as_ref() {
            Value::I64(n) => Some(*n),
            _ => unreachable!("validated Option<I64>"),
        },
        Value::Option(None) => None,
        _ => unreachable!("validated Option<I64>"),
    }
}
