#[cfg_attr(not(unix), path = "backup_unsupported.rs")]
mod backup;
mod daily;
mod doctor;
mod focus_report;
mod ical_import;
mod logical_sync_cli;
mod mcp;
mod migration_cli;
mod planning;
mod projection_cli;
mod proposal_cli;
mod saved_views_cli;
mod scheduling_cli;
mod vault_cli;
mod workflow;
mod workflow_runtime_cli;

use std::{
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use chrono_tz::Tz;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use icalendar::{Calendar as IcalCalendar, Component, Event as IcalEvent, EventLike, Todo};
use mcbtodo_application::{
    CalendarItem, VaultCommands, VaultQueries,
    work_query::{self, QueryContext, QueryResult},
};
use mcbtodo_client::{
    agent_discovery, calendar_format, daemon_client, parse_day, proposal, timer_label,
};
use mcbtodo_domain::{Id, Occurrence, time::Deadline};
use mcbtodo_platform::{AppConfig, WorkspacePaths};
use mcbtodo_protocol::{Request, Response};
use mcbtodo_tui as tui;
use mcbtodo_vault::Vault;

#[derive(Parser)]
#[command(version, about = "Markdown-first calendar and task workspace")]
struct Options<C: Subcommand> {
    /// Use a Markdown vault other than ~/.mcbtodo/vault.
    #[arg(long, global = true, value_name = "PATH")]
    vault: Option<PathBuf>,
    /// Override the configured IANA display timezone for this invocation.
    #[arg(long, global = true, value_name = "ZONE")]
    timezone: Option<Tz>,
    /// Do not prompt (daily commands only).
    #[arg(long, global = true)]
    no_input: bool,
    #[command(subcommand)]
    command: Option<C>,
}

type Cli = Options<Command>;

// Clap derives a separate frame for each command tree. Building the two
// largest branches inside the root builder exceeds a 1 MiB stack in debug
// builds. Attach them when clap descends into the selected command.
struct Deferred<C>(C);

impl<C: FromArgMatches> FromArgMatches for Deferred<C> {
    fn from_arg_matches(m: &clap::ArgMatches) -> Result<Self, clap::Error> {
        C::from_arg_matches(m).map(Self)
    }
    fn from_arg_matches_mut(m: &mut clap::ArgMatches) -> Result<Self, clap::Error> {
        C::from_arg_matches_mut(m).map(Self)
    }
    fn update_from_arg_matches(&mut self, m: &clap::ArgMatches) -> Result<(), clap::Error> {
        self.0.update_from_arg_matches(m)
    }
}

impl<C: Subcommand> Subcommand for Deferred<C> {
    fn augment_subcommands(cmd: clap::Command) -> clap::Command {
        cmd.defer(C::augment_subcommands)
    }
    fn augment_subcommands_for_update(cmd: clap::Command) -> clap::Command {
        cmd.defer(C::augment_subcommands_for_update)
    }
    fn has_subcommand(name: &str) -> bool {
        C::has_subcommand(name)
    }
}

#[derive(Subcommand)]
enum Command {
    #[command(flatten)]
    Daily(daily::Action),
    /// Initialize the application directories and config file without overwriting them.
    Init,
    /// Verify front matter, references, time ranges and the work-unit DAG.
    Validate,
    /// Set work hours, inspect availability, and schedule independent TimeBlocks.
    #[command(name = "availability")]
    Schedule {
        #[command(subcommand)]
        command: scheduling_cli::Command,
    },
    /// Diagnose workspace paths, the Vault, and the daemon socket without changing state.
    #[command(
        after_help = "The Linux daemon check looks for a listening socket without connecting. \
        A stopped daemon and missing optional prerequisites do not affect the exit status."
    )]
    Doctor {
        /// Print a JSON report. Workspace errors still cause a nonzero exit.
        #[arg(long)]
        json: bool,
    },
    /// Make atomic changes to the Markdown vault.
    Vault {
        #[command(subcommand)]
        command: Deferred<vault_cli::Command>,
    },
    /// List projects, tasks and work units.
    Outline {
        /// Query the Linux daemon's default Vault.
        #[arg(long)]
        daemon: bool,
    },
    /// Filter, sort and group native and legacy WorkItems from one Vault snapshot.
    #[command(group(clap::ArgGroup::new("query_input").required(true).args(["preset", "query_json", "view", "search"])))]
    Query {
        /// Built-in query (today, overdue, next, waiting, completed).
        #[arg(long)]
        preset: Option<String>,
        /// Version 1 query AST as a UTF-8 JSON argument.
        #[arg(long)]
        query_json: Option<String>,
        /// Open a saved or built-in view by ID.
        #[arg(long, value_name = "ID")]
        view: Option<String>,
        /// Literal substring search across WorkItem titles and tags.
        #[arg(long, value_name = "TEXT")]
        search: Option<String>,
        /// Freeze the clock at an RFC 3339 instant with explicit offset.
        #[arg(long)]
        as_of: Option<DateTime<FixedOffset>>,
        /// Query the Linux daemon's default Vault.
        #[arg(long)]
        daemon: bool,
        #[arg(long)]
        json: bool,
    },
    /// List and manage persistent WorkItem queries.
    SavedView {
        #[command(subcommand)]
        command: saved_views_cli::Command,
    },
    /// Show the selected day's calendar projection.
    Calendar {
        /// Query the Linux daemon's default Vault for this day.
        #[arg(long)]
        daemon: bool,
        #[arg(long, value_parser = parse_day)]
        date: Option<NaiveDate>,
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        export: Option<CalendarExport>,
    },
    /// Export the work-unit DAG as Mermaid.
    Graph,
    /// Open the keyboard-driven workspace.
    Tui {
        /// Open the morning review of unfinished work in the daemon workspace.
        #[arg(long)]
        review: bool,
        /// Open pending and ready work, the timeline and shared plans.
        #[arg(long, conflicts_with = "review")]
        workbench: bool,
        #[arg(long, value_parser = parse_day)]
        date: Option<NaiveDate>,
    },
    /// Control the persistent focus timer through the local daemon.
    Timer {
        #[command(subcommand)]
        command: TimerCommand,
        #[arg(long, global = true)]
        json: bool,
    },
    /// Validate, publish, schedule and inspect workflows.
    Workflow {
        #[command(subcommand)]
        command: Deferred<workflow::Command>,
    },
    /// List persisted notifications as JSON, newest first.
    Notifications {
        /// Show reminder deliveries instead of workflow outcomes.
        #[arg(long)]
        reminders: bool,
        /// Continue from the next_before cursor returned by the previous page.
        #[arg(long, value_name = "UUID")]
        before: Option<uuid::Uuid>,
    },
    /// Expose the configured Vault over Model Context Protocol.
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
    /// Review proposed Vault changes.
    Proposal {
        #[command(subcommand)]
        command: proposal_cli::Command,
    },
    /// Initialize Vault identity and export read-only projection snapshots.
    Projection {
        #[command(subcommand)]
        command: projection_cli::Command,
    },
    /// Back up the configured workspace while mcbtodo-daemon is stopped.
    Backup { destination: PathBuf },
    /// Exchange explicitly selected native WorkItems via offline packages.
    Sync {
        #[command(subcommand)]
        command: logical_sync_cli::Command,
    },
    /// Restore a backup into a new home directory.
    Restore {
        source: PathBuf,
        destination_home: PathBuf,
    },
}

#[derive(Subcommand)]
enum CalendarExport {
    /// Export calendar projections in an inclusive date window as RFC 5545 iCalendar.
    ExportIcal {
        #[arg(long, value_parser = parse_day)]
        from: NaiveDate,
        #[arg(long, value_parser = parse_day)]
        through: NaiveDate,
        #[arg(long, value_name = "PATH")]
        output: Option<PathBuf>,
    },
    /// Import supported VEVENT components as independent Markdown calendar events.
    ImportIcal {
        /// Input iCalendar file.
        input: PathBuf,
    },
}

#[derive(Subcommand)]
enum McpCommand {
    /// Serve Vault queries and proposal tools over stdio.
    Serve {
        /// Allow a trusted local caller to write daily work directly through the daemon, bypassing proposal review.
        #[arg(long)]
        allow_daily_writes: bool,
    },
}

#[derive(Subcommand)]
enum TimerCommand {
    Status,
    Start {
        /// Associate the session with a WorkUnit in the selected vault.
        #[arg(long)]
        unit: Option<Id>,
    },
    Pause,
    Stop,
    /// Show focus time and estimates by day, week or date range.
    Report(focus_report::ReportArgs),
}

/// Both installed names use the same parser, help and dispatch path.
pub fn main() -> ExitCode {
    let mut args = std::env::args_os();
    let name = if args
        .next()
        .as_deref()
        .and_then(|path| Path::new(path).file_stem())
        == Some("mcb".as_ref())
    {
        "mcb"
    } else {
        "mcbtodo"
    };
    let args: Vec<_> = args.collect();
    let all = args.len() == 2 && args[0] == "help" && args[1] == "all";
    let no_action = args.is_empty() && !(io::stdin().is_terminal() && io::stdout().is_terminal());
    let brief = no_action
        || matches!(args.as_slice(), [arg] if arg == "--help" || arg == "-h" || arg == "help");
    let verb = args
        .iter()
        .find(|arg| *arg != "--no-input" && *arg != "help");
    // Build just the daily verbs on frequent paths. The complete
    // parser flattens the same Action enum, including all output options.
    let mut parser = if brief || verb.and_then(|arg| arg.to_str()).is_some_and(daily::Action::has_subcommand) {
        Options::<daily::Action>::command()
            .mut_arg("vault", |arg| arg.hide(true))
            .mut_arg("timezone", |arg| arg.hide(true))
            .after_help(format!("Daily commands use the default workspace and require mcbtodo-daemon.\n\nAll commands: {name} help all    Command help: {name} help <command>"))
    } else {
        Cli::command()
    }.name(name).bin_name(name);
    if all || brief {
        return match parser.print_help() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let matches = parser.get_matches_from(std::iter::once(name.into()).chain(args));
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    if let Some(Command::Daily(action)) = cli.command {
        if cli.vault.is_some() || cli.timezone.is_some() {
            eprintln!(
                "{name}: daily commands use the daemon's default Vault and timezone. Remove --vault and --timezone."
            );
            return ExitCode::from(2);
        }
        return daily::run(name, action);
    }
    if cli.no_input {
        eprintln!("{name}: --no-input is supported only for daily commands");
        return ExitCode::from(2);
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{name}: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let command = cli.command.unwrap_or(Command::Tui {
        date: None,
        review: false,
        workbench: false,
    });
    if let Command::Restore {
        source,
        destination_home,
    } = command
    {
        backup::restore(&source, &destination_home)?;
        println!("Restored workspace to {}", destination_home.display());
        return Ok(());
    }
    let location = VaultLocation {
        root_override: cli.vault,
        timezone_override: cli.timezone,
    };
    if let Command::Doctor { json } = command {
        return doctor::run(WorkspacePaths::discover(), location, json);
    }
    let paths = WorkspacePaths::discover()?;
    match command {
        Command::Tui {
            date,
            review,
            workbench,
        } => {
            let has_timezone_override = location.timezone_override.is_some();
            let Some((root, timezone, config)) = location.resolve_tui(&paths)? else {
                return Ok(());
            };
            tui::run(
                &root,
                timezone,
                date,
                &paths,
                config,
                has_timezone_override,
                if workbench {
                    tui::TuiStart::Workbench
                } else if review {
                    tui::TuiStart::Review
                } else {
                    tui::TuiStart::Default
                },
            )?;
        }
        Command::Workflow {
            command: Deferred(command),
        } => workflow::run(command, &paths)?,
        Command::Init => {
            paths.initialize()?;
            println!(
                "Config: {}\nVault: {}",
                paths.config_path().display(),
                paths.vault_root().display()
            );
        }
        Command::Timer { command, json } => {
            if let TimerCommand::Report(args) = command {
                let (root, timezone) = location.resolve(&paths)?;
                require_default_focus_vault(&paths, &root)?;
                return focus_report::run(&paths, &root, timezone, args, json);
            }
            let command = match command {
                TimerCommand::Status => daemon_client::TimerOperation::Status,
                TimerCommand::Start { unit } => {
                    if let Some(id) = unit {
                        let (root, zone) = location.resolve(&paths)?;
                        require_default_focus_vault(&paths, &root)?;
                        let queries = VaultQueries::new(&root, zone);
                        ensure!(
                            queries.contains_work_unit(id)?,
                            "no work unit with ID {id} in the vault"
                        );
                    }
                    daemon_client::TimerOperation::Start { work_unit_id: unit }
                }
                TimerCommand::Pause => daemon_client::TimerOperation::Pause,
                TimerCommand::Stop => daemon_client::TimerOperation::Stop,
                TimerCommand::Report(_) => unreachable!("handled above"),
            };
            let status = daemon_client::timer(&paths, command)?;
            if json {
                serde_json::to_writer_pretty(io::stdout().lock(), &status)?;
                println!();
            } else {
                println!("{}", timer_label(&status));
            }
        }
        Command::Mcp {
            command: McpCommand::Serve { allow_daily_writes },
        } => {
            let (root, timezone) = location.resolve(&paths)?;
            mcp::serve(&root, timezone, &paths, allow_daily_writes)?;
        }
        Command::Notifications { before, reminders } => {
            let request = if reminders {
                Request::ListReminderNotifications { before }
            } else {
                Request::ListNotifications { before }
            };
            match daemon_client::exchange(&paths, request)? {
                Response::Notifications(page) if !reminders => {
                    serde_json::to_writer_pretty(io::stdout().lock(), &page)?;
                }
                Response::ReminderNotifications(page) if reminders => {
                    serde_json::to_writer_pretty(io::stdout().lock(), &page)?;
                }
                _ => bail!("unexpected response to notifications request"),
            }
            println!();
        }
        Command::Proposal { command } => {
            let (root, timezone) = location.resolve(&paths)?;
            proposal_cli::run(command, &root, timezone, &paths)?;
        }
        Command::Projection { command } => {
            let (root, timezone) = location.resolve(&paths)?;
            projection_cli::run(command, &root, timezone)?;
        }
        Command::Backup { destination } => {
            ensure!(
                location.root_override.is_none(),
                "backup operates on the default Vault"
            );
            backup::backup(&paths, &destination)?;
            println!("Backed up workspace to {}", destination.display());
        }
        Command::Sync { command } => {
            let (root, timezone) = location.resolve(&paths)?;
            logical_sync_cli::run(command, &root, timezone)?;
        }
        Command::Vault {
            command: Deferred(command),
        } => {
            let (root, timezone) = location.resolve(&paths)?;
            if vault_cli::requires_snapshot(&command) {
                let vault = Vault::load(&root, timezone)?;
                vault_cli::run(command, &root, &vault, &paths)?;
            } else {
                vault_cli::run_without_snapshot(command, &root, timezone, &paths)?;
            }
        }
        Command::SavedView { command } => saved_views_cli::run(&paths, command)?,
        Command::Query {
            preset,
            query_json,
            view,
            search,
            as_of,
            daemon,
            json,
        } => {
            let search_json = search
                .as_deref()
                .map(|text| work_query::ValidatedQuery::search(text)?.to_json())
                .transpose()?;
            let catalog;
            let (preset, query_json, saved) = match view.as_deref() {
                Some(id) if work_query::Preset::NAMES.contains(&id) => (Some(id), None, None),
                Some(id) => {
                    mcbtodo_client::saved_views::check_id(id)?;
                    catalog = mcbtodo_client::saved_views::Catalog::read(&paths)?;
                    let definition = catalog.get(id)?;
                    (None, Some(definition.query_json()), Some(definition))
                }
                None => (
                    preset.as_deref(),
                    query_json.as_deref().or(search_json.as_deref()),
                    None,
                ),
            };
            let parsed;
            let query = if let Some(definition) = saved {
                definition.query().as_ref()
            } else {
                parsed = work_query::parse(preset, query_json)?;
                &parsed
            };
            let as_of = as_of.map_or_else(Utc::now, |value| value.to_utc());
            ensure!(
                !daemon || location.root_override.is_none(),
                "--daemon queries the default Vault and cannot be combined with --vault"
            );
            let (root, timezone) = location.resolve(&paths)?;
            let context = QueryContext::new(timezone, as_of)?;
            let result = if daemon {
                daemon_client::query_work_items(&paths, timezone, as_of, preset, query_json)?
            } else {
                VaultQueries::new(root, timezone)
                    .query_work_items(query, context)?
                    .into_result()?
            };
            print_work_query(result, json)?;
        }
        Command::Outline { daemon } => {
            ensure!(
                !daemon || location.root_override.is_none(),
                "--daemon queries the default Vault and cannot be combined with --vault"
            );
            let (root, timezone) = location.resolve(&paths)?;
            let rows = if daemon {
                daemon_client::outline(&paths, timezone)?
            } else {
                VaultQueries::new(root, timezone).outline()?
            };
            for row in rows {
                let blocked = if row.blocked { " [blocked]" } else { "" };
                println!(
                    "{}{title}{blocked}",
                    "  ".repeat(row.depth),
                    title = row.title
                );
            }
        }
        Command::Graph => {
            let (root, timezone) = location.resolve(&paths)?;
            print!(
                "{}",
                VaultQueries::new(root, timezone).work_unit_graph_mermaid()?
            );
        }
        Command::Validate => {
            let (root, timezone) = location.resolve(&paths)?;
            VaultQueries::new(root, timezone).validate()?;
            println!("Vault is valid ({timezone})");
        }
        Command::Schedule { command } => {
            let (root, timezone) = location.resolve(&paths)?;
            scheduling_cli::run(command, &root, timezone)?;
        }
        Command::Calendar {
            daemon,
            export:
                Some(CalendarExport::ExportIcal {
                    from,
                    through,
                    output,
                }),
            ..
        } => {
            ensure!(
                !daemon,
                "--daemon is only supported for calendar day queries"
            );
            let (root, timezone) = location.resolve(&paths)?;
            let window = mcbtodo_domain::time::DateSpan::new(from, through)?;
            let entries = VaultQueries::new(root, timezone).calendar(window)?;
            export_ical(entries, timezone, output.as_deref())?;
        }
        Command::Calendar {
            daemon,
            date,
            json,
            export: None,
        } => {
            ensure!(
                !daemon || location.root_override.is_none(),
                "--daemon queries the default Vault and cannot be combined with --vault"
            );
            let (root, timezone) = location.resolve(&paths)?;
            let date = date.unwrap_or_else(|| Utc::now().with_timezone(&timezone).date_naive());
            let entries = if daemon {
                daemon_client::calendar(
                    &paths,
                    mcbtodo_domain::time::DateSpan::new(date, date)?,
                    timezone,
                )?
            } else {
                VaultQueries::new(root, timezone).calendar_day(date)?
            };
            if json {
                serde_json::to_writer_pretty(io::stdout().lock(), &entries)?;
                println!();
            } else {
                println!("{date} · {timezone}");
                for entry in &entries {
                    println!("{}", calendar_format::item_label(entry, timezone));
                }
            }
        }
        Command::Calendar {
            daemon,
            export: Some(CalendarExport::ImportIcal { input }),
            ..
        } => {
            ensure!(
                !daemon,
                "--daemon is only supported for calendar day queries"
            );
            let (root, timezone) = location.resolve(&paths)?;
            Vault::load(&root, timezone)?;
            let imported = ical_import::parse_file(&input)?;
            let count = imported.len();
            VaultCommands::new(&root, timezone)
                .create_events_atomic(imported)
                .map_err(anyhow::Error::new)?;
            println!("Imported {count} calendar events");
        }
        Command::Daily(_) | Command::Doctor { .. } | Command::Restore { .. } => {
            unreachable!("handled above")
        }
    }
    Ok(())
}

struct VaultLocation {
    root_override: Option<PathBuf>,
    timezone_override: Option<Tz>,
}

impl VaultLocation {
    fn resolve_tui(self, paths: &WorkspacePaths) -> Result<Option<(PathBuf, Tz, AppConfig)>> {
        let snapshot = if self.root_override.is_some() {
            paths.read_app_config_snapshot()?
        } else {
            paths.initialize_config_snapshot()?
        };
        let config = match snapshot.preferences() {
            Some(config) => config,
            None => match tui::repair_config(paths, snapshot)? {
                Some(config) => config,
                None => return Ok(None),
            },
        };
        let timezone = self.timezone_override.unwrap_or(config.timezone);
        Ok(Some((self.root(paths), timezone, config)))
    }

    fn resolve(self, paths: &WorkspacePaths) -> Result<(PathBuf, Tz)> {
        let timezone = match self.timezone_override {
            Some(timezone) => timezone,
            None if self.root_override.is_some() => {
                paths.load_optional_config()?.unwrap_or_default().timezone
            }
            None => paths.load_config()?.timezone,
        };
        Ok((self.root(paths), timezone))
    }

    fn root(self, paths: &WorkspacePaths) -> PathBuf {
        self.root_override.unwrap_or_else(|| paths.vault_root())
    }
}

pub(crate) fn require_default_focus_vault(paths: &WorkspacePaths, root: &Path) -> Result<()> {
    let default = paths.vault_root();
    if root != default {
        ensure!(
            default.try_exists()? && root.canonicalize()? == default.canonicalize()?,
            "focus sessions can only reference WorkUnits in the default Vault ({})",
            default.display(),
        );
    }
    Ok(())
}

fn print_work_query(result: QueryResult, json: bool) -> Result<()> {
    if json {
        serde_json::to_writer(io::stdout().lock(), &result)?;
        println!();
        return Ok(());
    }
    for group in result.groups {
        if let Some(key) = group.key {
            println!("[{}]", serde_json::to_string(&key)?);
        }
        for row in group.rows {
            let title = row.title.replace(char::is_control, " ");
            println!("{}  {}  {}", row.id, row.status.as_str(), title);
        }
    }
    if result.has_more {
        println!("More matching WorkItems · narrow the filter");
    }
    Ok(())
}

fn export_ical(entries: Vec<CalendarItem>, timezone: Tz, output: Option<&Path>) -> Result<()> {
    let mut calendar = IcalCalendar::new().name("mcbtodo").done();
    for entry in entries {
        let kind = entry.kind.label();
        match entry.occurrence {
            Occurrence::Span(mcbtodo_domain::time::Span::DateSpan(span)) => {
                let end = span
                    .through()
                    .succ_opt()
                    .context("date span cannot be represented as an exclusive iCalendar end")?;
                let uid = format!("urn:uuid:{}:{kind}:{}", entry.id, span.start());
                let mut event = IcalEvent::with_uid(&uid);
                event
                    .summary(&entry.title)
                    .starts(span.start())
                    .ends(end)
                    .add_property("X-MCBTODO-KIND", kind)
                    .add_property("X-MCBTODO-ID", entry.id.to_string());
                calendar.push(event.done());
            }
            Occurrence::Span(mcbtodo_domain::time::Span::DateTimeSpan(span)) => {
                let uid = format!("urn:uuid:{}:{kind}:{}", entry.id, span.start().to_utc());
                let mut event = IcalEvent::with_uid(&uid);
                event
                    .summary(&entry.title)
                    .starts(span.start().to_utc())
                    .ends(span.end().to_utc())
                    .add_property("X-MCBTODO-KIND", kind)
                    .add_property("X-MCBTODO-ID", entry.id.to_string());
                calendar.push(event.done());
            }
            Occurrence::Deadline(Deadline::Date { value }) => {
                let mut todo = Todo::with_uid(&format!("urn:uuid:{}:due:{value}", entry.id));
                todo.summary(&entry.title)
                    .due(value)
                    .add_property("X-MCBTODO-KIND", kind)
                    .add_property("X-MCBTODO-ID", entry.id.to_string());
                calendar.push(todo.done());
            }
            Occurrence::Deadline(deadline @ Deadline::DateTime(_)) => {
                let instant = deadline
                    .datetime(timezone)
                    .context("date-time deadline has no instant")?
                    .to_utc();
                let mut todo = Todo::with_uid(&format!("urn:uuid:{}:due:{instant}", entry.id));
                todo.summary(&entry.title)
                    .due(instant)
                    .add_property("X-MCBTODO-KIND", kind)
                    .add_property("X-MCBTODO-ID", entry.id.to_string());
                calendar.push(todo.done());
            }
        }
    }
    let serialized = calendar.to_string();
    if let Some(path) = output {
        std::fs::write(path, serialized)
            .with_context(|| format!("writing iCalendar export to {}", path.display()))?;
    } else {
        print!("{serialized}");
    }
    Ok(())
}

#[cfg(test)]
mod parser_tests {
    use super::{Cli, Parser};

    #[test]
    fn full_cli_and_nested_help_fit_the_windows_stack_budget() {
        std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(|| {
                for args in [
                    &["mcb", "--help"][..],
                    &["mcb", "vault", "work-item", "--help"],
                    &["mcb", "workflow", "schedule", "--help"],
                ] {
                    let Err(error) = Cli::try_parse_from(args) else {
                        panic!("expected help for {args:?}");
                    };
                    assert_eq!(error.kind(), clap::error::ErrorKind::DisplayHelp);
                }
            })
            .unwrap()
            .join()
            .unwrap();
    }
}
