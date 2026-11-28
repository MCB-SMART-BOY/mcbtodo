//! Emit the application projection for an inclusive window as JSON for IPC acceptance.
use std::{io, path::PathBuf};

use anyhow::{Result, bail};
use mcbtodo_application::VaultQueries;
use mcbtodo_domain::time::DateSpan;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [vault, start, through, timezone] = args.as_slice() else {
        bail!("usage: calendar_projection VAULT START THROUGH TIMEZONE");
    };
    let window = DateSpan::new(start.parse()?, through.parse()?)?;
    let items = VaultQueries::new(PathBuf::from(vault), timezone.parse()?).calendar(window)?;
    serde_json::to_writer(io::stdout().lock(), &items)?;
    Ok(())
}
