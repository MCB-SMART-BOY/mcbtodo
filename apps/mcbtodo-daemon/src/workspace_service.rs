//! Owns the default Vault's watcher and validated snapshot on the daemon loop.

use std::time::Duration;

use anyhow::{Context, Result};
use mcbtodo_application::{ReminderSummary, VaultCommands, project_reminders};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::VaultWatchStatus;
use mcbtodo_vault::{Vault, VaultWatcher};
use uuid::Uuid;

const VAULT_WATCH_POLL: Duration = Duration::from_secs(1);

pub struct WorkspaceService {
    paths: WorkspacePaths,
    watcher: Option<VaultWatcher>,
    watch_version: Uuid,
    snapshot: Option<PublishedSnapshot>,
    last_error: Option<String>,
}

struct PublishedSnapshot {
    // Retain the validated Vault with its derived definitions. IPC queries
    // deliberately load current Markdown for read-after-write consistency.
    _vault: Vault,
    reminders: Vec<ReminderSummary>,
    generation: u64,
}

impl PublishedSnapshot {
    fn load(paths: &WorkspacePaths, generation: u64) -> Result<Self> {
        let config = paths
            .load_config()
            .context("loading workspace configuration")?;
        let root = paths.vault_root();
        let vault = Vault::load(&root, config.timezone)
            .with_context(|| format!("loading Vault at {}", root.display()))?;
        Ok(Self {
            reminders: project_reminders(&vault),
            _vault: vault,
            generation,
        })
    }
}

impl WorkspaceService {
    pub fn open(paths: WorkspacePaths) -> Self {
        // Register before the first load so edits during that load are watched.
        let watcher = match VaultWatcher::new(&paths.vault_root()) {
            Ok(watcher) => Some(watcher),
            Err(error) => {
                eprintln!("mcbtodo-daemon: Vault auto-validation unavailable: {error:#}");
                None
            }
        };
        let snapshot = match PublishedSnapshot::load(&paths, 0) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                eprintln!("mcbtodo-daemon: validating Vault: {error:#}");
                None
            }
        };
        Self {
            paths,
            watcher,
            watch_version: Uuid::new_v4(),
            snapshot,
            last_error: None,
        }
    }

    pub fn paths(&self) -> &WorkspacePaths {
        &self.paths
    }

    pub fn commands(&self) -> Result<VaultCommands> {
        let config = self
            .paths
            .load_config()
            .context("loading workspace configuration")?;
        Ok(VaultCommands::new(self.paths.vault_root(), config.timezone))
    }

    pub fn wait_timeout(&self) -> Option<Duration> {
        self.watcher.as_ref().map(|_| VAULT_WATCH_POLL)
    }

    pub fn watch_status(&self) -> VaultWatchStatus {
        VaultWatchStatus {
            version: self.watch_version,
            watching: self.watcher.is_some(),
        }
    }

    pub fn reminder_snapshot(&self) -> (u64, &[ReminderSummary]) {
        self.snapshot
            .as_ref()
            .map(|snapshot| (snapshot.generation, snapshot.reminders.as_slice()))
            .unwrap_or((0, &[]))
    }

    pub fn tick(&mut self) {
        let Some(watcher) = &mut self.watcher else {
            return;
        };
        match watcher.changed() {
            Ok(false) => return,
            Ok(true) => {}
            Err(error) => {
                eprintln!("mcbtodo-daemon: Vault watcher stopped: {error:#}");
                self.watcher = None;
                return;
            }
        }
        // IPC subscribers must see failed validation and the subsequent repair.
        self.watch_version = Uuid::new_v4();
        let generation = self.reminder_snapshot().0.wrapping_add(1);
        match PublishedSnapshot::load(&self.paths, generation) {
            Ok(snapshot) => {
                self.snapshot = Some(snapshot);
                self.last_error = None;
            }
            Err(error) => {
                let message = format!("{error:#}");
                if self.last_error.as_ref() != Some(&message) {
                    eprintln!(
                        "mcbtodo-daemon: Vault reload rejected; retaining last valid snapshot: {message}"
                    );
                    self.last_error = Some(message);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "workspace_service_tests.rs"]
mod tests;
