//! Shared argument decoding for CLI input and MCP draft rows. Only the daemon
//! resolves titles, validates a plan as a whole and publishes the selection.
use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, Utc};
use chrono_tz::Tz;
use mcbtodo_client::daemon_client;
use mcbtodo_domain::{
    Edit, Id,
    planning::{MAX_PLAN_ROWS, Workbench},
    time::{DateTimeSpan, parse_date},
};
use mcbtodo_platform::WorkspacePaths;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Serialize)]
pub(crate) struct Board {
    pub timezone: Tz,
    #[serde(flatten)]
    pub day: Workbench,
}

pub(crate) fn workbench(paths: &WorkspacePaths, date: Option<NaiveDate>) -> Result<Board> {
    let zone = paths.load_config()?.timezone;
    let date = date.unwrap_or_else(|| Utc::now().with_timezone(&zone).date_naive());
    Ok(Board {
        timezone: zone,
        day: daemon_client::workbench(paths, date)?,
    })
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Change {
    Schedule {
        start: String,
        end: String,
    },
    Move {
        original: DateTimeSpan,
        start: String,
        end: String,
    },
    Unschedule {
        original: DateTimeSpan,
    },
    Due {
        date: String,
    },
    ClearDue {},
    Edit {
        title: String,
    },
    Depend {
        prerequisite: String,
    },
    Undepend {
        prerequisite: String,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Caller {
    Cli,
    Mcp,
}

pub(crate) fn select(
    rows: &mut [mcbtodo_domain::planning::PlanChoice],
    only: &[std::num::NonZeroUsize],
) -> Result<()> {
    ensure!(!only.is_empty(), "Expected at least one row to keep");
    let mut selected = std::collections::BTreeSet::new();
    for n in only {
        ensure!(n.get() <= rows.len(), "No row {n}.");
        ensure!(selected.insert(n.get()), "Duplicate row {n}.");
    }
    for (i, row) in rows.iter_mut().enumerate() {
        row.selected = selected.contains(&(i + 1))
    }
    Ok(())
}

#[derive(Debug)]
pub(crate) struct InvalidRow(pub usize);
impl std::fmt::Display for InvalidRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Row {}", self.0)
    }
}

pub(crate) fn edits(raw: &Value, caller: Caller) -> Result<Vec<Edit>> {
    let rows = raw.as_array().context("Expected an array of edits")?;
    ensure!(
        (1..=MAX_PLAN_ROWS).contains(&rows.len()),
        "Expected 1 to {MAX_PLAN_ROWS} edits"
    );
    rows.iter()
        .enumerate()
        .map(|(index, row)| {
            row.as_object()
                .context("Expected an edit object")
                .and_then(|fields| edit(fields.clone(), caller))
                .with_context(|| InvalidRow(index + 1))
        })
        .collect()
}

pub(crate) fn edit(mut fields: Map<String, Value>, caller: Caller) -> Result<Edit> {
    if fields.get("action").and_then(Value::as_str) == Some("create") {
        return Ok(serde_json::from_value(Value::Object(fields))?);
    }
    let mcp = caller == Caller::Mcp;
    let target = match fields.remove("id") {
        Some(value) => serde_json::from_value::<Id>(value)
            .context("Expected work UUID in id")?
            .to_string(),
        None if !mcp => {
            serde_json::from_value::<String>(fields.remove("target").context("Missing target")?)?
        }
        None => anyhow::bail!("Missing work UUID in id"),
    };
    ensure!(!target.trim().is_empty(), "Empty target");
    let revision = fields
        .remove("expected_revision")
        .map(serde_json::from_value::<String>)
        .transpose()?;
    ensure!(!mcp || revision.is_some(), "Missing expected_revision");
    if let Some(digest) = &revision {
        ensure!(
            digest.len() == 64 && digest.bytes().all(|c| c.is_ascii_hexdigit()),
            "Expected a SHA-256 revision"
        );
    }
    if let Some(span) = fields.get_mut("original") {
        // A workspace TimeBlock is already UTC and has no display timezone.
        if let Some(obj) = span.as_object_mut()
            && obj.len() == 2
            && obj.contains_key("start")
            && obj.contains_key("end")
        {
            obj.insert("timezone".into(), Value::String("UTC".into()));
        }
        ensure!(
            span.as_object().is_some_and(|o| o.len() == 3),
            "Copy the original start, end and timezone"
        );
    }
    let change = serde_json::from_value::<Change>(Value::Object(fields))?;
    let schedule = |start, end, replace| Edit::Schedule {
        target: target.clone(),
        revision: revision.clone(),
        start,
        end,
        replace,
        preview: false,
    };
    let dependency = |prerequisite: String, add| -> Result<Edit> {
        ensure!(
            !mcp || prerequisite.parse::<Id>().is_ok(),
            "Expected prerequisite UUID"
        );
        Ok(Edit::Dependency {
            target: target.clone(),
            revision: revision.clone(),
            prerequisite,
            add,
        })
    };
    Ok(match change {
        Change::Schedule { start, end } => schedule(start, end, None),
        Change::Move {
            start,
            end,
            original,
        } => schedule(start, end, Some(original)),
        Change::Unschedule { original } => Edit::Unschedule {
            target,
            revision,
            remove: original,
        },
        Change::Due { date } => Edit::Due {
            target,
            revision,
            date: Some(parse_date(&date)?),
        },
        Change::ClearDue {} => Edit::Due {
            target,
            revision,
            date: None,
        },
        Change::Edit { title } => Edit::Rename {
            target,
            revision,
            title,
        },
        Change::Depend { prerequisite } => dependency(prerequisite, true)?,
        Change::Undepend { prerequisite } => dependency(prerequisite, false)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn drafts_never_accept_execution_authority_or_inferred_mcp_targets() {
        let cli =
            json!([{"action":"schedule","target":"A","start":"2026-12-19T09:30","end":"10:30"}]);
        assert!(edits(&cli, Caller::Cli).is_ok());
        assert!(edits(&cli, Caller::Mcp).is_err());
        let row = json!({"action":"clear_due","id":Id::nil(),"expected_revision":"f".repeat(64)});
        assert!(edits(&json!([row]), Caller::Mcp).is_ok());
        for (k, v) in [
            ("action", json!("done")),
            ("apply", json!(true)),
            ("target", json!("another")),
            ("expected_revision", json!(null)),
            ("expected_revision", json!("bad")),
        ] {
            let mut unsafe_row = row.clone();
            unsafe_row[k] = v;
            assert!(edits(&json!([unsafe_row]), Caller::Mcp).is_err(), "{k}");
        }
        assert!(edits(&Value::Array(vec![row; MAX_PLAN_ROWS + 1]), Caller::Mcp).is_err());
    }
}
