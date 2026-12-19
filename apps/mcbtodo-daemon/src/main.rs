#[cfg(target_os = "linux")]
mod endpoint;
#[cfg(all(test, target_os = "linux"))]
#[path = "../tests/support/fixture.rs"]
mod fixture;
#[cfg(target_os = "linux")]
mod notifications;
#[cfg(target_os = "linux")]
mod runtime;
#[cfg(target_os = "linux")]
mod scheduler;
#[cfg(target_os = "linux")]
mod server;
#[cfg(target_os = "linux")]
mod service;
#[cfg(target_os = "linux")]
mod timer;
#[cfg(target_os = "linux")]
mod worker_process;
#[cfg(target_os = "linux")]
mod worker_supervisor;
#[cfg(all(target_os = "linux", feature = "meros-graph"))]
mod workspace;

use anyhow::Result;
use clap::{Parser, Subcommand};
use mcbtodo_platform::WorkerSlots;

#[cfg(all(test, target_os = "linux"))]
const TEST_OPTIONS: runtime::RuntimeOptions = runtime::RuntimeOptions {
    worker_slots: WorkerSlots::MIN,
    #[cfg(feature = "meros-graph")]
    managed_writes: false,
};

#[derive(Parser)]
#[command(
    version,
    about = "Run the local mcbtodo workspace daemon",
    args_conflicts_with_subcommands = true
)]
struct Args {
    /// Serve one SQLite workspace. A managed default root is detected automatically.
    #[cfg(target_os = "linux")]
    #[arg(long, value_name = "PATH")]
    vault: Option<std::path::PathBuf>,
    /// Serve until the interactive client closes its control pipe.
    #[cfg(target_os = "linux")]
    #[arg(long, requires = "vault", hide = true)]
    attached: bool,
    /// Override the Worker limit in config.toml (default: 1).
    #[arg(
        long,
        value_parser = clap::value_parser!(u8)
            .range(i64::from(WorkerSlots::MIN)..=i64::from(WorkerSlots::MAX))
    )]
    worker_slots: Option<u8>,
    /// Skip per-file checks between audits. Only use when all writes go through this daemon.
    /// External edits can be missed until the next audit.
    #[cfg(all(target_os = "linux", feature = "meros-graph"))]
    #[arg(long)]
    managed_writes: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Install a systemd user unit for this executable without starting it (Linux).
    InstallService,
}

#[cfg(target_os = "linux")]
impl Args {
    fn runtime_options(&self, paths: &mcbtodo_platform::WorkspacePaths) -> runtime::RuntimeOptions {
        runtime::RuntimeOptions {
            worker_slots: self.worker_limit(paths),
            #[cfg(feature = "meros-graph")]
            managed_writes: self.managed_writes,
        }
    }

    fn worker_limit(&self, paths: &mcbtodo_platform::WorkspacePaths) -> u8 {
        if let Some(limit) = self.worker_slots {
            return limit;
        }
        match paths.load_optional_config() {
            Ok(config) => config.unwrap_or_default().worker_slots.get(),
            Err(error) => {
                let limit = WorkerSlots::DEFAULT.get();
                eprintln!("mcbtodo-daemon: using {limit} Worker slot: {error:#}");
                limit
            }
        }
    }
}

// A missing selection or a different on-disk contract needs a human decision.
// A login service must not keep restarting against the same unusable root.
#[cfg(target_os = "linux")]
fn selected_root(
    paths: &mcbtodo_platform::WorkspacePaths,
    requested: Option<&std::path::Path>,
) -> Result<Option<std::path::PathBuf>> {
    let root = mcbtodo_vault::location::resolve(paths, requested)?;
    if requested.is_some() || mcbtodo_vault::is_workspace(&root)? {
        mcbtodo_vault::workspace::workspace_id(&root)?;
        return Ok(Some(root));
    }
    Ok(None)
}

fn main() -> Result<()> {
    let args = Args::parse();
    #[cfg(target_os = "linux")]
    {
        let paths = mcbtodo_platform::WorkspacePaths::discover()?;
        match args.command {
            Some(Command::InstallService) => service::install(paths.home_dir()),
            None => {
                let selected =
                    selected_root(&paths, args.vault.as_deref()).unwrap_or_else(|error| {
                        eprintln!(
                            "mcbtodo-daemon: {error:#}. Check mcb doctor or mcbtodo-gui --choose."
                        );
                        std::process::exit(78);
                    });
                if let Some(root) = selected {
                    #[cfg(feature = "meros-graph")]
                    {
                        anyhow::ensure!(
                            args.worker_slots.is_none() && !args.managed_writes,
                            "worker and Markdown audit flags do not apply to SQLite workspaces"
                        );
                        return workspace::run(&paths, &root, args.attached);
                    }
                    #[cfg(not(feature = "meros-graph"))]
                    anyhow::bail!(
                        "SQLite workspace {} requires the meros-graph feature",
                        root.display()
                    );
                }
                if !paths.vault_root().try_exists()? && !paths.config_path().try_exists()? {
                    eprintln!(
                        "No workspace yet. Open mcbtodo-gui or run mcb workspace init NAME before starting the service."
                    );
                    return Ok(());
                }
                let options = args.runtime_options(&paths);
                server::Server::open(paths, options)?.run()
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = args;
        anyhow::bail!("mcbtodo-daemon requires Linux");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use mcbtodo_platform::WorkspacePaths;

    #[test]
    fn managed_writes_require_an_explicit_flag_and_meros() -> Result<()> {
        let managed = Args::try_parse_from(["mcbtodo-daemon", "--managed-writes"]);
        #[cfg(feature = "meros-graph")]
        {
            let home = tempfile::tempdir()?;
            let paths = WorkspacePaths::from_home(home.path().to_owned());
            let defaults = Args::try_parse_from(["mcbtodo-daemon"])?;
            assert!(!defaults.runtime_options(&paths).managed_writes);
            assert!(managed?.runtime_options(&paths).managed_writes);
            assert!(
                Args::try_parse_from(["mcbtodo-daemon", "--managed-writes", "install-service"])
                    .is_err()
            );
        }
        #[cfg(not(feature = "meros-graph"))]
        assert!(managed.is_err());
        Ok(())
    }

    #[test]
    fn daemon_prefers_cli_worker_slots_to_the_saved_limit() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let default_args = Args::try_parse_from(["mcbtodo-daemon"])?;
        assert_eq!(default_args.worker_limit(&paths), 1);

        paths.initialize_config()?;
        std::fs::write(paths.config_path(), "worker_slots = 3\n")?;
        assert_eq!(default_args.worker_limit(&paths), 3);
        let override_args = Args::try_parse_from(["mcbtodo-daemon", "--worker-slots", "2"])?;
        assert_eq!(override_args.worker_limit(&paths), 2);

        std::fs::write(paths.config_path(), "worker_slots = 5\n")?;
        assert!(paths.load_config().is_err());
        assert_eq!(default_args.worker_limit(&paths), 1);
        assert_eq!(override_args.worker_limit(&paths), 2);
        assert!(Args::try_parse_from(["mcbtodo-daemon", "--worker-slots", "5"]).is_err());
        Ok(())
    }
}
