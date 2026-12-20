use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use chrono::{DateTime, FixedOffset, NaiveDate};
use chrono_tz::Tz;
use clap::{Args, Subcommand};
use mcbtodo_client::markdown_local::{
    LocalMarkdown,
    scheduling::{ScheduleDraft, ScheduleReview, WorkScheduleRecord},
};
use mcbtodo_domain::{
    Id,
    scheduling::{AvailabilityQuery, WorkSchedule},
    time::{DateSpan, DateTimeSpan},
};
use serde::{Serialize, de::DeserializeOwned};

#[derive(Subcommand)]
pub enum Command {
    /// Read the current WorkSchedule and its revision as JSON.
    Show,
    /// Create or replace the WorkSchedule from a JSON file.
    Set {
        #[arg(long)]
        id: Id,
        #[arg(long)]
        revision: Option<String>,
        #[arg(long)]
        file: PathBuf,
    },
    /// Show working windows, busy intervals, free slots, and non-busy markers.
    #[command(name = "windows")]
    Availability(AvailabilityWindow),
    /// List independent blocks, optionally for a WorkItem or with occurrences.
    Blocks {
        #[arg(long)]
        target: Option<Id>,
        #[arg(long, value_parser = crate::parse_day, requires = "through")]
        from: Option<NaiveDate>,
        #[arg(long, value_parser = crate::parse_day, requires = "from")]
        through: Option<NaiveDate>,
    },
    /// Verify a JSON batch and print its read-only review for explicit approval.
    Preview {
        #[arg(long)]
        file: PathBuf,
    },
    /// Approve and atomically publish the exact reviewed batch.
    Confirm {
        #[arg(long)]
        file: PathBuf,
        /// Explicitly confirm after inspecting the preview.
        #[arg(long, required = true)]
        yes: bool,
    },
}

#[derive(Args)]
#[group(required = true, multiple = true)]
pub struct AvailabilityWindow {
    /// First civil date in the CLI display timezone.
    #[arg(long, value_parser = crate::parse_day, requires = "through", conflicts_with_all = ["start", "end"])]
    from: Option<NaiveDate>,
    /// Final inclusive civil date.
    #[arg(long, value_parser = crate::parse_day, requires = "from")]
    through: Option<NaiveDate>,
    /// Inclusive RFC 3339 instant with an explicit offset.
    #[arg(long, requires = "end")]
    start: Option<DateTime<FixedOffset>>,
    /// Exclusive RFC 3339 instant with an explicit offset.
    #[arg(long, requires = "start")]
    end: Option<DateTime<FixedOffset>>,
}

impl AvailabilityWindow {
    fn query(self, timezone: Tz) -> Result<AvailabilityQuery> {
        if let Some((start, end)) = self.start.zip(self.end) {
            return Ok(AvailabilityQuery::new(DateTimeSpan::from_utc(
                start.to_utc(),
                end.to_utc(),
                timezone,
            )?)?);
        }
        let (from, through) = self
            .from
            .zip(self.through)
            .context("provide --from/--through or --start/--end")?;
        date_query(from, through, timezone)
    }
}

fn date_query(from: NaiveDate, through: NaiveDate, timezone: Tz) -> Result<AvailabilityQuery> {
    Ok(AvailabilityQuery::for_dates(
        DateSpan::new(from, through)?,
        timezone,
    )?)
}

pub fn run(command: Command, root: &Path, timezone: Tz) -> Result<()> {
    let local = LocalMarkdown::new(root, timezone);
    let queries = local.queries();
    let commands = local.commands();
    match command {
        Command::Show => print_json(&queries.work_schedule()?),
        Command::Set { id, revision, file } => {
            let schedule: WorkSchedule = read_json(&file)?;
            let doc = commands
                .set_work_schedule(&WorkScheduleRecord { id, schedule }, revision.as_deref())?;
            print_json(&serde_json::json!({ "id": doc.id, "revision": doc.revision.digest() }))
        }
        Command::Availability(window) => {
            print_json(&queries.scheduling_availability(&window.query(timezone)?)?)
        }
        Command::Blocks {
            target,
            from,
            through,
        } => {
            let query = from
                .zip(through)
                .map(|(from, through)| date_query(from, through, timezone))
                .transpose()?;
            print_json(&queries.time_blocks(target, query.as_ref())?)
        }
        Command::Preview { file } => {
            let draft: ScheduleDraft = read_json(&file)?;
            print_json(&commands.review_schedule(draft)?)
        }
        Command::Confirm { file, yes } => {
            ensure!(yes, "confirm the reviewed schedule with --yes");
            let review: ScheduleReview = read_json(&file)?;
            let docs = commands.commit_approved_schedule(review, false)?;
            let receipt = docs
                .iter()
                .map(|doc| serde_json::json!({ "id": doc.id, "revision": doc.revision.digest() }))
                .collect::<Vec<_>>();
            print_json(&receipt)
        }
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    use std::io::Read;
    const MAX_BYTES: u64 = 128 * 1024;
    let mut contents = Vec::new();
    std::fs::File::open(path)
        .with_context(|| format!("opening {}", path.display()))?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut contents)?;
    ensure!(
        contents.len() as u64 <= MAX_BYTES,
        "{} exceeds 128 KiB",
        path.display()
    );
    serde_json::from_slice(&contents).with_context(|| format!("decoding {}", path.display()))
}

fn print_json(data: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(data)?);
    Ok(())
}
