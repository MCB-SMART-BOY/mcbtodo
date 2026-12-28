//! Approval is tied to the exact plan proof shown at preview time.
use super::{Failure, Format, JsonReceipt, clean, edit::client_error, headline, review_reasons};
use crate::planning::{self, Caller};
use crate::workspace_cli::FollowUp;
use chrono::NaiveDate;
use clap::{Args, Subcommand};
use mcbtodo_client::daemon_client::{ErrorCode, MAX_REQUEST_BYTES};
use mcbtodo_client::{calendar_format, daemon_client, parse_day};
use mcbtodo_domain::{
    Edit, Id,
    planning::{
        DayPlan, MAX_PLAN_ROWS, PlanChoice, PlanRequest, PlanResponse, PlanStatus, PlanSummary,
    },
};
use mcbtodo_platform::WorkspacePaths;
use serde::Serialize;
use std::{
    collections::HashSet,
    io::{self, Read, Write},
    num::NonZeroUsize,
};

#[derive(Args)]
pub(crate) struct Reviewed {
    /// UUID from mcbtodo plan list.
    id: Id,
    /// Copy the proof printed by mcbtodo plan show after reviewing the selected rows.
    #[arg(long, value_parser = proof)]
    proof: String,
}

fn proof(s: &str) -> Result<String, &'static str> {
    super::revision(s).map_err(|_| "expected the SHA-256 proof from mcbtodo plan show")
}

#[derive(Subcommand)]
pub(crate) enum Command {
    /// List recent shared drafts, applied and undone plans.
    List,
    /// Inspect differences and overlapping times. An applied plan shows an undo preview.
    Show { id: Id },
    /// Save 1–24 changes for review. Drafts are saved without changing work.
    #[command(after_help = r#"Examples:
  mcbtodo plan draft --schedule Draft 2026-12-19T09:00 10:00 --due Send 2026-12-20
  echo '[{"action":"schedule","target":"Draft","start":"2026-12-19T09:00","end":"10:00"},{"action":"due","target":"Send","date":"2026-12-20"}]' | mcbtodo plan draft --stdin

Use an exact title or UUID in target. Scripts may pass id and expected_revision
from mcbtodo workbench --json (item.id and cursor.digest on SQLite). Actions and extra fields:
  create       key, title, requires (SQLite only, e.g. ["@design"] or [] for no prerequisites)
  schedule     start, end
  move         original, start, end
  unschedule   original (exact item.block or blocks[].when from mcbtodo show --json)
  due          date (YYYY-MM-DD)
  clear_due
  edit         title
  depend       prerequisite
  undepend     prerequisite"#)]
    Draft {
        /// Bind this draft to an unchanged JSON response from mcbtodo notes (SQLite only).
        #[arg(long, value_name = "FILE")]
        notes_basis: Option<std::path::PathBuf>,
        /// Read one JSON array of edits instead of flags.
        #[arg(long,required_unless_present_any=["schedule","due"],conflicts_with_all=["schedule","due"])]
        stdin: bool,
        /// Add a time block. Repeat for more work. These rows precede deadline rows.
        #[arg(long, num_args=3, value_names=["WORK","START","END"], action=clap::ArgAction::Append)]
        schedule: Vec<String>,
        /// Set a deadline. Repeat for more work.
        #[arg(long, num_args=2, value_names=["WORK","YYYY-MM-DD"], action=clap::ArgAction::Append)]
        due: Vec<String>,
    },
    /// Change a draft, preview again and receive its new proof.
    #[command(
        after_help = "Example: mcbtodo plan revise ID --proof HASH --only 1,3 --time 1 2026-12-19T10:00 11:00"
    )]
    Revise {
        #[command(flatten)]
        reviewed: Reviewed,
        /// Keep only these row numbers, starting at 1. Omit to preserve selection.
        #[arg(long,value_delimiter=',',value_name="ROW,...",required_unless_present_any=["time","stdin"])]
        only: Vec<NonZeroUsize>,
        /// Change a schedule or move row. Repeat for more rows.
        #[arg(long, num_args=3, value_names=["ROW","START","END"], action=clap::ArgAction::Append)]
        time: Vec<String>,
        /// Replace all rows with the same JSON format as draft. Select all unless --only is given.
        #[arg(long)]
        stdin: bool,
    },
    /// Publish all selected rows as one batch. Recheck issues and overlapping times first.
    Apply(Reviewed),
    /// Restore an applied batch. Use the proof from its undo preview.
    Undo(Reviewed),
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::local(2, format!("invalid_request: {}", clean(&message.into())))
}

/// Keep a printed follow-up in the same workspace and scope, including
/// shell-quoted paths selected explicitly by the caller.
pub(super) fn invocation(
    root: Option<&std::path::Path>,
    route: FollowUp,
    zone: Option<chrono_tz::Tz>,
    scope: Option<Id>,
) -> String {
    if let Some(path) = root
        .and_then(|p| p.to_str())
        .filter(|s| !s.chars().any(char::is_control))
    {
        let command = format!("mcbtodo --vault '{}'", path.replace('\'', "'\\''"));
        options(command, zone, scope)
    } else {
        recovery(route, zone, scope)
    }
}

pub(super) fn recovery(route: FollowUp, zone: Option<chrono_tz::Tz>, scope: Option<Id>) -> String {
    options(route.command().to_owned(), zone, scope)
}

fn options(mut command: String, zone: Option<chrono_tz::Tz>, scope: Option<Id>) -> String {
    if let Some(zone) = zone {
        command.push_str(&format!(" --timezone {zone}"));
    }
    if let Some(id) = scope {
        command.push_str(&format!(" --scope {id}"));
    }
    command
}

fn review_hint(id: Id, invocation: &str) -> String {
    format!("With the original identity, review the differences with {invocation} plan show {id}.")
}

fn stale(id: Id, invocation: &str) -> Failure {
    Failure::remote(
        ErrorCode::StalePlanProof,
        format!(
            "The plan or its work changed. {}",
            review_hint(id, invocation)
        ),
    )
}

/// Compare the file with a live, authorized read before drafting. The SDK
/// carries only revision identifiers to the final atomic check at the resident.
pub(super) fn bind_notes(
    command: &mut Command,
    client: &mut mcbtodo_client::workspace::Workspace,
    route: FollowUp,
) -> Result<(), Failure> {
    let Command::Draft { notes_basis, .. } = command else {
        return Ok(());
    };
    let Some(path) = notes_basis.take() else {
        return Ok(());
    };
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(invalid("expected a regular notes file"));
    }
    let mut data = Vec::new();
    // Allow escaped JSON and whitespace in addition to the 16 KiB of text.
    const LIMIT: u64 = 256 * 1024;
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err(invalid("notes file exceeds 256 KiB"));
    }
    let mut saved: mcbtodo_client::workspace::ScopeNotes = serde_json::from_slice(&data)
        .map_err(|_| invalid("expected the complete JSON response from mcbtodo notes"))?;
    let current = client
        .notes()
        .map_err(|e| super::workspace_failure(e, route))?;
    saved.cursor.seq = current.cursor.seq;
    saved.cursor.digest.clone_from(&current.cursor.digest);
    if saved != *current {
        return Err(invalid("范围资料或工作区已变化，请重新阅读并起草计划"));
    }
    Ok(())
}

fn read_edits() -> Result<Vec<Edit>, Failure> {
    let mut data = Vec::new();
    io::stdin()
        .lock()
        .take(u64::from(MAX_REQUEST_BYTES) + 1)
        .read_to_end(&mut data)?;
    if data.len() > MAX_REQUEST_BYTES as usize {
        return Err(invalid("Plan input exceeds 64 KiB."));
    }
    let raw = serde_json::from_slice(&data)
        .map_err(|e| invalid(format!("Expected a JSON array of edits. {e}")))?;
    planning::edits(&raw, Caller::Cli).map_err(|e| invalid(format!("{e:#}")))
}

fn flag_edits(schedule: &[String], due: &[String]) -> Result<Vec<Edit>, Failure> {
    let schedule = schedule.as_chunks::<3>().0;
    let due = due.as_chunks::<2>().0;
    if schedule.len() + due.len() > MAX_PLAN_ROWS {
        return Err(invalid(format!("Expected at most {MAX_PLAN_ROWS} edits.")));
    }
    let mut edits = Vec::with_capacity(schedule.len() + due.len());
    for [target, start, end] in schedule {
        edits.push(Edit::Schedule {
            target: target.clone(),
            revision: None,
            start: start.clone(),
            end: end.clone(),
            replace: None,
            preview: false,
        });
    }
    for [target, date] in due {
        edits.push(Edit::Due {
            target: target.clone(),
            revision: None,
            date: Some(parse_day(date).map_err(invalid)?),
        });
    }
    Ok(edits)
}

fn adjust(rows: &mut [PlanChoice], only: &[NonZeroUsize], times: &[String]) -> Result<(), Failure> {
    if !only.is_empty() {
        planning::select(rows, only).map_err(|e| invalid(e.to_string()))?;
    }
    for [number, from, to] in times.as_chunks::<3>().0 {
        let row = number
            .parse::<NonZeroUsize>()
            .ok()
            .and_then(|row| rows.get_mut(row.get() - 1))
            .ok_or_else(|| invalid(format!("No row {number}.")))?;
        let Edit::Schedule { start, end, .. } = &mut row.edit else {
            return Err(invalid(format!(
                "Row {number} does not schedule or move a block."
            )));
        };
        start.clone_from(from);
        end.clone_from(to);
    }
    Ok(())
}

pub(super) fn execute(
    paths: &WorkspacePaths,
    command: Command,
    format: Format,
    out: &mut impl Write,
) -> Result<(), Failure> {
    run(command, format, out, "mcbtodo", "mcbtodo", |request| {
        let write = !matches!(request, PlanRequest::List | PlanRequest::Show { .. });
        match request {
            PlanRequest::List => daemon_client::plans(paths).map(PlanResponse::Plans),
            _ => daemon_client::plan(paths, request).map(|p| PlanResponse::Plan(Box::new(p))),
        }
        .map_err(|e| client_error(e, write))
    })
}

pub(super) fn run(
    command: Command,
    format: Format,
    out: &mut impl Write,
    invocation: &str,
    check: &str,
    mut call: impl FnMut(PlanRequest) -> Result<PlanResponse, Failure>,
) -> Result<(), Failure> {
    if [format.json, format.ids, format.plain]
        .into_iter()
        .filter(|flag| *flag)
        .count()
        > 1
    {
        return Err(invalid("Use only one of --ids, --json or --plain."));
    }
    let request = match command {
        Command::List => {
            let PlanResponse::Plans(plans) = call(PlanRequest::List)? else {
                return Err(invalid("expected plan list"));
            };
            if format.json {
                return json(out, "mcb.plans", &serde_json::json!({"plans":plans}))
                    .map_err(Into::into);
            }
            if plans.is_empty() && !format.ids {
                writeln!(out, "No plans. Try {invocation} plan draft --help.")?;
            }
            for plan in plans {
                if format.ids {
                    writeln!(out, "{}", plan.id)?;
                } else {
                    header(out, &plan)?;
                }
            }
            return Ok(());
        }
        Command::Show { id } => PlanRequest::Show { id },
        Command::Draft {
            notes_basis: Some(_),
            ..
        } => return Err(invalid("--notes-basis requires a SQLite workspace")),
        Command::Draft {
            notes_basis: None,
            stdin,
            schedule,
            due,
        } => PlanRequest::Draft {
            source: "CLI".into(),
            edits: if stdin {
                read_edits()?
            } else {
                flag_edits(&schedule, &due)?
            },
        },
        Command::Revise {
            reviewed: Reviewed { id, proof },
            only,
            time,
            stdin,
        } => {
            let mut rows = if stdin {
                read_edits()?
                    .into_iter()
                    .map(|edit| PlanChoice {
                        selected: true,
                        edit,
                    })
                    .collect()
            } else {
                let PlanResponse::Plan(plan) = call(PlanRequest::Show { id })? else {
                    return Err(invalid("expected plan"));
                };
                if plan.proof != proof {
                    return Err(stale(id, check));
                }
                plan.choices()
            };
            adjust(&mut rows, &only, &time)?;
            PlanRequest::Revise { id, proof, rows }
        }
        Command::Apply(Reviewed { id, proof }) => PlanRequest::Apply { id, proof },
        Command::Undo(Reviewed { id, proof }) => PlanRequest::Undo { id, proof },
    };
    let show = matches!(request, PlanRequest::Show { .. });
    let reviewed = match request {
        PlanRequest::Apply { id, .. }
        | PlanRequest::Undo { id, .. }
        | PlanRequest::Revise { id, .. } => Some(id),
        _ => None,
    };
    let PlanResponse::Plan(plan) = call(request).map_err(|mut err| {
        if let Some(id) = reviewed
            && matches!(
                err.code,
                Some(ErrorCode::StaleRevision | ErrorCode::StalePlanProof)
            )
        {
            err.message.push_str(". ");
            err.message.push_str(&review_hint(id, check));
        }
        if err.code == Some(ErrorCode::OutcomeUnknown) {
            let command = reviewed.map_or_else(
                || format!("{check} plan list"),
                |id| format!("{check} plan show {id}"),
            );
            err.message = format!(
                "outcome_unknown: write outcome unknown. Check {command} with the original identity before any new write."
            );
        }
        err
    })?
    else {
        return Err(invalid("expected plan"));
    };
    if format.json {
        json(out, "mcb.plan", &plan)?;
    } else if format.ids {
        writeln!(out, "{}", plan.id)?;
    } else {
        render(out, &plan, show, invocation)?;
    }
    Ok(())
}

fn json(out: &mut impl Write, schema: &'static str, receipt: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *out, &JsonReceipt { schema, receipt })?;
    writeln!(out)
}

fn header(out: &mut impl Write, plan: &PlanSummary) -> io::Result<()> {
    writeln!(
        out,
        "{}  {:?}  {}  {}/{} selected",
        plan.id,
        plan.status,
        clean(&plan.source),
        plan.selected,
        plan.total
    )
}

fn render(out: &mut impl Write, plan: &DayPlan, show: bool, invocation: &str) -> io::Result<()> {
    header(out, &plan.summary())?;
    if let Some(basis) = &plan.basis {
        writeln!(
            out,
            "  Scope materials  {} read, {} omitted",
            basis.notes.iter().filter(|n| n.included).count(),
            basis.omitted_count()
        )?;
        for note in &basis.notes {
            writeln!(
                out,
                "  {}  revision {}  {}",
                note.resource,
                note.revision,
                if note.included {
                    "read"
                } else {
                    "text omitted"
                }
            )?;
        }
    }
    for edge in mcbtodo_client::creation_graph(plan) {
        writeln!(out, "  Prerequisite  {edge}")?;
    }
    let undo = show && plan.status == PlanStatus::Applied;
    if undo {
        writeln!(out, "Undo preview · restore the selected changes together")?;
    }
    for (i, row) in plan.rows.iter().enumerate() {
        if plan.status != PlanStatus::Draft && !row.selected {
            continue;
        }
        let mark = if row.selected { 'x' } else { ' ' };
        let (before, after) = if undo || plan.status == PlanStatus::Undone {
            (&row.after, &row.before)
        } else {
            (&row.before, &row.after)
        };
        let field = match &row.edit {
            Edit::Create { .. } => "New work",
            Edit::Schedule { .. } | Edit::Unschedule { .. } => "Time block",
            Edit::Due { .. } => "Deadline",
            Edit::Rename { .. } => "Title",
            Edit::Dependency { .. } => "Prerequisite",
            _ => "Change",
        };
        writeln!(
            out,
            "  {:>2} [{mark}] {}  {}\n         {field}  {} → {}",
            i + 1,
            clean(&row.title),
            row.id,
            clean(before),
            clean(after)
        )?;
        if let Edit::Dependency { prerequisite, .. } = &row.edit {
            writeln!(out, "         {}", clean(prerequisite))?;
        }
    }
    for conflict in &plan.conflicts {
        writeln!(out, "  Overlap · {}", clean(&conflict.to_string()))?;
    }
    for issue in &plan.issues {
        writeln!(out, "  ! Blocked · {}", clean(&issue.to_string()))?;
    }
    match plan.status {
        PlanStatus::Draft if plan.issues.is_empty() && plan.rows.iter().any(|r| r.selected) => {
            writeln!(
                out,
                "  {invocation} plan apply {} --proof {}",
                plan.id, plan.proof
            )?;
        }
        PlanStatus::Applied if undo && plan.issues.is_empty() => {
            writeln!(
                out,
                "  {invocation} plan undo {} --proof {}",
                plan.id, plan.proof
            )?;
        }
        PlanStatus::Draft => {
            writeln!(out, "  Revise before applying · proof {}", plan.proof)?;
        }
        PlanStatus::Applied if undo => {}
        PlanStatus::Applied => writeln!(
            out,
            "  Inspect undo with {invocation} plan show {}",
            plan.id
        )?,
        PlanStatus::Undone => {}
    }
    Ok(())
}

pub(super) fn workbench(
    paths: &WorkspacePaths,
    date: Option<NaiveDate>,
    format: Format,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let result = planning::workbench(paths, date).map_err(|e| client_error(e, false))?;
    let zone = result.timezone;
    let board = &result.day;
    if format.json {
        json(out, "mcb.workbench/v1", &result)?;
    } else if format.ids {
        let mut seen = HashSet::new();
        for id in board
            .pending
            .iter()
            .map(|r| r.item.id)
            .chain(board.ready.iter().map(|r| r.id))
            .chain(board.timeline.iter().map(|r| r.id))
        {
            if board.revisions.contains_key(&id) && seen.insert(id) {
                writeln!(out, "{id}")?;
            }
        }
    } else {
        writeln!(
            out,
            "{}  {zone}\n\nPending  {}",
            board.date,
            board.pending.len()
        )?;
        for row in &board.pending {
            headline(out, &row.item, zone)?;
            writeln!(out, "  {}", review_reasons(row))?;
        }
        writeln!(out, "\nReady  {}", board.ready.len())?;
        for item in &board.ready {
            headline(out, item, zone)?;
            writeln!(out)?;
        }
        writeln!(out, "\nTimeline  {}", board.timeline.len())?;
        for item in &board.timeline {
            writeln!(out, "  {}", clean(&calendar_format::item_label(item, zone)))?;
        }
        if board.revisions.is_empty() {
            writeln!(out, "\nTry mcbtodo add \"First step\" or mcbtodo inbox.")?;
        } else {
            writeln!(out, "\nSee suggestions with mcbtodo plan list.")?;
        }
    }
    Ok(())
}

#[test]
fn follow_ups_keep_the_remote_route_and_original_scope() {
    let scope = Id::new_v4();
    let id = Id::new_v4();
    let route = FollowUp::new(false, true);
    let command = format!("mcbtodo --require-remote --timezone UTC --scope {scope}");
    assert_eq!(
        invocation(None, route, Some(chrono_tz::UTC), Some(scope)),
        command
    );
    assert_eq!(recovery(route, Some(chrono_tz::UTC), Some(scope)), command);
    let query = crate::workspace_cli::delivery_error(id, Some(scope), route);
    assert!(query.ends_with(&format!(
        "mcbtodo --require-remote --scope {scope} workspace receipt {id}"
    )));
    let path = crate::workspace_cli::delivery_error(id, None, FollowUp::new(true, false));
    assert!(path.contains("--vault \"${VAULT_PATH:?"));
}
