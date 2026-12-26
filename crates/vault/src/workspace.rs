//! Exclusive, local workspace. SQLite decides which pre-published immutable
//! objects exist logically. A directory entry alone never changes a work item.
#[cfg_attr(windows, path = "workspace/content_windows.rs")]
mod content;
#[cfg(unix)]
mod portable;
pub use crate::BACKUP_MANIFEST;
#[cfg(unix)]
pub use portable::{BackupInfo, Restored, Upgraded};
#[cfg(all(test, unix))]
mod tests;

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, workspace::*};
use mcbtodo_platform::owner_lock::OwnerLock;
#[cfg(windows)]
use mcbtodo_platform::private_file;
#[cfg(unix)]
use mcbtodo_platform::workspace::manifest::manifest_text;
use mcbtodo_platform::workspace::manifest::{ensure_published, manifest_for, read_manifest};
pub use mcbtodo_platform::workspace::manifest::{requires_upgrade, workspace_id};
use mcbtodo_platform::workspace::{WORKSPACE_DIR, WORKSPACE_INIT};
use mcbtodo_storage_sqlite::workspace::{
    Changes, OpenTimings, Recovered, Store, WriteTimings, contract,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};
#[cfg(unix)]
use std::{
    fs::{DirBuilder, File},
    io::Read,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
};

// Every execution change journals the complete item. Reserve room before
// starting for 24 full outcomes, feedback, reassignment and JSON escaping
// under the 32 MiB commit limit. Never trim history, or refuse to close an
// existing attempt merely because it crossed this admission threshold.
fn check_execution_capacity(execution: &Execution) -> Result<()> {
    if serde_json::to_vec(execution)?.len() > 1024 * 1024 {
        return Err(service::FailureCode::InvalidRequest)
            .context("execution history exceeds 1 MiB. Start a new work item");
    }
    Ok(())
}

#[derive(Default, Serialize)]
pub struct Timings {
    pub lookup_ns: u128,
    pub address_ns: u128,
    pub stage_ns: u128,
    pub plan_ns: u128,
    #[serde(flatten)]
    pub write: WriteTimings,
    pub apply_ns: u128,
}

#[derive(Serialize)]
pub struct RecoveryTimings {
    pub owner_ns: u128,
    #[serde(flatten)]
    pub store: OpenTimings,
    pub content_ns: u128,
}
/// Fresh durable changes only. Receipt lookup (including an old successful
/// commit) has no publication. Before-images stay in memory for invalidation.
pub struct Publication {
    pub changes: Vec<Change>,
    pub replaced: Vec<WorkItem>,
    pub reblocked: Vec<Id>,
}

pub struct Workspace {
    store: Store,
    state: State,
    revisions: BTreeMap<Id, Resource>,
    control: PathBuf,
    content_fault: std::cell::Cell<bool>,
}

fn manifest(id: Id) -> String {
    manifest_for(id, contract())
}

#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
fn publish(root: &File) -> Result<()> {
    rustix::fs::renameat_with(
        root,
        WORKSPACE_INIT,
        root,
        WORKSPACE_DIR,
        rustix::fs::RenameFlags::NOREPLACE,
    )?;
    root.sync_all()?;
    Ok(())
}
#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "android", target_vendor = "apple"))
))]
fn publish(_: &File) -> Result<()> {
    anyhow::bail!("atomic no-replace workspace initialization unsupported on this platform")
}

fn only_entry(root: &Path, allowed: &str) -> Result<()> {
    for entry in fs::read_dir(root)? {
        ensure!(
            entry?.file_name() == allowed,
            "expected a new or empty workspace directory"
        );
    }
    Ok(())
}

// Reserved paths are never valid roots, even through an alias. Check
// before creating directories to avoid populating a managed content store.
fn check_destination(path: &Path) -> Result<()> {
    let existing = path
        .ancestors()
        .find(|p| p.exists())
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let physical = existing.canonicalize()?;
    ensure!(
        !path
            .iter()
            .chain(physical.iter())
            .any(crate::workspace_marker),
        "workspace cannot live inside a control directory"
    );
    Ok(())
}

impl Workspace {
    pub fn create(root: &Path, name: &str) -> Result<Self> {
        ensure!(
            cfg!(any(
                target_os = "linux",
                target_os = "android",
                target_vendor = "apple",
                windows
            )),
            "atomic workspace publication unsupported on this platform"
        );
        let scope = Facts::root(Id::new_v4(), name)?;
        let id = scope.id;
        check_destination(root)?;
        #[cfg(unix)]
        if !root.try_exists()? {
            DirBuilder::new().recursive(true).mode(0o700).create(root)?;
            let path = root.canonicalize()?;
            File::open(path.parent().context("expected a workspace parent")?)?.sync_all()?;
        }
        #[cfg(windows)]
        if !root.try_exists()? {
            if let Some(parent) = root.parent() {
                fs::create_dir_all(parent)?;
            }
            private_file::create_private_dir(root)?;
        }
        let root = root.canonicalize()?;
        only_entry(&root, "")?;
        #[cfg(unix)]
        let dir = File::open(&root)?;
        let stage = root.join(WORKSPACE_INIT);
        #[cfg(unix)]
        DirBuilder::new().mode(0o700).create(&stage)?;
        #[cfg(windows)]
        private_file::create_private_dir(&stage)?;
        let owner = OwnerLock::acquire(&stage)?;
        only_entry(&root, WORKSPACE_INIT)?;
        content::initialize(&stage)?;
        Store::create(&stage, &owner, scope)?;
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options
            .create_new(true)
            .write(true)
            .open(stage.join("manifest.toml"))?;
        file.write_all(manifest(id).as_bytes())?;
        file.sync_all()?;
        owner.sync_all()?;
        only_entry(&root, WORKSPACE_INIT)?;
        #[cfg(unix)]
        publish(&dir)?;
        #[cfg(windows)]
        let owner = {
            // Windows cannot rename a directory while its children are open.
            // Keep the reservation until every file is flushed, then check
            // the directory identity again before admitting a single write.
            drop(file);
            owner.check(&stage)?;
            let identity = private_file::directory_id(&stage)?;
            let control = root.join(WORKSPACE_DIR);
            drop(owner);
            private_file::publish(&stage, &control)?;
            let owner = OwnerLock::acquire(&control)?;
            ensure!(
                private_file::directory_id(&control)? == identity && read_manifest(&control)? == id,
                "workspace replaced during publication"
            );
            owner
        };
        only_entry(&root, WORKSPACE_DIR)?;
        Self::load(root.join(WORKSPACE_DIR), owner, Instant::now()).map(|r| r.0)
    }

    pub fn open(root: &Path) -> Result<Self> {
        Ok(Self::profile_open(root)?.0)
    }

    pub fn profile_open(root: &Path) -> Result<(Self, RecoveryTimings)> {
        Self::open_with(root, content::verify)
    }

    fn open_with(
        root: &Path,
        verify: impl FnMut(&Path, &str, u64) -> Result<()>,
    ) -> Result<(Self, RecoveryTimings)> {
        let start = Instant::now();
        let root = root.canonicalize()?;
        ensure!(
            !root.iter().any(crate::workspace_marker),
            "workspace cannot live inside a control directory"
        );
        ensure_published(&root)?;
        let control = root.join(WORKSPACE_DIR);
        let owner = OwnerLock::acquire(&control).context("opening workspace owner")?;
        Self::load_with(control, owner, start, verify)
    }

    fn load(control: PathBuf, owner: OwnerLock, start: Instant) -> Result<(Self, RecoveryTimings)> {
        Self::load_with(control, owner, start, content::verify)
    }

    fn load_with(
        control: PathBuf,
        owner: OwnerLock,
        start: Instant,
        mut verify: impl FnMut(&Path, &str, u64) -> Result<()>,
    ) -> Result<(Self, RecoveryTimings)> {
        owner.check(&control)?;
        let id = read_manifest(&control)?;
        let owner_ns = start.elapsed().as_nanos();
        let Recovered {
            timings,
            store,
            state,
            revisions,
        } = Store::open(&control, owner)?;
        ensure!(store.head().root == id, "workspace root mismatch");
        let start = Instant::now();
        let mut checked = BTreeSet::new();
        for r in revisions.values() {
            if checked.insert((&r.hash, r.len)) {
                verify(&control, &r.hash, r.len)?;
            }
        }
        let ws = Self {
            store,
            state,
            revisions,
            control,
            content_fault: std::cell::Cell::new(false),
        };
        ws.check()?;
        Ok((
            ws,
            RecoveryTimings {
                owner_ns,
                store: timings,
                content_ns: start.elapsed().as_nanos(),
            },
        ))
    }

    pub fn head(&self) -> &Cursor {
        self.store.head()
    }

    // Called only inside the unpublished restore. Never expose a copy with
    // the old epoch or live bearer sessions, even for an empty workspace.
    #[cfg(unix)]
    fn begin_restored_epoch(&mut self, manager: Option<Id>) -> Result<()> {
        self.check()?;
        let base = self.head().clone();
        let mut plan = self.state.restore_plan(&base, manager)?;
        self.store.restore_epoch(&base, &mut plan)?;
        self.state.apply(plan);
        self.check()
    }

    pub fn uncertain(&self) -> bool {
        self.store.uncertain()
    }

    fn check(&self) -> Result<()> {
        ensure_published(self.control.parent().context("missing workspace root")?)?;
        ensure!(
            read_manifest(&self.control)? == self.head().root,
            "workspace root changed"
        );
        self.store.check()
    }

    /// Borrow the one verified set of facts and its DAG at this head.
    pub fn current(&self) -> Result<&State> {
        self.check()?;
        Ok(&self.state)
    }

    pub fn changes_since(&self, base: &Cursor, limit: usize) -> Result<Option<Changes>> {
        self.check()?;
        self.store.changes_since(base, limit)
    }

    pub fn recent_changes(&self, limit: usize, budget: usize) -> Result<Changes> {
        self.check()?;
        self.store.recent_changes(limit, budget)
    }

    pub fn snapshot(&self) -> Result<Snapshot> {
        self.check()?;
        Ok(self.state.snapshot(self.head().clone()))
    }

    pub fn resource(&self, id: Id) -> Result<Option<Resource>> {
        self.check()?;
        Ok(self.state.resource(id).cloned())
    }

    pub fn read(&self, id: Id, revision: Option<Id>) -> Result<Vec<u8>> {
        self.check()?;
        let r = match revision {
            Some(key) => self.revisions.get(&key).filter(|r| r.id == id),
            None => self.state.resource(id),
        }
        .context("unknown resource or revision")?;
        content::read(&self.control, &r.hash, r.len).inspect_err(|_| self.content_fault.set(true))
    }

    /// Filter only the caller's response copy. A successful durable decision
    /// must never turn into a rejection due to a second ownership check.
    pub fn restrict_unlocks(&self, r: &mut Receipt, scope: Id) {
        r.unlocked
            .retain(|id| self.state.visible(Some(scope), *id, true));
    }

    pub fn audit(&self, after: u64, limit: usize) -> Result<Vec<Receipt>> {
        self.check()?;
        self.store.audit(after, limit)
    }

    pub fn by_commit(&self, commit: Id) -> Result<Option<Receipt>> {
        self.check()?;
        self.store.by_commit(commit)
    }

    pub fn receipt(&self, id: Id) -> Result<Option<Receipt>> {
        self.check()?;
        Ok(self.store.receipt(id)?.map(|(_, r)| r))
    }

    /// Reconcile a pending request on a privately owned local copy, including
    /// decisions made in an earlier epoch of the same root. This does not
    /// authorize replay or grant a remote caller access to another actor's receipt.
    pub fn receipt_for(&self, request: &Request) -> Result<Option<Receipt>> {
        use service::FailureCode;
        self.check()?;
        if request.base.root != self.head().root {
            return Err(FailureCode::RootChanged).context("foreign workspace");
        }
        let hash = Self::request_hash(request)?;
        let Some((original, receipt)) = self.store.receipt(request.request_id)? else {
            return Ok(None);
        };
        if hash != original {
            return Err(FailureCode::Conflict)
                .context("request identity reused with different content");
        }
        Ok(Some(receipt))
    }

    fn request_hash(req: &Request) -> Result<String> {
        use service::FailureCode;
        if !(1..=4096).contains(&req.actions.len()) {
            return Err(FailureCode::InvalidRequest).context("invalid action count");
        }
        let bytes = serde_json::to_vec(req)?;
        if bytes.len() > 64 * 1024 * 1024 {
            return Err(FailureCode::InvalidRequest).context("request exceeds 64 MiB");
        }
        Ok(hex::encode(
            Sha256::new()
                .chain_update(b"workspace.request\0")
                .chain_update(&bytes)
                .finalize(),
        ))
    }

    pub fn submit(&mut self, req: &Request) -> Result<Receipt> {
        Ok(self.profile(req)?.0)
    }

    pub fn profile(&mut self, req: &Request) -> Result<(Receipt, Timings)> {
        let (receipt, _, times) = self.decide(req)?;
        Ok((receipt, times))
    }

    pub fn decide(&mut self, req: &Request) -> Result<(Receipt, Option<Publication>, Timings)> {
        self.decide_as(req, None)
    }
    pub fn decide_as(
        &mut self,
        req: &Request,
        actor: Option<mcbtodo_domain::workspace::access::Attribution>,
    ) -> Result<(Receipt, Option<Publication>, Timings)> {
        use service::FailureCode;

        let mut times = Timings::default();
        let start = Instant::now();
        self.check()?;
        if req.base.root != self.head().root || req.base.epoch != self.head().epoch {
            return Err(FailureCode::RootChanged).context("foreign workspace or epoch");
        }
        let hash = Self::request_hash(req)?;
        if let Some((original, reply)) = self.store.receipt(req.request_id)? {
            // Reopening a session for the same user is not authority to replay
            // the prior session's writes. Check ownership before content.
            if let Some(a) = &actor
                && !reply.actor.as_ref().is_some_and(|p| p.same_session(a))
            {
                return Err(FailureCode::PermissionDenied)
                    .context("request belongs to a different user, scope or session");
            }
            if hash != original {
                return Err(FailureCode::Conflict)
                    .context("request identity reused with different content");
            }
            times.lookup_ns = start.elapsed().as_nanos();
            return Ok((reply, None, times));
        }
        ensure!(
            !self.content_fault.get(),
            "resource integrity failure, repair and reopen before writing"
        );
        if &req.base != self.head() {
            return Err(FailureCode::Conflict).context("stale workspace cursor");
        }
        let undo = match req.actions.as_slice() {
            [Action::Undo { commit }] => self.store.by_commit(*commit)?,
            _ => None,
        };
        times.lookup_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        let mut hashes = BTreeMap::new();
        let mut objects = BTreeMap::new();
        for action in &req.actions {
            if let Action::Run {
                update: RunUpdate::Start { item, .. },
            } = action
                && let Some(work) = self.state.item(*item)
            {
                check_execution_capacity(&work.execution)?;
            }
            if let Action::Put { id, text, .. } = action {
                ensure!(text.len() <= 8 * 1024 * 1024, "resource exceeds 8 MiB");
                ensure!(!hashes.contains_key(id), "duplicate resource revision");
                let bytes = text.as_bytes();
                let hash = content::address(bytes);
                objects.entry(hash.clone()).or_insert(bytes);
                hashes.insert(*id, hash);
            }
        }
        times.address_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        let mut plan = self
            .state
            .plan_as(
                req,
                &hashes,
                undo.as_ref(),
                chrono::Utc::now().timestamp_micros(),
                actor.as_ref(),
            )
            .map_err(|e| anyhow::Error::new(FailureCode::InvalidRequest).context(e))?;
        if let Some(actor) = actor {
            plan.attribute(actor);
        }
        times.plan_ns = start.elapsed().as_nanos();
        if !objects.is_empty() {
            let start = Instant::now();
            content::stage(&self.control, objects.iter().map(|(k, v)| (k.as_str(), *v)))
                .inspect_err(|_| self.content_fault.set(true))?;
            #[cfg(all(test, unix))]
            tests::interrupt("directory");
            times.stage_ns = start.elapsed().as_nanos();
            self.check()?;
        }
        times.write = self.store.commit(&req.base, &hash, &mut plan)?;
        let start = Instant::now();
        for change in plan.changes() {
            if let Change::Resource(r) = change {
                self.revisions
                    .entry(r.revision)
                    .or_insert_with(|| r.clone());
            }
        }
        let reblocked = plan.take_reblocked();
        let (result, changes, replaced) = self.state.apply_committed(plan);
        let fresh = (!changes.is_empty()).then_some(Publication {
            changes,
            replaced,
            reblocked,
        });
        times.apply_ns = start.elapsed().as_nanos();
        Ok((result, fresh, times))
    }
}
