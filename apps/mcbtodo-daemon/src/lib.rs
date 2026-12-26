//! Linux workspace service for the mcbtodo executable.
#![cfg(target_os = "linux")]

mod endpoint;
#[cfg(test)]
#[path = "../tests/support/fixture.rs"]
mod fixture;
mod notifications;
mod runtime;
mod scheduler;
mod server;
mod service;
mod timer;
mod worker_process;
mod worker_supervisor;
#[cfg(feature = "meros-graph")]
mod workspace;

use anyhow::Result;
use clap::Parser;
use std::path::Path;

use mcbtodo_platform::WorkerSlots;

#[cfg(test)]
const TEST_OPTIONS: runtime::RuntimeOptions = runtime::RuntimeOptions {
    worker_slots: WorkerSlots::MIN,
    #[cfg(feature = "meros-graph")]
    managed_writes: false,
};

#[derive(Parser, Default)]
pub struct Serve {
    /// Serve until the interactive client closes its control pipe.
    #[arg(long, hide = true)]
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
    #[cfg(feature = "meros-graph")]
    #[arg(long)]
    managed_writes: bool,
    /// Also accept ticket-authenticated TLS connections to this SQLite workspace.
    #[cfg(feature = "meros-graph")]
    #[arg(long, value_name = "IP:PORT", requires_all = ["tls_cert", "tls_key"])]
    listen: Option<std::net::SocketAddr>,
    /// PEM server certificate chain, leaf first.
    #[cfg(feature = "meros-graph")]
    #[arg(long, value_name = "CERT-CHAIN.PEM", requires = "listen")]
    tls_cert: Option<std::path::PathBuf>,
    /// PEM private key, readable only by the service account.
    #[cfg(feature = "meros-graph")]
    #[arg(long, value_name = "PRIVATE-KEY.PEM", requires = "listen")]
    tls_key: Option<std::path::PathBuf>,
}

impl Serve {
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
                eprintln!("mcbtodo serve: using {limit} Worker slot: {error:#}");
                limit
            }
        }
    }
}

// A missing selection or a different on-disk contract needs a human decision.
// A login service must not keep restarting against the same unusable root.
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

pub fn install_service() -> Result<()> {
    service::install(mcbtodo_platform::WorkspacePaths::discover()?.home_dir())
}

fn require_control_pipe() -> Result<()> {
    use rustix::fs::{FsWord, OFlags, fcntl_getfl, fstatfs};

    // An anonymous pipe has exactly the lifetime of its writers. A named FIFO
    // can be reopened by an unrelated process and keep the owner alive.
    const PIPEFS_MAGIC: FsWord = 0x5049_5045; // linux/magic.h
    let input = std::io::stdin();
    let flags = fcntl_getfl(&input)?;
    anyhow::ensure!(
        fstatfs(&input)?.f_type == PIPEFS_MAGIC
            && flags & (OFlags::ACCMODE | OFlags::NONBLOCK | OFlags::PATH) == OFlags::RDONLY,
        "--attached requires a blocking, read-only control pipe on stdin"
    );
    Ok(())
}

impl Serve {
    /// The service owns this process. Exit 78 prevents login restart loops on invalid roots.
    pub fn run(self, vault: Option<&Path>) -> Result<()> {
        if self.attached {
            anyhow::ensure!(vault.is_some(), "--attached requires --vault PATH");
            require_control_pipe()?;
        }
        let paths = mcbtodo_platform::WorkspacePaths::discover()?;
        let selected = selected_root(&paths, vault).unwrap_or_else(|error| {
            eprintln!(
                "mcbtodo serve: {error:#}. Check mcbtodo doctor or mcbtodo-desktop --choose."
            );
            std::process::exit(78);
        });
        if let Some(root) = selected {
            #[cfg(feature = "meros-graph")]
            {
                anyhow::ensure!(
                    self.worker_slots.is_none() && !self.managed_writes,
                    "worker and Markdown audit flags do not apply to SQLite workspaces"
                );
                let result = workspace::run(&paths, &root, &self);
                if self.attached
                    && let Err(error) = &result
                    && error.is::<endpoint::StateLockBusy>()
                {
                    // The launcher may wait for the lock holder to start
                    // listening. All other startup failures are definitive.
                    eprintln!("mcbtodo serve: {error:#}");
                    std::process::exit(mcbtodo_platform::service::ATTACHED_LOCK_BUSY);
                }
                return result;
            }
            #[cfg(not(feature = "meros-graph"))]
            anyhow::bail!(
                "SQLite workspace {} requires the meros-graph feature",
                root.display()
            );
        }
        #[cfg(feature = "meros-graph")]
        anyhow::ensure!(
            self.listen.is_none(),
            "--listen requires a SQLite workspace"
        );
        if !paths.vault_root().try_exists()? && !paths.config_path().try_exists()? {
            eprintln!(
                "No workspace yet. Open mcbtodo-desktop or run mcbtodo workspace init NAME before starting the service."
            );
            return Ok(());
        }
        let options = self.runtime_options(&paths);
        server::Server::open(paths, options)?.run()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_platform::WorkspacePaths;

    #[test]
    fn tls_requires_a_listener_and_both_pem_files() -> Result<()> {
        let flags = [
            ["--listen", "127.0.0.1:9443"],
            ["--tls-cert", "chain.pem"],
            ["--tls-key", "key.pem"],
        ];
        for mask in 0..8 {
            let mut args = vec!["mcbtodo serve"];
            for (index, pair) in flags.iter().enumerate() {
                if mask & (1 << index) != 0 {
                    args.extend_from_slice(pair);
                }
            }
            let supported = mask == 0 || (cfg!(feature = "meros-graph") && mask == 7);
            assert_eq!(Serve::try_parse_from(&args).is_ok(), supported, "{args:?}");
        }
        #[cfg(feature = "meros-graph")]
        assert!(Serve::try_parse_from(["mcbtodo serve"])?.listen.is_none());
        Ok(())
    }

    #[test]
    fn managed_writes_require_an_explicit_flag_and_meros() -> Result<()> {
        let managed = Serve::try_parse_from(["mcbtodo serve", "--managed-writes"]);
        #[cfg(feature = "meros-graph")]
        {
            let home = tempfile::tempdir()?;
            let paths = WorkspacePaths::from_home(home.path().to_owned());
            let defaults = Serve::try_parse_from(["mcbtodo serve"])?;
            assert!(!defaults.runtime_options(&paths).managed_writes);
            assert!(managed?.runtime_options(&paths).managed_writes);
            assert!(
                Serve::try_parse_from(["mcbtodo serve", "--managed-writes", "install-service"])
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
        let default_args = Serve::try_parse_from(["mcbtodo serve"])?;
        assert_eq!(default_args.worker_limit(&paths), 1);

        paths.initialize_config()?;
        std::fs::write(paths.config_path(), "worker_slots = 3\n")?;
        assert_eq!(default_args.worker_limit(&paths), 3);
        let override_args = Serve::try_parse_from(["mcbtodo serve", "--worker-slots", "2"])?;
        assert_eq!(override_args.worker_limit(&paths), 2);

        std::fs::write(paths.config_path(), "worker_slots = 5\n")?;
        assert!(paths.load_config().is_err());
        assert_eq!(default_args.worker_limit(&paths), 1);
        assert_eq!(override_args.worker_limit(&paths), 2);
        assert!(Serve::try_parse_from(["mcbtodo serve", "--worker-slots", "5"]).is_err());
        Ok(())
    }
}
