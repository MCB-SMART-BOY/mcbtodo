//! Read-only native WorkItem projections for the bounded IPC lanes.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use mcbtodo_application::VaultCommands;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_vault::{Vault, VaultWatcher};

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
    query_cache: Arc<QueryCache>,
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

    pub fn default_snapshot(&self) -> Result<Arc<Vault>> {
        self.snapshot(self.paths.load_config()?.timezone)
    }

    /// Return the current validated Vault snapshot.
    ///
    /// `QueryWorkItems` evaluates all calendar/date rules using the caller's
    /// `QueryContext` timezone rather than `Vault::timezone`, so one validated
    /// snapshot serves queries across any requested timezone as long as the
    /// resolved Vault identity and underlying files have not changed.
    pub fn snapshot(&self, timezone: Tz) -> Result<Arc<Vault>> {
        match mcbtodo_vault::projection::with_settled_read(&self.paths.vault_root(), || {
            self.snapshot_with_hook(timezone, || {})
        }) {
            Ok(result) => result,
            Err(error) => {
                self.invalidate();
                Err(error.into())
            }
        }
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
        // Runtime already loads reminders. Defer native projections to the first query.
        Self {
            query_cache: QueryCache::open(paths.clone(), None, None, None),
            paths,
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
}

#[cfg(test)]
#[path = "workspace_service_tests.rs"]
mod tests;
