//! The only SQLite writer for a local root. A decision, its typed after-images,
//! events and result have exactly one durability boundary.
mod history;
mod rows;

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, workspace::*};
use mcbtodo_platform::owner_lock::OwnerLock;
use rusqlite::{
    Connection, OpenFlags, OptionalExtension, TransactionBehavior, config::DbConfig, params,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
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
}

pub struct Store {
    db: Connection,
    path: PathBuf,
    files: [(u64, u64); 3],
    version: i64,
    head: Cursor,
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

fn identity(path: &Path) -> Result<(u64, u64)> {
    file_id(path, &fs::symlink_metadata(path)?)
}

fn file_id(path: &Path, m: &fs::Metadata) -> Result<(u64, u64)> {
    ensure!(
        path.extension().is_none_or(|e| e != "sqlite3-wal") || m.len() >= 32,
        "incomplete workspace WAL"
    );
    ensure!(
        m.is_file() && m.nlink() == 1,
        "expected unaliased file at {}",
        path.display()
    );
    Ok((m.dev(), m.ino()))
}

fn files(path: &Path) -> Result<[(u64, u64); 3]> {
    ensure!(
        matches!(fs::symlink_metadata(path.with_extension("sqlite3-journal")), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
        "unexpected SQLite sidecar"
    );
    Ok([
        identity(path)?,
        identity(&path.with_extension("sqlite3-wal"))?,
        identity(&path.with_extension("sqlite3-shm"))?,
    ])
}

fn connect(control: &Path, create: bool) -> Result<(Connection, PathBuf, (u64, u64))> {
    let path = control.join("workspace.sqlite3");
    for suffix in ["-wal", "-shm", "-journal"] {
        let side = path.with_extension(format!("sqlite3{suffix}"));
        match fs::symlink_metadata(&side) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                ensure!(
                    create || suffix != "-wal",
                    "missing workspace WAL, preserve the database and restore the matching files"
                );
            }
            Err(e) => return Err(e.into()),
            Ok(meta) => {
                // Every published root retains its WAL, including genesis.
                // Opening without it could silently expose an older checkpoint.
                ensure!(!create && suffix != "-journal", "unexpected SQLite sidecar");
                file_id(&side, &meta)?;
            }
        }
    }
    if create {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)?;
    }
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
        owner.check(control)?;
        let (mut db, _, _) = connect(control, true)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        history::initialize(&tx, root)?;
        tx.commit()?;
        let busy: i64 = db.query_row("PRAGMA wal_checkpoint(FULL)", [], |r| r.get(0))?;
        ensure!(busy == 0, "initial checkpoint busy");
        Ok(())
    }

    /// Consume exclusive ownership so no connection outlives its lock.
    pub fn open(control: &Path, owner: OwnerLock) -> Result<Recovered> {
        owner.check(control)?;
        let start = Instant::now();
        let (mut db, path, inode) = connect(control, false)?;
        let mut timings = OpenTimings {
            connect_ns: start.elapsed().as_nanos(),
            ..OpenTimings::default()
        };
        let tx = db.transaction()?;
        let version = version(&tx)?;
        let files = files(&path)?;
        ensure!(files[0] == inode, "database replaced during open");
        let history::Recovery {
            head,
            seal,
            facts,
            revisions,
        } = history::recover(&tx, &mut timings)?;
        let start = Instant::now();
        let state = facts.into_state(head.root)?;
        timings.graph_ns = start.elapsed().as_nanos();
        tx.commit()?;
        let store = Self {
            db,
            path,
            files,
            owner,
            version,
            head,
            seal,
            uncertain: false,
        };
        store.check()?;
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
        self.owner
            .check(self.path.parent().expect("control directory"))?;
        ensure!(
            files(&self.path)? == self.files && version(&self.db)? == self.version,
            "out-of-band SQLite change, reopen and verify"
        );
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
        if base.root != self.head.root || base.epoch != self.head.epoch || base.seq > self.head.seq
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
                    && r.cursor.epoch == self.head.epoch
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
        ensure!(base == &self.head, "stale workspace cursor");
        self.check()?;
        let target = &plan.receipt().cursor;
        ensure!(
            !plan.receipt().request_id.is_nil()
                && target.root == base.root
                && target.epoch == base.epoch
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
            version(&tx)? == self.version && files(&self.path)? == self.files,
            "workspace changed during preparation"
        );
        times.begin_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        for change in plan.changes() {
            rows::write(&tx, change)?;
        }
        times.rows_ns = start.elapsed().as_nanos();
        let start = Instant::now();
        decision.append(&tx, &base.digest, request_hash, &receipt)?;
        let head = &receipt.cursor;
        let changed = tx
            .prepare_cached(
                "UPDATE vault SET head_seq=?1,head_hash=?2,seal=?3 WHERE singleton=1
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
                contract()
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
        let intact = files(&self.path).is_ok_and(|f| f == self.files)
            && version(&self.db).is_ok_and(|v| v == self.version);
        ensure!(
            intact,
            "unknown commit outcome, SQLite files changed, reopen and verify"
        );
        times.commit_ns = start.elapsed().as_nanos();
        self.head = head.clone();
        plan.set_digest(receipt.cursor.digest);
        self.seal = decision.seal;
        self.uncertain = false;
        Ok(times)
    }
}

#[cfg(test)]
mod tests;
