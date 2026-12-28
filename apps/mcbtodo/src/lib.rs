#[cfg_attr(not(any(unix, windows)), path = "backup_unsupported.rs")]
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
#[cfg(any(unix, windows))]
mod shell;
mod vault_cli;
mod workflow;
mod workflow_runtime_cli;
mod workspace_cli;

use std::{
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use chrono_tz::Tz;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use icalendar::{Calendar as IcalCalendar, Component, Event as IcalEvent, EventLike, Todo};
use mcbtodo_client::{agent_discovery, calendar_format, daemon_client, parse_day, timer_label};
use mcbtodo_domain::{
    Id, Occurrence,
    time::{DateSpan, Deadline},
};
use mcbtodo_local::markdown_local::{
    CalendarItem, LocalMarkdown,
    work_query::{self, QueryContext, QueryResult},
};
use mcbtodo_local::proposal;
use mcbtodo_platform::{AppConfig, WorkspacePaths, workspace::SetupFailure};
use mcbtodo_tui as tui;

#[derive(Parser)]
#[command(
    bin_name = "mcbtodo",
    version,
    about = "Local calendar and task workspace"
)]
struct Options<C: Subcommand> {
    /// Print this core's release and workspace contract as JSON without opening a workspace.
    #[arg(long, exclusive = true)]
    build_info: bool,
    /// Select a Vault path. Defaults to the selected workspace or ~/.mcbtodo/vault.
    #[arg(long, global = true, value_name = "PATH")]
    vault: Option<PathBuf>,
    /// Override the configured IANA display timezone for this invocation.
    #[arg(long, global = true, value_name = "ZONE")]
    timezone: Option<Tz>,
    /// Bind this command or interactive session to a SQLite Scope UUID.
    #[arg(long = "scope", global = true, value_name = "UUID")]
    work_scope: Option<mcbtodo_domain::Id>,
    /// Require a TLS session. Never use a local session or the default workspace.
    #[arg(long, global = true, conflicts_with = "vault")]
    require_remote: bool,
    /// Do not prompt (daily commands only).
    #[arg(long, global = true)]
    no_input: bool,
    /// Print input for workspace apply. Use the same --scope for apply and receipt lookup.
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
enum Appearance {
    Light,
    Dark,
    System,
}

fn tui_options(
    appearance: Option<Appearance>,
    agenda: bool,
    review: bool,
    workbench: bool,
) -> tui::TuiOptions {
    tui::TuiOptions {
        start: if review {
            tui::TuiStart::Review
        } else if workbench {
            tui::TuiStart::Workbench
        } else {
            tui::TuiStart::Default
        },
        agenda,
        light: match appearance {
            Some(Appearance::Light) => Some(true),
            Some(Appearance::Dark) => Some(false),
            Some(Appearance::System) | None => None,
        },
    }
}

#[derive(Subcommand)]
enum Command {
    /// List available local chat and terminal programs without starting them.
    #[cfg(target_os = "linux")]
    Agents {
        /// Show the built-in configuration template names.
        #[arg(long, conflicts_with = "template")]
        templates: bool,
        /// Print one shell-agents.toml fragment for review.
        #[arg(long, value_name = "NAME")]
        template: Option<String>,
        /// Output machine-readable program metadata.
        #[arg(long, conflicts_with_all = ["template","templates"])]
        json: bool,
    },
    /// Start a trusted interactive agent in this terminal with your personal settings.
    #[cfg(target_os = "linux")]
    AgentTui { name: String },
    /// Run the local workspace service. Use --vault PATH to serve a specific SQLite root.
    #[cfg(target_os = "linux")]
    Serve(mcbtodo_daemon::Serve),
    /// Manage the systemd user service.
    #[cfg(target_os = "linux")]
    Service {
        #[command(subcommand)]
        command: Service,
    },
    #[cfg(any(unix, windows))]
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
        /// Choose, create, upgrade or restore a local SQLite workspace.
        #[cfg(target_os = "linux")]
        #[arg(long, alias = "setup", conflicts_with_all = ["review","workbench","markdown"])]
        choose: bool,
        /// Open the standalone Markdown client even when SQLite is the default.
        #[arg(long, conflicts_with_all = ["week","chat"])]
        markdown: bool,
        /// Open the SQLite workspace directly in its weekly calendar.
        #[arg(long, conflicts_with_all = ["chat", "review", "workbench"])]
        week: bool,
        /// Open the SQLite weekly calendar or the six-week Markdown calendar.
        #[arg(long, conflicts_with_all = ["week","chat","review","workbench"])]
        agenda: bool,
        /// Override the initial appearance without changing saved preferences.
        #[arg(long, value_enum)]
        appearance: Option<Appearance>,
        /// Open the independent conversation screen in the SQLite workspace.
        #[arg(long,conflicts_with_all=["review","workbench"])]
        chat: bool,
        /// Open the morning review of unfinished work.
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
        after_help = "For SQLite, DESTINATION is a new root directory. Retire the old writer before switching. Restore keeps the workspace identity, starts a new epoch, closes sessions and revokes ordinary grants. Root management grants remain in effect. It prints the original snapshot and the restored head as JSON. For Markdown, DESTINATION is a new HOME directory."
    )]
    Restore {
        /// Choose the local root manager when several are eligible.
        #[arg(long)]
        manager: Option<uuid::Uuid>,
        source: PathBuf,
        destination: PathBuf,
    },
    /// Convert a stopped, released SQLite workspace into a new root directory.
    #[command(
        after_help = "Stop the source daemon and external writers first. Keep the original SQLite database and matching WAL together. The source is preserved. Use a new directory outside it. Upgrade keeps object and event IDs, rebinds history to the new contract, starts a new epoch, closes sessions and revokes ordinary grants. Root management grants remain in effect. Inspect the new root before switching writers."
    )]
    Upgrade {
        /// Choose the local root manager when several are eligible.
        #[arg(long)]
        manager: Option<uuid::Uuid>,
        source: PathBuf,
        new_root: PathBuf,
    },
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
        /// Expose only the assigned member's run tools. Requires --scope and a named SQLite session.
        #[arg(long, value_name="WORK_UUID", conflicts_with_all = ["allow_plan_decisions", "allow_work_changes", "allow_scope_notes", "allow_daily_writes"])]
        allow_run: Option<Id>,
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

pub fn main() -> ExitCode {
    let argv: Vec<_> = std::env::args_os().collect();
    let args = argv.get(1..).unwrap_or_default();
    let all = args.len() == 2 && args[0] == "help" && args[1] == "all";
    let no_action = args.is_empty() && !(io::stdin().is_terminal() && io::stdout().is_terminal());
    let brief =
        no_action || matches!(args, [arg] if arg == "--help" || arg == "-h" || arg == "help");
    let verb = args
        .iter()
        .find(|arg| *arg != "--no-input" && *arg != "help");
    // Build just the daily verbs on frequent paths. The complete
    // parser flattens the same Action enum, including all output options.
    let mut parser = if brief
        || verb
            .and_then(|arg| arg.to_str())
            .is_some_and(daily::Action::has_subcommand)
    {
        let daily = Options::<daily::Action>::command()
            .mut_arg("vault", |arg| arg.hide(true))
            .mut_arg("timezone", |arg| arg.hide(true));
        #[cfg(target_os = "linux")]
        let tip = "Create a SQLite root with mcbtodo workspace init NAME. Daily commands use the default root unless you select another SQLite root. Markdown requires mcbtodo serve.\n\nScope shell: mcbtodo shell    Identity: mcbtodo whoami    ";
        #[cfg(not(target_os = "linux"))]
        let tip = "";
        #[cfg(not(target_os = "linux"))]
        let daily = if brief {
            let scope = if cfg!(windows) {
                "For offline daily commands, run mcbtodo workspace init NAME on a local NTFS volume."
            } else {
                "For offline daily commands, first run mcbtodo workspace init NAME in a fresh location."
            };
            daily.before_help(format!(
                "Offline Markdown: mcbtodo --vault PATH outline\nAlso available: calendar, graph, validate, doctor and tui.\n{scope} Markdown daily commands require the Linux daemon."
            ))
        } else {
            daily
        };
        daily.after_help(format!(
            "{tip}All commands: mcbtodo help all    Command help: mcbtodo help <command>"
        ))
    } else {
        Cli::command()
    };
    if all || brief {
        return match parser.print_help() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let matches = parser.get_matches_from(argv);
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit());
    if cli.build_info {
        if cli.command.is_some() {
            eprintln!("mcbtodo: --build-info must be used alone");
            return ExitCode::from(2);
        }
        println!(
            "{}",
            serde_json::json!({
                "program": env!("CARGO_PKG_NAME"),
                "version": env!("CARGO_PKG_VERSION"),
                "workspace_contract":mcbtodo_client::WORKSPACE_CONTRACT,"workspace_ipc": mcbtodo_client::WORKSPACE_IPC,
            })
        );
        return ExitCode::SUCCESS;
    }
    if let Some(Command::Daily(action)) = cli.command {
        return daily::run(
            action,
            cli.vault,
            cli.timezone,
            cli.work_scope,
            cli.prepare,
            cli.require_remote,
        );
    }
    if cli.require_remote {
        let supported = match &cli.command {
            Some(Command::Workspace { .. } | Command::Calendar { .. }) => true,
            #[cfg(any(unix, windows))]
            Some(Command::Shell(_)) => true,
            #[cfg(unix)]
            Some(Command::Mcp { .. }) => true,
            _ => false,
        };
        if !supported {
            eprintln!("mcbtodo: --require-remote requires a TLS workspace command");
            return ExitCode::from(2);
        }
    }
    if cli.no_input {
        eprintln!("mcbtodo: --no-input is supported only for daily commands");
        return ExitCode::from(2);
    }
    // Reserve setup statuses for the commands the desktop invokes. Ordinary
    // operations keep their existing exit convention, including unknown writes.
    let setup = match &cli.command {
        Some(Command::Upgrade { .. } | Command::Restore { .. }) => true,
        Some(Command::Workspace {
            command: Deferred(workspace_cli::Command::Init { .. }),
        }) => true,
        #[cfg(target_os = "linux")]
        Some(Command::Serve(_)) => true,
        _ => false,
    };
    let route = workspace_cli::FollowUp::new(cli.vault.is_some(), cli.require_remote);
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            if !setup
                && let Some(failure) =
                    error.downcast_ref::<mcbtodo_client::workspace::WorkspaceError>()
            {
                return daily::report_workspace(failure, route);
            }
            eprintln!("mcbtodo: {error:#}");
            if setup && let Some(failure) = error.downcast_ref::<SetupFailure>() {
                return ExitCode::from(*failure as u8);
            }
            if matches!(
                daemon_client::transport_failure(&error),
                Some(daemon_client::TransportFailure::OutcomeUnknown(_))
            ) {
                ExitCode::from(7)
            } else {
                ExitCode::FAILURE
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn offer_conversion(path: Option<&std::path::Path>) -> bool {
    use mcbtodo_client::desk::workspace::{Kind, Target};
    std::env::var_os("MCB_SESSION").is_none()
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && WorkspacePaths::discover()
            .and_then(|paths| Target::discover(&paths, path))
            .is_ok_and(|target| matches!(target.kind, Kind::Upgrade | Kind::Backup))
}

fn run(cli: Cli) -> Result<()> {
    let implicit_output =
        cli.command.is_none() && !(io::stdin().is_terminal() && io::stdout().is_terminal());
    let command = cli.command.unwrap_or(Command::Tui {
        #[cfg(target_os = "linux")]
        choose: false,
        markdown: false,
        week: false,
        agenda: false,
        appearance: None,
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
        Command::Agents { .. } | Command::AgentTui { .. } => {
            use mcbtodo_client::desk::AgentProgram;
            ensure!(
                cli.vault.is_none()
                    && cli.work_scope.is_none()
                    && cli.timezone.is_none()
                    && !cli.prepare,
                "device agents do not accept workspace options"
            );
            let paths = WorkspacePaths::discover()?;
            match command {
                Command::AgentTui { name } => return AgentProgram::run_terminal(&paths, &name),
                Command::Agents {
                    templates: true, ..
                } => {
                    for name in AgentProgram::templates() {
                        println!("{name}");
                    }
                }
                Command::Agents {
                    template: Some(name),
                    ..
                } => print!("{}", AgentProgram::template(&paths, &name)?),
                Command::Agents { json, .. } => {
                    let programs = AgentProgram::installed(&paths)?;
                    if json {
                        println!("{}", serde_json::to_string(&programs)?);
                    } else {
                        for p in programs {
                            println!("{:<22} {:<10} {}", p.name, p.protocol, p.program.display());
                        }
                        println!(
                            "tui → mcbtodo agent-tui 名称 · 其他 → 会话中 /agent 名称 · 配置示例 → mcbtodo agents --templates"
                        );
                    }
                }
                _ => unreachable!(),
            }
            return Ok(());
        }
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
    #[cfg(any(unix, windows))]
    if let Command::Shell(Deferred(action)) = command {
        ensure!(!cli.prepare, "--prepare requires a business change");
        let paths = WorkspacePaths::discover()?;
        let target = workspace_cli::target(&paths, cli.vault.as_deref(), cli.require_remote)?;
        return shell::run(&paths, target, cli.timezone, cli.work_scope, action);
    }
    if let Command::Workspace {
        command: Deferred(action),
    } = command
    {
        ensure!(cli.timezone.is_none(), "workspace does not use --timezone");
        let paths = WorkspacePaths::discover()?;
        let target = workspace_cli::target(&paths, cli.vault.as_deref(), cli.require_remote)?;
        let route = workspace_cli::FollowUp::new(cli.vault.is_some(), cli.require_remote);
        return workspace_cli::run(&paths, (target, route), cli.work_scope, action, cli.prepare);
    }
    ensure!(!cli.prepare, "--prepare requires a SQLite business change");
    #[cfg(target_os = "linux")]
    if let Command::Tui {
        choose,
        markdown: false,
        review,
        workbench,
        week,
        agenda,
        appearance,
        chat,
        date,
    } = command
        && (choose || offer_conversion(cli.vault.as_deref()))
    {
        let paths = WorkspacePaths::discover()?;
        let zone = workspace_cli::timezone(&paths, cli.timezone)?;
        let desk = if std::env::var_os("MCB_SESSION").is_some() {
            // A delegated launch must not expose or allow browsing owner paths.
            let target = workspace_cli::Target::resolve(&paths, cli.vault.as_deref())
                .map_err(|_| anyhow::anyhow!("请核对登录文件和工作区"))?;
            mcbtodo_client::desk::Desk::terminal(&paths, target, zone, date, cli.work_scope)
                .map_err(|_| anyhow::anyhow!("成员登录失败，请核对工作区、服务和授权"))?
        } else {
            ensure!(cli.work_scope.is_none(), "请在打开工作区后再选择范围");
            let Some(desk) = tui::choose_workspace(&paths, cli.vault.as_deref(), zone, date)?
            else {
                return Ok(());
            };
            desk
        };
        return tui::run_workspace_with_options(
            desk,
            chat,
            tui_options(appearance, week || agenda, review, workbench),
        );
    }
    if matches!(command, Command::Init) {
        ensure!(
            cli.vault.is_none() && cli.timezone.is_none(),
            "init configures the default home. To create a workspace use --vault PATH workspace init NAME"
        );
    }
    if !matches!(
        command,
        Command::Tui { markdown: true, .. }
            | Command::Init
            | Command::Doctor { .. }
            | Command::Backup { .. }
            | Command::Restore { .. }
            | Command::Upgrade { .. }
            | Command::ResumeAutomation { .. }
            | Command::SavedView { .. }
    ) {
        let paths = WorkspacePaths::discover()?;
        let target = workspace_cli::target(&paths, cli.vault.as_deref(), cli.require_remote)?;
        #[cfg(target_os = "linux")]
        if matches!(command, Command::Tui { chat: false, .. })
            && cli.vault.is_none()
            && cli.work_scope.is_none()
            && !target.is_named()
            && let Some(root) = target.local_path()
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
                (target.clone(), workspace_cli::FollowUp::Default),
                None,
                workspace_cli::Command::Init {
                    name: "我的工作".into(),
                },
                false,
            )?;
        }
        if target.is_workspace()? {
            if implicit_output {
                return daily::workspace::execute(
                    &paths,
                    (
                        target,
                        workspace_cli::FollowUp::new(cli.vault.is_some(), cli.require_remote),
                    ),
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
            #[cfg(unix)]
            if let Command::Mcp {
                command:
                    McpCommand::Serve {
                        allow_run,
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
                if let Some(item) = allow_run {
                    return mcp::serve_run(
                        target,
                        workspace_cli::timezone(&paths, cli.timezone)?,
                        &paths,
                        cli.work_scope
                            .context("--allow-run requires an explicit --scope UUID")?,
                        item,
                    );
                }
                return mcp::serve_workspace(
                    target,
                    workspace_cli::timezone(&paths, cli.timezone)?,
                    &paths,
                    allow_plan_decisions,
                    cli.work_scope,
                    allow_work_changes,
                    allow_scope_notes,
                );
            }
            #[cfg(unix)]
            if let Command::Tui {
                date,
                chat,
                week,
                agenda,
                appearance,
                review,
                workbench,
                ..
            } = command
            {
                let desk = mcbtodo_client::desk::Desk::terminal(
                    &paths,
                    target,
                    workspace_cli::timezone(&paths, cli.timezone)?,
                    date,
                    cli.work_scope,
                )?;
                return tui::run_workspace_with_options(
                    desk,
                    chat,
                    tui_options(appearance, week || agenda, review, workbench),
                );
            }
            let Command::Calendar {
                daemon,
                date,
                through,
                json,
                export,
            } = command
            else {
                anyhow::bail!(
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
                workspace_cli::client(&paths, target, daemon, cli.work_scope)?,
                timezone,
                start,
                through.unwrap_or(start),
                json,
            );
        }
        if cli.vault.is_some() {
            mcbtodo_vault::require_markdown(
                target.local_path().context("local workspace required")?,
            )?;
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
                manager,
                source,
                destination,
            } => {
                backup::restore_with_manager(&source, Some(&destination), manager)?;
            }
            Command::Upgrade {
                source,
                new_root,
                manager,
            } => {
                backup::upgrade(&source, &new_root, manager)?;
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
            week,
            markdown,
            agenda,
            appearance,
            ..
        } => {
            if markdown {
                let path = location
                    .root_override
                    .clone()
                    .unwrap_or_else(|| paths.vault_root());
                mcbtodo_vault::require_markdown(&path)?;
                if location.root_override.is_none() {
                    ensure!(
                        paths.existing_markdown_config()?.is_some(),
                        "请先配置独立 Markdown 工作区"
                    );
                }
            }
            ensure!(!week, "--week requires a SQLite workspace");
            ensure!(
                !chat,
                "--chat requires a SQLite workspace and its running daemon"
            );
            let has_timezone_override = location.timezone_override.is_some();
            let Some((root, timezone, config)) = location.resolve_tui(&paths)? else {
                return Ok(());
            };
            // Explicit Markdown on the service Vault starts at the board.
            // A local --vault PATH remains usable without the Linux service.
            let board = workbench
                || (markdown && !agenda && !review && daemon_client::owns_vault(&paths, &root)?);
            tui::run_with_options(
                &root,
                timezone,
                date,
                &paths,
                config,
                has_timezone_override,
                tui_options(appearance, agenda, review, board),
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
                        let queries = LocalMarkdown::new(&root, zone);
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
                    allow_run,
                    allow_daily_writes,
                    allow_plan_decisions,
                    allow_work_changes,
                    allow_scope_notes,
                },
        } => {
            ensure!(
                allow_run.is_none(),
                "--allow-run requires a SQLite workspace and --scope"
            );
            let (root, timezone) = location.resolve(&paths)?;
            ensure!(
                !allow_plan_decisions && !allow_work_changes && !allow_scope_notes,
                "--allow-plan-decisions, --allow-work-changes and --allow-scope-notes require a SQLite workspace"
            );
            mcp::serve(&root, timezone, &paths, allow_daily_writes)?;
        }
        Command::Notifications { before, reminders } => {
            if reminders {
                let page = daemon_client::markdown::reminder_notifications(&paths, before)?;
                serde_json::to_writer_pretty(io::stdout().lock(), &page)?;
            } else {
                let page = daemon_client::markdown::notifications(&paths, before)?;
                serde_json::to_writer_pretty(io::stdout().lock(), &page)?;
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
                let vault = LocalMarkdown::new(&root, timezone).snapshot()?;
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
                    mcbtodo_local::saved_views::check_id(id)?;
                    catalog = mcbtodo_local::saved_views::Catalog::read(&paths)?;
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
                mcbtodo_local::work_items::query_work_items(
                    &paths, timezone, as_of, preset, query_json,
                )?
            } else {
                LocalMarkdown::new(&root, timezone)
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
                LocalMarkdown::new(&root, timezone).outline()?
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
                LocalMarkdown::new(&root, timezone).work_unit_graph_mermaid()?
            );
        }
        Command::Validate => {
            let (root, timezone) = location.resolve(&paths)?;
            LocalMarkdown::new(&root, timezone).validate()?;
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
                        LocalMarkdown::new(&root, timezone).create_events_atomic(imported)?;
                    println!("Imported {count} calendar events");
                }
            }
        }
        #[cfg(any(unix, windows))]
        Command::Shell(_) => unreachable!("handled above"),
        #[cfg(target_os = "linux")]
        Command::Serve(_)
        | Command::Service { .. }
        | Command::Agents { .. }
        | Command::AgentTui { .. } => unreachable!("handled above"),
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
        let snapshot =
            mcbtodo_client::preferences::terminal::app_config(paths, self.root_override.is_none())?;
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
            Self::Local(root) => LocalMarkdown::new(root, timezone).calendar(window),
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
    fn terminal_openings_are_exclusive_and_do_not_change_the_implicit_command() {
        use super::{Appearance, Command, tui_options};
        use mcbtodo_tui::TuiStart;
        let parse = |args: &[&str]| {
            Cli::try_parse_from(["mcbtodo", "tui"].into_iter().chain(args.iter().copied()))
        };
        for mode in ["--chat", "--review", "--week", "--workbench"] {
            assert!(parse(&[mode, "--agenda"]).is_err());
        }
        assert!(parse(&["--markdown", "--week"]).is_err());
        assert!(parse(&["--appearance", "neon"]).is_err());
        assert!(Cli::try_parse_from(["mcbtodo"]).unwrap().command.is_none());
        for (value, expected) in [
            ("light", Some(true)),
            ("dark", Some(false)),
            ("system", None),
        ] {
            let Some(Command::Tui {
                agenda,
                appearance,
                review,
                workbench,
                markdown,
                ..
            }) = parse(&["--markdown", "--agenda", "--appearance", value])
                .unwrap()
                .command
            else {
                panic!()
            };
            assert!(agenda && markdown);
            assert_eq!(
                tui_options(appearance, agenda, review, workbench).light,
                expected
            );
        }
        assert_eq!(
            tui_options(Some(Appearance::Dark), false, true, false).start,
            TuiStart::Review
        );
        assert_eq!(
            tui_options(None, false, false, false).start,
            TuiStart::Default
        );
    }

    #[cfg(unix)]
    #[test]
    fn remote_session_open_requires_both_address_and_ca() {
        let args = [
            "mcbtodo",
            "session",
            "open",
            "00000000-0000-4000-8000-000000000001",
            "--out",
            "ticket",
        ];
        let parse =
            |more: &[&str]| Cli::try_parse_from(args.into_iter().chain(more.iter().copied()));
        assert!(parse(&[]).is_ok());
        assert!(parse(&["--connect", "127.0.0.1:9000", "--ca", "ca.pem"]).is_ok());
        assert!(parse(&["--connect", "[::1]:9000", "--ca", "ca.pem", "--management"]).is_ok());
        assert!(parse(&["--connect", "127.0.0.1:9000"]).is_err());
        assert!(parse(&["--ca", "ca.pem"]).is_err());
        assert!(parse(&["--connect", "missing-port", "--ca", "ca.pem"]).is_err());
    }

    #[test]
    fn full_cli_and_nested_help_fit_the_windows_stack_budget() {
        std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(|| {
                for args in [
                    &["mcbtodo", "--help"][..],
                    &["mcbtodo", "vault", "work-item", "--help"],
                    &["mcbtodo", "workflow", "schedule", "--help"],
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
