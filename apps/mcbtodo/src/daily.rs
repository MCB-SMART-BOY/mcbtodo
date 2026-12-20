//! Daily commands. The owner resolves targets, civil days and readiness.
mod batch;
mod done;
mod edit;
mod plan;
#[cfg(unix)]
pub(crate) mod workspace;

use std::{
    collections::HashSet,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use chrono::NaiveDate;
use chrono_tz::Tz;
use clap::{Args, Subcommand};
use mcbtodo_client::{calendar_format, parse_day};
use mcbtodo_domain::{Availability, DailyBatchKind, Id, WorkUnitStatus, time::Deadline};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{
    DailyPage, DailyQuery, DailyResult, ErrorCode, ProtocolError, Request, Response, WorkSummary,
};
use serde::Serialize;

#[derive(Subcommand)]
pub(super) enum Action {
    #[command(flatten)]
    Edit(edit::Command),
    /// See pending work, ready work and the timeline together.
    #[command(
        after_help = "A ready item may also need attention. --ids lists each work UUID once across all three sections. Use mcbtodo plan draft to review a group of edits. SQLite business requests also support --prepare."
    )]
    Workbench {
        /// Workspace date. Defaults to today.
        #[arg(long, value_name = "YYYY-MM-DD", value_parser = parse_day)]
        date: Option<NaiveDate>,
        #[command(flatten)]
        format: Format,
    },
    /// Review a shared draft, apply selected changes or undo a decision.
    #[command(
        after_help = "Start with mcbtodo plan draft --help or mcbtodo plan list. Use mcbtodo plan show ID to inspect the differences and copy the proof for the next action."
    )]
    Plan {
        #[command(subcommand)]
        command: plan::Command,
        #[command(flatten)]
        format: Format,
    },
    /// List today's calendar in the selected workspace timezone.
    #[command(
        after_help = "Example: mcbtodo today --date 2026-11-20 --json\n--ids lists each calendar source only once."
    )]
    Today {
        /// Choose a local day. Repeat that date when continuing with --offset.
        #[arg(long, value_name = "YYYY-MM-DD", value_parser = parse_day)]
        date: Option<NaiveDate>,
        #[command(flatten)]
        output: Output,
    },
    /// Review overdue, yesterday's unfinished and unscheduled work in the workspace timezone.
    Review {
        #[arg(long, value_name = "YYYY-MM-DD", value_parser = parse_day)]
        date: Option<NaiveDate>,
        #[command(flatten)]
        output: Output,
    },
    /// List unfinished work ready to start or continue.
    #[command(
        after_help = "Example: mcbtodo next --ids\nWaiting for review, completed and cancelled work is excluded."
    )]
    Next(Output),
    /// Show work units, their schedules and direct relationships.
    #[command(
        after_help = "Examples: mcbtodo show \"Review notes\"\n          mcbtodo next --ids | mcbtodo show --stdin --summary --json\nUse the UUID if the title is ambiguous. --ids returns the selected UUIDs.\nSQLite --limit counts work items. Markdown pages count blocks, prerequisites and dependents per target."
    )]
    Show {
        /// Skip relationship details. In SQLite, return the cursor and selected work items.
        #[arg(long, conflicts_with_all = ["offset", "limit"])]
        summary: bool,
        #[command(flatten)]
        source: Target,
    },
    /// Explain readiness and list unmet direct prerequisites.
    #[command(
        after_help = "Examples: mcbtodo why \"Review notes\"\n          mcbtodo why \"Review notes\" --ids | mcbtodo why --stdin\n--ids lists unmet direct prerequisites in target order. SQLite --limit counts targets. Markdown paging applies per target."
    )]
    Why(Target),
    /// Complete one work unit or a batch and list the newly unlocked work.
    #[command(
        after_help = "Examples: mcbtodo done \"Review notes\" --ids | mcbtodo show --stdin\n          mcbtodo done --stdin --preview --json < ids.txt\n          mcbtodo done --stdin --confirm PROOF < ids.txt\nSQLite batches require confirmation and complete prerequisites first. --ids lists only newly unlocked work outside the batch.\nFor SQLite, --revision is cursor.digest from show --json."
    )]
    Done(done::Completion),
}

#[derive(Args)]
pub(super) struct Target {
    /// Work unit UUID or unique exact nonnumeric title. Use -- before a leading hyphen.
    #[arg(required_unless_present = "stdin", conflicts_with = "stdin", value_parser = clap::builder::NonEmptyStringValueParser::new())]
    target: Option<String>,
    /// Read one UUID or exact title per nonblank line. Preserve order and repeats.
    /// SQLite returns one view for the batch. Markdown emits one page per line.
    #[arg(long)]
    stdin: bool,
    #[command(flatten)]
    output: Output,
}

#[derive(Args, Default)]
pub(crate) struct Format {
    /// Emit JSON including the observed cursor or revision.
    #[arg(long, global = true, conflicts_with_all = ["ids", "plain"])]
    json: bool,
    /// Emit one UUID per line.
    #[arg(long, global = true, conflicts_with = "plain")]
    ids: bool,
    /// Emit plain text without decoration.
    #[arg(long, global = true)]
    plain: bool,
}

#[derive(Args)]
pub(super) struct Output {
    #[command(flatten)]
    format: Format,
    /// Limit to 1–100 results. Markdown defaults to 50 and pages --ids automatically.
    #[arg(long, value_parser = clap::value_parser!(u16).range(1..=100))]
    limit: Option<u16>,
    /// Continue at the previous Markdown page’s next_offset with --version.
    #[arg(long, requires = "version")]
    offset: Option<u32>,
    /// Require the source version from a previous Markdown page.
    #[arg(long, value_name = "UUID")]
    version: Option<Id>,
}

#[derive(Serialize)]
struct JsonPage<'a> {
    schema: &'static str,
    offset: u32,
    #[serde(flatten)]
    page: &'a DailyPage,
}

#[derive(Serialize)]
struct JsonReceipt<'a, T> {
    schema: &'static str,
    #[serde(flatten)]
    receipt: &'a T,
}

fn confirmation(value: &str) -> Result<String, &'static str> {
    mcbtodo_domain::workspace::service::DailyReview::request_id_from_proof(value)
        .map(|_| value.to_owned())
        .ok_or("expected a daily review proof from --preview")
}

fn revision(value: &str) -> Result<String, &'static str> {
    if value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(value.to_owned())
    } else {
        Err("expected a SHA-256 digest from mcbtodo show --json or mcbtodo inbox --json")
    }
}

struct Failure(u8, String);

impl Failure {
    fn remote(code: ErrorCode, message: String) -> Self {
        if code == ErrorCode::InvalidRequest && message.contains("unknown variant `") {
            return Self(
                6,
                "unsupported_version: update and restart mcbtodo serve to use daily commands."
                    .into(),
            );
        }
        let (exit, label) = match code {
            ErrorCode::InvalidRequest => (2, "invalid_request"),
            ErrorCode::Conflict => (3, "ambiguous"),
            ErrorCode::NotFound => (3, "not_found"),
            ErrorCode::StaleRevision => (4, "stale_version"),
            ErrorCode::Rejected => (4, "rejected"),
            ErrorCode::PermissionDenied => (5, "permission_denied"),
            ErrorCode::UnsupportedVersion => (6, "unsupported_version"),
            ErrorCode::ServiceUnavailable => (6, "service_unavailable"),
            ErrorCode::OutcomeUnknown => return Self::unknown(&message),
            ErrorCode::Internal => (1, "request_failed"),
        };
        let message = message.lines().map(clean).collect::<Vec<_>>().join("\n  ");
        Self(exit, format!("{label}: {message}"))
    }

    fn unknown(message: &str) -> Self {
        Self(
            7,
            format!(
                "outcome_unknown: {}. Check `mcbtodo show <target>` or `mcbtodo inbox` before retrying.",
                clean(message.trim_end_matches('.'))
            ),
        )
    }

    fn transport(error: ProtocolError) -> Self {
        if let ProtocolError::OutcomeUnknown(message) = error {
            return Self::unknown(&message);
        }
        if let ProtocolError::Io(ref error) = error
            && error.kind() == io::ErrorKind::PermissionDenied
        {
            return Self(5, format!("permission_denied: {error}"));
        }
        Self(
            6,
            format!(
                "service_unavailable: {error}. Check that mcbtodo serve is running on Linux with Meros support."
            ),
        )
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self(1, error.to_string())
    }
}

#[cfg(unix)]
fn workspace_failure(err: anyhow::Error) -> Failure {
    if let Some(ProtocolError::OutcomeUnknown(_)) = err.downcast_ref::<ProtocolError>() {
        return Failure::unknown(&err.to_string());
    }
    let msg = clean(&format!("{err:#}"));
    if msg.contains("stale plan proof") || msg.contains("stale expected_revision") {
        return Failure::remote(ErrorCode::StaleRevision, msg);
    }
    Failure(1, msg)
}

pub(super) fn run(
    name: &str,
    action: Action,
    root: Option<PathBuf>,
    timezone: Option<Tz>,
    scope: Option<mcbtodo_domain::Id>,
    prepare: bool,
) -> ExitCode {
    let mut out = BufWriter::new(io::stdout().lock());
    match execute(action, &mut out, root, timezone, scope, prepare)
        .and_then(|()| out.flush().map_err(Into::into))
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(Failure(code, message)) => {
            eprintln!("{name}: {message}");
            ExitCode::from(code)
        }
    }
}

fn execute(
    action: Action,
    out: &mut impl Write,
    root: Option<PathBuf>,
    timezone: Option<Tz>,
    scope: Option<mcbtodo_domain::Id>,
    prepare: bool,
) -> Result<(), Failure> {
    let paths = WorkspacePaths::discover().map_err(|err| Failure(1, err.to_string()))?;
    #[cfg(unix)]
    {
        let path =
            mcbtodo_vault::location::resolve(&paths, root.as_deref()).map_err(workspace_failure)?;
        if mcbtodo_vault::is_workspace(&path).map_err(|err| Failure(1, err.to_string()))? {
            if !prepare && let Action::Plan { command, format } = action {
                let zone = crate::workspace_cli::timezone(&paths, timezone)
                    .map_err(|e| Failure(1, e.to_string()))?;
                let mut client =
                    crate::workspace_cli::Client::new(&paths, path, false).in_scope(scope);
                let invocation = plan::invocation(root.as_deref(), timezone, scope);
                return plan::run(command, format, out, &invocation, |request| {
                    use mcbtodo_domain::workspace::service::{Command, Reply};
                    let Reply::Plan(answer) = client
                        .call(Command::Plan {
                            timezone: zone.name().to_owned(),
                            request,
                        })
                        .map_err(workspace_failure)?
                    else {
                        return Err(Failure(1, "unexpected plan response".into()));
                    };
                    Ok(answer)
                });
            }
            return workspace::execute(&paths, path, timezone, scope, action, prepare, out)
                .map_err(workspace_failure);
        }
    }
    if std::env::var_os("MCB_SESSION").is_some() {
        return Err(Failure(2, "MCB_SESSION requires a SQLite workspace".into()));
    }
    if prepare {
        return Err(Failure(2, "--prepare requires a SQLite workspace".into()));
    }
    if root.is_some() || timezone.is_some() || scope.is_some() {
        return Err(Failure(
            2,
            "Daily overrides require a SQLite workspace. Use the default Markdown daemon without overrides.".into(),
        ));
    }
    let socket = paths.socket_path();
    let (query, options) = match action {
        Action::Edit(command) => return edit::execute(&paths, command, out),
        Action::Workbench { date, format } => return plan::workbench(&paths, date, format, out),
        Action::Plan { command, format } => return plan::execute(&paths, command, format, out),
        Action::Review { date, output } => (DailyQuery::Review { date }, output),
        Action::Today { date, output } => (DailyQuery::Today { date }, output),
        Action::Next(output) if output.format.ids => (DailyQuery::NextIds, output),
        Action::Next(output) => (DailyQuery::Next, output),
        Action::Done(args) => return done::execute(&socket, args, out),
        Action::Show { summary, source } => {
            let kind = if summary || (source.output.format.ids && source.output.offset.is_none()) {
                DailyBatchKind::Summary
            } else {
                DailyBatchKind::Show
            };
            return targets(&socket, kind, source, out);
        }
        Action::Why(source) => return targets(&socket, DailyBatchKind::Why, source, out),
    };
    single(&socket, query, &options, out)
}

fn targets(
    socket: &Path,
    kind: DailyBatchKind,
    source: Target,
    out: &mut impl Write,
) -> Result<(), Failure> {
    match source.target {
        Some(target) if kind == DailyBatchKind::Why && source.output.format.ids => {
            single(socket, DailyQuery::WhyIds { target }, &source.output, out)
        }
        Some(target) => single(socket, kind.single(target), &source.output, out),
        None => batch::execute(socket, kind, &source.output, out),
    }
}

fn single(
    socket: &Path,
    query: DailyQuery,
    options: &Output,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let page = fetch(
        socket,
        &query,
        page_size(&query, options),
        options.offset.unwrap_or(0),
        options.version,
    )?;
    emit(socket, page, options, out)
}

fn page_size(query: &DailyQuery, options: &Output) -> u16 {
    if matches!(query, DailyQuery::NextIds | DailyQuery::WhyIds { .. })
        && options.offset.is_none()
        && options.limit.is_none()
    {
        query.max_limit()
    } else {
        options.limit.unwrap_or(50)
    }
}

fn emit(
    socket: &Path,
    mut page: DailyPage,
    options: &Output,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let mut offset = options.offset.unwrap_or(0);
    if options.format.json {
        let envelope = JsonPage {
            schema: "mcb.daily/v1",
            offset,
            page: &page,
        };
        serde_json::to_writer(&mut *out, &envelope).map_err(io::Error::other)?;
        writeln!(out)?;
        return Ok(());
    }
    if !options.format.ids {
        return render(out, &page).map_err(Into::into);
    }

    // Buffer until all requested pages agree on a version. Piping a
    // partial answer to another command after a stale cursor is unsafe.
    let all_ids = options.offset.is_none() && options.limit.is_none();
    let total = page.total;
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    loop {
        let query = match &page.data {
            DailyResult::Review { date, items } => {
                ids.extend(items.iter().map(|r| r.item.id));
                DailyQuery::Review { date: Some(*date) }
            }
            DailyResult::Today { date, items } => {
                ids.extend(
                    items
                        .iter()
                        .map(|item| item.id)
                        .filter(|id| seen.insert(*id)),
                );
                DailyQuery::Today { date: Some(*date) }
            }
            DailyResult::NextIds { ids: rows } | DailyResult::WhyIds { ids: rows, .. } => {
                if !rows.is_sorted_by(|a, b| a < b)
                    || ids.last().zip(rows.first()).is_some_and(|(a, b)| a >= b)
                {
                    return Err(Failure(6, "inconsistent UUID order".into()));
                }
                ids.extend(rows);
                if let DailyResult::WhyIds { target, .. } = &page.data {
                    DailyQuery::WhyIds {
                        target: target.to_string(),
                    }
                } else {
                    DailyQuery::NextIds
                }
            }
            DailyResult::Show { item, .. } | DailyResult::Summary { item } => {
                return writeln!(out, "{}", item.id).map_err(Into::into);
            }
            DailyResult::Why { item, blockers } => {
                ids.extend(blockers.iter().map(|blocker| blocker.id));
                DailyQuery::WhyIds {
                    target: item.id.to_string(),
                }
            }
            DailyResult::Batch { .. } | DailyResult::Next { .. } => {
                unreachable!("expected an ID page")
            }
        };
        let Some(next) = page.next_offset.filter(|_| all_ids) else {
            break;
        };
        offset = next;
        page = fetch(
            socket,
            &query,
            page_size(&query, options),
            offset,
            Some(page.version),
        )?;
        if page.total != total {
            return Err(Failure(6, "inconsistent UUID page size".into()));
        }
    }
    for id in ids {
        writeln!(out, "{id}")?;
    }
    Ok(())
}

fn fetch(
    socket: &Path,
    query: &DailyQuery,
    limit: u16,
    offset: u32,
    version: Option<Id>,
) -> Result<DailyPage, Failure> {
    let request = Request::Daily {
        query: query.clone(),
        limit,
        offset,
        version,
    };
    let page = match mcbtodo_protocol::request(socket, request).map_err(Failure::transport)? {
        Response::Daily(page) => *page,
        Response::Error { code, message } => return Err(Failure::remote(code, message)),
        _ => return Err(Failure(6, "unexpected response from mcbtodo serve".into())),
    };
    if version.is_some_and(|base| base != page.version)
        || !matches_query(query, &page, offset, limit)
    {
        return Err(Failure(
            6,
            "inconsistent query page from mcbtodo serve".into(),
        ));
    }
    Ok(page)
}

pub(super) fn matches_query(query: &DailyQuery, page: &DailyPage, offset: u32, limit: u16) -> bool {
    let valid = match (query, &page.data) {
        (DailyQuery::Today { date }, DailyResult::Today { date: actual, .. })
        | (DailyQuery::Review { date }, DailyResult::Review { date: actual, .. }) => {
            date.is_none_or(|expected| expected == *actual)
        }
        (DailyQuery::Next, DailyResult::Next { .. })
        | (DailyQuery::NextIds, DailyResult::NextIds { .. })
        | (DailyQuery::Show { .. }, DailyResult::Show { .. })
        | (DailyQuery::Why { .. }, DailyResult::Why { .. }) => true,
        (DailyQuery::Summary { .. }, DailyResult::Summary { .. }) => page.total == 1,
        (DailyQuery::WhyIds { target }, DailyResult::WhyIds { target: actual, .. }) => {
            target.parse::<Id>().ok().is_none_or(|id| id == *actual)
        }
        (
            DailyQuery::Batch {
                kind,
                targets,
                offset: inner,
                limit: size,
            },
            DailyResult::Batch { pages },
        ) => {
            targets.len() == page.total as usize
                && pages
                    .iter()
                    .zip(targets.iter().skip(offset as usize))
                    .all(|(entry, target)| {
                        let item = match (kind, &entry.data) {
                            (DailyBatchKind::Show, DailyResult::Show { item, .. })
                            | (DailyBatchKind::Why, DailyResult::Why { item, .. }) => item,
                            (DailyBatchKind::Summary, DailyResult::Summary { item })
                                if entry.total == 1 =>
                            {
                                item
                            }
                            _ => return false,
                        };
                        entry.version == page.version
                            && entry.timezone == page.timezone
                            && valid_cursor(entry, *inner, *size)
                            && target
                                .parse::<Id>()
                                .map_or_else(|_| *target == item.title, |id| id == item.id)
                    })
        }
        _ => false,
    };
    valid && valid_cursor(page, offset, limit)
}

fn valid_cursor(page: &DailyPage, offset: u32, limit: u16) -> bool {
    let rows = page.data.rows();
    page.next_offset
        .is_none_or(|next| next > offset && next < page.total)
        && rows <= usize::from(limit)
        && offset.checked_add(rows as u32) == Some(page.next_offset.unwrap_or(page.total))
}

fn clean(text: &str) -> String {
    text.replace(char::is_control, " ")
}

fn status(item: &WorkSummary) -> &'static str {
    match item.status {
        WorkUnitStatus::Completed => "completed",
        WorkUnitStatus::Cancelled => "cancelled",
        WorkUnitStatus::WaitingReview => "waiting for review",
        WorkUnitStatus::InProgress if item.blocked => "in progress, blocked",
        WorkUnitStatus::InProgress => "in progress",
        WorkUnitStatus::Todo if item.blocked => "blocked",
        WorkUnitStatus::Todo => "ready",
    }
}

fn headline(out: &mut impl Write, item: &WorkSummary, zone: Tz) -> io::Result<()> {
    write!(out, "  {}  [{}]", clean(&item.title), status(item))?;
    if let Some(deadline) = item.deadline {
        match deadline {
            Deadline::Date { value } => write!(out, "  due {value}")?,
            Deadline::DateTime(moment) => write!(
                out,
                "  due {}",
                moment.instant().with_timezone(&zone).format("%F %R %:z")
            )?,
        }
    }
    Ok(())
}

fn review_reasons(row: &mcbtodo_domain::ReviewItem) -> String {
    [
        ("overdue", row.overdue),
        ("yesterday", row.yesterday),
        ("unscheduled", row.unscheduled),
    ]
    .into_iter()
    .filter_map(|(label, yes)| yes.then_some(label))
    .collect::<Vec<_>>()
    .join(" · ")
}

fn summary(out: &mut impl Write, item: &WorkSummary, zone: Tz) -> io::Result<()> {
    headline(out, item, zone)?;
    writeln!(
        out,
        "\n    {} / {}\n    {}",
        clean(&item.project),
        clean(&item.task),
        item.id
    )
}

fn render(out: &mut impl Write, page: &DailyPage) -> io::Result<()> {
    let zone: Tz = page.timezone.parse().map_err(io::Error::other)?;
    match &page.data {
        DailyResult::Summary { item } => summary(out, item, zone)?,
        DailyResult::Batch { .. } | DailyResult::NextIds { .. } | DailyResult::WhyIds { .. } => {
            unreachable!("expected a text page")
        }
        DailyResult::Today { date, items } => {
            writeln!(out, "{date}  {zone}")?;
            if page.total == 0 {
                writeln!(out, "No calendar entries. Try mcbtodo next.")?;
            }
            for item in items {
                writeln!(
                    out,
                    "  {}\n    {}",
                    clean(&calendar_format::item_label(item, zone)),
                    item.id
                )?;
            }
        }
        DailyResult::Review { date, items } => {
            writeln!(out, "Review  {date}  {zone}  ·  {} open", page.total)?;
            if page.total == 0 {
                writeln!(
                    out,
                    "Nothing to carry forward. Try mcbtodo today --date {date}."
                )?;
            }
            for row in items {
                writeln!(out, "  {}", review_reasons(row))?;
                summary(out, &row.item, zone)?;
                if let Some(block) = row.previous {
                    writeln!(
                        out,
                        "    {} → {}",
                        block.start().with_timezone(&zone).format("%F %R %:z"),
                        block.end().with_timezone(&zone).format("%F %R %:z")
                    )?;
                }
            }
        }
        DailyResult::Next { items } => {
            if page.total == 0 {
                writeln!(
                    out,
                    "No work is ready. Try mcbtodo add \"First step\" or mcbtodo inbox."
                )?;
            }
            for item in items {
                summary(out, item, zone)?;
            }
        }
        DailyResult::Show {
            item,
            blocks,
            prerequisites,
            dependents,
            ..
        } => {
            summary(out, item, zone)?;
            for block in blocks {
                let start = block.when.start().with_timezone(&zone);
                let end = block.when.end().with_timezone(&zone);
                let busy = if block.availability == Availability::Busy {
                    "busy"
                } else {
                    "free"
                };
                writeln!(
                    out,
                    "  {} → {}  {busy}",
                    start.format("%F %T%.f%:z"),
                    end.format("%F %T%.f%:z")
                )?;
            }
            for (label, links) in [("Prerequisites", prerequisites), ("Dependents", dependents)] {
                if !links.is_empty() {
                    writeln!(out, "{label}")?;
                    for link in links {
                        summary(out, link, zone)?;
                    }
                }
            }
        }
        DailyResult::Why { item, blockers } => {
            summary(out, item, zone)?;
            if page.total == 0 {
                writeln!(out, "No unmet direct prerequisites.")?;
            } else {
                writeln!(out, "Unmet direct prerequisites")?;
                for link in blockers {
                    summary(out, link, zone)?;
                }
            }
        }
    }
    if let Some(offset) = page.next_offset {
        write!(out, "More of {}. Repeat with", page.total)?;
        if let DailyResult::Today { date, .. } | DailyResult::Review { date, .. } = page.data {
            write!(out, " --date {date}")?;
        }
        writeln!(out, " --offset {offset} --version {}", page.version)?;
    }
    Ok(())
}
