//! Owns the default Vault's watcher, validated snapshot, and query snapshot cache on the daemon loop.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result};
use chrono_tz::Tz;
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
    query_cache: Arc<QueryCache>,
    last_error: Option<String>,
}

struct PublishedSnapshot {
    // Retain the validated Vault with its derived definitions.
    _vault: Arc<Vault>,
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
        let reminders = project_reminders(&vault);
        Ok(Self {
            reminders,
            _vault: Arc::new(vault),
            generation,
        })
    }
}

/// Shared read-only WorkItem query snapshot cache for the daemon connection lane.
///
/// Uses an immediate (non-debounced) inotify watcher plus explicit write invalidation
/// so hot WorkItem queries reuse the validated in-memory `Vault` while external edits,
/// Daemon writes, and invalid Vault states are observed on the very next query.
pub struct QueryCache {
    paths: WorkspacePaths,
    state: Mutex<QueryCacheState>,
}

struct QueryCacheState {
    watcher: Option<VaultWatcher>,
    snapshot: Option<Arc<Vault>>,
    dirty: bool,
    generation: u64,
    #[cfg(test)]
    loads: u64,
}

impl QueryCache {
    fn open(
        paths: WorkspacePaths,
        mut watcher: Option<VaultWatcher>,
        initial: Option<Arc<Vault>>,
    ) -> Arc<Self> {
        let mut snapshot = None;
        let mut dirty = true;
        if let (Some(vault), Some(watch)) = (initial, watcher.as_mut()) {
            match watch.drain_immediate() {
                Ok(false) => {
                    snapshot = Some(vault);
                    dirty = false;
                }
                Ok(true) => {}
                Err(error) => {
                    eprintln!("mcbtodo-daemon: query snapshot watcher unavailable: {error:#}");
                    watcher = None;
                }
            }
        }
        Arc::new(Self {
            paths,
            state: Mutex::new(QueryCacheState {
                watcher,
                snapshot,
                dirty,
                generation: 0,
                #[cfg(test)]
                loads: 0,
            }),
        })
    }

    pub fn invalidate(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.generation = state.generation.wrapping_add(1);
        state.dirty = true;
        state.snapshot = None;
    }

    /// Return the current validated Vault snapshot.
    ///
    /// `QueryWorkItems` evaluates all calendar/date rules using the caller's
    /// `QueryContext` timezone rather than `Vault::timezone`, so one validated
    /// snapshot serves queries across any requested timezone as long as the
    /// underlying Vault files have not changed.
    pub fn snapshot(&self, timezone: Tz) -> Result<Arc<Vault>> {
        let load_gen = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut watch_dirty = false;
            if let Some(watcher) = state.watcher.as_mut() {
                match watcher.drain_immediate() {
                    Ok(changed) => watch_dirty = changed,
                    Err(error) => {
                        eprintln!("mcbtodo-daemon: query snapshot watcher stopped: {error:#}");
                        state.watcher = None;
                        watch_dirty = true;
                    }
                }
            }
            if !watch_dirty
                && !state.dirty
                && state.watcher.is_some()
                && let Some(vault) = state.snapshot.as_ref()
            {
                return Ok(Arc::clone(vault));
            }
            // Prepare watcher before loading so edits during the load are captured.
            if state.watcher.is_none() {
                state.watcher = VaultWatcher::new(&self.paths.vault_root()).ok();
            } else if let Some(watcher) = state.watcher.as_mut() {
                let _ = watcher.drain_immediate();
            }
            state.snapshot = None;
            state.dirty = true;
            state.generation
        };

        let root = self.paths.vault_root();
        let vault = Arc::new(
            Vault::load(&root, timezone)
                .with_context(|| format!("loading Vault at {}", root.display()))?,
        );

        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            #[cfg(test)]
            {
                state.loads = state.loads.saturating_add(1);
            }
            if state.generation == load_gen
                && let Some(watcher) = state.watcher.as_mut()
            {
                match watcher.drain_immediate() {
                    Ok(false) => {
                        state.snapshot = Some(Arc::clone(&vault));
                        state.dirty = false;
                    }
                    Ok(true) => {
                        // A write happened concurrently during Vault::load; do not cache.
                        state.snapshot = None;
                        state.dirty = true;
                    }
                    Err(error) => {
                        eprintln!("mcbtodo-daemon: query snapshot watcher stopped: {error:#}");
                        state.watcher = None;
                        state.snapshot = None;
                        state.dirty = true;
                    }
                }
            }
        }
        Ok(vault)
    }

    #[cfg(test)]
    pub fn load_count(&self) -> u64 {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).loads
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
        let query_watcher = VaultWatcher::new(&paths.vault_root()).ok();
        let snapshot = match PublishedSnapshot::load(&paths, 0) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                eprintln!("mcbtodo-daemon: validating Vault: {error:#}");
                None
            }
        };
        let initial = snapshot.as_ref().map(|snap| Arc::clone(&snap._vault));
        let query_cache = QueryCache::open(paths.clone(), query_watcher, initial);
        Self {
            paths,
            watcher,
            watch_version: Uuid::new_v4(),
            snapshot,
            query_cache,
            last_error: None,
        }
    }

    pub fn paths(&self) -> &WorkspacePaths {
        &self.paths
    }

    pub fn query_cache(&self) -> Arc<QueryCache> {
        Arc::clone(&self.query_cache)
    }

    pub fn invalidate_query_cache(&self) {
        self.query_cache.invalidate();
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
        self.query_cache.invalidate();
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
