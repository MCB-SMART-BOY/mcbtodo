//! Unix-only test fixture comparing two prototype persistence strategies.
use anyhow::{Context, Result, ensure};
use mcbtodo_domain::Id;
use mcbtodo_platform::owner_lock::OwnerLock;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};

mod continuous;
mod log;
mod markdown;
mod protocol;
mod recovery_bench;
mod sqlite;
mod tests;

pub type Hash = String;

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Engine {
    Sqlite,
    Log,
}
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    Open,
    Managed,
}
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub workspace: Id,
    pub epoch: Id,
    pub mode: Mode,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub identity: Identity,
    pub version: u64,
    pub digest: Hash,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub id: Id,
    pub path: String,
    pub kind: String,
    pub title: String,
    pub status: Option<String>,
    pub dependencies: Vec<Id>,
    pub parent: Option<Id>,
    pub project: Option<Id>,
    pub source: String,
    pub digest: Hash,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub id: Id,
    pub before: Option<Hash>,
    pub after: Option<Document>,
}
#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub enum Origin {
    Application,
    External,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Event {
    pub id: Id,
    pub document: Id,
    pub kind: String,
    pub payload: String,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: Id,
    pub parent: Cursor,
    pub origin: Origin,
    pub changes: Vec<Change>,
    pub events: Vec<Event>,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub id: Id,
    pub fingerprint: Hash,
    pub parent_digest: Hash,
    pub cursor: Cursor,
    pub events: Vec<Id>,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub request: Request,
    pub receipt: Receipt,
}
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
struct State {
    head: Cursor,
    documents: BTreeMap<Id, Document>,
    requests: BTreeMap<Id, Receipt>,
    events: BTreeMap<Id, Event>,
}

fn hash(bytes: &[u8]) -> Hash {
    blake3::hash(bytes).to_hex().to_string()
}

// Armed only in the dedicated crash-test child. The continuous benchmark
// should exercise a single write per group and perform no environment lookups.
static INTERRUPT: OnceLock<String> = OnceLock::new();

fn interrupt(phase: &str) {
    if INTERRUPT.get().is_some_and(|point| point == phase) {
        std::process::exit(73);
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Page {
    Delta(Vec<Commit>),
    Reset {
        head: Cursor,
        documents: Vec<Document>,
        events: Vec<Event>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: u32,
    engine: Engine,
    initial: Cursor,
    // The order of facts carried by an import or a restored epoch.
    prior_events: Vec<Id>,
}

enum Backend {
    Log(Box<log::Log>),
    Sqlite(Box<sqlite::Sqlite>),
}

/// One local writer. The private directory must not be edited by other
/// programs. Markdown I/O belongs to the import/projection boundary.
/// Accessors describe the last acknowledged in-memory view. After an I/O
/// error drop this owner, resume from a witnessed cursor and retry the
/// original request. Absence from this instance does not imply rollback.
pub struct Authority {
    dir: PathBuf,
    backend: Backend,
    state: State,
    manifest: Manifest,
    // One UUID per version, indexing the retained idempotency receipts.
    order: Vec<Id>,
    floor: u64,
    failed: bool,
    // The backend must close before the directory becomes writable again.
    _lock: OwnerLock,
}

const MANIFEST: &str = "workspace.json";

impl Authority {
    /// Creates an independent private working directory. Existing directories
    /// (including interrupted creates) are never overwritten or auto-adopted.
    pub fn create(
        dir: &Path,
        engine: Engine,
        identity: Identity,
        documents: Vec<Document>,
    ) -> Result<Self> {
        Self::seed(dir, engine, identity, documents, vec![])
    }

    fn seed(
        dir: &Path,
        engine: Engine,
        identity: Identity,
        documents: Vec<Document>,
        events: Vec<Event>,
    ) -> Result<Self> {
        ensure!(cfg!(unix), "durable authority needs Unix directory sync");
        let prior_events = events.iter().map(|e| e.id).collect::<Vec<_>>();
        let events = events
            .into_iter()
            .map(|e| (e.id, e))
            .collect::<BTreeMap<_, _>>();
        ensure!(
            events.len() == prior_events.len(),
            "duplicate imported event"
        );
        let state = State::initial(identity, documents, events, &prior_events)?;
        let manifest = Manifest {
            format: 1,
            engine,
            initial: state.head.clone(),
            prior_events,
        };
        fs::DirBuilder::new().mode(0o700).create(dir)?;
        let dir = dir.canonicalize()?;
        let guard = OwnerLock::acquire(&dir)?;
        let backend = match engine {
            Engine::Sqlite => Backend::Sqlite(Box::new(sqlite::Sqlite::create(&dir, &state)?)),
            Engine::Log => Backend::Log(Box::new(log::Log::create(&dir, &state)?)),
        };
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(
            &mut tmp,
            &(hash(&serde_json::to_vec(&manifest)?), &manifest),
        )?;
        tmp.as_file().sync_all()?;
        interrupt("manifest-staged");
        tmp.persist_noclobber(dir.join(MANIFEST))?;
        guard.sync_all()?;
        File::open(dir.parent().context("missing parent")?)?.sync_all()?;
        Ok(Self {
            dir,
            backend,
            state,
            manifest,
            order: vec![],
            floor: 0,
            failed: false,
            _lock: guard,
        })
    }

    /// For maintenance when the caller has no external witness. A valid,
    /// whole-directory rollback is indistinguishable from an earlier backup.
    pub fn inspect(dir: &Path) -> Result<Self> {
        Self::load(dir, None, None)
    }

    /// Require the caller's exact independently retained head.
    pub fn open(dir: &Path, expected: &Cursor) -> Result<Self> {
        Self::load(dir, Some(expected), None)
    }

    /// Recover a lost response: the witnessed version must be on our chain.
    pub fn resume(dir: &Path, witness: &Cursor) -> Result<Self> {
        let owner = Self::inspect(dir)?;
        owner.verify_cursor(witness)?;
        Ok(owner)
    }

    /// Only a short final log frame is repairable. Preserve its bytes and
    /// require the precise last verified cursor before changing the file.
    pub fn repair_tail(dir: &Path, expected: &Cursor) -> Result<Self> {
        Self::load(dir, Some(expected), Some(expected))
    }

    fn load(dir: &Path, expected: Option<&Cursor>, repair: Option<&Cursor>) -> Result<Self> {
        let lock = OwnerLock::acquire(dir)?;
        let dir = dir.canonicalize()?;
        let name = dir.join(MANIFEST);
        ensure!(
            fs::symlink_metadata(&name)?.is_file(),
            "invalid workspace metadata"
        );
        let (checksum, manifest): (Hash, Manifest) = serde_json::from_slice(&fs::read(name)?)?;
        ensure!(
            checksum == hash(&serde_json::to_vec(&manifest)?)
                && manifest.format == 1
                && manifest.initial.version == 0,
            "damaged or unknown workspace metadata"
        );
        if let Some(anchor) = expected {
            ensure!(
                manifest.initial.identity == anchor.identity,
                "workspace or epoch mismatch"
            );
        }
        let (backend, state, floor) = match manifest.engine {
            Engine::Log => {
                let (store, state, floor) = log::Log::open(&dir, repair, &manifest)?;
                (Backend::Log(Box::new(store)), state, floor)
            }
            Engine::Sqlite => {
                ensure!(repair.is_none(), "SQLite does not use log tail repair");
                let (store, state, floor) = sqlite::Sqlite::open(&dir)?;
                (Backend::Sqlite(Box::new(store)), state, floor)
            }
        };
        ensure!(
            state.head.identity == manifest.initial.identity && floor <= state.head.version,
            "store identity or floor mismatch"
        );
        if let Some(expected) = expected {
            ensure!(
                *expected == state.head,
                "head mismatch: workspace advanced or rolled back"
            );
        }
        let order = state.validate_manifest(&manifest)?;
        Ok(Self {
            dir,
            backend,
            state,
            manifest,
            order,
            floor,
            failed: false,
            _lock: lock,
        })
    }

    pub fn head(&self) -> &Cursor {
        &self.state.head
    }
    pub fn floor(&self) -> u64 {
        self.floor
    }
    pub fn engine(&self) -> Engine {
        self.manifest.engine
    }
    pub fn documents(&self) -> &BTreeMap<Id, Document> {
        &self.state.documents
    }
    pub fn events(&self) -> &BTreeMap<Id, Event> {
        &self.state.events
    }
    pub fn receipt(&self, id: Id) -> Option<&Receipt> {
        self.state.requests.get(&id)
    }
    pub fn cursor(&self, version: u64) -> Result<&Cursor> {
        ensure!(version <= self.head().version, "cursor ahead of head");
        if version == 0 {
            Ok(&self.manifest.initial)
        } else {
            Ok(&self.state.requests[&self.order[version as usize - 1]].cursor)
        }
    }
    fn verify_cursor(&self, cursor: &Cursor) -> Result<()> {
        ensure!(
            self.cursor(cursor.version)? == cursor,
            "different workspace, epoch or version digest"
        );
        Ok(())
    }

    pub fn ordered_events(&self) -> impl Iterator<Item = &Event> {
        self.manifest
            .prior_events
            .iter()
            .chain(
                self.order
                    .iter()
                    .flat_map(|id| &self.state.requests[id].events),
            )
            .map(|id| &self.state.events[id])
    }

    pub fn snapshot(&self, timezone: chrono_tz::Tz) -> Result<crate::Vault> {
        self.ready()?;
        self.state.vault(timezone)
    }

    /// Fork a verified backup into a fresh epoch in a *new* directory.
    /// Historical events stay ordered. Old request keys and cursors are fenced.
    pub fn restore_into(&self, dir: &Path, engine: Engine, mode: Mode) -> Result<Self> {
        self.ready()?;
        let parent = dir.parent().context("missing destination parent")?;
        let parent = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        ensure!(
            !parent.canonicalize()?.starts_with(&self.dir),
            "restore outside the source store"
        );
        Self::seed(
            dir,
            engine,
            Identity {
                workspace: self.head().identity.workspace,
                epoch: Id::new_v4(),
                mode,
            },
            self.documents().values().cloned().collect(),
            self.ordered_events().cloned().collect(),
        )
    }

    fn ready(&self) -> Result<()> {
        ensure!(
            !self.failed,
            "ambiguous storage result, reopen before continuing"
        );
        Ok(())
    }

    /// Each new request gets a version. All new versions become durable in
    /// one transaction. Duplicate requests return their original receipts.
    pub fn submit(&mut self, group: Vec<Request>) -> Result<Vec<Receipt>> {
        self.ready()?;
        ensure!(!group.is_empty(), "empty transaction group");
        let before = self.state.head.clone();
        let mut undo = vec![];
        let mut fresh = Vec::new();
        let mut answers = Vec::with_capacity(group.len());
        let result = (|| -> Result<()> {
            for request in group {
                let receipt = request.receipt()?;
                if let Some(known) = self.state.requests.get(&request.id) {
                    ensure!(*known == receipt, "same request ID with different input");
                    answers.push(receipt);
                    continue;
                }
                let commit = Commit { request, receipt };
                self.state.apply(&commit, &mut undo)?;
                answers.push(commit.receipt.clone());
                fresh.push(commit);
            }
            if !fresh.is_empty() {
                self.failed = true;
                match &mut self.backend {
                    Backend::Log(b) => b.append(&fresh)?,
                    Backend::Sqlite(b) => b.append(&fresh)?,
                }
                self.failed = false;
            }
            Ok(())
        })();
        if let Err(error) = result {
            for (id, old) in undo.into_iter().rev() {
                match old {
                    Some(d) => {
                        self.state.documents.insert(id, d);
                    }
                    None => {
                        self.state.documents.remove(&id);
                    }
                }
            }
            for c in fresh {
                self.state.requests.remove(&c.request.id);
                for e in c.request.events {
                    self.state.events.remove(&e.id);
                }
            }
            self.state.head = before;
            if self.failed {
                return Err(error.context(
                    "storage outcome unknown; reopen with a witness and retry the same request",
                ));
            }
            return Err(error);
        }
        self.order.extend(fresh.iter().map(|c| c.request.id));
        Ok(answers)
    }

    /// Read retained transitions in order. If the cursor predates retention,
    /// the returned image is for rebuilding, never for reissuing side effects.
    pub fn read(&mut self, after: &Cursor, limit: usize) -> Result<Page> {
        self.page(after, limit, u64::MAX)
    }

    /// A current-state consumer can skip replay when the backlog exceeds
    /// its own budget. Intermediate events must not be dispatched on reset.
    pub fn read_view(&mut self, after: &Cursor, budget: usize) -> Result<Page> {
        self.page(after, budget.max(1), budget as u64)
    }

    fn page(&mut self, after: &Cursor, limit: usize, budget: u64) -> Result<Page> {
        self.ready()?;
        self.verify_cursor(after)?;
        ensure!(limit > 0, "expected positive page size");
        if after.version < self.floor || self.head().version - after.version > budget {
            return Ok(Page::Reset {
                head: self.head().clone(),
                documents: self.documents().values().cloned().collect(),
                events: self.ordered_events().cloned().collect(),
            });
        }
        let n = limit.min((self.head().version - after.version) as usize);
        if n == 0 {
            return Ok(Page::Delta(vec![]));
        }
        self.failed = true;
        let changes = match &mut self.backend {
            Backend::Log(b) => b.read(after.version, n)?,
            Backend::Sqlite(b) => b.read(after.version, n)?,
        };
        ensure!(changes.len() == n, "missing history");
        let mut parent = after;
        for c in &changes {
            c.validate()?;
            ensure!(
                &c.request.parent == parent && self.receipt(c.request.id) == Some(&c.receipt),
                "history diverged"
            );
            parent = &c.receipt.cursor;
        }
        self.failed = false;
        Ok(Page::Delta(changes))
    }

    /// Preserve all delta pages while making recovery cheaper.
    pub fn checkpoint(&mut self) -> Result<()> {
        self.ready()?;
        self.failed = true;
        match &mut self.backend {
            Backend::Log(b) => b.checkpoint(&self.state)?,
            Backend::Sqlite(b) => b.checkpoint(&self.state)?,
        }
        self.failed = false;
        Ok(())
    }
    /// A lagging reader receives a complete snapshot instead of a gap.
    /// The request and event indexes outlive the delta retention window.
    pub fn compact(&mut self) -> Result<()> {
        self.ready()?;
        self.failed = true;
        match &mut self.backend {
            Backend::Log(b) => b.compact(&self.state)?,
            Backend::Sqlite(b) => b.compact(&self.state)?,
        }
        self.floor = self.head().version;
        self.failed = false;
        Ok(())
    }
}
