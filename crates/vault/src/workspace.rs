//! Exclusive, local workspace. SQLite decides which pre-published immutable
//! objects exist logically. A directory entry alone never changes a work item.
mod content;
mod portable;
pub use crate::BACKUP_MANIFEST;
pub use portable::{BackupInfo, Restored, Upgraded};
#[cfg(test)]
mod tests;

use crate::{WORKSPACE_DIR, WORKSPACE_INIT};
use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, workspace::*};
use mcbtodo_platform::owner_lock::OwnerLock;
use mcbtodo_storage_sqlite::workspace::{
    Changes, OpenTimings, Recovered, Store, WriteTimings, contract,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::Instant,
};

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

fn manifest_for(id: Id, format: &str) -> String {
    format!(
        "format = \"mcbtodo.vault\"\nroot = \"{id}\"\nstore = \"sqlite\"\ncontract = \"sha256:{format}\"\n"
    )
}

fn manifest_text(control: &Path) -> Result<(Id, String)> {
    use rustix::fs::{Mode, OFlags, open, openat};
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let dir = open(control, flags | OFlags::DIRECTORY, Mode::empty())?;
    let file = File::from(openat(&dir, "manifest.toml", flags, Mode::empty())?);
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.nlink() == 1 && meta.len() < 512,
        "invalid workspace manifest"
    );
    let mut text = String::new();
    file.take(512).read_to_string(&mut text)?;
    let id = text
        .lines()
        .nth(1)
        .and_then(|s| s.strip_prefix("root = \""))
        .and_then(|s| s.strip_suffix('"'))
        .context("missing workspace root")?
        .parse()?;
    Ok((id, text))
}

fn read_manifest(control: &Path) -> Result<Id> {
    let (id, text) = manifest_text(control)?;
    if text != manifest(id) {
        ensure!(
            text == manifest_for(id, mcbtodo_storage_sqlite::workspace::UPGRADE_SOURCE),
            "unknown workspace format or contract"
        );
        anyhow::bail!(
            "earlier SQLite format. Stop the old service and run `mcbtodo upgrade SOURCE NEW_ROOT` with a new directory"
        );
    }
    Ok(id)
}

/// Discover an existing current root without opening SQLite or acquiring the owner lock.
pub fn workspace_id(root: &Path) -> Result<Id> {
    ensure_published(root)?;
    read_manifest(&root.join(WORKSPACE_DIR))
}

/// Only a known convertible manifest warrants offering a separate upgrade.
/// The upgrade itself must still verify the entire locked source.
pub fn requires_upgrade(root: &Path) -> Result<bool> {
    ensure_published(root)?;
    let (id, text) = manifest_text(&root.join(WORKSPACE_DIR))?;
    if text == manifest(id) {
        return Ok(false);
    }
    ensure!(
        text == manifest_for(id, mcbtodo_storage_sqlite::workspace::UPGRADE_SOURCE),
        "unknown workspace format or contract"
    );
    Ok(true)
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
#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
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

fn ensure_published(root: &Path) -> Result<()> {
    ensure!(
        matches!(
            fs::symlink_metadata(root.join(WORKSPACE_INIT)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound
        ),
        "unfinished workspace initialization"
    );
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
                target_vendor = "apple"
            )),
            "atomic workspace publication unsupported on this platform"
        );
        let scope = Facts::root(Id::new_v4(), name)?;
        let id = scope.id;
        check_destination(root)?;
        if !root.try_exists()? {
            DirBuilder::new().recursive(true).mode(0o700).create(root)?;
            let path = root.canonicalize()?;
            File::open(path.parent().context("expected a workspace parent")?)?.sync_all()?;
        }
        let root = root.canonicalize()?;
        only_entry(&root, "")?;
        let dir = File::open(&root)?;
        let stage = root.join(WORKSPACE_INIT);
        DirBuilder::new().mode(0o700).create(&stage)?;
        let owner = OwnerLock::acquire(&stage)?;
        only_entry(&root, WORKSPACE_INIT)?;
        content::initialize(&stage)?;
        Store::create(&stage, &owner, scope)?;
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(stage.join("manifest.toml"))?;
        file.write_all(manifest(id).as_bytes())?;
        file.sync_all()?;
        owner.sync_all()?;
        only_entry(&root, WORKSPACE_INIT)?;
        publish(&dir)?;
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
    fn begin_restored_epoch(&mut self) -> Result<()> {
        self.check()?;
        let base = self.head().clone();
        let mut plan = self.state.restore_plan(&base);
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
        let mut times = Timings::default();
        let start = Instant::now();
        self.check()?;
        ensure!(
            req.base.root == self.head().root && req.base.epoch == self.head().epoch,
            "foreign workspace or epoch"
        );
        ensure!(
            (1..=4096).contains(&req.actions.len()),
            "invalid action count"
        );
        let bytes = serde_json::to_vec(req)?;
        ensure!(bytes.len() <= 64 * 1024 * 1024, "request exceeds 64 MiB");
        let hash = hex::encode(
            Sha256::new()
                .chain_update(b"workspace.request\0")
                .chain_update(&bytes)
                .finalize(),
        );
        if let Some((original, reply)) = self.store.receipt(req.request_id)? {
            ensure!(
                hash == original,
                "request identity reused with different content"
            );
            if let Some(a) = &actor {
                ensure!(
                    reply
                        .actor
                        .as_ref()
                        .map_or(a.session.is_none(), |p| p.user == a.user
                            && p.scope == a.scope),
                    "request belongs to a different user or scope"
                );
            }
            times.lookup_ns = start.elapsed().as_nanos();
            return Ok((reply, None, times));
        }
        ensure!(
            !self.content_fault.get(),
            "resource integrity failure, repair and reopen before writing"
        );
        ensure!(&req.base == self.head(), "stale workspace cursor");
        let undo = match req.actions.as_slice() {
            [Action::Undo { commit }] => self.store.by_commit(*commit)?,
            _ => None,
        };
        times.lookup_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        let mut hashes = BTreeMap::new();
        let mut objects = BTreeMap::new();
        for action in &req.actions {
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
        let mut plan = self.state.plan(
            req,
            &hashes,
            undo.as_ref(),
            chrono::Utc::now().timestamp_micros(),
        )?;
        if let Some(actor) = actor {
            plan.attribute(actor);
        }
        times.plan_ns = start.elapsed().as_nanos();
        if !objects.is_empty() {
            let start = Instant::now();
            content::stage(&self.control, objects.iter().map(|(k, v)| (k.as_str(), *v)))
                .inspect_err(|_| self.content_fault.set(true))?;
            #[cfg(test)]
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
