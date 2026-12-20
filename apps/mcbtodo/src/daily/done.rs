use std::{
    collections::HashSet,
    io::{self, Write},
    path::Path,
};

use clap::Args;
use mcbtodo_domain::Id;
use mcbtodo_protocol::{DoneBatchReceipt, MAX_DONE_TARGETS, Request, Response, Unlocked, wire};
use serde::Serialize;

use super::{Failure, Format, JsonReceipt, batch, clean, revision};

#[derive(Args)]
pub(crate) struct Completion {
    /// Work unit UUID or unique exact nonnumeric title. Use -- before a leading hyphen.
    #[arg(required_unless_present = "stdin", conflicts_with = "stdin", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    pub(super) target: Option<String>,
    /// Review a SQLite batch after EOF. One UUID or title per nonblank line.
    /// At most 1,024 targets and 64 KiB encoded. Empty input does nothing.
    #[arg(long, conflicts_with = "revision")]
    pub(super) stdin: bool,
    /// Inspect SQLite completion order without writing.
    #[arg(long)]
    pub(super) preview: bool,
    /// Confirm the exact SQLite batch shown by --preview.
    #[arg(long, conflicts_with="preview", value_name="PROOF",value_parser=super::confirmation)]
    pub(super) confirm: Option<String>,
    /// Require cursor.digest in SQLite or the Markdown revision from mcbtodo show --json.
    #[arg(long, value_name = "SHA256", value_parser = revision)]
    pub(super) revision: Option<String>,
    #[command(flatten)]
    pub(super) format: Format,
}

pub(super) fn execute(
    socket: &Path,
    args: Completion,
    out: &mut impl Write,
) -> Result<(), Failure> {
    if args.preview || args.confirm.is_some() {
        return Err(Failure(
            1,
            "--preview and --confirm require a SQLite workspace".into(),
        ));
    }
    let Some(target) = args.target else {
        return complete_batch(socket, &args.format, out);
    };
    let target_id = target.parse::<Id>().ok();
    let command = Request::Done {
        target,
        revision: args.revision,
    };
    // One submission returns the entire receipt, including large fan-outs.
    // Never reissue the command to recover a missing or incomplete reply.
    let receipt = match mcbtodo_protocol::request(socket, command).map_err(Failure::transport)? {
        Response::Done(receipt) => receipt,
        Response::Error { code, message } => return Err(Failure::remote(code, message)),
        _ => return Err(Failure::unknown("Unexpected completion response")),
    };
    if target_id.is_some_and(|id| id != receipt.id)
        || receipt.completed != receipt.event_id.is_some()
        || (!receipt.completed && !receipt.unlocked.is_empty())
    {
        return Err(Failure::unknown("Inconsistent completion receipt"));
    }
    if !receipt.projection_updated {
        eprintln!(
            "warning: {} is complete, but the daemon could not refresh its views. Check mcbtodo show {}.",
            receipt.id, receipt.id
        );
    }
    render(
        out,
        &args.format,
        JsonReceipt {
            schema: "mcb.done/v1",
            receipt: &receipt,
        },
        [(receipt.id, receipt.title.as_str(), receipt.completed)],
        &receipt.unlocked,
    )
    .and_then(|()| out.flush())
    .map_err(|error| {
        Failure(
            1,
            format!(
                "{} is complete. Could not print the receipt: {error}",
                receipt.id
            ),
        )
    })
}

/// Both daily stores require bounded input and EOF before a submission.
pub(super) fn inputs() -> Result<(Vec<String>, usize), Failure> {
    let mut targets = Vec::new();
    let mut bytes = 0;
    batch::read_targets(|line, target, cost| {
        if targets.len() == MAX_DONE_TARGETS {
            return Err(Failure(
                2,
                format!(
                    "stdin line {line} exceeds the limit of {MAX_DONE_TARGETS} targets. Nothing submitted."
                ),
            ));
        }
        bytes += cost;
        if bytes > wire::MAX_FRAME_BYTES as usize {
            return Err(oversized());
        }
        targets.push(target);
        Ok(())
    })?;
    Ok((targets, bytes))
}

fn complete_batch(socket: &Path, format: &Format, out: &mut impl Write) -> Result<(), Failure> {
    let (targets, bytes) = inputs()?;
    if targets.is_empty() {
        return Ok(());
    }
    let request = Request::DoneBatch {
        targets: targets.clone(),
    };
    // Near the wire limit include the exact envelope size before connecting.
    if bytes + 128 > wire::MAX_FRAME_BYTES as usize {
        wire::write(&mut io::sink(), &request).map_err(|_| oversized())?;
    }
    let batch = match mcbtodo_protocol::request(socket, request).map_err(Failure::transport)? {
        Response::DoneBatch(batch) => batch,
        Response::Error { code, message } => return Err(Failure::remote(code, message)),
        _ => return Err(Failure::unknown("Unexpected batch completion response")),
    };
    if !matches_input(&targets, &batch) {
        return Err(Failure::unknown("Inconsistent batch completion receipt"));
    }
    if !batch.projection_updated {
        eprintln!(
            "warning: batch complete, but the daemon could not refresh its views. Check mcbtodo show --stdin."
        );
    }
    render(
        out,
        format,
        JsonReceipt {
            schema: "mcb.done_batch/v1",
            receipt: &batch,
        },
        batch
            .items
            .iter()
            .map(|i| (i.id, i.title.as_str(), i.event_id.is_some())),
        &batch.unlocked,
    )
    .and_then(|()| out.flush())
    .map_err(|error| {
        Failure(
            1,
            format!("Batch complete. Could not print the receipt: {error}"),
        )
    })
}

fn oversized() -> Failure {
    Failure(
        2,
        "The batch exceeds the 64 KiB encoded request limit. Nothing submitted.".into(),
    )
}

// An input can name a unit again by title after using its UUID or vice versa.
// Verify the ordered receipt and all final unlocks before feeding a pipeline.
fn matches_input(targets: &[String], receipt: &DoneBatchReceipt) -> bool {
    let mut seen = HashSet::new();
    let mut titles = HashSet::new();
    let mut events = HashSet::new();
    let mut items = receipt.items.iter();
    for target in targets {
        let id = target.parse::<Id>().ok();
        if id.map_or_else(|| titles.contains(target.as_str()), |id| seen.contains(&id)) {
            continue;
        }
        let Some(item) = items.next() else {
            return false;
        };
        if id.map_or_else(|| item.title != *target, |id| item.id != id)
            || !seen.insert(item.id)
            || item.event_id.is_some_and(|event| !events.insert(event))
        {
            return false;
        }
        titles.insert(item.title.as_str());
    }
    items.next().is_none()
        && (!events.is_empty() || receipt.unlocked.is_empty())
        && receipt.unlocked.iter().all(|item| seen.insert(item.id))
}

fn render<'a, T: Serialize>(
    out: &mut impl Write,
    format: &Format,
    json: JsonReceipt<'_, T>,
    items: impl IntoIterator<Item = (Id, &'a str, bool)>,
    unlocked: &[Unlocked],
) -> io::Result<()> {
    if format.json {
        serde_json::to_writer(&mut *out, &json)?;
        return writeln!(out);
    }
    if format.ids {
        for item in unlocked {
            writeln!(out, "{}", item.id)?;
        }
        return Ok(());
    }
    let mut changed = false;
    for (id, title, completed) in items {
        changed |= completed;
        let status = if completed {
            "Completed"
        } else {
            "Already completed"
        };
        writeln!(out, "{status}  {}\n  {id}", clean(title))?;
    }
    if changed {
        if unlocked.is_empty() {
            writeln!(out, "No newly unlocked work.")?;
        } else {
            writeln!(out, "Newly unlocked ({})", unlocked.len())?;
            for item in unlocked {
                writeln!(out, "  {}\n    {}", clean(&item.title), item.id)?;
            }
        }
    }
    Ok(())
}
