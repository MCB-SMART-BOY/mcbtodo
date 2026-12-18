//! Desktop workspace window for mcbtodo (Linux-first GPUI front end).

use std::process::ExitCode;

use anyhow::{Context, Result};
use chrono::NaiveDate;
use chrono_tz::Tz;
use clap::Parser;
use mcbtodo_platform::WorkspacePaths;

#[derive(Parser)]
#[command(
    version,
    about = "Daily workbench, shared plans, dependencies and focus timer for mcbtodo"
)]
struct Cli {
    /// Open the full calendar instead of the daily workbench.
    #[arg(long, conflicts_with = "review")]
    agenda: bool,
    /// Open unfinished work in the workspace timezone.
    #[arg(long)]
    review: bool,
    /// Pin the workbench, agenda or review to this date. Defaults to following today.
    #[arg(long, value_name = "YYYY-MM-DD", value_parser = mcbtodo_domain::time::parse_date)]
    date: Option<NaiveDate>,
    /// Override the agenda display timezone. Planning uses the workspace timezone.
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
    paths.initialize()?;
    let config = paths.load_config()?;
    let timezone = cli.timezone.unwrap_or(config.timezone);
    mcbtodo_gui::run(
        paths,
        timezone,
        config.timezone,
        config.tui_theme,
        mcbtodo_gui::Opening {
            date: cli.date,
            review: cli.review,
            agenda: cli.agenda,
        },
    )
}
