//! Desktop workspace window for mcbtodo (Linux-first GPUI front end).

use std::process::ExitCode;

use anyhow::{Context, Result};
use chrono_tz::Tz;
use clap::Parser;
use mcbtodo_platform::WorkspacePaths;

#[derive(Parser)]
#[command(version, about = "Desktop calendar and focus workspace for mcbtodo")]
struct Cli {
    /// Override the configured IANA display timezone for this invocation.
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
    mcbtodo_gui::run(paths, timezone, config.tui_theme)
}
