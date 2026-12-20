use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use clap::Subcommand;
use mcbtodo_client::markdown_local::{LocalMarkdown, MAX_PACKAGE_BYTES};
use mcbtodo_domain::Id;
use serde::Serialize;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Write a deterministic package to stdout. Select every parent and prerequisite explicitly.
    Export {
        /// Native WorkItem UUID to include. Repeat for each WorkItem.
        #[arg(long, required = true, value_name = "UUID")]
        id: Vec<Id>,
        /// Prior exchange package supplying the expected destination revisions.
        #[arg(long, value_name = "PACKAGE")]
        base: Option<PathBuf>,
    },
    /// Validate an incoming package and report changes or conflicts without writing.
    Preview { package: PathBuf },
    /// Apply a package after reviewing its preview and copying its confirmation digest.
    Apply {
        package: PathBuf,
        #[arg(long, value_name = "DIGEST")]
        confirm: String,
    },
}

pub(crate) fn run(command: Command, root: &Path, timezone: Tz) -> Result<()> {
    let local = LocalMarkdown::new(root, timezone);
    match command {
        Command::Export { id, base } => {
            let selected: BTreeSet<_> = id.iter().copied().collect();
            ensure!(
                selected.len() == id.len(),
                "duplicate WorkItem UUID in selection"
            );
            let base = base.as_deref().map(read_package).transpose()?;
            let package = local.export_logical_sync(&selected, base.as_deref())?;
            io::stdout().lock().write_all(&package)?;
        }
        Command::Preview { package } => {
            let preview = local.preview_logical_sync(&read_package(&package)?)?;
            print_json(&preview)?;
            ensure!(
                preview.confirmation().is_some(),
                "logical sync preview is blocked; see its JSON report"
            );
        }
        Command::Apply { package, confirm } => {
            print_json(&local.apply_logical_sync(&read_package(&package)?, &confirm)?)?;
        }
    }
    Ok(())
}

fn read_package(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .with_context(|| format!("opening package {}", path.display()))?
        .take((MAX_PACKAGE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading package {}", path.display()))?;
    Ok(bytes)
}

fn print_json(value: &impl Serialize) -> Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, value)?;
    writeln!(stdout)?;
    Ok(())
}
