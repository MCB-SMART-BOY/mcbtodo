//! Shared edit flags and Markdown commands. SQLite uses the same parser
//! and binds resolved inputs to one cursor in the workspace client.
use std::io::{self, Write};

use chrono::NaiveDate;
use clap::{Args, Subcommand, builder::NonEmptyStringValueParser};
use mcbtodo_client::daemon_client::{ErrorCode, TransportFailure, transport_failure};
use mcbtodo_client::{
    calendar_format,
    daemon_client::{self, Edit, EditReceipt, RemoteError},
    parse_day,
};
use mcbtodo_domain::{DailyQuery, DailyResult};
use mcbtodo_domain::{
    Id,
    edit::{parse_block, parse_start},
    time::DateTimeSpan,
};
use mcbtodo_platform::WorkspacePaths;
use serde::Serialize;

use super::{Failure, Format, JsonReceipt, clean, fetch, revision};

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create work, including in an empty workspace.
    #[command(
        after_help = "Examples: mcbtodo add \"Draft\"\n          mcbtodo add \"Review\" --after Draft --ids | mcbtodo show --stdin"
    )]
    Add {
        /// Work title. Quote multi-word titles.
        #[arg(value_parser = NonEmptyStringValueParser::new())]
        title: String,
        /// SQLite Scope UUID (defaults to the selected Scope or root) or Markdown parent task.
        #[arg(long, value_name = "TASK", value_parser = NonEmptyStringValueParser::new())]
        to: Option<String>,
        /// Require this work unit to finish first. Repeat for multiple prerequisites.
        #[arg(long, value_name = "TARGET", value_parser = NonEmptyStringValueParser::new())]
        after: Vec<String>,
        #[command(flatten)]
        format: Format,
    },
    /// List unfiled notes, capture one by title or file it as work.
    #[command(
        subcommand_precedence_over_arg = true,
        after_help = "Examples: mcbtodo inbox \"Check references\"\n          mcbtodo inbox --ids\n          mcbtodo inbox file \"Check references\"\nUse mcbtodo inbox -- file to capture a note titled file."
    )]
    Inbox {
        #[command(subcommand)]
        command: Option<Inbox>,
        /// Note to capture. Omit to list unfiled notes.
        #[arg(value_parser = NonEmptyStringValueParser::new())]
        title: Option<String>,
        #[command(flatten)]
        format: Format,
    },
    /// Set or clear a deadline without moving scheduled work.
    #[command(
        after_help = "Examples: mcbtodo due Review 2026-12-21\n          mcbtodo due Review --clear"
    )]
    Due {
        #[command(flatten)]
        work: Existing,
        /// Local deadline date. Required unless clearing the deadline.
        #[arg(value_name = "YYYY-MM-DD", required_unless_present = "clear", conflicts_with = "clear", value_parser = parse_day)]
        date: Option<NaiveDate>,
        /// Remove this deadline.
        #[arg(long)]
        clear: bool,
        #[command(flatten)]
        format: Format,
    },
    /// Change the title while preserving UUID and other fields.
    Edit {
        #[command(flatten)]
        work: Existing,
        #[arg(value_parser=NonEmptyStringValueParser::new())]
        title: String,
        #[command(flatten)]
        format: Format,
    },
    /// Remove one scheduled occurrence without changing the deadline.
    Unschedule {
        #[command(flatten)]
        work: Existing,
        #[arg(long)]
        from: Option<String>,
        #[arg(long, requires = "from")]
        until: Option<String>,
        #[command(flatten)]
        format: Format,
    },
    /// Return completed or cancelled work to todo. Keep its history.
    Reopen(One),
    /// Undo a SQLite creation, edit, time change or completion by COMMIT UUID, or a Markdown edit by TARGET.
    Undo {
        #[command(flatten)]
        work: Existing,
        /// Inspect previous values without applying the change.
        #[arg(long)]
        preview: bool,
        /// Markdown only. Require the undo proof from --preview --json with --revision.
        #[arg(long,requires="revision",conflicts_with="preview",value_parser=revision)]
        proof: Option<String>,
        /// Confirm the exact SQLite review shown by --preview.
        #[arg(long, conflicts_with_all=["preview","proof"], value_name="PROOF",value_parser=super::confirmation)]
        confirm: Option<String>,
        #[command(flatten)]
        format: Format,
    },
    /// Require PREREQUISITE to finish before TARGET.
    Depend(Edge),
    /// Remove PREREQUISITE from TARGET's direct prerequisites.
    Undepend(Edge),
    /// Add a time block without changing the deadline.
    #[command(
        after_help = "Example: mcbtodo schedule Review 2026-12-18T09:00 10:00 --preview\nSQLite: --append to add a segment to an existing schedule. Other work may overlap. Use --preview to check first and --confirm PROOF to submit that exact review."
    )]
    Schedule(Block),
    /// Move one time block without changing the deadline or other blocks.
    #[command(
        after_help = "Example: mcbtodo move Review 2026-12-18T14:00 15:00 --from 2026-12-18T09:00 --until 10:30\nUse mcbtodo show TARGET to find the original times. Include the offset for ambiguous hours.\nSQLite allows overlapping times. Use --preview to check first and --confirm PROOF to submit that exact review."
    )]
    Move {
        #[command(flatten)]
        block: Block,
        /// Select the exact original start. Required when several blocks exist.
        #[arg(long, value_name = "OLDSTART", value_parser = NonEmptyStringValueParser::new())]
        from: Option<String>,
        /// Original end if several blocks share a start. Accepts the same formats as END.
        #[arg(long, requires = "from", value_name = "OLDEND", value_parser = NonEmptyStringValueParser::new())]
        until: Option<String>,
    },
}

#[derive(Subcommand)]
pub(crate) enum Inbox {
    /// File an unassigned note as work. --ids returns the work unit UUID.
    File(Existing),
}

#[derive(Args)]
pub(crate) struct Existing {
    /// UUID or unique exact title.
    #[arg(value_parser = NonEmptyStringValueParser::new())]
    pub(super) target: String,
    /// Require cursor.digest in SQLite or the Markdown revision from show --json or inbox --json.
    #[arg(long, value_name = "SHA256", value_parser = revision)]
    pub(super) revision: Option<String>,
}

#[derive(Args)]
pub(crate) struct One {
    #[command(flatten)]
    pub(super) work: Existing,
    #[command(flatten)]
    pub(super) format: Format,
}
#[derive(Args)]
pub(crate) struct Edge {
    #[command(flatten)]
    pub(super) work: Existing,
    #[arg(value_parser=NonEmptyStringValueParser::new())]
    pub(super) prerequisite: String,
    #[command(flatten)]
    pub(super) format: Format,
}
impl Edge {
    fn intent(self, add: bool) -> (Edit, Format) {
        (
            Edit::Dependency {
                target: self.work.target,
                revision: self.work.revision,
                prerequisite: self.prerequisite,
                add,
            },
            self.format,
        )
    }
}

#[derive(Args)]
pub(crate) struct Block {
    #[command(flatten)]
    pub(super) work: Existing,
    /// Workspace local YYYY-MM-DDTHH:MM, quoted "YYYY-MM-DD HH:MM" or RFC3339.
    #[arg(value_parser = NonEmptyStringValueParser::new())]
    pub(super) start: String,
    /// Same as START, or HH:MM on the same local day.
    #[arg(value_parser = NonEmptyStringValueParser::new())]
    pub(super) end: String,
    /// SQLite schedule only. Keep existing intervals and append a new one.
    #[arg(long)]
    pub(super) append: bool,
    /// Preview the change and any overlapping times without saving.
    #[arg(long)]
    pub(super) preview: bool,
    /// Confirm the exact SQLite review shown by --preview.
    #[arg(long, conflicts_with="preview", value_name="PROOF",value_parser=super::confirmation)]
    pub(super) confirm: Option<String>,
    #[command(flatten)]
    pub(super) format: Format,
}

impl Block {
    fn intent(self, replace: Option<DateTimeSpan>) -> (Edit, Format) {
        (
            Edit::Schedule {
                target: self.work.target,
                revision: self.work.revision,
                start: self.start,
                end: self.end,
                replace,
                preview: self.preview,
            },
            self.format,
        )
    }
}

pub(super) fn client_error(error: anyhow::Error, may_write: bool) -> Failure {
    let interrupted_read = || {
        Failure::remote(
            ErrorCode::ServiceUnavailable,
            "Incomplete response to a read-only request. No edit submitted.".into(),
        )
    };
    let error = match error.downcast::<RemoteError>() {
        Ok(remote) if may_write && remote.outcome_unknown() => {
            return Failure::unknown(&remote.message);
        }
        Ok(remote) if remote.code == ErrorCode::OutcomeUnknown => return interrupted_read(),
        Ok(remote) => return Failure::remote(remote.code, remote.message),
        Err(error) => error,
    };
    match transport_failure(&error) {
        Some(TransportFailure::TooLarge(_)) => Failure::remote(
            ErrorCode::InvalidRequest,
            "Edit exceeds the 64 KiB request limit.".into(),
        ),
        Some(TransportFailure::OutcomeUnknown(_)) if !may_write => interrupted_read(),
        Some(kind) => Failure::transport(kind),
        None if !may_write => interrupted_read(),
        None => Failure::unknown(&error.to_string()),
    }
}

pub(super) fn execute(
    paths: &WorkspacePaths,
    command: Command,
    out: &mut impl Write,
) -> Result<(), Failure> {
    if matches!(
        &command,
        Command::Undo {
            confirm: Some(_),
            ..
        } | Command::Move {
            block: Block {
                confirm: Some(_),
                ..
            },
            ..
        } | Command::Schedule(Block {
            confirm: Some(_),
            ..
        })
    ) {
        return Err(Failure::local(
            1,
            "--confirm requires a SQLite workspace".into(),
        ));
    }
    if matches!(
        &command,
        Command::Schedule(Block { append: true, .. })
            | Command::Move {
                block: Block { append: true, .. },
                ..
            }
    ) {
        return Err(Failure::local(
            1,
            "--append is for SQLite schedule. Markdown schedule already adds a block.".into(),
        ));
    }
    let (intent, format) = match command {
        Command::Add {
            title,
            to,
            after,
            format,
        } => (Edit::Add { title, to, after }, format),
        Command::Inbox {
            command: Some(_),
            title: Some(_),
            ..
        } => {
            return Err(Failure::remote(
                ErrorCode::InvalidRequest,
                "Use mcbtodo inbox TITLE or mcbtodo inbox file TARGET.".into(),
            ));
        }
        Command::Inbox {
            command: Some(Inbox::File(note)),
            format,
            ..
        } => (
            Edit::File {
                target: note.target,
                revision: note.revision,
            },
            format,
        ),
        Command::Inbox {
            title: Some(title),
            format,
            ..
        } => (Edit::Capture { title }, format),
        Command::Inbox { format, .. } => return list_inbox(paths, &format, out),
        Command::Due {
            work, date, format, ..
        } => (
            Edit::Due {
                target: work.target,
                revision: work.revision,
                date,
            },
            format,
        ),
        Command::Edit {
            work,
            title,
            format,
        } => (
            Edit::Rename {
                target: work.target,
                revision: work.revision,
                title,
            },
            format,
        ),
        Command::Reopen(One { work, format }) => (
            Edit::Reopen {
                target: work.target,
                revision: work.revision,
            },
            format,
        ),
        Command::Undo {
            work,
            format,
            preview,
            proof,
            ..
        } => (
            if preview {
                Edit::PreviewUndo {
                    target: work.target,
                    revision: work.revision,
                }
            } else {
                Edit::Undo {
                    target: work.target,
                    revision: work.revision,
                    proof,
                }
            },
            format,
        ),
        Command::Depend(edge) => edge.intent(true),
        Command::Undepend(edge) => edge.intent(false),
        Command::Unschedule {
            mut work,
            from,
            until,
            format,
        } => {
            let remove = select_block(paths, &mut work, from.as_deref(), until.as_deref())?;
            (
                Edit::Unschedule {
                    target: work.target,
                    revision: work.revision,
                    remove,
                },
                format,
            )
        }
        Command::Schedule(block) => block.intent(None),
        Command::Move {
            mut block,
            from,
            until,
        } => {
            let original = select_block(paths, &mut block.work, from.as_deref(), until.as_deref())?;
            block.intent(Some(original))
        }
    };
    // Clap checks conflicts within each command. Inbox flags can also
    // straddle the "file" subcommand, so check the merged flags first.
    if [format.json, format.ids, format.plain]
        .into_iter()
        .filter(|enabled| *enabled)
        .count()
        > 1
    {
        return Err(Failure::remote(
            ErrorCode::InvalidRequest,
            "Use only one of --ids, --json or --plain.".into(),
        ));
    }
    let label = match &intent {
        Edit::Rename { .. } => "Renamed",
        Edit::Unschedule { .. } => "Unscheduled",
        Edit::Reopen { .. } => "Reopened",
        Edit::PreviewUndo { .. } | Edit::Undo { .. } => "Restored",
        Edit::Dependency { add: true, .. } => "Prerequisite added",
        Edit::Dependency { add: false, .. } => "Prerequisite removed",
        Edit::Add { .. } | Edit::Create { .. } => "Added",
        Edit::Capture { .. } => "Captured",
        Edit::File { .. } => "Filed",
        Edit::Due { date: None, .. } => "Deadline cleared",
        Edit::Due { .. } => "Deadline set",
        Edit::Schedule {
            replace: Some(_), ..
        } => "Moved",
        Edit::Schedule { .. } => "Scheduled",
    };
    let preview = matches!(
        intent,
        Edit::PreviewUndo { .. } | Edit::Schedule { preview: true, .. }
    );
    let receipt =
        daemon_client::edit(paths, intent).map_err(|error| client_error(error, !preview))?;
    if receipt.changed {
        super::projection_warning(
            receipt.projection_warning,
            &format!("{} saved", receipt.id),
            &receipt.id.to_string(),
        );
    }
    render(out, &format, label, &receipt)
        .and_then(|()| out.flush())
        .map_err(|error| {
            let status = if receipt.changed {
                "saved"
            } else {
                "unchanged"
            };
            Failure::local(
                1,
                format!(
                    "{} {status}. Could not print the receipt: {error}",
                    receipt.id
                ),
            )
        })
}

fn list_inbox(
    paths: &WorkspacePaths,
    format: &Format,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let mut items = daemon_client::inbox(paths).map_err(|error| client_error(error, false))?;
    items.retain(|item| item.project_id.is_none());
    items.sort_by_key(|item| (item.captured_at, item.id));
    if format.json {
        #[derive(Serialize)]
        struct List {
            schema: &'static str,
            items: Vec<mcbtodo_domain::InboxSummary>,
        }
        serde_json::to_writer(
            &mut *out,
            &List {
                schema: "mcb.inbox/v1",
                items,
            },
        )
        .map_err(io::Error::other)?;
        writeln!(out)?;
        return Ok(());
    }
    if !format.ids && items.is_empty() {
        writeln!(
            out,
            "Inbox empty. Capture a note with mcbtodo inbox \"Title\"."
        )?;
    }
    for item in items {
        if !format.ids {
            write!(out, "  {}\n    ", clean(&item.title))?;
        }
        writeln!(out, "{}", item.id)?;
    }
    Ok(())
}

fn select_block(
    paths: &WorkspacePaths,
    work: &mut Existing,
    from: Option<&str>,
    until: Option<&str>,
) -> Result<DateTimeSpan, Failure> {
    let socket = paths.socket_path();
    // Show orders blocks before links. Stop at the first link even on a
    // very wide graph. Two blocks already prove ambiguity without --from.
    let limit = if from.is_some() { 100 } else { 2 };
    let mut page = fetch(
        &socket,
        &DailyQuery::Show {
            target: work.target.clone(),
        },
        limit,
        0,
        None,
    )?;
    let (version, total, timezone) = (page.version, page.total, page.timezone.clone());
    let expected = from
        .map(|value| {
            let zone = timezone
                .parse()
                .map_err(|_| Failure::local(6, "invalid daemon timezone".into()))?;
            match until {
                Some(end) => {
                    parse_block(value, end, zone).map(|span| (span.start(), Some(span.end())))
                }
                None => parse_start(value, zone).map(|start| (start, None)),
            }
            .map_err(|msg| Failure::remote(ErrorCode::InvalidRequest, msg))
        })
        .transpose()?;
    let mut selected = None;
    loop {
        let DailyResult::Show {
            item,
            revision,
            blocks,
            prerequisites,
            dependents,
        } = page.data
        else {
            unreachable!("fetch checked the reply type")
        };
        if page.total != total
            || page.timezone != timezone
            || work
                .target
                .parse::<Id>()
                .map_or_else(|_| work.target != item.title, |id| id != item.id)
        {
            return Err(Failure::local(
                6,
                "inconsistent move target from mcbtodo serve".into(),
            ));
        }
        if work
            .revision
            .as_ref()
            .is_some_and(|expected| !expected.eq_ignore_ascii_case(&revision))
        {
            return Err(Failure::remote(
                ErrorCode::StaleRevision,
                "Work changed. Check mcbtodo show before moving.".into(),
            ));
        }
        work.target = item.id.to_string();
        work.revision = Some(revision);
        for block in blocks {
            if let Some((start, end)) = expected
                && (block.when.start() != start || end.is_some_and(|end| block.when.end() != end))
            {
                continue;
            }
            if selected.replace(block.when).is_some() {
                return Err(Failure::remote(
                    ErrorCode::Conflict,
                    if until.is_some() {
                        "Several blocks share this exact interval. Move cancelled.".into()
                    } else if from.is_some() {
                        "Several blocks share this start. Also specify --until OLDEND.".into()
                    } else {
                        "Several blocks. Use mcbtodo show and specify --from OLDSTART.".into()
                    },
                ));
            }
        }
        let Some(next) = page.next_offset else { break };
        if !prerequisites.is_empty() || !dependents.is_empty() {
            break;
        }
        page = fetch(
            &socket,
            &DailyQuery::Show {
                target: work.target.clone(),
            },
            limit,
            next,
            Some(version),
        )?;
    }
    selected.ok_or_else(|| {
        Failure::remote(
            ErrorCode::NotFound,
            "No matching time block. Check mcbtodo show or add one with mcbtodo schedule.".into(),
        )
    })
}

fn render(
    out: &mut impl Write,
    format: &Format,
    label: &str,
    receipt: &EditReceipt,
) -> io::Result<()> {
    if format.json {
        serde_json::to_writer(
            &mut *out,
            &JsonReceipt {
                schema: "mcb.edit/v1",
                receipt,
            },
        )?;
        return writeln!(out);
    }
    if format.ids {
        return writeln!(out, "{}", receipt.id);
    }
    let label = if receipt.preview {
        "Preview (not saved)"
    } else if receipt.changed {
        label
    } else {
        "Unchanged"
    };
    writeln!(out, "{label}  {}\n  {}", clean(&receipt.title), receipt.id)?;
    if let Some(change) = &receipt.undo {
        writeln!(out, "  {}", clean(&change.summary()))?;
        if receipt.preview {
            writeln!(out, "  History and external effects are retained.")?;
        }
    }
    if let Some(date) = receipt.date {
        writeln!(out, "  due {date}")?;
    }
    for (name, block) in [("from", receipt.before), ("to", receipt.after)] {
        if let Some(block) = block {
            writeln!(
                out,
                "  {name} {} → {}  {}",
                block.start().format("%F %T%.f%:z"),
                block.end().format("%F %T%.f%:z"),
                block.timezone()
            )?;
        }
    }
    if let Some(after) = receipt.after {
        for conflict in &receipt.conflicts {
            let label = calendar_format::item_label(conflict, after.timezone());
            writeln!(out, "  Conflict: {}\n    {}", clean(&label), conflict.id)?;
        }
    }
    Ok(())
}
