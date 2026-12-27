//! The daemon is the only authority for daily queries and mutations.
//! Granting write access is a local launch decision, never a tool parameter.
use super::Failure;
use crate::planning::{self, Caller};
use mcbtodo_client::ClientError;
use mcbtodo_client::daemon_client::{self, Edit, ErrorCode, RemoteError, TransportFailure};
use mcbtodo_client::workspace::Phase;
use mcbtodo_domain::{
    DailyQuery, Id,
    planning::{MAX_PLAN_ROWS, PlanRequest},
    time::parse_date,
};
use mcbtodo_platform::WorkspacePaths;
use serde_json::{Map, Value, json};

#[derive(Clone, Copy)]
pub(super) struct Access {
    pub allow_daily_writes: bool,
}

impl Access {
    fn tools(self) -> impl Iterator<Item = &'static Tool> {
        available(TOOLS, self.allow_daily_writes)
    }

    pub(super) fn list(self) -> impl Iterator<Item = Value> {
        self.tools().map(|tool| tool.description(field))
    }

    pub(super) fn named(self, name: &str) -> Option<&'static Tool> {
        self.tools().find(|tool| tool.name == name)
    }
}

const PAGE: &[&str] = &["offset", "limit", "version"];
const DAY: &[&str] = &["date", "offset", "limit", "version"];
const WORK: &[&str] = &["id", "expected_revision"];
const SCHEDULE: &[&str] = &["id", "expected_revision", "start", "end"];
const LINK: &[&str] = &["id", "expected_revision", "prerequisite"];

pub(super) struct Tool {
    pub(super) name: &'static str,
    description: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
    effect: Effect,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Effect {
    Read,
    Draft,
    Publish,
}

pub(super) fn available(tools: &[Tool], delegated: bool) -> impl Iterator<Item = &Tool> {
    tools
        .iter()
        .filter(move |tool| delegated || tool.effect != Effect::Publish)
}

pub(super) const fn draft(description: &'static str) -> Tool {
    Tool {
        name: "daily_plan_draft",
        description,
        required: &["edits"],
        optional: &[],
        effect: Effect::Draft,
    }
}

pub(super) const fn read(
    name: &'static str,
    description: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
) -> Tool {
    Tool {
        name,
        description,
        required,
        optional,
        effect: Effect::Read,
    }
}

pub(super) const fn write(
    name: &'static str,
    description: &'static str,
    required: &'static [&'static str],
    optional: &'static [&'static str],
) -> Tool {
    Tool {
        name,
        description,
        required,
        optional,
        effect: Effect::Publish,
    }
}

const TOOLS: &[Tool] = &[
    read(
        "daily_workbench",
        "See pending work, ready work and the timeline together. Use revisions keyed by work UUID to draft changes. Use daily_review, daily_next and daily_today for paged results.",
        &[],
        &["date"],
    ),
    read(
        "daily_plan_list",
        "List recent shared plans and their status. Check for an existing draft after an interruption. Do not resubmit automatically.",
        &[],
        &[],
    ),
    read(
        "daily_plan_show",
        "Inspect one shared plan by UUID. Differences are forward changes. A person decides which rows to keep, adjust, apply or undo.",
        &["id"],
        &[],
    ),
    draft(
        "Save one shared draft for a person to review. No Vault changes. Each edit needs action, work id and expected_revision from daily_workbench or daily_show. Use a new draft for alternatives. Report the plan UUID, conflicts and issues to the person. Never publish rows separately.",
    ),
    read(
        "daily_review",
        "Discover unfinished work with independent overdue, yesterday and unscheduled reasons. Use previous as the original block for a move.",
        &[],
        DAY,
    ),
    read(
        "daily_today",
        "List one day's calendar in the daemon's workspace timezone.",
        &[],
        DAY,
    ),
    read(
        "daily_next",
        "List work the user can start or continue now.",
        &[],
        PAGE,
    ),
    read(
        "daily_show",
        "Get a UUID, current revision, blocks and direct relationships. Use blocks[].when for the exact original interval.",
        &["target"],
        PAGE,
    ),
    read(
        "daily_why",
        "Explain why work is blocked. Only unmet prerequisites consume page slots.",
        &["target"],
        PAGE,
    ),
    read(
        "daily_preview_schedule",
        "Preview adding a time block or moving original. Returns busy overlaps without saving or reserving time.",
        SCHEDULE,
        &["original"],
    ),
    write(
        "daily_add",
        "Create new executable work. Optionally attach it to a task and existing prerequisites.",
        &["title"],
        &["to", "after"],
    ),
    write(
        "daily_capture",
        "Capture a new inbox note. This does not schedule or create executable work.",
        &["title"],
        &[],
    ),
    write(
        "daily_file",
        "File an inbox note as executable work. Use the inbox UUID and revision from list_inbox.",
        WORK,
        &[],
    ),
    write(
        "daily_edit",
        "Rename a work item. Preserve its Markdown body.",
        &["id", "expected_revision", "title"],
        &[],
    ),
    write(
        "daily_due",
        "Set a date deadline. Replaces any precise deadline, leaving time blocks alone.",
        &["id", "expected_revision", "date"],
        &[],
    ),
    write(
        "daily_clear_due",
        "Remove the deadline, keeping all time blocks.",
        WORK,
        &[],
    ),
    write(
        "daily_schedule",
        "Add a time block. Preview first. Overlaps are advisory and still saved.",
        SCHEDULE,
        &[],
    ),
    write(
        "daily_move",
        "Move exactly one original block. Preview first. Overlaps are advisory and still saved.",
        &["id", "expected_revision", "original", "start", "end"],
        &[],
    ),
    write(
        "daily_unschedule",
        "Remove exactly one original block without changing the deadline.",
        &["id", "expected_revision", "original"],
        &[],
    ),
    write(
        "daily_depend",
        "Require prerequisite to finish before the work identified by id.",
        LINK,
        &[],
    ),
    write(
        "daily_undepend",
        "Remove one direct prerequisite from the work identified by id.",
        LINK,
        &[],
    ),
    write(
        "daily_done",
        "Complete eligible work and return actual unlocks. May trigger configured workflows.",
        WORK,
        &[],
    ),
    write(
        "daily_reopen",
        "Reopen completed or cancelled work. Check dependent readiness again.",
        WORK,
        &[],
    ),
    read(
        "daily_preview_undo",
        "Inspect the last undoable change and its proof. Does not restore anything.",
        WORK,
        &[],
    ),
    write(
        "daily_undo",
        "Revert the last undoable change to this work item. Pass proof from daily_preview_undo to bind the exact change.",
        &["id", "expected_revision", "proof"],
        &[],
    ),
];

pub(super) fn field(key: &str) -> Value {
    match key {
        "edits" => draft_schema(field),
        "date" => {
            json!({"type":"string","format":"date","description":"Workspace day YYYY-MM-DD. Repeat the date on subsequent pages."})
        }
        "offset" => {
            json!({"type":"integer","minimum":0,"maximum":u32::MAX,"description":"Use next_offset from the previous page with its version."})
        }
        "version" => {
            json!({"type":"string","format":"uuid","description":"Source observation from the previous page, distinct from a document revision."})
        }
        "limit" => json!({"type":"integer","minimum":1,"maximum":100,"default":25}),
        "target" => {
            json!({"type":"string","minLength":1,"description":"Work UUID or unique exact title."})
        }
        "id" | "to" | "prerequisite" => json!({"type":"string","format":"uuid"}),
        "proof" => {
            json!({"type":"string","minLength":1,"description":"Copy undo.proof from daily_preview_undo."})
        }
        "expected_revision" => {
            json!({"type":"string","pattern":"^[a-fA-F0-9]{64}$","description":"Current SHA-256 document revision from daily_show, daily_review or list_inbox. Refresh on stale revision."})
        }
        "title" => {
            json!({"type":"string","minLength":1,"maxLength":mcbtodo_local::markdown_local::MAX_TITLE_CHARS})
        }
        "after" => {
            json!({"type":"array","items":{"type":"string","format":"uuid"},"description":"Prerequisite work UUIDs."})
        }
        "start" => {
            json!({"type":"string","description":"YYYY-MM-DD HH:MM in the workspace timezone or RFC 3339."})
        }
        "end" => {
            json!({"type":"string","description":"HH:MM on the same day, full local date and time or RFC 3339."})
        }
        "original" => {
            json!({"type":"object","additionalProperties":false,"required":["start","end","timezone"],
            "description":"Copy one exact blocks[].when from daily_show or previous from daily_review.",
            "properties":{
                "start":{"type":"string","format":"date-time"},
                "end":{"type":"string","format":"date-time"},
                "timezone":{"type":"string"}
            }})
        }
        _ => unreachable!("unknown daily field"),
    }
}

// Match the direct tool vocabulary while excluding every action which
// cannot be part of a plan (completion, workflow execution, undo, ...).
pub(super) fn draft_schema(field: fn(&str) -> Value) -> Value {
    let alternatives:Vec<_> = TOOLS.iter().filter_map(|tool| {
        let action = tool.plan_action()?;
        let mut properties: Map<_, _> = tool.required.iter().map(|&key| (key.to_owned(), field(key))).collect();
        properties.insert("action".into(), json!({"type":"string","enum":[action]}));
        let mut required = tool.required.to_vec();
        required.push("action");
        Some(json!({"type":"object","additionalProperties":false,"properties":properties,"required":required}))
    }).collect();
    json!({"type":"array","minItems":1,"maxItems":MAX_PLAN_ROWS,"items":{"oneOf":alternatives}})
}

impl Tool {
    fn plan_action(&self) -> Option<&str> {
        match self.name.strip_prefix("daily_")? {
            action @ ("schedule" | "move" | "unschedule" | "due" | "clear_due" | "edit"
            | "depend" | "undepend") => Some(action),
            _ => None,
        }
    }

    pub(super) fn description(&self, field: fn(&str) -> Value) -> Value {
        let properties: Map<_, _> = self
            .required
            .iter()
            .chain(self.optional)
            .map(|&k| (k.to_owned(), field(k)))
            .collect();
        let description = if self.effect == Effect::Publish {
            format!(
                "Direct local write. {} If the result is unknown, inspect it without resubmitting.",
                self.description
            )
        } else {
            self.description.to_owned()
        };
        json!({
            "name":self.name, "description":description,
            "inputSchema":{"type":"object", "properties": properties, "required":self.required, "additionalProperties":false},
            "annotations":{"readOnlyHint":self.effect == Effect::Read,"destructiveHint":self.effect == Effect::Publish,"openWorldHint":self.effect == Effect::Publish,"idempotentHint":false}
        })
    }

    pub(super) fn validate(&self, args: &Map<String, Value>) -> Result<(), Failure> {
        for key in self.required {
            if !args.contains_key(*key) {
                return Err(Failure::invalid(key));
            }
        }
        for (key, value) in args {
            if value.is_null()
                || !(self.required.contains(&key.as_str()) || self.optional.contains(&key.as_str()))
            {
                return Err("Unknown or null field. Check the tool's input schema.".into());
            }
        }
        Ok(())
    }

    // request_write marks all failures after the first possible write as
    // OutcomeUnknown. A successful exchange with an unusable receipt is
    // equally uncertain, even if the SDK reports only a validation error.
    fn daemon_failure(&self, error: anyhow::Error) -> Failure {
        let read = self.effect == Effect::Read;
        let code = if let Some(remote) = error.downcast_ref::<RemoteError>() {
            if !remote.outcome_unknown() {
                let (action, advice) = match remote.code {
                    ErrorCode::StaleRevision | ErrorCode::Conflict => {
                        ("refresh", "Refresh the current work and review changes.")
                    }
                    ErrorCode::StalePlanProof => {
                        ("check_plan", "Review the current plan and proof.")
                    }
                    ErrorCode::PermissionDenied => {
                        ("check_access", "Check access to the selected Vault.")
                    }
                    ErrorCode::UnsupportedVersion | ErrorCode::ServiceUnavailable => {
                        ("check_service", "Check the service and its version.")
                    }
                    _ => (
                        "review_request",
                        "Check the target, arguments and prerequisites.",
                    ),
                };
                return Failure::new(Phase::Rejected, remote.code, action, advice);
            }
            json!(remote.code)
        } else {
            let phase = if read {
                Phase::ReadFailed
            } else {
                Phase::NotSent
            };
            match daemon_client::transport_failure(&error) {
                // A mismatched receipt is a known cause, even though the
                // write itself cannot be confirmed. Never parse the message.
                Some(TransportFailure::OutcomeUnknown(_)) => json!(
                    error
                        .downcast_ref::<ClientError>()
                        .copied()
                        .map_or("outcome_unknown", ClientError::as_str)
                ),
                Some(TransportFailure::PermissionDenied(_)) => {
                    return Failure::new(
                        phase,
                        "permission_denied",
                        "check_access",
                        "Check service access.",
                    );
                }
                Some(TransportFailure::TooLarge(_)) => {
                    return Failure::new(
                        phase,
                        "frame_too_large",
                        "reduce_size",
                        "Use a smaller request or page.",
                    );
                }
                Some(TransportFailure::Unavailable(_)) => {
                    return Failure::new(
                        phase,
                        "unavailable",
                        "check_service",
                        "Check mcbtodo serve and its version.",
                    );
                }
                None => json!("invalid_response"),
            }
        };
        match self.effect {
            Effect::Read => Failure::new(
                Phase::ReadFailed,
                code,
                "check_service",
                "Check the service and reload the view.",
            ),
            Effect::Draft => Failure::new(
                Phase::Unknown,
                code,
                "check_plans",
                "Inspect daily_plan_list in the same Vault.",
            ),
            Effect::Publish => Failure::new(
                Phase::Unknown,
                code,
                "check_work",
                "Inspect the work and Vault under the original identity.",
            ),
        }
    }

    pub(super) fn run(
        &self,
        paths: &WorkspacePaths,
        args: &Map<String, Value>,
    ) -> Result<Value, Failure> {
        let failed = |error| self.daemon_failure(error);
        let submit = |edit| {
            let receipt = daemon_client::edit(paths, edit).map_err(failed)?;
            Ok(if receipt.preview {
                json!(receipt)
            } else {
                confirmed(&receipt, receipt.projection_warning)
            })
        };
        self.validate(args)?;
        let text = |key: &'static str| {
            args.get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Failure::invalid(key))
        };
        let uuid = |key: &'static str| Id::parse_str(text(key)?).map_err(|_| Failure::invalid(key));
        let date = args
            .get("date")
            .map(|_| parse_date(text("date")?).map_err(|_| Failure::invalid("date")))
            .transpose()?;
        let query = match self.name {
            "daily_workbench" => {
                return Ok(json!(planning::workbench(paths, date).map_err(failed)?));
            }
            "daily_plan_list" => {
                return Ok(json!({"plans":daemon_client::plans(paths).map_err(failed)?}));
            }
            "daily_plan_show" => {
                return Ok(json!(
                    daemon_client::plan(paths, PlanRequest::Show { id: uuid("id")? })
                        .map_err(failed)?
                ));
            }
            "daily_plan_draft" => {
                let edits = planning::edits(&args["edits"], Caller::Mcp).map_err(Failure::edits)?;
                return Ok(json!(
                    daemon_client::plan(
                        paths,
                        PlanRequest::Draft {
                            source: "MCP".into(),
                            edits
                        }
                    )
                    .map_err(failed)?
                ));
            }
            "daily_today" => Some(DailyQuery::Today { date }),
            "daily_review" => Some(DailyQuery::Review { date }),
            "daily_next" => Some(DailyQuery::Next),
            "daily_show" => Some(DailyQuery::Show {
                target: text("target")?.to_owned(),
            }),
            "daily_why" => Some(DailyQuery::Why {
                target: text("target")?.to_owned(),
            }),
            _ => None,
        };
        if let Some(query) = query {
            let limit = args
                .get("limit")
                .map(|v| serde_json::from_value::<u16>(v.clone()))
                .transpose()
                .map_err(|_| Failure::invalid("limit"))?
                .unwrap_or(25);
            if !(1..=query.max_limit()).contains(&limit) {
                return Err(Failure::invalid("limit"));
            }
            let version = args.get("version").map(|_| uuid("version")).transpose()?;
            let offset = args
                .get("offset")
                .map(|v| serde_json::from_value::<u32>(v.clone()))
                .transpose()
                .map_err(|_| Failure::invalid("offset"))?;
            if offset.is_some() && version.is_none() {
                return Err(Failure::invalid("version"));
            }
            if offset.is_some() && self.optional.contains(&"date") && date.is_none() {
                return Err(Failure::invalid("date"));
            }
            let offset = offset.unwrap_or_default();
            let page =
                daemon_client::markdown::daily(&paths.socket_path(), query, limit, offset, version)
                    .map_err(failed)?;
            return Ok(json!(page));
        }

        let preview = self.name == "daily_preview_schedule";
        let action = self.plan_action().or_else(|| {
            preview.then_some(if args.contains_key("original") {
                "move"
            } else {
                "schedule"
            })
        });
        if let Some(action) = action {
            let mut row = args.clone();
            row.insert("action".into(), json!(action));
            let mut edit = planning::edit(row, Caller::Mcp)
                .map_err(|_| Failure::from("Check the edit fields and expected revision."))?;
            if let Edit::Schedule { preview: flag, .. } = &mut edit {
                *flag = preview;
            }
            return submit(edit);
        }
        let title = || text("title").map(str::to_owned);
        let edit = match self.name {
            "daily_add" => Edit::Add {
                title: title()?,
                to: args
                    .get("to")
                    .map(|_| uuid("to").map(|id| id.to_string()))
                    .transpose()?,
                after: args
                    .get("after")
                    .map(|v| serde_json::from_value::<Vec<Id>>(v.clone()))
                    .transpose()
                    .map_err(|_| Failure::invalid("after"))?
                    .unwrap_or_default()
                    .into_iter()
                    .map(|id| id.to_string())
                    .collect(),
            },
            "daily_capture" => Edit::Capture { title: title()? },
            _ => {
                let id = uuid("id")?;
                let target = id.to_string();
                let digest = text("expected_revision")?;
                if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Failure::invalid("expected_revision"));
                }
                if self.name == "daily_done" {
                    let receipt =
                        daemon_client::complete(paths, id, digest.to_owned()).map_err(failed)?;
                    return Ok(confirmed(&receipt, receipt.projection_warning));
                }
                let revision = Some(digest.to_owned());
                match self.name {
                    "daily_file" => Edit::File { target, revision },
                    "daily_preview_undo" => Edit::PreviewUndo { target, revision },
                    "daily_undo" => Edit::Undo {
                        target,
                        revision,
                        proof: Some(text("proof")?.to_owned()),
                    },
                    "daily_reopen" => Edit::Reopen { target, revision },
                    _ => unreachable!("unknown daily edit"),
                }
            }
        };
        submit(edit)
    }
}

fn confirmed(
    receipt: &impl serde::Serialize,
    warning: Option<mcbtodo_domain::ProjectionWarning>,
) -> Value {
    let mut data = json!(receipt);
    data["outcome"] = json!("confirmed");
    data["action"] = json!(if warning.is_some() { "refresh" } else { "none" });
    data
}
