//! The only SQLite writer for a local root. A decision, its typed after-images,
//! events and result have exactly one durability boundary.
mod durability;
mod history;
mod rows;
use durability::Confirmation;

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, workspace::*};
use mcbtodo_platform::owner_lock::OwnerLock;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, TransactionBehavior, config::DbConfig, params,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
#[cfg(windows)]
use std::os::windows::fs::OpenOptionsExt;
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Instant,
};

#[derive(Default, Serialize)]
pub struct WriteTimings {
    /// Exact committed changes.payload length. No-op decisions store no row.
    pub change_bytes: usize,
    pub encode_ns: u128,
    pub begin_ns: u128,
    pub rows_ns: u128,
    pub journal_ns: u128,
    pub commit_ns: u128,
    pub confirm_ns: u128,
}

pub struct Store {
    db: Connection,
    path: PathBuf,
    files: [(u64, u64); 3],
    version: std::cell::Cell<i64>,
    head: Cursor,
    epoch_start: u64,
    confirmation: Confirmation,
    wal_bytes: std::cell::Cell<u64>,
    seal: String,
    uncertain: bool,
    // The connection must close before the root can be acquired again.
    owner: OwnerLock,
}

#[derive(Serialize, Default)]
pub struct OpenTimings {
    pub connect_ns: u128,
    pub integrity_ns: u128,
    pub replay_ns: u128,
    pub verify_rows_ns: u128,
    pub graph_ns: u128,
}

pub struct Recovered {
    pub timings: OpenTimings,
    pub store: Store,
    pub state: State,
    pub revisions: BTreeMap<Id, Resource>,
}

pub type Changes = Vec<(Cursor, Vec<Change>)>;

pub use mcbtodo_platform::workspace::manifest::UPGRADE_SOURCE;

#[test]
fn host_manifest_recognition_matches_the_exact_storage_contract() {
    assert_eq!(
        mcbtodo_platform::workspace::manifest::CURRENT_CONTRACT,
        contract()
    );
}

const AUDIT_SQL: &str = "SELECT c.seq,c.commit_id,c.digest,r.request_id,r.result
    FROM commits c LEFT JOIN receipts r ON r.commit_id=c.commit_id AND r.seq=c.seq
    WHERE c.seq>?1 AND c.seq<=?2 ORDER BY c.seq";

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn contract() -> &'static str {
    static ID: OnceLock<String> = OnceLock::new();
    ID.get_or_init(|| digest(include_bytes!("workspace/contract.json")))
}

// Sample length and identity from the same object. In particular, opening
// an extra file descriptor on Unix would interfere with SQLite's locks.
struct FileStamp {
    id: (u64, u64),
    len: u64,
}

impl FileStamp {
    #[cfg(unix)]
    fn metadata(path: &Path, m: fs::Metadata) -> Result<Self> {
        ensure!(
            m.is_file() && m.nlink() == 1,
            "expected unaliased file at {}",
            path.display()
        );
        Ok(Self {
            id: (m.dev(), m.ino()),
            len: m.len(),
        })
    }

    fn path(path: &Path) -> Result<Self> {
        #[cfg(unix)]
        return Self::metadata(path, fs::symlink_metadata(path)?);
        #[cfg(windows)]
        return Self::opened(path, &private_options().access_mode(0).open(path)?);
    }

    fn opened(path: &Path, file: &File) -> Result<Self> {
        #[cfg(unix)]
        return Self::metadata(path, file.metadata()?);
        #[cfg(windows)]
        Ok(Self {
            id: mcbtodo_platform::private_file::handle_id(file)
                .with_context(|| format!("expected unaliased file at {}", path.display()))?,
            len: file.metadata()?.len(),
        })
    }
}

fn identity(path: &Path) -> Result<(u64, u64)> {
    Ok(FileStamp::path(path)?.id)
}

fn private_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    #[cfg(windows)]
    {
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options
}

fn files(path: &Path) -> Result<([(u64, u64); 3], u64)> {
    ensure!(
        matches!(fs::symlink_metadata(path.with_extension("sqlite3-journal")), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
        "unexpected SQLite sidecar"
    );
    let wal = FileStamp::path(&path.with_extension("sqlite3-wal"))?;
    Ok((
        [
            identity(path)?,
            wal.id,
            identity(&path.with_extension("sqlite3-shm"))?,
        ],
        wal.len,
    ))
}

fn check_sidecars(path: &Path, create: bool) -> Result<()> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let side = path.with_extension(format!("sqlite3{suffix}"));
        match fs::symlink_metadata(&side) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e.into()),
            Ok(_) => {
                // Presence is optional at rest. Never follow aliases through SQLite.
                ensure!(!create && suffix != "-journal", "unexpected SQLite sidecar");
                identity(&side)?;
            }
        }
    }
    Ok(())
}

fn connect(control: &Path, create: bool) -> Result<(Connection, PathBuf, (u64, u64))> {
    let path = control.join("workspace.sqlite3");
    check_sidecars(&path, create)?;
    let inode = identity(&path)?;
    let db = Connection::open_with_flags(
        &path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    ensure!(
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?,
        "cannot disable checkpoint on close"
    );
    db.set_prepared_statement_cache_capacity(48);
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA wal_autocheckpoint=1000;")?;
    let mode: String = if create {
        db.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?
    } else {
        db.pragma_query_value(None, "journal_mode", |row| row.get(0))?
    };
    ensure!(
        mode == "wal" && identity(&path)? == inode,
        "expected stable SQLite WAL database"
    );
    Ok((db, path, inode))
}

fn version(db: &Connection) -> Result<i64> {
    Ok(db.pragma_query_value(None, "data_version", |r| r.get(0))?)
}

impl Store {
    /// Create only inside an unpublished, locked staging directory.
    pub fn create(control: &Path, owner: &OwnerLock, root: Scope) -> Result<()> {
        let check_destination = || {
            owner.check(control)?;
            check_sidecars(&control.join("workspace.sqlite3"), true)?;
            crate::new_database::require_absent(&control.join("confirmed"))
        };
        check_destination()?;
        let seal = crate::new_database::create(control, "workspace.sqlite3", |stage| {
            let (mut db, staged, _) = connect(stage, true)?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            history::initialize(&tx, root)?;
            tx.commit()?;
            let busy: i64 = db.query_row("PRAGMA wal_checkpoint(FULL)", [], |r| r.get(0))?;
            ensure!(busy == 0, "initial checkpoint busy");
            let seal: String = db.query_row("SELECT seal FROM vault", [], |r| r.get(0))?;
            db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
            db.close().map_err(|(_, error)| error)?;
            check_sidecars(&staged, true)?;
            check_destination()?;
            Ok(seal)
        })?;
        Confirmation::install(control, owner, 1, &seal)
    }

    /// Consume exclusive ownership so no connection outlives its lock.
    pub fn open(control: &Path, owner: OwnerLock) -> Result<Recovered> {
        owner.check(control)?;
        let start = Instant::now();
        let mut confirmation = Confirmation::read(control)?;
        let (mut db, path, inode) = connect(control, false)?;
        let mut timings = OpenTimings {
            connect_ns: start.elapsed().as_nanos(),
            ..OpenTimings::default()
        };
        let tx = db.transaction()?;
        let version = version(&tx)?;
        let (files, wal_bytes) = files(&path)?;
        ensure!(files[0] == inode, "database replaced during open");
        let history::Recovery {
            head,
            seal,
            position,
            previous,
            epoch_start,
            facts,
            revisions,
        } = history::recover(&tx, &mut timings)?;
        let start = Instant::now();
        let state = facts.into_state(head.root)?;
        timings.graph_ns = start.elapsed().as_nanos();
        tx.commit()?;
        // At most one decision may have committed before its acknowledgment.
        // Never bless an arbitrary older (but internally consistent) checkpoint.
        confirmation.recover(control, &owner, position, &previous, &seal)?;
        let store = Self {
            db,
            path,
            files,
            owner,
            version: std::cell::Cell::new(version),
            head,
            epoch_start,
            confirmation,
            wal_bytes: std::cell::Cell::new(wal_bytes),
            seal,
            uncertain: false,
        };
        store.check()?;
        store
            .db
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
        Ok(Recovered {
            timings,
            store,
            state,
            revisions,
        })
    }

    pub fn head(&self) -> &Cursor {
        &self.head
    }

    pub fn uncertain(&self) -> bool {
        self.uncertain
    }

    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.uncertain,
            "unknown commit outcome, reopen and look up the request"
        );
        let control = self.path.parent().expect("control directory");
        self.owner.check(control)?;
        self.confirmation.check(control)?;
        self.check_sqlite()
    }

    fn check_sqlite(&self) -> Result<()> {
        let (ids, len) = files(&self.path)?;
        ensure!(ids == self.files, "out-of-band SQLite file replacement");
        let observed = version(&self.db)?;
        if len < self.wal_bytes.get() {
            // A live TRUNCATE checkpoint resets the frame index. A raw
            // truncation can instead leave readers pointing beyond EOF.
            let (busy, frames): (i64, i64) =
                self.db
                    .query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })?;
            ensure!(
                busy == 0 && frames == 0,
                "workspace WAL truncated while in use"
            );
        }
        if observed != self.version.get() {
            // SQLite also invalidates cached pages on a TRUNCATE checkpoint.
            // Accept that exceptional path only after revalidating the exact
            // logical state. A SQL mutation followed by TRUNCATE must fail.
            ensure!(
                len == 0 && self.db.is_autocommit(),
                "out-of-band SQLite change, reopen and verify"
            );
            self.recheck_checkpoint(observed)
                .context("out-of-band SQLite change, reopen and verify")?;
        }
        self.wal_bytes.set(len);
        Ok(())
    }

    fn recheck_checkpoint(&self, observed: i64) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        let recovered = history::recover(&tx, &mut OpenTimings::default())?;
        ensure!(
            recovered.head == self.head && recovered.seal == self.seal,
            "workspace changed at checkpoint"
        );
        tx.commit()?;
        ensure!(
            version(&self.db)? == observed,
            "SQLite changed during checkpoint verification"
        );
        self.version.set(observed);
        Ok(())
    }

    pub fn receipt(&self, id: Id) -> Result<Option<(String, Receipt)>> {
        ensure!(!id.is_nil(), "nil request identity");
        self.check()?;
        let row: Option<(String, Vec<u8>)> = self
            .db
            .prepare_cached("SELECT request_hash,result FROM receipts WHERE request_id=?1")?
            .query_row([id.as_bytes()], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        self.check()?;
        row.map(|(hash, bytes)| {
            let receipt: Receipt = serde_json::from_slice(&bytes)?;
            ensure!(receipt.request_id == id, "receipt identity mismatch");
            Ok((hash, receipt))
        })
        .transpose()
    }

    /// Read accepted commits in (base, head], omitting no-op decisions.
    /// None is a cursor mismatch. Missing/corrupt history is an error.
    pub fn changes_since(&self, base: &Cursor, limit: usize) -> Result<Option<Changes>> {
        ensure!(limit != 0, "a change page must allow at least one commit");
        self.check()?;
        if base.root != self.head.root
            || base.epoch != self.head.epoch
            || base.seq > self.head.seq
            || base.seq < self.epoch_start
        {
            return Ok(None);
        }
        if base.seq == self.head.seq {
            return Ok((base == &self.head).then(Vec::new));
        }
        let tx = self.db.unchecked_transaction()?;
        let page = history::changes_since(&tx, base, &self.head, limit, CHANGE_PAGE_BYTES)?;
        tx.commit()?;
        self.check()?;
        Ok(page)
    }

    /// Return a verified, contiguous suffix of this epoch in commit order.
    /// The budget counts both change and receipt bytes. If the latest commit
    /// exceeds it, return nothing instead of silently skipping that commit.
    pub fn recent_changes(&self, limit: usize, budget: usize) -> Result<Changes> {
        ensure!(
            limit > 0 && (1..=CHANGE_PAGE_BYTES).contains(&budget),
            "invalid history budget"
        );
        self.check()?;
        let tx = self.db.unchecked_transaction()?;
        let page = history::recent_changes(&tx, &self.head, self.epoch_start, limit, budget)?;
        tx.commit()?;
        self.check()?;
        Ok(page)
    }

    pub fn by_commit(&self, id: Id) -> Result<Option<Receipt>> {
        self.check()?;
        let row: Option<Vec<u8>> = self
            .db
            .prepare_cached("SELECT result FROM receipts WHERE commit_id=?1")?
            .query_row([id.as_bytes()], |r| r.get(0))
            .optional()?;
        self.check()?;
        row.map(|bytes| {
            let receipt: Receipt = serde_json::from_slice(&bytes)?;
            ensure!(receipt.commit == Some(id), "commit identity mismatch");
            Ok(receipt)
        })
        .transpose()
    }

    /// Full-root commit receipts for the trusted owner. Seek by sequence so
    /// even long runs of no-op decisions need no scan. Genesis is sequence 0.
    pub fn audit(&self, after: u64, limit: usize) -> Result<Vec<Receipt>> {
        ensure!(limit != 0, "an audit page must allow at least one commit");
        self.check()?;
        let count = self
            .head
            .seq
            .saturating_sub(after)
            .min(u64::try_from(limit)?);
        if count == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = self.db.prepare_cached(AUDIT_SQL)?;
        let mut rows = stmt.query(params![
            i64::try_from(after)?,
            i64::try_from(after + count)?
        ])?;
        let mut page = Vec::new();
        let mut remaining = CHANGE_PAGE_BYTES;
        for seq in (after + 1)..=(after + count) {
            let row = rows.next()?.context("missing audit record")?;
            let bytes = row.get_ref(4)?.as_blob()?;
            if bytes.len() > remaining {
                ensure!(!page.is_empty(), "audit page cannot fit a single receipt");
                break;
            }
            remaining -= bytes.len();
            let r: Receipt = serde_json::from_slice(bytes)?;
            ensure!(
                seq == u64::try_from(row.get::<_, i64>(0)?)?
                    && r.cursor.seq == seq
                    && r.cursor.root == self.head.root
                    && (seq < self.epoch_start || r.cursor.epoch == self.head.epoch)
                    && r.cursor.digest == row.get_ref(2)?.as_str()?
                    && r.commit == Some(Id::from_bytes(row.get(1)?))
                    && r.request_id == Id::from_bytes(row.get(3)?),
                "inconsistent audit record at {seq}"
            );
            page.push(r);
        }
        drop(rows);
        self.check()?;
        Ok(page)
    }

    pub fn commit(
        &mut self,
        base: &Cursor,
        request_hash: &str,
        plan: &mut Plan,
    ) -> Result<WriteTimings> {
        ensure!(
            plan.receipt().cursor.epoch == base.epoch,
            "unexpected epoch change"
        );
        self.persist(base, request_hash, plan)
    }

    pub fn restore_epoch(&mut self, base: &Cursor, plan: &mut Plan) -> Result<()> {
        ensure!(
            matches!(plan.changes(), [Change::Restored { from,.. }] if *from == base.epoch),
            "expected an offline restore decision"
        );
        let hash = history::restore_hash(base, &self.seal, plan.receipt().cursor.epoch)?;
        self.persist(base, &hash, plan)?;
        self.epoch_start = self.head.seq;
        Ok(())
    }

    fn persist(
        &mut self,
        base: &Cursor,
        request_hash: &str,
        plan: &mut Plan,
    ) -> Result<WriteTimings> {
        ensure!(base == &self.head, "stale workspace cursor");
        self.check()?;
        let target = &plan.receipt().cursor;
        ensure!(
            !plan.receipt().request_id.is_nil()
                && target.root == base.root
                && target.digest == base.digest
                && target.seq == base.seq + u64::from(plan.receipt().commit.is_some()),
            "plan cursor mismatch"
        );
        let mut times = WriteTimings::default();
        let start = Instant::now();
        let mut receipt = plan.receipt().clone();
        let decision = history::Decision::encode(
            &self.seal,
            &base.digest,
            request_hash,
            &mut receipt,
            plan.changes(),
        )?;
        times.change_bytes = decision.change_bytes();
        times.encode_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            version(&tx)? == self.version.get() && files(&self.path)?.0 == self.files,
            "workspace changed during preparation"
        );
        times.begin_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        for change in plan.changes() {
            rows::write(&tx, change)?;
        }
        rows::retire(&tx, plan)?;
        times.rows_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        decision.append(&tx, &base.digest, request_hash, &receipt)?;
        let head = &receipt.cursor;
        let changed = tx
            .prepare_cached(
                "UPDATE vault SET head_seq=?1,head_hash=?2,seal=?3,epoch=?10 WHERE singleton=1
            AND root=?4 AND epoch=?5 AND head_seq=?6 AND head_hash=?7 AND seal=?8 AND contract=?9",
            )?
            .execute(params![
                i64::try_from(head.seq)?,
                head.digest,
                decision.seal,
                base.root.as_bytes(),
                base.epoch.as_bytes(),
                i64::try_from(base.seq)?,
                base.digest,
                self.seal,
                contract(),
                head.epoch.as_bytes()
            ])?;
        ensure!(changed == 1, "workspace head conflict");
        times.journal_ns = start.elapsed().as_nanos();
        #[cfg(test)]
        tests::stop("before");
        let start = Instant::now();
        self.uncertain = true;
        tx.commit()
            .context("unknown commit outcome, reopen and look up the request")?;
        #[cfg(test)]
        tests::stop("after");
        self.check_sqlite()
            .context("unknown commit outcome, reopen and verify")?;
        times.commit_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        let control = self.path.parent().expect("control directory");
        self.confirmation
            .advance(control, &self.owner, &decision.seal)
            .context("unknown commit outcome, reopen and look up the request")?;
        #[cfg(test)]
        tests::stop("confirmed");
        times.confirm_ns = start.elapsed().as_nanos();
        self.head = head.clone();
        plan.set_digest(receipt.cursor.digest);
        self.seal = decision.seal;
        self.uncertain = false;
        Ok(times)
    }
}

#[cfg(test)]
mod tests;
