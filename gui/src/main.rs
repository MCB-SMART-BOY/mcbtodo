//! Desktop workspace window for mcbtodo (Linux-first GPUI front end).

use std::{path::PathBuf, process::ExitCode};

use anyhow::{Context, Result};
use chrono::NaiveDate;
use chrono_tz::Tz;
use clap::Parser;
use mcbtodo_client::desk::{Desk, is_workspace};
use mcbtodo_platform::WorkspacePaths;

#[derive(Parser)]
#[command(
    version,
    about = "Daily workbench, shared plans, dependencies and focus timer for mcbtodo"
)]
struct Cli {
    /// Launch the packaged desktop workspace setup.
    #[arg(long, conflicts_with_all = ["vault", "chat", "scope", "agenda", "review", "date", "timezone"])]
    setup: bool,
    /// Open this single-root SQLite workspace. Defaults to the configured Vault.
    #[arg(long, value_name = "PATH")]
    vault: Option<PathBuf>,
    /// Go directly to the single-root conversation.
    #[arg(long, conflicts_with_all = ["review", "agenda"])]
    chat: bool,
    /// Open a specific Scope in the workspace, also usable with --chat.
    #[arg(long, value_name = "UUID")]
    scope: Option<mcbtodo_domain::Id>,
    /// Start on the timeline or open the Markdown calendar.
    #[arg(long, conflicts_with = "review")]
    agenda: bool,
    /// Start with pending work.
    #[arg(long)]
    review: bool,
    /// Pin the workbench, agenda or review to this date. Defaults to following today.
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = mcbtodo_domain::time::parse_date)]
    date: Option<NaiveDate>,
    /// Set the SQLite workbench or Markdown agenda timezone.
    #[arg(long, global = true, value_name = "ZONE")]
    timezone: Option<Tz>,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mcbtodo-gui: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let paths = WorkspacePaths::discover().context("resolving workspace paths")?;
    if cli.setup {
        return mcbtodo_gui::run_setup(paths);
    }
    let opening = mcbtodo_gui::Opening {
        date: cli.date,
        chat: cli.chat,
        review: cli.review,
        agenda: cli.agenda,
    };
    let root = cli.vault.clone().unwrap_or_else(|| paths.vault_root());
    if is_workspace(&root)? {
        let zone = cli
            .timezone
            .unwrap_or(paths.load_optional_config()?.unwrap_or_default().timezone);
        let desk = Desk::open_in(&paths, root, zone, cli.date, cli.scope)?;
        return mcbtodo_gui::run_desk(desk, opening);
    }
    anyhow::ensure!(
        cli.vault.is_none() && !cli.chat && cli.scope.is_none(),
        "--vault, --scope and --chat require a single-root SQLite workspace"
    );
    anyhow::ensure!(
        std::env::var_os("MCB_SESSION").is_none(),
        "MCB_SESSION requires a SQLite workspace"
    );
    paths.initialize()?;
    let config = paths.load_config()?;
    mcbtodo_gui::run(
        paths,
        cli.timezone.unwrap_or(config.timezone),
        config.timezone,
        config.tui_theme,
        opening,
    )
}
