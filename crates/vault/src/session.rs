//! One process-local feed for a writer group and a set of readers. Always take
//! the filesystem lock before the session mutex. Neither cache nor receipts
//! grant permission to publish or establish that external files are unchanged.
#[cfg(all(test, target_os = "linux"))]
mod experiments;
#[cfg(all(test, target_os = "linux"))]
mod record;
#[cfg(all(test, target_os = "linux"))]
mod recovery;

use crate::{
    Document, Id, Kind, PersistedDocument, Revision, Vault,
    coverage::{self, CaptureTimings, Input},
    document::{self, Metadata},
    projection::{self, ProjectionError, codes},
};
use anyhow::{Context, ensure};
use chrono_tz::Tz;
use mcbtodo_domain::{DependencyPlan, TaskGraph};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Instant,
};

/// Last observation for one UUID. A receipt authenticates the after-image,
/// not the identity of a process that may have written identical bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentChange {
    Committed,
    External,
    Deleted,
}

#[derive(Debug)]
pub(crate) enum PendingGraph {
    Edit(DependencyPlan),
    Rebuild(Box<TaskGraph>),
}

/// Net changes since the matching observation in business orientation
/// (dependent, prerequisite). The half-open range covers all changed ranks.
#[derive(Debug, Default)]
pub struct DependencyDelta {
    pub removed: BTreeSet<(Id, Id)>,
    pub added: BTreeSet<(Id, Id)>,
    pub reordered: Option<std::ops::Range<usize>>,
}

impl DependencyDelta {
    fn record(&mut self, plan: &DependencyPlan) {
        for &(pre, unit) in plan.removed() {
            if !self.added.remove(&(unit, pre)) {
                self.removed.insert((unit, pre));
            }
        }
        for &(pre, unit) in plan.added() {
            if !self.removed.remove(&(unit, pre)) {
                self.added.insert((unit, pre));
            }
        }
        if self.removed.is_empty() && self.added.is_empty() {
            self.reordered = None;
        } else if let Some(r) = plan.reordered() {
            self.reordered = Some(match self.reordered.take() {
                None => r,
                Some(prev) => prev.start.min(r.start)..prev.end.max(r.end),
            });
        }
    }
}

impl CaptureTimings {
    fn topology(&mut self, plan: &DependencyPlan, ns: u64) {
        let work = plan.work();
        self.dag_ns += ns;
        self.dag_compared += work.compared;
        self.dag_visited += work.visited;
        self.dag_traversed += work.traversed;
        self.dag_moved += plan.reordered().map_or(0, |r| r.len());
        self.edge_edits += plan.added().len() + plan.removed().len();
    }
}

/// Changes since the preceding observation. The matching Vault contains the
/// complete typed after-images. Only a matching base permits incremental use.
#[derive(Debug, Default)]
pub struct ChangeBatch {
    /// Present only when this entire delta matches one durable decision.
    pub receipt: Option<crate::CommitReceipt>,
    pub base: Option<u64>,
    pub revision: u64,
    /// Coalesced by UUID. When base is None read the entire Vault instead.
    pub documents: BTreeMap<Id, DocumentChange>,
    /// Net direct blocked-bit flips across dependency and status edits.
    /// None when membership changes or the graph is rebuilt.
    pub blocked_changes: Option<BTreeSet<Id>>,
    /// None on reset, membership change or a full rebuild.
    pub dependencies: Option<DependencyDelta>,
    /// These counters include intermediate observations between queries.
    pub committed: usize,
    pub external: usize,
    pub publications: usize,
}

impl ChangeBatch {
    fn flip(&mut self, id: Id) {
        if let Some(flips) = &mut self.blocked_changes
            && !flips.insert(id)
        {
            flips.remove(&id);
        }
    }
}

/// Choose the evidence available to the caller. Only Verify is appropriate
/// for an independent read without continuous observation.
#[derive(Debug)]
pub enum CaptureMode {
    Verify,
    /// Drain the session's own cursor under the read lock. A session without
    /// a trusted local cursor falls back to the independent verification path.
    Incremental,
    /// Publish synced after-images from this session's last locked baseline.
    /// This does not consume or supersede any queued external edits.
    Committed,
    /// All hints since the last good capture, from a continuously armed watcher.
    Watch(crate::WatchChange),
}

pub struct VaultObservation {
    /// Total capture time excluding the business write and projection.
    pub capture_ns: u64,
    pub vault: Arc<Vault>,
    pub vault_id: Option<String>,
    pub root: PathBuf,
    pub changes: ChangeBatch,
    pub timings: CaptureTimings,
}

// Missing files in a path sample mean nothing unless explicitly confirmed.
enum Evidence {
    Scanned(Option<Box<crate::cache::Checkpoint>>),
    Matched,
    Paths(BTreeSet<PathBuf>),
}

#[derive(Debug, Default)]
struct State {
    root: PathBuf,
    id: Option<String>,
    vault: Option<Arc<Vault>>,
    paths: BTreeMap<PathBuf, Id>,
    // Last durable document per UUID. Never infer deletion from omission.
    receipts: BTreeMap<Id, (PathBuf, Revision)>,
    edits: BTreeMap<Id, document::Parsed>,
    committed_graph: Option<PendingGraph>,
    decision: Option<crate::CommitReceipt>,
    batch: ChangeBatch,
    serial: u64,
    writes: CaptureTimings,
    slow_directory_sync: bool,
    observed_noop: bool,
    preflight: Option<crate::watch::Preflight>,
    watcher: Option<crate::VaultWatcher>,
    cache: Option<crate::cache::Cache>,
}

/// A fresh session per graph service. Clones share a bounded set of latest
/// document revisions. An opt-in parse checkpoint can outlive the session.
#[derive(Clone, Debug, Default)]
pub struct VaultSession {
    state: Arc<Mutex<State>>,
    pub(super) uncached: bool,
    local: Option<crate::watch::Checks>,
    pub(crate) plan_state: Option<PathBuf>,
    pub(crate) undo: Arc<crate::persistence::undo::History>,
}

impl VaultSession {
    /// Bind the Daemon's notification stream to this session's local cursor.
    /// A public poll can never consume evidence required by a future preflight.
    /// Without a public watcher the session arms its own local cursor.
    pub fn with_watcher(self, watcher: Option<crate::VaultWatcher>) -> Self {
        let mut state = self.state.lock().expect("Vault session");
        state.watcher = watcher;
        state.preflight = None;
        drop(state);
        self
    }

    /// Keep the last guarded daily change per work across restarts. Supply
    /// private application state outside the editable Vault.
    pub fn with_history(mut self, state: PathBuf) -> Self {
        self.plan_state = Some(state.clone());
        self.undo = Arc::new(crate::persistence::undo::History::persistent(state));
        self
    }

    /// Opt into local writer preflight using a continuously watched baseline.
    /// Unsupported filesystems and gaps require independent full reads.
    /// Requires ordinary local writes, not remote edits, mount changes or
    /// writable memory mappings which can bypass change notifications.
    pub fn local_incremental() -> Self {
        Self {
            local: Some(crate::watch::Checks::Open),
            ..Self::default()
        }
    }

    /// Single local writer. All changes must go through this owner. An
    /// unreported out-of-band edit may remain invisible until a full audit.
    /// Without reliable local watches the session falls back to scanning.
    pub fn managed() -> Self {
        Self {
            local: Some(crate::watch::Checks::Managed),
            ..Self::default()
        }
    }

    /// Configure a disposable, authenticated parse checkpoint before sharing
    /// this session. Use a dedicated private canonical directory outside the Vault. The key
    /// must be kept separately from the cache, never supplied by the Vault.
    pub fn with_parse_cache(self, directory: PathBuf, key: [u8; 32]) -> Self {
        self.state.lock().expect("Vault session").cache =
            Some(crate::cache::Cache::new(directory, key));
        self
    }

    /// A non-blocking barrier for cached responses. Events drained here stay
    /// queued for the next observation and can also wake the Daemon.
    pub fn can_replay(&self) -> bool {
        self.state.try_lock().is_ok_and(|mut state| {
            state.receipts.is_empty()
                && state.batch.base == Some(state.serial)
                && state
                    .preflight
                    .as_mut()
                    .is_some_and(|baseline| baseline.quiet())
        })
    }

    /// Collect write timings without caching, for full snapshot comparisons.
    pub fn measure_uncached() -> Self {
        Self {
            uncached: true,
            ..Default::default()
        }
    }

    /// Capture the current disk state, including edits that bypassed the writer.
    pub fn observe(&self, root: &Path, timezone: Tz) -> Result<VaultObservation, ProjectionError> {
        self.observe_with(root, timezone, CaptureMode::Verify, true)
    }

    /// Process-local views accept the same paths and optional identity as Vault::load.
    pub fn observe_local(
        &self,
        root: &Path,
        timezone: Tz,
        mode: CaptureMode,
    ) -> Result<VaultObservation, ProjectionError> {
        self.observe_with(root, timezone, mode, false)
    }

    fn observe_with(
        &self,
        root: &Path,
        timezone: Tz,
        mode: CaptureMode,
        portable: bool,
    ) -> Result<VaultObservation, ProjectionError> {
        let result = self.capture(root, timezone, mode, portable);
        if result.is_err() {
            self.state.lock().expect("Vault session").invalidate();
        }
        result
    }

    fn capture(
        &self,
        root: &Path,
        timezone: Tz,
        mode: CaptureMode,
        portable: bool,
    ) -> Result<VaultObservation, ProjectionError> {
        let start = Instant::now();
        let root = projection::canonical_vault_root(root)?;
        let lock = projection::read_lock(&root, portable)?;
        let id = if portable {
            Some(projection::read_vault_id_from(&root)?)
        } else {
            projection::read_optional_vault_id(&root)?
        };
        let mut timings = CaptureTimings::default();
        let mut state = self.state.lock().expect("Vault session");
        let scan = if portable {
            coverage::scan
        } else {
            coverage::scan_local
        };
        let same_source = state.root == root
            && state.id == id
            && state
                .vault
                .as_ref()
                .is_some_and(|v| v.timezone() == timezone);
        // Keep the detached cursor only on successful validation. If an
        // error occurs after draining hints, even a racing writer must
        // establish a fresh baseline before reusing any path.
        let mut cursor = state.preflight.take().filter(|_| same_source);
        let subset = if same_source {
            // For a local owner, hints alone cannot attest to watch
            // coverage. Keep the committed path for exact after-images.
            let mut mode = match mode {
                CaptureMode::Incremental | CaptureMode::Watch(_)
                    if self.local.is_some() && cursor.is_none() =>
                {
                    CaptureMode::Verify
                }
                other => other,
            };
            if let Some(baseline) = &mut cursor {
                // A full Verify still reads every byte, but can reuse
                // directory watches after absorbing earlier hints. Never
                // drain again during the scan, nor extend the audit deadline.
                let start = Instant::now();
                let mut incremental = crate::WatchChange::Paths(BTreeSet::new());
                let active = match &mut mode {
                    CaptureMode::Watch(change) => baseline.changes(change, None),
                    CaptureMode::Incremental => {
                        let evidence = baseline.changes(&mut incremental, None);
                        mode = CaptureMode::Watch(incremental);
                        evidence
                    }
                    CaptureMode::Verify => {
                        baseline.changes(&mut crate::WatchChange::Paths(BTreeSet::new()), None)
                    }
                    CaptureMode::Committed => Some(()),
                };
                if let CaptureMode::Watch(change) = &mode {
                    timings.watch_ns += start.elapsed().as_nanos() as u64;
                    if let crate::WatchChange::Paths(paths) = change {
                        timings.hints += paths.len();
                    }
                }
                if active.is_none() {
                    cursor = None;
                    mode = CaptureMode::Verify;
                }
                let ns = start.elapsed().as_nanos() as u64;
                timings.metadata_ns += ns;
                timings.read_ns += ns;
            }
            state.partial_input(mode, &mut timings)
        } else {
            None
        };
        let (input, evidence) = if let Some((input, removed)) = subset {
            (input, Evidence::Paths(removed))
        } else {
            if self.local.is_some() && cursor.is_none() {
                let start = Instant::now();
                cursor = self.local.and_then(|checks| {
                    crate::watch::Preflight::start(&root, checks, state.watcher.as_ref())
                });
                let ns = start.elapsed().as_nanos() as u64;
                timings.metadata_ns += ns;
                timings.read_ns += ns;
            }
            let first = scan(&root, &mut timings).map_err(projection::classify_vault_load_error)?;
            let start = Instant::now();
            // A previous verified observation plus exact synced after-images can
            // stand in for the first read only if every path and byte still agrees.
            let matched = state.expected(&root, timezone, &first);
            timings.reuse_ns += start.elapsed().as_nanos() as u64;
            // Only the first complete, byte-for-byte matching observation can
            // reuse a checkpoint. Check the continuously armed cursor last.
            let mut checkpoint = if !same_source && !portable {
                state
                    .cache
                    .as_ref()
                    .and_then(|c| c.prepare(&root, timezone, &first))
            } else {
                None
            };
            let trusted = checkpoint.as_ref().is_some_and(|cp| cp.exact())
                && cursor.as_mut().is_some_and(|baseline| baseline.quiet());
            let input = if matched || trusted {
                first
            } else {
                let mut first = Some(first);
                let mut second = false;
                projection::load_stable_with(
                    projection::STABLE_ATTEMPTS,
                    projection::STABLE_RETRY_DELAY,
                    || {
                        first.take().map(Ok).unwrap_or_else(|| {
                            // Only the initial matching pair shares key order.
                            if second {
                                checkpoint = None;
                            }
                            second = true;
                            scan(&root, &mut timings)
                        })
                    },
                )?
            };
            // A full audit can discover a new business path without a
            // corresponding hint. Do not let the old, incomplete inventory
            // authorize the next cached read or incremental write.
            if same_source
                && !matched
                && let Some(baseline) = &cursor
            {
                let start = Instant::now();
                if input.files.keys().any(|path| !baseline.covers(path)) {
                    cursor = None;
                }
                let ns = start.elapsed().as_nanos() as u64;
                timings.metadata_ns += ns;
                timings.read_ns += ns;
            }
            (
                input,
                if matched {
                    Evidence::Matched
                } else {
                    Evidence::Scanned(checkpoint)
                },
            )
        };
        projection::verify_read_lock(&root, lock.as_ref())?;
        if input.vault_id != id || projection::read_optional_vault_id(&root)? != id {
            return Err(ProjectionError::new(
                codes::UNSTABLE_VAULT,
                "Vault identity changed during capture",
            ));
        }
        let observation = state.finish_capture(input, evidence, timings, &root, timezone, start)?;
        state.preflight = cursor;
        Ok(observation)
    }

    /// Only for the owner of the original writer lock, after publication.
    /// The locked preflight already established the baseline, including any
    /// external edits. Even a no-op can have a pending preflight delta.
    pub(super) fn after_plan(
        &self,
        root: &Path,
        timezone: Tz,
    ) -> Result<VaultObservation, ProjectionError> {
        let start = Instant::now();
        let mut state = self.state.lock().expect("Vault session");
        let result = (|| {
            if state.root != root
                || state
                    .vault
                    .as_ref()
                    .is_none_or(|v| v.timezone() != timezone)
                || projection::read_optional_vault_id(root)? != state.id
            {
                return Err(ProjectionError::new(
                    codes::UNSTABLE_VAULT,
                    "Vault changed during plan publication",
                ));
            }
            let input = state.committed_input().ok_or_else(|| {
                ProjectionError::new(codes::UNSTABLE_VAULT, "unexpected committed plan path")
            })?;
            state.finish_capture(
                input,
                Evidence::Paths(BTreeSet::new()),
                CaptureTimings::default(),
                root,
                timezone,
                start,
            )
        })();
        if result.is_err() {
            state.invalidate();
        }
        result
    }

    /// Write timing counters since the previous sample, separate from query time.
    pub fn take_write_timings(&self) -> CaptureTimings {
        std::mem::take(&mut self.state.lock().expect("Vault session").writes)
    }

    pub(super) fn record_publication(
        &self,
        guards: usize,
        prepare_ns: u64,
        guard_ns: u64,
        replace_ns: u64,
        finalize_ns: u64,
    ) {
        let mut state = self.state.lock().expect("Vault session");
        state.writes.completion_ns += prepare_ns + guard_ns + replace_ns + finalize_ns;
        state.writes.prepare_ns += prepare_ns;
        state.writes.replace_ns += replace_ns;
        state.writes.finalize_ns += finalize_ns;
        state.writes.prerequisite_checks += guards;
        state.writes.prerequisite_ns += guard_ns;
    }

    pub(super) fn record_feedback(&self, ns: u64) {
        self.state.lock().expect("Vault session").writes.feedback_ns += ns;
    }

    pub(super) fn record_target_guard(&self, ns: u64) {
        let mut state = self.state.lock().expect("Vault session");
        state.writes.target_guard_reads += 1;
        state.writes.target_guard_ns += ns;
    }

    pub(super) fn record_stage(&self, path: &Path, metadata: &std::fs::Metadata) {
        #[cfg(target_os = "linux")]
        if let Some(cursor) = &mut self.state.lock().expect("Vault session").preflight {
            cursor.staged(path, metadata);
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (path, metadata);
    }

    /// Only a managed writer holding the root lock can rely on its preflight
    /// for unchanged references. Never discard a queued edit or a watcher gap.
    pub(super) fn owns_dependencies(&self, vault: &Vault) -> bool {
        if self.local != Some(crate::watch::Checks::Managed) {
            return false;
        }
        let mut state = self.state.lock().expect("Vault session");
        state
            .vault
            .as_deref()
            .is_some_and(|v| std::ptr::eq(v, vault))
            && state.preflight.as_mut().is_some_and(|w| w.quiet())
    }

    pub(super) fn record_prerequisite_guards(&self, n: usize, ns: u64) {
        let mut state = self.state.lock().expect("Vault session");
        state.writes.guard_reads += n;
        state.writes.guard_ns += ns;
    }

    pub(super) fn record_topology(&self, plan: &DependencyPlan, ns: u64) {
        self.state
            .lock()
            .expect("Vault session")
            .writes
            .topology(plan, ns);
    }

    pub(super) fn record_batch(&self, stats: crate::PlanTimings) {
        self.state.lock().expect("Vault session").writes.batch = Some(Box::new(stats));
    }

    pub(super) fn before_write(&self, root: &Path, timezone: Tz) -> anyhow::Result<Arc<Vault>> {
        let mut state = self.state.lock().expect("Vault session");
        state.observed_noop = false;
        if self.uncached {
            return coverage::load_timed(root, timezone, &mut state.writes).map(Arc::new);
        }
        let mut timings = std::mem::take(&mut state.writes);
        let result = if let Some(checks) = self.local {
            state.preflight(root, timezone, &mut timings, checks)
        } else {
            coverage::scan_local(root, &mut timings).and_then(|input| {
                state.refresh(root, timezone, input, &mut timings, Evidence::Scanned(None))
            })
        };
        if result.is_err() {
            // A known bad baseline also invalidates any queued publication.
            state.invalidate();
        }
        state.writes = timings;
        result
    }

    // Performance hint only. Its lifetime is the verified source baseline.
    pub(super) fn slow_sync(&self, root: &Path) -> bool {
        let state = self.state.lock().expect("Vault session");
        state.root == root && state.slow_directory_sync
    }

    pub(super) fn record_sync(&self, root: &Path, slow: bool) {
        let mut state = self.state.lock().expect("Vault session");
        if state.root == root {
            state.slow_directory_sync = slow;
        }
    }

    // Called while still holding the exclusive lock, after sync and (for
    // completion) after committing the durable journal entry.
    pub(super) fn committed(
        &self,
        root: &Path,
        docs: impl IntoIterator<Item = (PersistedDocument, document::Parsed)>,
    ) {
        self.committed_with_graph(root, docs, None);
    }

    pub(super) fn committed_with_graph(
        &self,
        root: &Path,
        docs: impl IntoIterator<Item = (PersistedDocument, document::Parsed)>,
        graph: Option<PendingGraph>,
    ) {
        self.committed_plan(root, docs, graph, None);
    }

    pub(super) fn committed_plan(
        &self,
        root: &Path,
        docs: impl IntoIterator<Item = (PersistedDocument, document::Parsed)>,
        graph: Option<PendingGraph>,
        receipt: Option<crate::CommitReceipt>,
    ) {
        if self.uncached {
            return;
        }
        let mut state = self.state.lock().expect("Vault session");
        if root != state.root {
            return;
        }
        let mut docs = docs.into_iter().peekable();
        // A successful, guarded no-op is evidence for exactly one view.
        // It can still include external changes detected by preflight.
        state.observed_noop = docs.peek().is_none();
        if state.observed_noop {
            return;
        }
        state.batch.publications += 1;
        state.decision = receipt.filter(|_| state.batch.publications == 1);
        state.committed_graph = if state.receipts.is_empty() {
            graph
        } else {
            None
        };
        for (doc, parsed) in docs {
            state.edits.insert(doc.id, parsed);
            state.receipts.insert(doc.id, (doc.path, doc.revision));
        }
        #[cfg(target_os = "linux")]
        if let State {
            preflight: Some(cursor),
            receipts,
            writes,
            ..
        } = &mut *state
        {
            let start = Instant::now();
            writes.echoes += cursor.published(receipts.values().map(|(path, _)| path));
            writes.watch_ns += start.elapsed().as_nanos() as u64;
        }
    }
}

impl State {
    fn preflight(
        &mut self,
        root: &Path,
        timezone: Tz,
        timings: &mut CaptureTimings,
        checks: crate::watch::Checks,
    ) -> anyhow::Result<Arc<Vault>> {
        let start = Instant::now();
        let change = self.preflight.as_mut().and_then(|baseline| {
            if self.root != root
                || self.vault.as_ref()?.timezone() != timezone
                || projection::read_optional_vault_id(root).ok()? != self.id
            {
                return None;
            }
            let mut change = crate::WatchChange::Paths(BTreeSet::new());
            baseline.changes(&mut change, Some(timings))?;
            Some(change)
        });
        let ns = start.elapsed().as_nanos() as u64;
        timings.metadata_ns += ns;
        timings.read_ns += ns;
        if let Some(change) = change
            && let Some((input, removed)) = self.partial_input(CaptureMode::Watch(change), timings)
        {
            timings.incremental_checks += 1;
            return self.refresh(root, timezone, input, timings, Evidence::Paths(removed));
        }
        let start = Instant::now();
        let baseline = crate::watch::Preflight::start(root, checks, self.watcher.as_ref());
        let ns = start.elapsed().as_nanos() as u64;
        timings.metadata_ns += ns;
        timings.read_ns += ns;
        let input = coverage::scan_local(root, timings)?;
        let vault = self.refresh(root, timezone, input, timings, Evidence::Scanned(None))?;
        self.preflight = baseline;
        Ok(vault)
    }

    fn finish_capture(
        &mut self,
        input: Input,
        evidence: Evidence,
        mut timings: CaptureTimings,
        root: &Path,
        timezone: Tz,
        start: Instant,
    ) -> Result<VaultObservation, ProjectionError> {
        let vault = self
            .refresh(root, timezone, input, &mut timings, evidence)
            .inspect_err(|_| self.invalidate())
            .map_err(projection::classify_vault_load_error)?;
        let mut changes = std::mem::take(&mut self.batch);
        self.observed_noop = false;
        changes.revision = self.serial;
        self.batch.base = Some(self.serial);
        self.batch.blocked_changes = Some(BTreeSet::new());
        self.batch.dependencies = Some(DependencyDelta::default());
        Ok(VaultObservation {
            vault,
            vault_id: self.id.clone(),
            root: root.into(),
            changes,
            timings,
            capture_ns: start.elapsed().as_nanos() as u64,
        })
    }

    fn invalidate(&mut self) {
        self.preflight = None;
        self.vault = None;
        self.observed_noop = false;
        self.slow_directory_sync = false;
        self.paths.clear();
        self.edits.clear();
        self.receipts.clear();
        self.committed_graph = None;
        self.decision = None;
        self.batch = ChangeBatch::default();
    }

    fn same_source(&self, root: &Path, timezone: Tz, input: &Input) -> bool {
        self.root == root
            && self.id == input.vault_id
            && self
                .vault
                .as_ref()
                .is_some_and(|v| v.timezone() == timezone)
    }

    fn expected(&self, root: &Path, timezone: Tz, input: &Input) -> bool {
        if !self.same_source(root, timezone, input) {
            return false;
        }
        let vault = self.vault.as_ref().unwrap();
        let added = self
            .receipts
            .keys()
            .filter(|key| !vault.revisions.contains_key(key))
            .count();
        if input.files.len() != self.paths.len() + added {
            return false;
        }
        if added != 0 {
            return self.paths.iter().all(|(path, &id)| {
                input
                    .files
                    .get(path)
                    .is_some_and(|(_, rev)| self.matches_revision(path, id, rev))
            }) && self.receipts.values().all(|(path, rev)| {
                input
                    .files
                    .get(path)
                    .is_some_and(|(_, source)| source == rev)
            });
        }
        self.paths
            .iter()
            .zip(&input.files)
            .all(|((path, &id), (next, (_, revision)))| {
                path == next && self.matches_revision(path, id, revision)
            })
    }

    fn matches_revision(&self, path: &Path, id: Id, revision: &Revision) -> bool {
        match self.receipts.get(&id) {
            Some((expected, bytes)) => path == expected && bytes == revision,
            None => self.vault.as_ref().unwrap().revision(id) == Some(revision),
        }
    }

    fn partial_input(
        &self,
        mode: CaptureMode,
        timings: &mut CaptureTimings,
    ) -> Option<(Input, BTreeSet<PathBuf>)> {
        use crate::WatchChange;
        let mut paths = match mode {
            CaptureMode::Committed if self.observed_noop || !self.receipts.is_empty() => {
                return Some((self.committed_input()?, BTreeSet::new()));
            }
            CaptureMode::Watch(WatchChange::Paths(paths)) => paths,
            _ => return None,
        };
        paths.extend(self.receipts.values().map(|(path, _)| path.clone()));
        let mut input = Input {
            vault_id: self.id.clone(),
            ..Default::default()
        };
        let mut removed = BTreeSet::new();
        let start = Instant::now();
        let sampled = self.read_paths(&paths, &mut input, &mut removed, timings);
        timings.read_ns += start.elapsed().as_nanos() as u64;
        sampled?;
        Some((input, removed))
    }

    fn committed_input(&self) -> Option<Input> {
        let mut input = Input {
            vault_id: self.id.clone(),
            ..Default::default()
        };
        for (path, revision) in self.receipts.values() {
            input
                .files
                .insert(path.clone(), (self.kind(path)?, revision.clone()));
        }
        Some(input)
    }

    // Always read the content, even when length and mtime match the cache.
    // Bind it to an open regular inode, then recheck *every* name after the
    // batch. All selected paths require content verification.
    #[cfg(target_os = "linux")]
    fn read_paths(
        &self,
        paths: &BTreeSet<PathBuf>,
        input: &mut Input,
        removed: &mut BTreeSet<PathBuf>,
        timings: &mut CaptureTimings,
    ) -> Option<()> {
        use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
        use std::{
            io::{ErrorKind, Read},
            os::unix::fs::MetadataExt,
        };
        if paths.is_empty() {
            return Some(());
        }
        let root = std::fs::File::open(&self.root).ok()?;
        let mut sampled = Vec::with_capacity(paths.len());
        for path in paths {
            let id = self.paths.get(path);
            // Other new names can affect coverage, even outside business
            // directories. Only accept units inside an inventoried project.
            if id.is_none()
                && (self.kind(path)? != Kind::Unit
                    || !self
                        .paths
                        .contains_key(&path.parent()?.parent()?.join("project.md")))
            {
                return None;
            }
            let fd = match openat2(
                &root,
                path.strip_prefix(&self.root).ok()?,
                OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
                Mode::empty(),
                ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
            ) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::NOENT) if id.is_some() && self.kind(path)? == Kind::Unit => {
                    removed.insert(path.clone());
                    continue;
                }
                Err(_) => return None,
            };
            let mut file = std::fs::File::from(fd);
            let meta = file.metadata().ok()?;
            if !meta.is_file() || meta.nlink() != 1 {
                return None;
            }
            let mut data = String::with_capacity(usize::try_from(meta.len()).ok()?.min(64 * 1024));
            timings.path_reads += 1;
            file.read_to_string(&mut data).ok()?;
            if meta.len() != data.len() as u64 {
                return None;
            }
            if id
                .and_then(|id| self.vault.as_ref()?.revision(*id))
                .map(Revision::source_bytes)
                != Some(data.as_str())
            {
                input.files.insert(
                    path.clone(),
                    (self.kind(path)?, Revision::from_source(data)),
                );
            }
            sampled.push((path, meta));
        }
        let stamp = |m: &std::fs::Metadata| {
            (
                m.dev(),
                m.ino(),
                m.len(),
                m.nlink(),
                m.ctime(),
                m.ctime_nsec(),
                m.mtime(),
                m.mtime_nsec(),
            )
        };
        for (path, previous) in sampled {
            let now = std::fs::symlink_metadata(path).ok()?;
            if stamp(&now) != stamp(&previous)
                || !now.is_file()
                || path.canonicalize().ok()?.as_path() != path
            {
                return None;
            }
        }
        // ENOENT may also mean a missing ancestor. Recheck both the parent
        // directory and absence of the leaf after reading the entire batch.
        for path in removed.iter() {
            let parent = path.parent()?;
            if parent.canonicalize().ok()? != parent
                || !parent.is_dir()
                || std::fs::symlink_metadata(path).err()?.kind() != ErrorKind::NotFound
            {
                return None;
            }
        }
        Some(())
    }

    #[cfg(not(target_os = "linux"))]
    fn read_paths(
        &self,
        _: &BTreeSet<PathBuf>,
        _: &mut Input,
        _: &mut BTreeSet<PathBuf>,
        _: &mut CaptureTimings,
    ) -> Option<()> {
        None
    }

    fn kind(&self, path: &Path) -> Option<Kind> {
        let rel = coverage::relative_name(path.strip_prefix(&self.root).ok()?);
        coverage::expected_kind(coverage::layout(&rel, &mut [""; 5]))
    }

    fn refresh(
        &mut self,
        root: &Path,
        timezone: Tz,
        mut input: Input,
        timings: &mut CaptureTimings,
        evidence: Evidence,
    ) -> anyhow::Result<Arc<Vault>> {
        let same = self.same_source(root, timezone, &input);
        if !same {
            self.invalidate();
            self.root = root.into();
            self.id = input.vault_id.clone();
        }
        let start = Instant::now();
        let mut touched = Vec::new();
        let mut prepared: BTreeMap<PathBuf, document::Parsed> = std::mem::take(&mut self.edits)
            .into_iter()
            .filter_map(|(id, parsed)| {
                let (path, revision) = self.receipts.get(&id)?;
                (input.files.get(path)?.1 == *revision).then(|| (path.clone(), parsed))
            })
            .collect();
        timings.reused_edits += prepared.len();
        let mut checkpoint = None;
        let sparse = match evidence {
            Evidence::Paths(removed) => Some(removed),
            Evidence::Matched => {
                input.files.clear();
                for (path, revision) in self.receipts.values() {
                    input.files.insert(
                        path.clone(),
                        (self.kind(path).expect("verified path"), revision.clone()),
                    );
                }
                Some(BTreeSet::new())
            }
            Evidence::Scanned(_) if same => self.narrow_scan(&mut input),
            Evidence::Scanned(c) => {
                checkpoint = c;
                None
            }
        };
        // A prechecked graph is tied to one exact preimage + receipt batch.
        // No partial matches, additional edits, or transfer across observations.
        let exact = sparse.as_ref().is_some_and(BTreeSet::is_empty)
            && prepared.len() == self.receipts.len()
            && prepared.keys().eq(input.files.keys());
        let graph = self.committed_graph.take().filter(|_| exact);
        // A receipt is for one observed delta. Never label a coalesced change,
        // a reset, or an editor's third image with the writer's decision.
        let decision = self.decision.take().filter(|proof| {
            exact
                && self.batch.base.is_some()
                && self.batch.documents.is_empty()
                && self.id == proof.vault_id
                && self.receipts.len() == proof.documents.len()
                && self.vault.as_ref().is_some_and(|before| {
                    self.receipts.iter().all(|(id, (_, after))| {
                        before
                            .revisions
                            .get(id)
                            .is_some_and(|rev| proof.before.get(id) == Some(&rev.digest()))
                            && proof.documents.get(id) == Some(&after.digest())
                    })
                })
        });
        timings.reuse_ns += start.elapsed().as_nanos() as u64;
        let vault = if let Some(removed) = sparse {
            if input.files.is_empty() && removed.is_empty() {
                self.receipts.clear();
                return Ok(self.vault.as_ref().unwrap().clone());
            }
            if self.patch(
                &input,
                &removed,
                &mut prepared,
                timings,
                &mut touched,
                graph,
            )? {
                self.vault.as_ref().unwrap().clone()
            } else {
                let start = Instant::now();
                let prior = self.vault.as_ref().unwrap();
                for (path, &id) in &self.paths {
                    if !removed.contains(path) && !input.files.contains_key(path) {
                        input.files.insert(
                            path.clone(),
                            (
                                self.kind(path).expect("verified path"),
                                prior.revisions[&id].clone(),
                            ),
                        );
                    }
                }
                timings.reuse_ns += start.elapsed().as_nanos() as u64;
                self.rebuild(input, timezone, timings, &mut touched, prepared, checkpoint)?
            }
        } else {
            self.rebuild(input, timezone, timings, &mut touched, prepared, checkpoint)?
        };
        let start = Instant::now();
        if same {
            for &id in &touched {
                let change = if self.receipts.get(&id).is_some_and(|(path, revision)| {
                    vault.source(id) == Some(path) && vault.revision(id) == Some(revision)
                }) {
                    self.batch.committed += 1;
                    DocumentChange::Committed
                } else {
                    self.batch.external += 1;
                    if vault.revision(id).is_some() {
                        DocumentChange::External
                    } else {
                        DocumentChange::Deleted
                    }
                };
                if self.batch.base.is_some() {
                    self.batch.documents.insert(id, change);
                }
            }
            // Bound churn during long gaps between queries. A full read is
            // cheaper than keeping arbitrarily many deleted identities.
            if self.batch.documents.len() > 2 * vault.revisions.len().max(64) {
                self.batch.documents.clear();
                self.batch.base = None;
                self.batch.dependencies = None;
            }
        }
        self.edits.clear();
        self.receipts.clear();
        if !touched.is_empty() {
            self.batch.receipt = decision.filter(|proof| {
                self.batch.base.is_some()
                    && self.batch.external == 0
                    && self.batch.committed == proof.documents.len()
            });
        }
        self.serial += 1;
        self.vault = Some(vault.clone());
        timings.reuse_ns += start.elapsed().as_nanos() as u64;
        Ok(vault)
    }

    // Account for every old name before treating a full scan as a patch.
    fn narrow_scan(&self, input: &mut Input) -> Option<BTreeSet<PathBuf>> {
        let prior = self.vault.as_ref()?;
        if input.files.keys().eq(self.paths.keys()) {
            // Both BTreeMaps have exactly the same sorted keys.
            let mut ids = self.paths.values();
            input
                .files
                .retain(|_, (_, revision)| prior.revisions[ids.next().unwrap()] != *revision);
            return Some(BTreeSet::new());
        }
        let mut removed = BTreeSet::new();
        for (path, id) in &self.paths {
            if !input.files.contains_key(path) {
                if !prior.units.contains_key(id) {
                    return None;
                }
                removed.insert(path.clone());
            }
        }
        input.files.retain(|path, (_, revision)| {
            self.paths
                .get(path)
                .is_none_or(|id| prior.revisions[id] != *revision)
        });
        Some(removed)
    }

    // Hand any work already parsed to the complete validator on fallback.
    fn patch(
        &mut self,
        input: &Input,
        removed: &BTreeSet<PathBuf>,
        prepared: &mut BTreeMap<PathBuf, document::Parsed>,
        timings: &mut CaptureTimings,
        touched: &mut Vec<Id>,
        graph: Option<PendingGraph>,
    ) -> anyhow::Result<bool> {
        let Some(vault) = self.vault.as_mut().and_then(Arc::get_mut) else {
            return Ok(false);
        };
        // Native identity, placement, completion history and all scheduling
        // data are in the header. An exact byte match retains the validated
        // typed record. Still apply the ordinary Markdown title rules.
        if removed.is_empty()
            && input.files.len() == 1
            && let Some((path, (Kind::WorkItem, revision))) = input.files.first_key_value()
            && let Some(&id) = self.paths.get(path)
            && let Some(item) = vault.work_items.get_mut(&id)
        {
            let start = Instant::now();
            let (_, header, _, body) = document::split(revision.source_bytes())
                .with_context(|| format!("parsing {}", path.display()))?;
            if document::split(vault.revisions[&id].source_bytes())?.1 == header {
                item.title = document::body_title(body)
                    .with_context(|| format!("parsing {}", path.display()))?
                    .to_owned();
                vault.revisions.insert(id, revision.clone());
                touched.push(id);
                timings.validations += 1;
                timings.patched_documents += 1;
                timings.validation_ns += start.elapsed().as_nanos() as u64;
                return Ok(true);
            }
            timings.reuse_ns += start.elapsed().as_nanos() as u64;
        }
        // Structural edits can invalidate native placement or dependencies.
        // Let the complete validator check records across both representations.
        if !vault.work_items.is_empty()
            || vault.work_schedule.is_some()
            || !vault.time_blocks.is_empty()
        {
            return Ok(false);
        }
        timings.validations += 1;
        let mut changed_rows = Vec::new();
        let mut inserted = false;
        let mut recheck_filing = false;
        let mut seen = BTreeSet::new();
        let mut displaced = removed.clone();
        // A rename preserves the exact parsed document. Match bytes, not
        // metadata, and restrict candidates to the names actually removed.
        let moved: BTreeMap<_, _> = removed
            .iter()
            .map(|path| {
                let id = self.paths[path];
                (vault.revisions[&id].source_bytes(), id)
            })
            .collect();
        for (path, (kind, rev)) in &input.files {
            let parsed = match prepared.entry(path.clone()) {
                std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::btree_map::Entry::Vacant(e)
                    if *kind == Kind::Unit
                        && let Some(id) = moved.get(rev.source_bytes()) =>
                {
                    let doc = &vault.units[id];
                    e.insert((doc.title.clone(), Metadata::Unit(doc.data.clone())))
                }
                std::collections::btree_map::Entry::Vacant(e) => {
                    let start = Instant::now();
                    let doc = document::parse(rev.source_bytes())
                        .with_context(|| format!("parsing {}", path.display()))?;
                    timings.parsed += 1;
                    timings.parse_ns += start.elapsed().as_nanos() as u64;
                    e.insert(doc)
                }
            };
            let start = Instant::now();
            let meta = &parsed.1;
            let (id, actual) = meta.identity();
            ensure!(
                actual == *kind,
                "{} has {actual:?} schema, expected {kind:?}",
                path.display()
            );
            let existing = self.paths.get(path).copied();
            if !seen.insert(id) {
                return Ok(false);
            }
            if existing != Some(id) {
                if existing.is_some() {
                    if actual != Kind::Unit {
                        return Ok(false);
                    }
                    displaced.insert(path.clone());
                }
                // A moved UUID must vacate its previous name in this same
                // batch. The complete validator handles cross-type changes.
                if let Some(source) = vault.source(id)
                    && (!vault.is_work_unit(id)
                        || actual != Kind::Unit
                        || !(removed.contains(source) || input.files.contains_key(source)))
                {
                    return Ok(false);
                }
            }
            match meta {
                Metadata::Unit(unit) => {
                    recheck_filing |= vault
                        .units
                        .get(&id)
                        .is_some_and(|d| d.data.project_id != unit.project_id);
                    if vault
                        .tasks
                        .get(&unit.parent_task_id)
                        .is_none_or(|task| task.data.project_id != unit.project_id)
                    {
                        return Ok(false);
                    }
                    match vault.units.get(&id) {
                        None => inserted = true,
                        Some(old) if graph.is_none() && old.data.depends_on != unit.depends_on => {
                            changed_rows.push(path)
                        }
                        _ => {}
                    }
                }
                Metadata::Task(task) => {
                    let Some(old) = vault.tasks.get(&id).map(|doc| &doc.data) else {
                        return Ok(false);
                    };
                    if (old.project_id, old.recurrence, old.occurrence)
                        != (task.project_id, task.recurrence, task.occurrence)
                    {
                        return Ok(false);
                    }
                }
                Metadata::Event(event) => {
                    if let Some(rule) = event.recurrence {
                        rule.validate_event(event.when).with_context(|| {
                            format!("validating recurring event {}", path.display())
                        })?;
                    }
                }
                Metadata::Reminder(reminder) => {
                    if let Some(target) = reminder.target_id
                        && !vault.is_reminder_target(target)
                    {
                        return Ok(false);
                    }
                }
                Metadata::Inbox(entry) => {
                    if let Some(project) = entry.project_id
                        && !vault.projects.contains_key(&project)
                    {
                        return Ok(false);
                    }
                }
                Metadata::WorkItem(_) | Metadata::WorkSchedule(_) | Metadata::TimeBlock(_) => {
                    return Ok(false);
                }
                Metadata::Project(_) => {}
            }
            timings.validation_ns += start.elapsed().as_nanos() as u64;
        }
        let start = Instant::now();
        // Resolve by UUID only after all destinations are known. This admits
        // swaps without treating a transient absence as a dangling reference.
        let mut deleted = false;
        for path in displaced {
            let id = self.paths.remove(&path).expect("previous unit path");
            if !seen.contains(&id) {
                vault.units.remove(&id);
                vault.work_item_locations.remove(&id);
                vault.revisions.remove(&id);
                touched.push(id);
                deleted = true;
            }
        }
        let structural = inserted || deleted || matches!(graph, Some(PendingGraph::Rebuild(_)));
        if structural {
            self.batch.blocked_changes = None;
        }
        // Apply edges against the old statuses, then let status transitions
        // propagate along the final adjacency, including mixed external edits.
        let rebuild = match graph {
            Some(PendingGraph::Rebuild(full)) => {
                self.batch.dependencies = None;
                Some(full)
            }
            _ if inserted || deleted => {
                self.batch.dependencies = None;
                None
            }
            incoming if !changed_rows.is_empty() || incoming.is_some() => {
                let started = Instant::now();
                let plan = if let Some(PendingGraph::Edit(plan)) = incoming {
                    timings.graph_reused += 1;
                    plan
                } else {
                    let rows = changed_rows.into_iter().map(|path| {
                        let Metadata::Unit(unit) = &prepared[path].1 else {
                            unreachable!("verified work unit")
                        };
                        (unit.id, unit.depends_on.as_slice())
                    });
                    let plan = vault.graph.plan_dependencies(rows).map_err(|error| {
                        crate::graph_error(error, |id| {
                            prepared
                                .iter()
                                .find_map(|(path, (_, m))| {
                                    (m.identity().0 == id).then_some(path.as_path())
                                })
                                .unwrap_or_else(|| &vault.units[&id].path)
                        })
                    })?;
                    timings.topology(&plan, 0);
                    plan
                };
                ensure!(
                    vault
                        .graph
                        .apply_dependencies(&plan, |id| self.batch.flip(id)),
                    "stale dependency plan"
                );
                if let Some(delta) = &mut self.batch.dependencies {
                    delta.record(&plan);
                }
                timings.dag_ns += started.elapsed().as_nanos() as u64;
                None
            }
            _ => None,
        };
        for (path, (_, revision)) in &input.files {
            let (title, metadata) = prepared.remove(path).expect("parsed document");
            let (id, _) = metadata.identity();
            if !self.paths.contains_key(path) {
                self.paths.insert(path.clone(), id);
            }
            vault.revisions.insert(id, revision.clone());
            touched.push(id);
            macro_rules! install {
                ($table:ident,$data:ident) => {{
                    vault.$table.insert(
                        id,
                        Document {
                            path: path.clone(),
                            title,
                            data: $data,
                        },
                    );
                }};
            }
            match metadata {
                Metadata::Unit(data) => {
                    if !structural {
                        for dep in vault.graph.set_status(id, data.status)? {
                            self.batch.flip(dep);
                        }
                    }
                    timings.patched_units += 1;
                    vault.work_item_locations.insert(
                        id,
                        mcbtodo_domain::WorkItemLocation {
                            depth: 2,
                            project_id: Some(data.project_id),
                        },
                    );
                    install!(units, data);
                }
                Metadata::Task(data) => install!(tasks, data),
                Metadata::Project(data) => install!(projects, data),
                Metadata::Event(data) => install!(events, data),
                Metadata::Reminder(data) => install!(reminders, data),
                Metadata::Inbox(data) => install!(inbox, data),
                Metadata::WorkItem(_) | Metadata::WorkSchedule(_) | Metadata::TimeBlock(_) => {
                    unreachable!("validated above")
                }
            }
        }
        if deleted || recheck_filing {
            for doc in vault.inbox.values() {
                crate::validate_filing(&doc.data, &vault.units)?
            }
        } else {
            for entry in touched.iter().filter_map(|id| vault.inbox.get(id)) {
                crate::validate_filing(&entry.data, &vault.units)?
            }
        }
        if deleted {
            for reminder in vault.reminders.values() {
                if let Some(id) = reminder.data.target_id {
                    crate::require_reference(
                        vault.is_reminder_target(id),
                        &reminder.path,
                        "Task or WorkUnit",
                        id,
                    )?;
                }
            }
        }
        if let Some(graph) = rebuild {
            vault.graph = *graph;
            timings.graph_reused += 1;
        } else if structural {
            let mut units = touched.iter().filter(|id| !vault.inbox.contains_key(id));
            if let Some(id) = units.next()
                && units.next().is_none()
                && match vault.units.get(id) {
                    Some(unit) => vault.graph.try_insert_leaf(&unit.data),
                    None => vault.graph.try_remove_leaf(*id),
                }
            {
                timings.graph_splices += 1;
            } else {
                timings.graph_builds += 1;
                vault.graph = crate::build_graph(&vault.units)?;
            }
        }
        timings.patched_documents += input.files.len();
        timings.validation_ns += start.elapsed().as_nanos() as u64;
        Ok(true)
    }

    fn rebuild(
        &mut self,
        input: Input,
        timezone: Tz,
        timings: &mut CaptureTimings,
        touched: &mut Vec<Id>,
        prepared: BTreeMap<PathBuf, document::Parsed>,
        checkpoint: Option<Box<crate::cache::Checkpoint>>,
    ) -> anyhow::Result<Arc<Vault>> {
        self.batch.blocked_changes = None;
        self.batch.dependencies = None;
        let vault = Arc::new(
            if self.vault.is_none()
                && prepared.is_empty()
                && let (Some(cache), Some(checkpoint)) = (&self.cache, checkpoint)
            {
                cache.load(&self.root, timezone, input, *checkpoint, timings)?
            } else {
                input.parse_with_changes(timezone, self.vault.take(), timings, touched, prepared)?
            },
        );
        let start = Instant::now();
        touched.sort_unstable();
        touched.dedup();
        self.paths = vault
            .revisions
            .keys()
            .map(|&id| (vault.source(id).unwrap().to_owned(), id))
            .collect();
        timings.reuse_ns += start.elapsed().as_nanos() as u64;
        Ok(vault)
    }
}
