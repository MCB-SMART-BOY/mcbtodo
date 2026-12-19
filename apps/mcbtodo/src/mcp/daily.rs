//! The daemon is the only authority for daily queries and mutations.
//! Granting write access is a local launch decision, never a tool parameter.
use crate::planning::{self, Caller};
use anyhow::{Context, Result, bail, ensure};
use mcbtodo_client::daemon_client::{self, Edit, RemoteError};
use mcbtodo_domain::{
    DailyQuery, Id,
    planning::{MAX_PLAN_ROWS, PlanRequest},
    time::parse_date,
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{Request, Response};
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
        "List recent shared plans and their status. Check for an existing draft before retrying after an interruption.",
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
            json!({"type":"string","minLength":1,"maxLength":mcbtodo_application::MAX_TITLE_CHARS})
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
                "Direct local write. {} Inspect before retrying uncertain outcomes.",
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

    pub(super) fn run(
        &self,
        paths: &WorkspacePaths,
        args: &Map<String, Value>,
    ) -> Result<Value, String> {
        self.call(paths, args).map_err(|e| {
            if let Some(remote) = e.downcast_ref::<RemoteError>() {
                if !remote.outcome_unknown() {
                    return remote.to_string();
                }
            } else if e
                .downcast_ref::<mcbtodo_protocol::ProtocolError>()
                .is_none()
            {
                return format!("{e:#}");
            }
            match self.effect {
                Effect::Draft => "Draft result unknown. Check daily_plan_list before retrying.",
                Effect::Publish => {
                    "Write result unknown. Inspect the work and Vault before retrying."
                }
                Effect::Read => {
                    "Query failed. Check mcbtodo-daemon and reload the current version."
                }
            }
            .to_owned()
        })
    }

    pub(super) fn validate(&self, args: &Map<String, Value>) -> Result<()> {
        for key in self.required {
            ensure!(
                args.contains_key(*key),
                "Missing {key}. See the tool's input schema."
            );
        }
        for (key, value) in args {
            ensure!(
                !value.is_null()
                    && (self.required.contains(&key.as_str())
                        || self.optional.contains(&key.as_str())),
                "Unknown or null field. See the tool's input schema."
            );
        }
        Ok(())
    }

    fn call(&self, paths: &WorkspacePaths, args: &Map<String, Value>) -> Result<Value> {
        self.validate(args)?;
        let text = |key: &str| {
            args.get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .with_context(|| format!("Expected a nonempty string for {key}"))
        };
        let uuid = |key: &str| {
            Id::parse_str(text(key)?).with_context(|| format!("Expected a UUID for {key}"))
        };
        let date = args
            .get("date")
            .map(|_| parse_date(text("date")?).context("Expected YYYY-MM-DD"))
            .transpose()?;
        let query = match self.name {
            "daily_workbench" => return Ok(json!(planning::workbench(paths, date)?)),
            "daily_plan_list" => return Ok(json!({"plans":daemon_client::plans(paths)?})),
            "daily_plan_show" => {
                return Ok(json!(daemon_client::plan(
                    paths,
                    PlanRequest::Show { id: uuid("id")? }
                )?));
            }
            "daily_plan_draft" => {
                let edits = planning::edits(&args["edits"], Caller::Mcp)?;
                return Ok(json!(daemon_client::plan(
                    paths,
                    PlanRequest::Draft {
                        source: "MCP".into(),
                        edits
                    }
                )?));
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
                .transpose()?
                .unwrap_or(25);
            ensure!(
                (1..=query.max_limit()).contains(&limit),
                "Expected limit in 1..=100"
            );
            let version = args.get("version").map(|_| uuid("version")).transpose()?;
            let offset = args
                .get("offset")
                .map(|v| serde_json::from_value::<u32>(v.clone()))
                .transpose()?;
            ensure!(
                offset.is_none() || version.is_some(),
                "Pagination requires version"
            );
            ensure!(
                offset.is_none() || !self.optional.contains(&"date") || date.is_some(),
                "Repeat the date for pagination"
            );
            let offset = offset.unwrap_or_default();
            let Response::Daily(page) = daemon_client::exchange(
                paths,
                Request::Daily {
                    query: query.clone(),
                    limit,
                    offset,
                    version,
                },
            )?
            else {
                bail!("Unexpected query response");
            };
            ensure!(
                version.is_none_or(|v| v == page.version)
                    && crate::daily::matches_query(&query, &page, offset, limit),
                "Inconsistent daily page. Refresh the observation."
            );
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
            let mut edit = planning::edit(row, Caller::Mcp)?;
            if let Edit::Schedule { preview: flag, .. } = &mut edit {
                *flag = preview;
            }
            return Ok(json!(daemon_client::edit(paths, edit)?));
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
                    .transpose()?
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
                ensure!(
                    digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()),
                    "Expected the SHA-256 document revision"
                );
                if self.name == "daily_done" {
                    return Ok(json!(
                        daemon_client::complete(paths, id, digest.to_owned()).context(
                            "Completion result unknown. Inspect the work before retrying."
                        )?
                    ));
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
        Ok(json!(daemon_client::edit(paths, edit)?))
    }
}
