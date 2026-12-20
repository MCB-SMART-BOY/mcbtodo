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
#[cfg(unix)]
mod shell;
mod vault_cli;
mod workflow;
mod workflow_runtime_cli;
#[cfg(unix)]
mod workspace_cli;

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
use mcbtodo_domain::{
    Id, Occurrence,
    time::{DateSpan, Deadline},
};
use mcbtodo_platform::{AppConfig, WorkspacePaths};
use mcbtodo_protocol::{Request, Response};
use mcbtodo_tui as tui;
use mcbtodo_vault::Vault;

#[derive(Parser)]
#[command(version, about = "Local calendar and task workspace")]
struct Options<C: Subcommand> {
    /// Select a Vault path. Defaults to the selected workspace or ~/.mcbtodo/vault.
    #[arg(long, global = true, value_name = "PATH")]
    vault: Option<PathBuf>,
    /// Override the configured IANA display timezone for this invocation.
    #[arg(long, global = true, value_name = "ZONE")]
    timezone: Option<Tz>,
    /// Bind this command or interactive session to a SQLite Scope UUID.
    #[arg(long = "scope", global = true, value_name = "UUID")]
    work_scope: Option<mcbtodo_domain::Id>,
    /// Do not prompt (daily commands only).
    #[arg(long, global = true)]
    no_input: bool,
    /// Print raw SQLite input for workspace apply. Use --preview to check conflicts.
    #[arg(long, global = true)]
    prepare: bool,
    #[command(subcommand)]
    command: Option<C>,
}

type Cli = Options<Command>;

// Clap derives a separate frame for each command tree. Building the large
// branches inside the root builder exceeds a 1 MiB stack in debug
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

#[cfg(target_os = "linux")]
#[derive(Subcommand)]
enum Service {
    /// Install a systemd user unit for this executable without starting it.
    Install,
}

#[derive(Subcommand)]
enum Command {
    /// Run the local workspace service. Use --vault PATH to serve a specific SQLite root.
    #[cfg(target_os = "linux")]
    Serve(mcbtodo_daemon::Serve),
    /// Manage the systemd user service.
    #[cfg(target_os = "linux")]
    Service {
        #[command(subcommand)]
        command: Service,
    },
    #[cfg(unix)]
    #[command(flatten)]
    Shell(Deferred<shell::Commands>),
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
        after_help = "Checks paths, workspace metadata and the service without connecting or starting programs. \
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
    /// Manage the SQLite root at the default path or --vault PATH. JSON output.
    #[cfg(unix)]
    #[command(
        after_help = "Use --prepare on a write to save the exact JSON request. Inspect it before workspace apply < request.json. This low-level submission does not prompt or review calendar overlaps. For daily edits use --preview and --confirm. The running daemon must own the selected root. Without a daemon, the command takes the exclusive owner lock."
    )]
    Workspace {
        #[command(subcommand)]
        command: Deferred<workspace_cli::Command>,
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
    /// Show scheduled work and deadlines in a local date window.
    #[command(
        after_help = "SQLite uses the running daemon or opens the root exclusively when offline. Markdown requires a daemon unless a path is selected."
    )]
    Calendar {
        /// Require the Linux daemon for a day query or iCalendar export.
        #[arg(long)]
        daemon: bool,
        #[arg(long, value_parser = parse_day)]
        date: Option<NaiveDate>,
        /// Include days through this date (SQLite, at most 366 days).
        #[arg(long, requires = "date", value_parser = parse_day)]
        through: Option<NaiveDate>,
        #[arg(long)]
        json: bool,
        #[command(subcommand)]
        export: Option<CalendarExport>,
    },
    /// Export the work-unit DAG as Mermaid.
    Graph,
    /// Open the keyboard-driven workspace.
    Tui {
        /// Open the independent conversation screen in the SQLite workspace.
        #[arg(long,conflicts_with_all=["review","workbench"])]
        chat: bool,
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
    /// Back up a stopped SQLite root (--vault or default) or the default Markdown home.
    #[command(
        after_help = "Use a new private destination outside the source. SQLite backups include committed history and resources, exclude device credentials, and print snapshot metadata as JSON. Backups are unencrypted. Use backup --verify PATH to check a backup without installing it."
    )]
    Backup {
        /// Trial-restore an existing backup without installing it.
        #[arg(long)]
        verify: bool,
        path: PathBuf,
    },
    /// Enable unattended work on the next daemon start after reviewing a restore.
    ResumeAutomation {
        /// Confirm review of schedules, pending jobs and local permissions.
        #[arg(long, required = true)]
        confirm: bool,
    },
    /// Exchange explicitly selected native WorkItems via offline packages.
    Sync {
        #[command(subcommand)]
        command: logical_sync_cli::Command,
    },
    /// Restore a backup into a new SQLite root or a new Markdown home.
    #[command(
        after_help = "For SQLite, DESTINATION is a new root directory. Retire the old writer before switching. Restore keeps the workspace identity, starts a new epoch, closes sessions and revokes grants. It prints the original snapshot and the restored head as JSON. For Markdown, DESTINATION is a new HOME directory."
    )]
    Restore {
        source: PathBuf,
        destination: PathBuf,
    },
    /// Convert a stopped, released SQLite workspace into a new root directory.
    #[command(
        after_help = "Stop the source daemon and external writers first. Keep the original SQLite database and matching WAL together. The source is preserved. Use a new directory outside it. Upgrade keeps object and event IDs, rebinds history to the new contract, starts a new epoch, closes sessions and revokes grants. Inspect the new root before switching writers."
    )]
    Upgrade { source: PathBuf, new_root: PathBuf },
}

#[derive(Subcommand)]
enum CalendarExport {
    /// Export an inclusive date window as RFC 5545 iCalendar (up to 366 days via daemon).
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
        /// Allow this connection to revise, apply and undo SQLite plans.
        #[arg(long, conflicts_with = "allow_daily_writes")]
        allow_plan_decisions: bool,
        /// Allow direct, non-administrative work requests in the selected SQLite scope.
        #[arg(long, conflicts_with = "allow_daily_writes")]
        allow_work_changes: bool,
        /// Expose directly linked Markdown notes in this SQLite Scope.
        #[arg(long, conflicts_with = "allow_daily_writes")]
        allow_scope_notes: bool,
        /// Allow direct daily writes to a Markdown Vault.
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
    let mut parser = if brief
        || verb.and_then(|arg| arg.to_str()).is_some_and(daily::Action::has_subcommand)
    {
        let daily = Options::<daily::Action>::command()
            .mut_arg("vault", |arg| arg.hide(true))
            .mut_arg("timezone", |arg| arg.hide(true));
        #[cfg(target_os = "linux")]
        let tip = format!("Create a SQLite root with {name} workspace init NAME. Daily commands use the default root unless you select another SQLite root. Markdown requires {name} serve.\n\nScope shell: {name} shell    Identity: {name} whoami    ");
        #[cfg(not(target_os = "linux"))]
        let tip = "";
        #[cfg(not(target_os = "linux"))]
        let daily = if brief {
            let scope = if cfg!(windows) {
                "SQLite workspaces and the daily service commands below are unavailable on Windows.".to_owned()
            } else {
                format!("For offline daily commands, first run {name} workspace init NAME in a fresh location.")
            };
            daily.before_help(format!(
                "Offline Markdown: {name} --vault PATH outline\nAlso available: calendar, graph, validate, doctor and tui.\n{scope} Markdown daily commands require the Linux daemon."
            ))
        } else {
            daily
        };
        daily.after_help(format!("{tip}All commands: {name} help all    Command help: {name} help <command>"))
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
        return daily::run(
            name,
            action,
            cli.vault,
            cli.timezone,
            cli.work_scope,
            cli.prepare,
        );
    }
    if cli.no_input {
        eprintln!("{name}: --no-input is supported only for daily commands");
        return ExitCode::from(2);
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{name}: {error:#}");
            if matches!(
                error.downcast_ref::<mcbtodo_protocol::ProtocolError>(),
                Some(mcbtodo_protocol::ProtocolError::OutcomeUnknown(_))
            ) {
                ExitCode::from(7)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    #[cfg(unix)]
    let implicit_output =
        cli.command.is_none() && !(io::stdin().is_terminal() && io::stdout().is_terminal());
    let command = cli.command.unwrap_or(Command::Tui {
        chat: false,
        date: None,
        review: false,
        workbench: false,
    });
    #[cfg(target_os = "linux")]
    if matches!(command, Command::Serve(_) | Command::Service { .. }) {
        ensure!(
            std::env::var_os("MCB_SESSION").is_none() && cli.work_scope.is_none(),
            "workspace owner required to run or install the service"
        );
    }
    #[cfg(target_os = "linux")]
    match command {
        Command::Serve(options) => {
            ensure!(
                cli.timezone.is_none() && !cli.prepare,
                "serve does not accept --timezone, --scope or --prepare"
            );
            return options.run(cli.vault.as_deref());
        }
        Command::Service {
            command: Service::Install,
        } => {
            ensure!(
                cli.vault.is_none() && cli.timezone.is_none() && !cli.prepare,
                "service install does not accept workspace options"
            );
            return mcbtodo_daemon::install_service();
        }
        _ => {}
    }
    #[cfg(unix)]
    if let Command::Shell(Deferred(action)) = command {
        ensure!(!cli.prepare, "--prepare requires a business change");
        let paths = WorkspacePaths::discover()?;
        let root = mcbtodo_vault::location::resolve(&paths, cli.vault.as_deref())?;
        return shell::run(&paths, root, cli.timezone, cli.work_scope, action);
    }
    #[cfg(unix)]
    if let Command::Workspace {
        command: Deferred(action),
    } = command
    {
        ensure!(cli.timezone.is_none(), "workspace does not use --timezone");
        ensure!(
            cli.work_scope.is_none(),
            "workspace administration is root-wide, omit --scope"
        );
        let paths = WorkspacePaths::discover()?;
        let root = mcbtodo_vault::location::resolve(&paths, cli.vault.as_deref())?;
        return workspace_cli::run(&paths, root, action, cli.prepare);
    }
    ensure!(!cli.prepare, "--prepare requires a SQLite business change");
    if matches!(command, Command::Init) {
        ensure!(
            cli.vault.is_none() && cli.timezone.is_none(),
            "init configures the default home. To create a workspace use --vault PATH workspace init NAME"
        );
    }
    #[cfg(unix)]
    if !matches!(
        command,
        Command::Init
            | Command::Doctor { .. }
            | Command::Backup { .. }
            | Command::Restore { .. }
            | Command::Upgrade { .. }
            | Command::ResumeAutomation { .. }
            | Command::SavedView { .. }
    ) {
        let paths = WorkspacePaths::discover()?;
        let root = mcbtodo_vault::location::resolve(&paths, cli.vault.as_deref())?;
        #[cfg(target_os = "linux")]
        if matches!(command, Command::Tui { chat: false, .. })
            && cli.vault.is_none()
            && cli.work_scope.is_none()
            && std::env::var_os("MCB_SESSION").is_none()
            && io::stdin().is_terminal()
            && io::stdout().is_terminal()
            && !paths.config_path().try_exists()?
            && !root.try_exists()?
        {
            use io::Write;
            eprint!("在 {} 创建工作区「我的工作」？[y/N] ", root.display());
            io::stderr().flush()?;
            let mut answer = String::new();
            io::stdin().read_line(&mut answer)?;
            if !matches!(
                answer.trim().to_ascii_lowercase().as_str(),
                "y" | "yes" | "是"
            ) {
                return Ok(());
            }
            workspace_cli::run(
                &paths,
                root.clone(),
                workspace_cli::Command::Init {
                    name: "我的工作".into(),
                },
                false,
            )?;
        }
        if mcbtodo_vault::is_workspace(&root)? {
            if implicit_output {
                return daily::workspace::execute(
                    &paths,
                    root,
                    cli.timezone,
                    cli.work_scope,
                    daily::Action::Workbench {
                        date: None,
                        format: Default::default(),
                    },
                    false,
                    &mut io::stdout().lock(),
                );
            }
            if let Command::Mcp {
                command:
                    McpCommand::Serve {
                        allow_daily_writes,
                        allow_plan_decisions,
                        allow_work_changes,
                        allow_scope_notes,
                    },
            } = command
            {
                ensure!(
                    !allow_daily_writes,
                    "--allow-daily-writes is unavailable for SQLite. Plan decisions require a separate explicit grant"
                );
                return mcp::serve_workspace(
                    &root,
                    workspace_cli::timezone(&paths, cli.timezone)?,
                    &paths,
                    allow_plan_decisions,
                    cli.work_scope,
                    allow_work_changes,
                    allow_scope_notes,
                );
            }
            if let Command::Tui { date, chat, .. } = command {
                let open = mcbtodo_client::desk::Desk::open_in;
                #[cfg(target_os = "linux")]
                let open = if io::stdin().is_terminal() && io::stdout().is_terminal() {
                    mcbtodo_client::desk::Desk::interactive
                } else {
                    open
                };
                let desk = open(
                    &paths,
                    root,
                    workspace_cli::timezone(&paths, cli.timezone)?,
                    date,
                    cli.work_scope,
                )?;
                return tui::run_workspace(desk, chat);
            }
            let Command::Calendar {
                daemon,
                date,
                through,
                json,
                export,
            } = command
            else {
                bail!(
                    "this command is unavailable for a SQLite workspace. Use workbench or workspace status"
                )
            };
            ensure!(
                export.is_none(),
                "iCalendar import and export are unavailable for a SQLite workspace"
            );
            let timezone = workspace_cli::timezone(&paths, cli.timezone)?;
            let start = date.unwrap_or_else(|| Utc::now().with_timezone(&timezone).date_naive());
            return daily::workspace::calendar(
                workspace_cli::Client::new(&paths, root, daemon).in_scope(cli.work_scope),
                timezone,
                start,
                through.unwrap_or(start),
                json,
            );
        }
        if cli.vault.is_some() {
            mcbtodo_vault::require_markdown(&root)?;
        }
    }
    if matches!(
        command,
        Command::Backup { .. }
            | Command::Restore { .. }
            | Command::Upgrade { .. }
            | Command::ResumeAutomation { .. }
    ) {
        ensure!(
            cli.work_scope.is_none() && std::env::var_os("MCB_SESSION").is_none(),
            "workspace owner required for backup, restore, upgrade and resume-automation"
        );
        ensure!(
            cli.timezone.is_none(),
            "backup, restore, upgrade and resume-automation do not accept --timezone"
        );
        ensure!(
            cli.vault.is_none() || matches!(command, Command::Backup { verify: false, .. }),
            "use --vault only to select a SQLite root when creating a backup"
        );
        match command {
            Command::Backup { verify: true, path } => {
                backup::restore_or_verify(&path, None)?;
            }
            Command::Backup {
                verify: false,
                path,
            } => {
                backup::create(&WorkspacePaths::discover()?, cli.vault.as_deref(), &path)?;
            }
            Command::Restore {
                source,
                destination,
            } => {
                backup::restore_or_verify(&source, Some(&destination))?;
            }
            Command::Upgrade { source, new_root } => {
                backup::upgrade(&source, &new_root)?;
            }
            Command::ResumeAutomation { confirm: true } => {
                backup::resume_automation(&WorkspacePaths::discover()?)?;
                println!(
                    "Automation enabled on next daemon start. Device permissions remain separate."
                );
            }
            _ => unreachable!(),
        }
        return Ok(());
    }
    ensure!(
        std::env::var_os("MCB_SESSION").is_none(),
        "MCB_SESSION requires a SQLite workspace command"
    );
    ensure!(
        cli.work_scope.is_none(),
        "--scope requires a SQLite daily command or interactive session"
    );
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
            chat,
        } => {
            ensure!(
                !chat,
                "--chat requires a SQLite workspace and its running daemon"
            );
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
            command:
                McpCommand::Serve {
                    allow_daily_writes,
                    allow_plan_decisions,
                    allow_work_changes,
                    allow_scope_notes,
                },
        } => {
            let (root, timezone) = location.resolve(&paths)?;
            ensure!(
                !allow_plan_decisions && !allow_work_changes && !allow_scope_notes,
                "--allow-plan-decisions, --allow-work-changes and --allow-scope-notes require a SQLite workspace"
            );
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
            date,
            through,
            json,
            export,
        } => {
            ensure!(through.is_none(), "--through requires a SQLite workspace");
            ensure!(
                !daemon || location.root_override.is_none(),
                "--daemon queries the default Vault and cannot be combined with --vault"
            );
            let use_daemon =
                daemon || (cfg!(target_os = "linux") && location.root_override.is_none());
            let (root, timezone) = location.resolve(&paths)?;
            let source = if use_daemon {
                CalendarSource::Daemon(&paths)
            } else {
                CalendarSource::Local(&root)
            };
            match export {
                None => {
                    let date =
                        date.unwrap_or_else(|| Utc::now().with_timezone(&timezone).date_naive());
                    let entries = source.read(DateSpan::new(date, date)?, timezone)?;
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
                Some(CalendarExport::ExportIcal {
                    from,
                    through,
                    output,
                }) => {
                    let entries = source.read(DateSpan::new(from, through)?, timezone)?;
                    export_ical(entries, timezone, output.as_deref())?;
                }
                Some(CalendarExport::ImportIcal { input }) => {
                    ensure!(
                        !daemon,
                        "calendar import-ical writes directly to the selected Vault"
                    );
                    let imported = ical_import::parse_file(&input)?;
                    let count =
                        VaultCommands::new(&root, timezone).create_events_atomic(imported)?;
                    println!("Imported {count} calendar events");
                }
            }
        }
        #[cfg(unix)]
        Command::Shell(_) => unreachable!("handled above"),
        #[cfg(target_os = "linux")]
        Command::Serve(_) | Command::Service { .. } => unreachable!("handled above"),
        #[cfg(unix)]
        Command::Workspace { .. } => unreachable!("handled above"),
        Command::Daily(_)
        | Command::Doctor { .. }
        | Command::Restore { .. }
        | Command::Upgrade { .. }
        | Command::Backup { .. }
        | Command::ResumeAutomation { .. } => {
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

enum CalendarSource<'a> {
    Daemon(&'a WorkspacePaths),
    Local(&'a Path),
}

impl CalendarSource<'_> {
    fn read(self, window: DateSpan, timezone: Tz) -> Result<Vec<CalendarItem>> {
        match self {
            Self::Daemon(paths) => daemon_client::calendar(paths, window, timezone),
            Self::Local(root) => VaultQueries::new(root, timezone).calendar(window),
        }
    }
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
