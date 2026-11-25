//! Terminal presentation and confirmation shared by the CLI and TUI.

use std::io::{self, BufRead, IsTerminal, Write};

use anyhow::{Result, ensure};
use mcbtodo_client::proposal::{Proposal, Queue};
use mcbtodo_domain::Id;
use serde::Serialize;

pub fn apply_interactively(queue: &Queue, id: Id) -> Result<()> {
    let reviewed = queue.review(id)?;
    confirm(&reviewed)?;
    let ids = queue.apply(&reviewed)?;
    print_receipt(&reviewed, &ids);
    Ok(())
}

pub(crate) fn apply_reviewed_interactively(queue: &Queue, reviewed: &Proposal) -> Result<()> {
    confirm(reviewed)?;
    let ids = queue.apply_reviewed(reviewed)?;
    print_receipt(reviewed, &ids);
    Ok(())
}

fn confirm(reviewed: &Proposal) -> Result<()> {
    if !reviewed.requires_approval()? {
        return Ok(());
    }
    let stdin = io::stdin();
    let stdout = io::stdout();
    ensure!(
        stdin.is_terminal() && stdout.is_terminal(),
        "proposal apply requires an interactive terminal"
    );
    print_review(reviewed)?;
    print!("Type 'apply' to confirm: ");
    stdout.lock().flush()?;
    let mut response = String::new();
    stdin.lock().read_line(&mut response)?;
    ensure!(response.trim() == "apply", "proposal was not confirmed");
    Ok(())
}

fn print_receipt(reviewed: &Proposal, ids: &[Id]) {
    if let Some(hash) = reviewed.workflow_revision() {
        println!("Published workflow revision {hash}");
    } else if let [id] = ids {
        println!("Applied proposal {} to document {id}", reviewed.id);
    } else {
        println!(
            "Applied proposal {} to {} work units",
            reviewed.id,
            ids.len()
        );
    }
}

// The JSON serializer escapes ASCII controls. Escape Unicode control and
// formatting characters that could also interfere with terminal review.
pub fn print_review(value: &impl Serialize) -> Result<()> {
    let json = serde_json::to_string_pretty(value)?;
    let mut out = io::stdout().lock();
    for ch in json.chars() {
        match ch {
            '\u{7f}'..='\u{9f}'
            | '\u{061c}'
            | '\u{200e}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => {
                write!(out, "\\u{:04x}", u32::from(ch))?;
            }
            ch => write!(out, "{ch}")?,
        }
    }
    writeln!(out)?;
    Ok(())
}
