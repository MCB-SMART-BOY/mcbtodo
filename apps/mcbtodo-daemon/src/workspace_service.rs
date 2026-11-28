//! Owns the default Vault's watcher, validated snapshot, and query snapshot cache on the daemon loop.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use mcbtodo_application::{ReminderSummary, VaultCommands, project_reminders};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::VaultWatchStatus;
use mcbtodo_vault::{Vault, VaultWatcher};
use uuid::Uuid;

const VAULT_WATCH_POLL: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq)]
struct VaultIdentity {
    canonical: PathBuf,
    dev: u64,
    ino: u64,
}

fn resolve_vault_identity(root: &Path) -> Result<VaultIdentity> {
    let canonical = root
        .canonicalize()
        .with_context(|| format!("opening vault {}", root.display()))?;
    let meta = fs::metadata(&canonical)
        .with_context(|| format!("inspecting vault {}", canonical.display()))?;
    ensure!(
        meta.is_dir(),
        "expected a vault directory at {}",
        canonical.display()
    );
    #[cfg(unix)]
    let (dev, ino) = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    #[cfg(not(unix))]
    let (dev, ino) = (0, 0);
    Ok(VaultIdentity {
        canonical,
        dev,
        ino,
    })
}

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
        Self::load_at(paths, &paths.vault_root(), generation)
    }

    fn load_at(paths: &WorkspacePaths, root: &Path, generation: u64) -> Result<Self> {
        let config = paths
            .load_config()
            .context("loading workspace configuration")?;
        let vault = Vault::load(root, config.timezone)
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
/// Tracks the resolved canonical directory identity `(canonical_path, dev, ino)`
/// together with an immediate (non-debounced) inotify watcher and explicit write
/// invalidation so hot WorkItem queries reuse the validated in-memory `Vault`,
/// while symlink rebinds, directory replacements, external edits, Daemon writes,
/// and invalid Vault targets are observed on the very next query.
pub struct QueryCache {
    paths: WorkspacePaths,
    state: Mutex<QueryCacheState>,
}

struct QueryCacheState {
    watcher: Option<VaultWatcher>,
    watched_identity: Option<VaultIdentity>,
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
        mut watched_identity: Option<VaultIdentity>,
        initial: Option<(VaultIdentity, Arc<Vault>)>,
    ) -> Arc<Self> {
        let mut snapshot = None;
        let mut dirty = true;
        let current = resolve_vault_identity(&paths.vault_root()).ok();
        if current.is_some()
            && current == watched_identity
            && let (Some((loaded_identity, vault)), Some(watch)) = (initial, watcher.as_mut())
            && watched_identity.as_ref() == Some(&loaded_identity)
        {
            match watch.drain_immediate() {
                Ok(false) => {
                    snapshot = Some(vault);
                    dirty = false;
                }
                Ok(true) => {}
                Err(error) => {
                    eprintln!("mcbtodo-daemon: query snapshot watcher unavailable: {error:#}");
                    watcher = None;
                    watched_identity = None;
                }
            }
        } else if current != watched_identity {
            watcher = None;
            watched_identity = None;
        }
        Arc::new(Self {
            paths,
            state: Mutex::new(QueryCacheState {
                watcher,
                watched_identity,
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
    /// resolved Vault identity and underlying files have not changed.
    pub fn snapshot(&self, timezone: Tz) -> Result<Arc<Vault>> {
        self.snapshot_with_hook(timezone, || {})
    }

    fn snapshot_with_hook(&self, timezone: Tz, after_load: impl FnOnce()) -> Result<Arc<Vault>> {
        let root = self.paths.vault_root();
        let current = match resolve_vault_identity(&root) {
            Ok(identity) => identity,
            Err(error) => {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                state.generation = state.generation.wrapping_add(1);
                state.watcher = None;
                state.watched_identity = None;
                state.snapshot = None;
                state.dirty = true;
                return Err(error);
            }
        };

        let load_gen = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let identity_changed = state.watched_identity.as_ref() != Some(&current);
            let mut watch_dirty = identity_changed;
            if identity_changed {
                state.generation = state.generation.wrapping_add(1);
                state.watcher = None;
                state.watched_identity = None;
            } else if let Some(watcher) = state.watcher.as_mut() {
                match watcher.drain_immediate() {
                    Ok(true) => {
                        state.generation = state.generation.wrapping_add(1);
                        watch_dirty = true;
                    }
                    Ok(false) => {}
                    Err(error) => {
                        eprintln!("mcbtodo-daemon: query snapshot watcher stopped: {error:#}");
                        state.generation = state.generation.wrapping_add(1);
                        state.watcher = None;
                        state.watched_identity = None;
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
            // Prepare watcher on the current resolved target before loading so
            // edits during the load are captured.
            if state.watcher.is_none() {
                state.generation = state.generation.wrapping_add(1);
                if let Ok(watcher) = VaultWatcher::new(&current.canonical) {
                    state.watcher = Some(watcher);
                    state.watched_identity = Some(current.clone());
                } else {
                    state.watched_identity = None;
                }
            } else if let Some(watcher) = state.watcher.as_mut() {
                match watcher.drain_immediate() {
                    Ok(true) => {
                        state.generation = state.generation.wrapping_add(1);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        eprintln!("mcbtodo-daemon: query snapshot watcher stopped: {error:#}");
                        state.generation = state.generation.wrapping_add(1);
                        state.watcher = None;
                        state.watched_identity = None;
                    }
                }
            }
            state.snapshot = None;
            state.dirty = true;
            state.generation
        };

        let vault = Arc::new(
            Vault::load(&current.canonical, timezone)
                .with_context(|| format!("loading Vault at {}", current.canonical.display()))?,
        );
        after_load();

        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            #[cfg(test)]
            {
                state.loads = state.loads.saturating_add(1);
            }
            let same_target = resolve_vault_identity(&root)
                .ok()
                .is_some_and(|after| after == current);
            if same_target
                && state.generation == load_gen
                && state.watched_identity.as_ref() == Some(&current)
                && let Some(watcher) = state.watcher.as_mut()
            {
                match watcher.drain_immediate() {
                    Ok(false) => {
                        state.snapshot = Some(Arc::clone(&vault));
                        state.dirty = false;
                    }
                    Ok(true) => {
                        // A write happened concurrently during Vault::load; advance
                        // generation so no concurrent stale loader can publish.
                        state.generation = state.generation.wrapping_add(1);
                        state.snapshot = None;
                        state.dirty = true;
                    }
                    Err(error) => {
                        eprintln!("mcbtodo-daemon: query snapshot watcher stopped: {error:#}");
                        state.generation = state.generation.wrapping_add(1);
                        state.watcher = None;
                        state.watched_identity = None;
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
        let initial_identity = resolve_vault_identity(&paths.vault_root()).ok();
        let query_watcher = initial_identity
            .as_ref()
            .and_then(|identity| VaultWatcher::new(&identity.canonical).ok());
        let watched_identity = query_watcher
            .as_ref()
            .and_then(|_| initial_identity.clone());
        // Load directly from the watched canonical target so a logical-path A→B→A
        // swap during startup cannot seed B's Vault under A's watched identity.
        let snapshot = match initial_identity.as_ref() {
            Some(identity) => PublishedSnapshot::load_at(&paths, &identity.canonical, 0),
            None => PublishedSnapshot::load(&paths, 0),
        };
        let snapshot = match snapshot {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                eprintln!("mcbtodo-daemon: validating Vault: {error:#}");
                None
            }
        };
        let initial = initial_identity.zip(snapshot.as_ref().map(|snap| Arc::clone(&snap._vault)));
        let query_cache = QueryCache::open(paths.clone(), query_watcher, watched_identity, initial);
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
