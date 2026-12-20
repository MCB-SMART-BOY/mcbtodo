use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use clap::Subcommand;
use mcbtodo_client::markdown_local::LocalMarkdown;

#[derive(Subcommand)]
pub(crate) enum Command {
    /// Create the explicit Vault identity metadata file without overwriting it.
    InitVaultId,
    /// Export a complete read-only projection snapshot to a directory.
    Export {
        /// Destination snapshot directory for manifest.json and records.ndjson.
        #[arg(long, value_name = "PATH")]
        output: PathBuf,
        /// Observation time in RFC 3339 (normalized to UTC; defaults to now).
        #[arg(long, value_name = "RFC3339", value_parser = parse_observed_at)]
        observed_at: Option<DateTime<Utc>>,
    },
}

pub(crate) fn run(command: Command, root: &Path, timezone: Tz) -> Result<()> {
    let local = LocalMarkdown::new(root, timezone);
    match command {
        Command::InitVaultId => {
            let initiated = local.initialize_vault_id()?;
            if initiated.created {
                println!("Initialized Vault ID: {}", initiated.vault_id);
            } else {
                println!("Vault ID already initialized: {}", initiated.vault_id);
            }
            Ok(())
        }
        Command::Export {
            output,
            observed_at,
        } => {
            let receipt = local.export_projection(&output, observed_at)?;
            println!(
                "Exported {} records to {}\nVault ID: {}\nObserved at: {}\nSnapshot ID: {}",
                receipt.record_count,
                receipt.output.display(),
                receipt.vault_id,
                receipt.observed_at,
                receipt.snapshot_id
            );
            Ok(())
        }
    }
}

fn parse_observed_at(value: &str) -> std::result::Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .with_context(|| format!("invalid RFC 3339 observation time {value:?}"))
        .map_err(|error| error.to_string())
}
