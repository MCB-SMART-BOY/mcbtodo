use std::io::{self, Write};

use anyhow::Result;
use chrono::{DateTime, Utc};
use clap::{Args, Subcommand, ValueEnum};
use mcbtodo_client::daemon_client::runtime::{self, Schedule};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_workflow::{
    run::{ObservedOutcome, RunSummary},
    schedule::{Fold, Missed, Overlap, Trigger},
};
use uuid::Uuid;

use crate::daemon_client;

#[derive(Subcommand)]
pub enum Command {
    /// Queue an immutable revision for immediate or one-time scheduled execution.
    Run {
        revision: String,
        /// RFC 3339 timestamp with an explicit UTC offset.
        #[arg(long)]
        at: Option<DateTime<Utc>>,
        /// Reuse the same ID to retry a request without queuing a second execution.
        #[arg(long)]
        run_id: Option<Uuid>,
    },
    /// Show a workflow run's state and the position of its latest step.
    Inspect { run_id: Uuid },
    /// Record a one-time operator observation for an interrupted, uncertain run.
    Resolve {
        run_id: Uuid,
        #[arg(long, value_enum)]
        outcome: ResolutionOutcome,
        #[arg(long)]
        note: String,
    },
    /// List recent workflow runs, with an optional pagination cursor.
    Runs {
        #[arg(long)]
        before: Option<Uuid>,
    },
    /// Read a recorded step and its artifact using a zero-based index.
    Trace { run_id: Uuid, index: u32 },
    /// Write the recorded step's artifact bytes to stdout.
    Artifact { run_id: Uuid, index: u32 },
    /// Continue a waiting run through an explicit approval node.
    Approve {
        run_id: Uuid,
        node: String,
        /// The approval_review value from the reviewed workflow inspect output.
        #[arg(long)]
        review: String,
    },
    /// Continue a waiting run through its rejection branch.
    Reject { run_id: Uuid, node: String },
    /// Cancel a pending or active run.
    Cancel { run_id: Uuid },
    /// Grant a specific published script revision permission to run in the sandbox.
    AuthorizeScript { revision: String, node: String },
    /// Revoke permission for future invocations of this script.
    RevokeScript { revision: String, node: String },
    /// Manage durable schedules and event triggers.
    Schedule {
        #[command(subcommand)]
        command: ScheduleCommand,
    },
}

#[derive(Subcommand)]
pub enum ScheduleCommand {
    /// Trigger on a five-field cron expression with an explicit IANA timezone.
    Cron {
        revision: String,
        expression: String,
        #[arg(long)]
        zone: String,
        #[arg(long, value_enum, default_value_t = FoldArg::Earlier)]
        fold: FoldArg,
        #[command(flatten)]
        policy: ScheduleOptions,
    },
    /// Trigger on a fixed rate using an explicit RFC 3339 anchor.
    Interval {
        revision: String,
        #[arg(long)]
        from: DateTime<Utc>,
        #[arg(long)]
        seconds: u32,
        #[command(flatten)]
        policy: ScheduleOptions,
    },
    /// Queue a pinned revision whenever another pinned revision succeeds.
    Dependency {
        /// Published downstream revision.
        revision: String,
        /// Published upstream revision to watch for future successes.
        upstream_revision: String,
        /// Reuse the ID to retry registration without creating a duplicate.
        #[arg(long)]
        id: Option<Uuid>,
    },
    /// Queue a pinned revision on future committed completions in the default Vault.
    WorkUnitCompleted {
        /// Published revision to queue.
        revision: String,
        /// Exact WorkUnit UUID to watch.
        work_unit_id: Uuid,
        /// Reuse the ID to retry registration with the original event cutoff.
        #[arg(long)]
        id: Option<Uuid>,
    },
    /// Inspect an existing schedule and its skipped occurrence counters.
    Inspect { id: Uuid },
    /// Stop new occurrences. Existing workflow runs keep their state.
    Disable { id: Uuid },
}

#[derive(Args)]
pub struct ScheduleOptions {
    #[arg(long)]
    id: Option<Uuid>,
    #[arg(long, value_enum, default_value_t = MissedArg::RunOnce)]
    missed: MissedArg,
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(1..=16))]
    replay_limit: u8,
    #[arg(long, value_enum, default_value_t = OverlapArg::Skip)]
    overlap: OverlapArg,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum FoldArg {
    Earlier,
    Later,
    Both,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ResolutionOutcome {
    Completed,
    Failed,
    NotStarted,
}

#[derive(Clone, Copy, ValueEnum)]
enum MissedArg {
    Skip,
    RunOnce,
    ReplayLimited,
}

#[derive(Clone, Copy, ValueEnum)]
enum OverlapArg {
    Skip,
    Queue,
}

impl ScheduleOptions {
    fn create(self, revision: String, trigger: Trigger) -> Schedule {
        Schedule {
            id: self.id.unwrap_or_else(Uuid::new_v4),
            revision,
            trigger,
            missed: match self.missed {
                MissedArg::Skip => Missed::Skip,
                MissedArg::RunOnce => Missed::RunOnce,
                MissedArg::ReplayLimited => Missed::ReplayLimited {
                    limit: self.replay_limit,
                },
            },
            overlap: match self.overlap {
                OverlapArg::Skip => Overlap::Skip,
                OverlapArg::Queue => Overlap::Queue,
            },
        }
    }
}

pub fn run(command: Command, paths: &WorkspacePaths) -> Result<()> {
    match command {
        Command::Run {
            revision,
            at,
            run_id,
        } => print_json(&runtime::enqueue(
            paths,
            run_id.unwrap_or_else(Uuid::new_v4),
            revision,
            at,
        )?),
        Command::Inspect { run_id } => {
            let run = daemon_client::workflow_run(paths, run_id)?;
            if let Some(review) = run.approval_review() {
                let mut output = serde_json::to_value(&run)?;
                output["approval_review"] = review.into();
                return print_json(&output);
            }
            print_json(&run)
        }
        Command::Resolve {
            run_id,
            outcome,
            note,
        } => print_json(&runtime::resolve(
            paths,
            run_id,
            match outcome {
                ResolutionOutcome::Completed => ObservedOutcome::Completed,
                ResolutionOutcome::Failed => ObservedOutcome::Failed,
                ResolutionOutcome::NotStarted => ObservedOutcome::NotStarted,
            },
            note,
        )?),
        Command::Runs { before } => {
            let page = daemon_client::workflow_runs(paths, before)?;
            print_json(&Report::Runs {
                runs: page.runs,
                next_before: page.next_before,
            })
        }
        Command::Trace { run_id, index } => {
            print_json(&daemon_client::workflow_step(paths, run_id, index)?)
        }
        Command::Artifact { run_id, index } => {
            runtime::artifact(paths, run_id, index, &mut io::stdout().lock())
        }
        Command::Approve {
            run_id,
            node,
            review,
        } => print_json(&daemon_client::decide_workflow(
            paths,
            run_id,
            node,
            true,
            Some(review),
        )?),
        Command::Reject { run_id, node } => print_json(&daemon_client::decide_workflow(
            paths, run_id, node, false, None,
        )?),
        Command::Cancel { run_id } => print_json(&runtime::cancel(paths, run_id)?),
        Command::AuthorizeScript { revision, node } => script(paths, revision, node, true),
        Command::RevokeScript { revision, node } => script(paths, revision, node, false),
        Command::Schedule { command } => {
            let schedule = match command {
                ScheduleCommand::Cron {
                    revision,
                    expression,
                    zone,
                    fold,
                    policy,
                } => {
                    let fold = match fold {
                        FoldArg::Earlier => Fold::Earlier,
                        FoldArg::Later => Fold::Later,
                        FoldArg::Both => Fold::Both,
                    };
                    policy.create(
                        revision,
                        Trigger::Cron {
                            expression,
                            timezone: zone,
                            fold,
                        },
                    )
                }
                ScheduleCommand::Interval {
                    revision,
                    from,
                    seconds,
                    policy,
                } => policy.create(
                    revision,
                    Trigger::Interval {
                        anchor: from,
                        seconds,
                    },
                ),
                ScheduleCommand::Dependency {
                    revision,
                    upstream_revision,
                    id,
                } => Schedule {
                    id: id.unwrap_or_else(Uuid::new_v4),
                    revision,
                    trigger: Trigger::Dependency { upstream_revision },
                    missed: Missed::Skip,
                    overlap: Overlap::Queue,
                },
                ScheduleCommand::WorkUnitCompleted {
                    revision,
                    work_unit_id,
                    id,
                } => Schedule {
                    id: id.unwrap_or_else(Uuid::new_v4),
                    revision,
                    trigger: Trigger::WorkUnitCompleted { work_unit_id },
                    missed: Missed::Skip,
                    overlap: Overlap::Queue,
                },
                ScheduleCommand::Inspect { id } => {
                    return print_json(&runtime::inspect_schedule(paths, id)?);
                }
                ScheduleCommand::Disable { id } => {
                    return print_json(&runtime::disable_schedule(paths, id)?);
                }
            };
            print_json(&runtime::add_schedule(paths, schedule)?)
        }
    }
}

// These two commands have historically included a type tag in CLI JSON.
#[derive(serde::Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Report {
    Runs {
        runs: Vec<RunSummary>,
        next_before: Option<Uuid>,
    },
    ScriptAuthorization {
        revision: String,
        node: String,
        granted: bool,
    },
}

fn script(paths: &WorkspacePaths, revision: String, node: String, granted: bool) -> Result<()> {
    runtime::authorize_script(paths, &revision, &node, granted)?;
    print_json(&Report::ScriptAuthorization {
        revision,
        node,
        granted,
    })
}

fn print_json(value: &impl serde::Serialize) -> Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, value)?;
    writeln!(stdout)?;
    Ok(())
}
