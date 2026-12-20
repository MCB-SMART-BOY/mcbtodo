//! Public application workloads are stable-Rust bench targets. Vault hooks stay
//! private: select one exact instrumented lib test and require a nonempty run.
mod p5;

use crate::engineering::{binaries, cargo, report, run};
use anyhow::{Result, ensure};
use clap::Subcommand;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

#[derive(Subcommand, Debug)]
pub(crate) enum Case {
    /// Compare trusted Linux builds (readelf, fincore, Bubblewrap). Emit raw JSONL.
    ReleaseComparison {
        /// Directory containing the four historical executables.
        #[arg(long)]
        legacy: PathBuf,
        /// Directory containing the unified mcbtodo executable.
        #[arg(long)]
        current: PathBuf,
        /// Existing disk-backed directory for disposable cold-start copies.
        #[arg(long, default_value = "target")]
        cold_dir: PathBuf,
        #[arg(long, default_value_t = 20)]
        samples: usize,
    },
    /// Measure capture, projection and delivery for Today and Calendar per change.
    WorkspaceStages,
    /// Compare the same live MCP read and edit as owner, grantee and delegate, then revoke.
    ScopeShell {
        /// Isolate permission checks with varying numbers of unrelated grants.
        #[arg(long)]
        authority: bool,
        #[arg(long, default_value_t = 5)]
        samples: usize,
    },
    /// Whole board versus a single-row change, plan review, decision and rollback.
    WorkspaceBoard {
        /// Measure actual MCP stdio response time with a resident daemon.
        #[arg(long)]
        mcp: bool,
        #[arg(long, default_value_t = 5)]
        samples: usize,
    },
    /// Single-owner write, independent subscriptions, replay and rebuild.
    WorkspaceResident {
        /// Compare real CLI processes on equivalent resident and offline roots.
        #[arg(long)]
        cli: bool,
        #[arg(long, default_value_t = 3)]
        samples: usize,
    },
    /// Single-root SQLite completion, dropped reply, reopen, retry and undo.
    WorkspaceCommit {
        #[arg(long, default_value_t = 3)]
        samples: usize,
    },
    /// Capture, verify, restore and re-open a SQLite root, including old revisions.
    WorkspaceRecovery {
        #[arg(long, default_value_t = 3)]
        samples: usize,
    },
    /// Full application with real sockets and process-wide read counters.
    Workspace {
        #[arg(long)]
        bin_dir: Option<PathBuf>,
        #[arg(long, default_value_t = 1024)]
        units: usize,
        #[arg(long, default_value_t = 5)]
        samples: usize,
        #[arg(long)]
        managed: bool,
    },
    /// Fresh load, warm snapshot, IPC and command process over the same WorkItems.
    WorkQuery {
        #[arg(long, default_value_t = 1024)]
        units: usize,
        #[arg(long, default_value_t = 5)]
        samples: usize,
    },
    /// Parallel readers, queued writers and independent owners.
    Runtime,
    /// Shared versus independent subscriber delivery.
    Delivery,
    /// Full versus incremental preflight.
    Commands,
    /// Background refresh with external edits.
    Refresh,
    /// Cold and hot daily reads.
    Daily,
    /// Page all blockers of a wide join.
    FanIn,
    /// Compare status-only edits with a complete dependency declaration.
    LiveGraph,
    /// Replace one direct dependency, cancel edits and replay patches in a live Vault.
    Dependencies,
    /// Time a complete Vault submission through its first subscriber and replay.
    Publication,
    /// Compare durable decisions, Markdown projection and recovery in isolated stores.
    CommitModels,
    /// Compare durable version streams, consumer lag, checkpoints and compaction.
    Authority {
        #[arg(long, default_value_t = 10_000)]
        versions: usize,
        #[arg(long, default_value_t = 256)]
        group: usize,
        #[arg(long, default_value_t = 1)]
        rounds: usize,
        #[arg(long, default_value = "all", value_parser=["all","sqlite","log","managed","open","sqlite-managed","sqlite-open","log-managed","log-open"])]
        filter: String,
    },
    /// Reopen after the writer exits without closing either store.
    AuthorityRecovery,
    /// Completion at increasing fan-in and fan-out.
    Completion,
    /// Per-item versus batch application stages with an independent oracle.
    BatchStages,
    /// Run the CLI pipeline under TMPDIR. Emit each observation as JSON.
    DoneBatch {
        #[arg(long)]
        bin_dir: Option<PathBuf>,
        #[arg(long, default_value_t = 3)]
        rounds: usize,
        #[arg(long, value_delimiter = ',', default_value = "4,16,64")]
        sizes: Vec<usize>,
    },
    /// Reopen a Vault across recovery strategies.
    Recovery,
    /// Compare watch evidence and full capture.
    Capture,
    /// Persistent change records after restart.
    Record,
    /// Interrupted multi-file publication.
    PlanRecovery,
    /// Independent Vault commits, sequential versus parallel.
    Partitions,
}

pub(crate) fn probe(root: &Path, package: &str, target: &[&str], name: &str) -> Result<()> {
    probe_with_env(root, package, target, name, &[])
}

fn probe_with_env(
    root: &Path,
    package: &str,
    target: &[&str],
    name: &str,
    settings: &[(&str, String)],
) -> Result<()> {
    let mut cmd = cargo(root);
    for (key, value) in settings {
        cmd.env(key, value);
    }
    cmd.args(["test", "--locked", "--release", "-p", package])
        .args(target)
        .args([
            "--",
            name,
            "--exact",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ]);
    eprintln!("+ {cmd:?}");
    let mut child = cmd.stdout(Stdio::piped()).spawn()?;
    use std::io::{BufRead, BufReader};
    let prefix = format!("test {name} ... ");
    let mut passed = false;
    let csv = name == "measure_independent_partitions";
    let mut rows = 0;
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line?;
        passed |= line.starts_with("test result: ok. 1 passed;");
        let data = line.strip_prefix(&prefix).unwrap_or(&line);
        if csv && data.starts_with("units_per_partition,") {
            println!("{data}");
        } else if (csv
            && data.as_bytes().first().is_some_and(u8::is_ascii_digit)
            && data.split(',').count() == 5)
            || (!csv
                && data.starts_with('{')
                && serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(data).is_ok())
        {
            println!("{data}");
            rows += 1;
        } else if !data.is_empty() {
            eprintln!("{data}");
        }
    }
    ensure!(
        child.wait()?.success() && passed && rows > 0,
        "expected one passing probe with observations for {name}"
    );
    Ok(())
}

pub(crate) fn measure(root: &Path, case: Case) -> Result<()> {
    report(root);
    eprintln!(
        "case={case:?} arch={} profile=release (unless supplied externally)",
        std::env::consts::ARCH
    );
    let name = match case {
        Case::ReleaseComparison {
            legacy,
            current,
            cold_dir,
            samples,
        } => {
            return p5::run(&legacy, &current, &cold_dir, samples);
        }
        Case::Workspace {
            bin_dir,
            units,
            samples,
            managed,
        } => {
            ensure!(
                (1..=100_000).contains(&units) && samples > 0,
                "expected 1..=100000 work items and at least one sample"
            );
            let bin = binaries(root, bin_dir, true)?;
            return crate::workspace_bench::run(&bin, units, samples, managed);
        }
        Case::WorkQuery { units, samples } => {
            return crate::native_query::run(root, units, samples);
        }
        Case::DoneBatch {
            bin_dir,
            rounds,
            sizes,
        } => {
            ensure!(
                rounds > 0 && !sizes.is_empty() && sizes.iter().all(|s| (1..=64).contains(s)),
                "rounds must be positive, sizes must be in 1..=64"
            );
            let bin = binaries(root, bin_dir, true)?;
            return crate::journeys::done_batch(&bin, rounds, &sizes);
        }
        Case::WorkspaceStages => "workspace-stages",
        Case::ScopeShell { samples, authority } => {
            ensure!(samples > 0, "expected at least one sample");
            if authority {
                return probe_with_env(
                    root,
                    "mcbtodo-application",
                    &["--test", "workspace_resident"],
                    "measure_workspace_authority",
                    &[("MCB_WORKSPACE_SAMPLES", samples.to_string())],
                );
            }
            return crate::journeys::shell::bench(&binaries(root, None, true)?, samples);
        }
        Case::WorkspaceBoard { samples, mcp } => {
            ensure!(samples > 0, "expected at least one sample");
            if mcp {
                return crate::journeys::mcp_board(&binaries(root, None, true)?, samples);
            }
            return probe_with_env(
                root,
                "mcbtodo-application",
                &["--test", "workspace_resident"],
                "measure_workspace_board",
                &[("MCB_WORKSPACE_SAMPLES", samples.to_string())],
            );
        }
        Case::WorkspaceResident { samples, cli } => {
            ensure!(samples > 0, "expected at least one sample");
            if cli {
                return crate::journeys::resident_cli(&binaries(root, None, true)?, samples);
            }
            return probe_with_env(
                root,
                "mcbtodo-application",
                &["--test", "workspace_resident"],
                "measure_workspace_resident",
                &[("MCB_WORKSPACE_SAMPLES", samples.to_string())],
            );
        }
        Case::WorkspaceCommit { samples } | Case::WorkspaceRecovery { samples } => {
            ensure!(samples > 0, "expected at least one sample");
            return probe_with_env(
                root,
                "mcbtodo-application",
                &["--test", "workspace_bench"],
                if matches!(case, Case::WorkspaceRecovery { .. }) {
                    "measure_workspace_recovery"
                } else {
                    "measure_workspace_commit"
                },
                &[("MCB_WORKSPACE_SAMPLES", samples.to_string())],
            );
        }
        Case::Runtime => "runtime",
        Case::Delivery => "delivery",
        Case::Commands => "commands",
        Case::Refresh => "refresh",
        Case::Daily => "daily",
        Case::FanIn => "fan-in",
        Case::LiveGraph => {
            return run(cargo(root).args([
                "run",
                "--release",
                "--locked",
                "-p",
                "mcbtodo-meros-adapter",
                "--example",
                "live_graph",
            ]));
        }
        Case::Dependencies => "dependencies",
        Case::Publication => "publication",
        Case::CommitModels => {
            return run(cargo(root).args([
                "bench",
                "--locked",
                "-p",
                "mcbtodo-vault",
                "--bench",
                "commit_models",
                "--",
                "measure",
            ]));
        }
        Case::Authority {
            versions,
            group,
            rounds,
            filter,
        } => {
            ensure!(
                versions > 0 && rounds > 0 && (1..=256).contains(&group),
                "expected positive versions and rounds and group in 1..=256"
            );
            return probe_with_env(
                root,
                "mcbtodo-vault",
                &["--lib"],
                "authority::continuous::measure",
                &[
                    ("MCB_AUTHORITY_VERSIONS", versions.to_string()),
                    ("MCB_AUTHORITY_GROUP", group.to_string()),
                    ("MCB_AUTHORITY_ROUNDS", rounds.to_string()),
                    ("MCB_AUTHORITY_FILTER", filter),
                ],
            );
        }
        Case::AuthorityRecovery => {
            return vault(root, "authority::recovery_bench::measure_recovery");
        }
        Case::Completion => "completion",
        Case::BatchStages => "batch-stages",
        Case::Partitions => {
            return probe(
                root,
                "mcbtodo-application",
                &["--test", "concurrent_views"],
                "measure_independent_partitions",
            );
        }
        Case::Recovery => return vault(root, "session::recovery::restart_cost"),
        Case::Capture => return vault(root, "session::experiments::capture_cost"),
        Case::Record => return vault(root, "session::record::record_restart"),
        Case::PlanRecovery => {
            return vault(
                root,
                "persistence::plan::publication::tests::measure_plan_recovery",
            );
        }
    };
    run(cargo(root).args([
        "bench",
        "--locked",
        "-p",
        "mcbtodo-application",
        "--bench",
        "runtime",
        "--",
        name,
    ]))
}

fn vault(root: &Path, name: &str) -> Result<()> {
    probe(root, "mcbtodo-vault", &["--lib"], name)
}
