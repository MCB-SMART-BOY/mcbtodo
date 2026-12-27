mod agents;
#[cfg(target_os = "linux")]
mod android_device;
mod engineering;
mod package;
#[cfg(any(target_os = "macos", windows))]
mod portable_dist;
mod release;
#[cfg(target_os = "linux")]
mod runner;

#[cfg(target_os = "linux")]
mod bench;
#[cfg(target_os = "linux")]
mod client_dist;
#[cfg(target_os = "linux")]
mod clients;
#[cfg(target_os = "linux")]
mod cluster;
#[cfg(target_os = "linux")]
mod codex_probe;
#[cfg(target_os = "linux")]
mod example;
#[cfg(target_os = "linux")]
mod journeys;
#[cfg(target_os = "linux")]
mod linux_dist;
#[cfg(target_os = "linux")]
mod native_query;
#[cfg(target_os = "linux")]
mod smoke;
#[cfg(target_os = "linux")]
mod systemd_smoke;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod upgrade;
#[cfg(target_os = "linux")]
mod workspace_bench;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use engineering::Profile;
use std::{env, path::PathBuf};

#[derive(Parser)]
#[command(about = "Development tasks for the mcbtodo workspace")]
struct Cli {
    #[command(subcommand)]
    command: Task,
}

#[cfg(any(target_os = "linux", target_os = "macos", windows))]
#[derive(clap::Args)]
#[group(required = true, multiple = false)]
struct Distribution {
    /// Verify a clean commit without retaining any release files.
    #[arg(long)]
    check: bool,
    /// Write a new directory of release files. Requires the exact version tag.
    #[arg(long)]
    out_dir: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Task {
    #[command(hide = true)]
    #[cfg(target_os = "linux")]
    ShellFixture { provider: String },
    /// Check routing, formatting, dependency boundaries and short contracts.
    Quick,
    /// Provision sandbox dependencies on disposable GitHub-hosted runners only.
    #[cfg(target_os = "linux")]
    SetupRunner {
        /// Only prepare Bubblewrap for isolated Android fixture checks.
        #[arg(long)]
        bubblewrap_only: bool,
    },
    /// Exercise a signed Android upgrade on a new, dedicated GitHub-hosted AVD.
    #[cfg(target_os = "linux")]
    AndroidDevice(android_device::Args),
    /// Verify the SDK sample, Android workspaces and isolated test keyboard on Linux.
    #[cfg(target_os = "linux")]
    CheckClients,
    /// Verify core and SDK contracts locally.
    Verify,
    /// Native CI with separate minimal build, daily and MCP journeys on Linux.
    Ci,
    /// Run an explicit release workload.
    #[cfg(target_os = "linux")]
    Bench {
        #[command(subcommand)]
        case: bench::Case,
    },
    /// Build, package, extract and test the actual native archive. No upload.
    #[cfg(target_os = "linux")]
    ReleaseCheck {
        #[arg(long)]
        out_dir: Option<PathBuf>,
        #[arg(long)]
        sandbox: bool,
    },
    /// Build and verify the native core and SDK release.
    #[cfg(target_os = "linux")]
    LinuxDist(Distribution),
    /// Package only the tagged core as native DEB and RPM files.
    #[cfg(target_os = "linux")]
    CorePackages(linux_dist::CorePackages),
    /// Rebuild the tagged runtime at the next patch for private upgrade tests only.
    #[cfg(target_os = "linux")]
    CoreUpgradeFixture(linux_dist::CorePackages),
    /// Combine two verified releases into one versioned, portable tar archive.
    #[cfg(target_os = "linux")]
    SuiteDist(linux_dist::Suite),
    /// Rehearse a clean install, upgrade and rollback in temporary homes.
    #[cfg(target_os = "linux")]
    UpgradeRehearsal {
        #[arg(long)]
        old_bin_dir: PathBuf,
        #[arg(long)]
        old_unit: PathBuf,
        #[arg(long)]
        archive: PathBuf,
    },
    /// Exercise one SQLite writer and a new reader in separate disposable homes.
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    UpgradeHistory(upgrade::history::Options),
    /// Rehearse Markdown journal upgrades, historical restores and optional daily operations.
    #[cfg(target_os = "linux")]
    MarkdownHistory(upgrade::markdown_history::Options),
    /// Build, extract and exercise the native offline client distribution.
    #[cfg(any(target_os = "macos", windows))]
    PortableDist(Distribution),
    /// Check both Arch recipes or pin them to verified release files.
    #[cfg(target_os = "linux")]
    Aur {
        /// Directory with core source, both Linux core archives, provenance records and checksums.
        #[arg(long)]
        pin: Option<PathBuf>,
        #[arg(long)]
        build: bool,
    },
    /// Generate a source archive at a clean, exact release tag.
    #[cfg(target_os = "linux")]
    SourceArchive {
        #[arg(long)]
        out_dir: Option<PathBuf>,
    },
    /// Print the publishable Cargo dependency order. Never uploads.
    PublishPlan {
        #[arg(long)]
        from: Option<String>,
    },
    /// Compare daily CLI, restart and projection results in disposable homes.
    #[cfg(target_os = "linux")]
    Replay {
        /// Trusted baseline mcbtodo executable, relative to the workspace or absolute.
        #[arg(long)]
        baseline: PathBuf,
        /// Trusted current executable. By default build this checkout with --locked.
        #[arg(long)]
        candidate: Option<PathBuf>,
    },
    /// Exercise isolated Linux workspaces with matching binaries.
    Smoke {
        #[command(subcommand)]
        case: Option<Scenario>,
        /// Use explicit artifacts instead of building the current checkout.
        #[arg(long, global = true)]
        bin_dir: Option<PathBuf>,
        /// Require Bubblewrap and Nushell for the workspace case.
        #[arg(long, global = true)]
        sandbox: bool,
    },
    /// Replay the historical workflow and Vault fixture in temporary homes.
    #[cfg(target_os = "linux")]
    SmokeWorkflowHistory {
        /// Directory of the binaries being checked.
        #[arg(long)]
        bin_dir: Option<PathBuf>,
        /// Optionally create the waiting run with the baseline binaries first.
        #[arg(long)]
        baseline_bin_dir: Option<PathBuf>,
    },
    /// Run versioned Actions through CLI, Daemon, and a disposable Vault.
    #[cfg(target_os = "linux")]
    SmokeActionRegistry {
        #[arg(long)]
        bin_dir: Option<PathBuf>,
    },
    /// Rebuild and replay the offline Case 4 research workflow twice.
    #[cfg(target_os = "linux")]
    SmokeWorkflowCase4 {
        #[arg(long)]
        bin_dir: Option<PathBuf>,
        /// New directory for observations and process output.
        #[arg(long)]
        out_dir: PathBuf,
    },
    /// Kill and restart a crash-enabled debug Daemon at each Task effect boundary.
    #[cfg(target_os = "linux")]
    SmokeEffectReceipts {
        #[arg(long)]
        bin_dir: Option<PathBuf>,
    },
    /// Exercise Inbox triage across CLI, MCP, TUI and backup/restore.
    #[cfg(target_os = "linux")]
    SmokeVaultJourney {
        /// Directory of the binaries being checked.
        #[arg(long)]
        bin_dir: Option<PathBuf>,
        /// Optional directory of older binaries used to create the pending queue.
        #[arg(long)]
        baseline_bin_dir: Option<PathBuf>,
    },
    /// Compare frozen WorkItem queries across CLI, MCP and local/daemon PTYs.
    #[cfg(target_os = "linux")]
    SmokeWorkQuery {
        #[arg(long)]
        bin_dir: Option<PathBuf>,
    },
    /// Verify TUI reopen and timer recovery through a transient systemd user service.
    SmokeSystemd {
        /// Directory relative to the workspace root, or an absolute path.
        #[arg(long)]
        bin_dir: Option<PathBuf>,
    },
    /// Package and compile all publishable crates, then verify the archives. No upload.
    CrateCheck {
        /// Also run Cargo's workspace publish dry-run after archive verification.
        #[arg(long)]
        publish_dry_run: bool,
    },
    /// Recheck existing crate archives, including sources and Apache-2.0 metadata.
    VerifyCratePackages,
    /// Probe a trusted system Codex executable in an offline Linux namespace.
    #[cfg(target_os = "linux")]
    CodexProbe {
        /// Absolute path to the Codex executable, without a version manager shim.
        #[arg(long)]
        codex: PathBuf,
        /// Also verify the Workflow path using binaries in this directory.
        #[arg(long)]
        bin_dir: Option<PathBuf>,
    },
    #[cfg(target_os = "linux")]
    #[command(hide = true)]
    CodexFixture,
    /// Build the native Rust page-table workflow example.
    WorkflowExample {
        /// Destination directory relative to the workspace root, or an absolute path.
        #[arg(long)]
        out_dir: Option<PathBuf>,
        /// Build a version with a deliberately failing page-offset check.
        #[arg(long)]
        inject_failure: bool,
    },
    /// Prepare or launch a project agent harness with a selected workflow.
    Agent {
        #[command(subcommand)]
        command: agents::Task,
    },
}

#[derive(Subcommand)]
enum Scenario {
    /// Run ten guests and eleven users over native workspace TLS (ARM64 Linux).
    #[cfg(target_os = "linux")]
    Cluster,
    /// Scoped User sessions, delegation, provider changes, revocation and restart.
    Shell,
    /// Exercise the offline agent_acp and local_brief examples over ACP, stdin and a terminal.
    #[cfg(target_os = "linux")]
    Agents {
        #[arg(long)]
        acp: PathBuf,
        #[arg(long)]
        brief: PathBuf,
    },
    /// Drive installed Codex and OpenCode against local deterministic model responses.
    Native,
    /// SQLite root, two civil days, retry after a killed daemon, replay and undo.
    Resident,
    /// Test a standalone Rust consumer against a live service and a lost reply.
    Sdk,
    /// Workspace, clients, workflows and recovery.
    Workspace,
    /// Empty workspace to planning, completion, restart and transfer.
    Daily,
    /// Agent protocol, approval and partial adoption.
    Mcp {
        #[arg(long)]
        codex: Option<PathBuf>,
    },
    /// Drive a real terminal through a pseudo-terminal.
    Tui,
    /// Exercise a real overflowing Linux watcher queue.
    Overflow,
}

fn main() -> Result<()> {
    #[cfg(target_os = "linux")]
    if let Some(result) = cluster::guest_entry() {
        return result;
    }
    let mut args = std::env::args_os().collect::<Vec<_>>();
    #[cfg(target_os = "linux")]
    if args.len() == 2 {
        // The fault fixture runs the same supervisor with a deliberately
        // malformed peer, without any production executable override.
        if args[1] == "--fixture-daemon" {
            smoke::ensure_fixture_home()?;
            return mcbtodo_daemon::Serve::default().run(None);
        }
        if args[1] == "--internal-worker" && std::env::var_os("MCBTODO_PARENT_PID").is_some() {
            smoke::ensure_fixture_home()?;
            return smoke::worker_fixture();
        }
    }
    if (args.len() == 2 && args[1] == "list")
        || (args.len() == 3 && (args[1] == "bench" || args[1] == "smoke") && args[2] == "--list")
    {
        *args.last_mut().unwrap() = "--help".into();
    }
    let cli = Cli::parse_from(args);
    #[cfg(target_os = "linux")]
    if let Task::ShellFixture { ref provider } = cli.command {
        return journeys::shell::fixture(provider);
    }
    #[cfg(target_os = "linux")]
    if let Task::CodexFixture = cli.command {
        return codex_probe::run_fixture();
    }
    let cwd = env::current_dir()?;
    let root = cwd
        .ancestors()
        .find(|path| path.join("Cargo.toml").is_file() && path.join("xtask/Cargo.toml").is_file())
        .context("run cargo xtask from the mcbtodo workspace or a subdirectory")?;
    #[cfg(target_os = "linux")]
    let output = |dir: Option<PathBuf>, sub: &str| -> Result<PathBuf> {
        match dir {
            Some(path) => Ok(root.join(path)),
            None => Ok(engineering::target(root)?.join(sub)),
        }
    };
    #[cfg(target_os = "linux")]
    let bins = |dir, release| engineering::binaries(root, dir, release);
    match cli.command {
        #[cfg(target_os = "linux")]
        Task::ShellFixture { provider } => journeys::shell::fixture(&provider),
        #[cfg(target_os = "linux")]
        Task::SetupRunner { bubblewrap_only } => runner::setup(bubblewrap_only),
        #[cfg(target_os = "linux")]
        Task::AndroidDevice(args) => android_device::run(args),
        #[cfg(target_os = "linux")]
        Task::CheckClients => clients::check(root),
        Task::Quick => engineering::verify(root, Profile::Quick),
        Task::Verify => engineering::verify(root, Profile::Verify),
        Task::Ci => engineering::verify(root, Profile::Ci),
        Task::PublishPlan { from } => package::publish_plan(root, from.as_deref()),
        #[cfg(target_os = "linux")]
        Task::Replay {
            baseline,
            candidate,
        } => journeys::replay::compare(root, &baseline, candidate.as_deref()),
        #[cfg(target_os = "linux")]
        Task::UpgradeRehearsal {
            old_bin_dir,
            old_unit,
            archive,
        } => upgrade::run(&old_bin_dir, &old_unit, &archive),
        #[cfg(any(target_os = "linux", target_os = "macos", windows))]
        Task::UpgradeHistory(options) => options.run(root),
        #[cfg(target_os = "linux")]
        Task::MarkdownHistory(options) => options.run(root),
        #[cfg(target_os = "linux")]
        Task::Bench { case } => bench::measure(root, case),
        #[cfg(target_os = "linux")]
        Task::ReleaseCheck { out_dir, sandbox } => {
            package::release_check(root, &output(out_dir, "dist")?, sandbox)
        }
        #[cfg(target_os = "linux")]
        Task::SuiteDist(options) => options.build(root),
        #[cfg(target_os = "linux")]
        Task::CorePackages(options) => options.build(root),
        #[cfg(target_os = "linux")]
        Task::CoreUpgradeFixture(options) => options.upgrade_fixture(root),
        #[cfg(target_os = "linux")]
        Task::LinuxDist(options) => release::distribute(root, options.out_dir.as_deref()),
        #[cfg(any(target_os = "macos", windows))]
        Task::PortableDist(options) => release::distribute(root, options.out_dir.as_deref()),
        #[cfg(target_os = "linux")]
        Task::Aur { build, pin } => package::aur(root, build, pin.as_deref()),
        #[cfg(target_os = "linux")]
        Task::SourceArchive { out_dir } => package::source_archive(root, &output(out_dir, "dist")?),
        #[cfg(target_os = "linux")]
        Task::Smoke {
            case,
            bin_dir,
            sandbox,
        } => {
            let case = case.unwrap_or(Scenario::Workspace);
            anyhow::ensure!(
                !sandbox || matches!(case, Scenario::Workspace),
                "--sandbox requires the workspace case"
            );
            if matches!(case, Scenario::Overflow) {
                anyhow::ensure!(
                    bin_dir.is_none(),
                    "overflow uses a private test hook, not --bin-dir"
                );
                return bench::probe(
                    root,
                    "mcbtodo-vault",
                    &["--lib"],
                    "session::experiments::overflow_rebuild",
                );
            }
            let bin = bins(bin_dir, true)?;
            match case {
                Scenario::Workspace => smoke::run(root, &bin, sandbox),
                Scenario::Cluster => cluster::run(&bin),
                Scenario::Resident => journeys::resident(&bin),
                Scenario::Sdk => journeys::sdk(root, &bin),
                Scenario::Shell => journeys::shell::run(&bin),
                Scenario::Agents { acp, brief } => {
                    journeys::native::agents::run(&bin, &acp, &brief)
                }
                Scenario::Native => journeys::native::run(&bin),
                Scenario::Daily => journeys::daily(&bin),
                Scenario::Tui => journeys::tui(&bin),
                Scenario::Mcp { codex } => journeys::mcp(&bin, codex.as_deref()),
                Scenario::Overflow => unreachable!(),
            }
        }
        #[cfg(not(target_os = "linux"))]
        Task::Smoke { .. } => anyhow::bail!("workspace smoke requires Linux"),
        #[cfg(target_os = "linux")]
        Task::SmokeWorkflowHistory {
            bin_dir,
            baseline_bin_dir,
        } => smoke::workflow_history(
            root,
            &bins(bin_dir, false)?,
            baseline_bin_dir.map(|dir| root.join(dir)).as_deref(),
        ),
        #[cfg(target_os = "linux")]
        Task::SmokeActionRegistry { bin_dir } => {
            smoke::action_registry(root, &bins(bin_dir, false)?)
        }
        #[cfg(target_os = "linux")]
        Task::SmokeWorkflowCase4 { bin_dir, out_dir } => {
            smoke::workflow_case4(root, &bins(bin_dir, false)?, &root.join(out_dir))
        }
        #[cfg(target_os = "linux")]
        Task::SmokeEffectReceipts { bin_dir } => {
            smoke::effect_receipts(root, &engineering::effect_programs(root, bin_dir)?)
        }
        #[cfg(target_os = "linux")]
        Task::SmokeVaultJourney {
            bin_dir,
            baseline_bin_dir,
        } => smoke::vault_journey(
            root,
            &bins(bin_dir, false)?,
            baseline_bin_dir.map(|dir| root.join(dir)).as_deref(),
        ),
        #[cfg(target_os = "linux")]
        Task::SmokeWorkQuery { bin_dir } => smoke::work_query(root, &bins(bin_dir, false)?),
        #[cfg(target_os = "linux")]
        Task::SmokeSystemd { bin_dir } => systemd_smoke::run(root, &bins(bin_dir, true)?),
        #[cfg(not(target_os = "linux"))]
        Task::SmokeSystemd { .. } => anyhow::bail!("smoke-systemd requires a Linux user manager"),
        Task::CrateCheck { publish_dry_run } => package::crate_check(root, publish_dry_run),
        Task::VerifyCratePackages => package::verify_crate_packages(root),
        #[cfg(target_os = "linux")]
        Task::CodexProbe { codex, bin_dir } => {
            let bin_dir = bin_dir.map(|path| root.join(path));
            codex_probe::run(&codex, bin_dir.as_deref())
        }
        #[cfg(target_os = "linux")]
        Task::CodexFixture => unreachable!("fixture dispatched before workspace discovery"),
        #[cfg(target_os = "linux")]
        Task::WorkflowExample {
            out_dir,
            inject_failure,
        } => {
            let graph =
                example::build(root, &output(out_dir, "examples/workflow")?, inject_failure)?;
            println!("{}", graph.display());
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        Task::WorkflowExample { .. } => {
            anyhow::bail!("the sandbox workflow example requires Linux")
        }
        Task::Agent { command } => agents::run(root, command),
    }
}
