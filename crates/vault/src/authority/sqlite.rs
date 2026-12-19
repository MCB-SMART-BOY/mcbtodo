//! The directory owner serializes writers. The database is the authority:
//! a committed WAL transaction includes the new head, typed rows, retained
//! replay data and permanent receipts. A checkpoint never advances the floor.
use super::*;
use rusqlite::{Connection, OpenFlags, Row, TransactionBehavior, config::DbConfig, params};
use std::fs::OpenOptions;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

pub(super) const FILE: &str = "authority.sqlite3";
const APPLICATION_ID: i32 = 0x4d434241; // MCBA
const FORMAT: i32 = 1;

const SCHEMA: &str = "
CREATE TABLE metadata (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    workspace BLOB NOT NULL, epoch BLOB NOT NULL,
    managed INTEGER NOT NULL CHECK(managed IN (0,1)),
    version INTEGER NOT NULL, digest TEXT NOT NULL,
    floor INTEGER NOT NULL CHECK(floor BETWEEN 0 AND version),
    seal BLOB NOT NULL
) STRICT;
CREATE TABLE documents (
    id BLOB PRIMARY KEY, path TEXT NOT NULL, kind TEXT NOT NULL,
    title TEXT NOT NULL, status TEXT, dependencies BLOB NOT NULL,
    source TEXT NOT NULL, digest TEXT NOT NULL, parent BLOB, project BLOB
) STRICT, WITHOUT ROWID;
CREATE TABLE requests (
    version INTEGER PRIMARY KEY, id BLOB NOT NULL UNIQUE,
    fingerprint BLOB NOT NULL, parent_digest BLOB NOT NULL,
    digest BLOB NOT NULL, events BLOB NOT NULL
) STRICT;
CREATE TABLE events (
    id BLOB PRIMARY KEY, document BLOB NOT NULL,
    kind TEXT NOT NULL, payload TEXT NOT NULL
) STRICT, WITHOUT ROWID;
CREATE TABLE history (
    version INTEGER PRIMARY KEY REFERENCES requests(version),
    request BLOB NOT NULL
) STRICT;";

// An order-independent corruption check over uniquely keyed typed rows.
// Replacement removes one old contribution and adds one new one. The final
// seal binds the row set, identity, chain head and history floor. It cannot
// authenticate an adversary who also rewrites the seal or a whole old backup.
#[derive(Default, Clone, Copy)]
struct Rows([u8; 32]);

impl Rows {
    fn toggle(&mut self, tag: u8, row: &impl Serialize) -> Result<()> {
        let sum = blake3::hash(&serde_json::to_vec(&(tag, row))?);
        for (slot, byte) in self.0.iter_mut().zip(sum.as_bytes()) {
            *slot ^= byte;
        }
        Ok(())
    }

    fn seal(&self, head: &Cursor, floor: u64) -> Result<[u8; 32]> {
        Ok(*blake3::hash(&serde_json::to_vec(&(FORMAT, head, floor, self.0))?).as_bytes())
    }
}

pub(super) struct Sqlite {
    db: Connection,
    path: PathBuf,
    inode: (u64, u64),
    data_version: i64,
    head: Cursor,
    floor: u64,
    rows: Rows,
}

fn regular(path: &Path) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file(),
        "expected a regular file at {}",
        path.display()
    );
    ensure!(
        meta.nlink() == 1,
        "aliased authority file at {}",
        path.display()
    );
    Ok(meta)
}

fn connect(path: &Path, create: bool) -> Result<Connection> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let side = path.with_extension(format!("sqlite3{suffix}"));
        match fs::symlink_metadata(&side) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
            Ok(_) => {
                ensure!(!create && suffix != "-journal", "unexpected SQLite sidecar");
                regular(&side)?;
            }
        }
    }
    if create {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
    }
    regular(path)?;
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    // Failed verification also drops this handle. Never checkpoint a possibly
    // damaged WAL during close: keep the original bytes for recovery. Normal
    // writes can still recycle the WAL at 1,000 pages; explicit checkpoints
    // truncate it. A backup must include the WAL or use a verified snapshot.
    ensure!(
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?,
        "SQLite cannot disable checkpoint on close"
    );
    db.execute_batch(
        "PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL;
         PRAGMA wal_autocheckpoint=1000;",
    )?;
    let mode: String = if create {
        db.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get(0))?
    } else {
        db.pragma_query_value(None, "journal_mode", |row| row.get(0))?
    };
    ensure!(mode == "wal", "workspace requires SQLite WAL");
    if !create {
        let (app, format, check): (i32, i32, String) = db.query_row(
            "SELECT application_id,user_version,quick_check FROM pragma_application_id,pragma_user_version,pragma_quick_check",
            [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        )?;
        ensure!(
            app == APPLICATION_ID && format == FORMAT,
            "unknown authority format"
        );
        ensure!(check == "ok", "corrupt SQLite authority: {check}");
        let unexpected: i64 = db.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type IN ('view','trigger')",
            [],
            |r| r.get(0),
        )?;
        ensure!(unexpected == 0, "unexpected authority schema");
    }
    Ok(db)
}

fn version(row: &Row<'_>, col: usize) -> rusqlite::Result<u64> {
    let value = row.get::<_, i64>(col)?;
    u64::try_from(value).map_err(|_| rusqlite::Error::IntegralValueOutOfRange(col, value))
}

fn head(db: &Connection) -> Result<(Cursor, u64, [u8; 32])> {
    Ok(db.query_row(
        "SELECT workspace,epoch,managed,version,digest,floor,seal FROM metadata WHERE singleton=1",
        [],
        |row| {
            let identity = Identity {
                workspace: Id::from_bytes(row.get(0)?),
                epoch: Id::from_bytes(row.get(1)?),
                mode: if row.get::<_, bool>(2)? {
                    Mode::Managed
                } else {
                    Mode::Open
                },
            };
            Ok((
                Cursor {
                    identity,
                    version: version(row, 3)?,
                    digest: row.get(4)?,
                },
                version(row, 5)?,
                row.get(6)?,
            ))
        },
    )?)
}

// UUIDs and BLAKE3 digests have a fixed width. Keep receipts compact after
// history pruning, while the protocol and replay encoding remain unchanged.
fn ids(values: &[Id]) -> Vec<u8> {
    values.iter().flat_map(|id| id.into_bytes()).collect()
}

fn read_ids(row: &Row<'_>, col: usize) -> Result<Vec<Id>> {
    let (values, tail) = row.get_ref(col)?.as_blob()?.as_chunks::<16>();
    ensure!(tail.is_empty(), "damaged UUID list");
    Ok(values.iter().copied().map(Id::from_bytes).collect())
}

fn digest(row: &Row<'_>, col: usize) -> Result<Hash> {
    Ok(blake3::Hash::from_bytes(row.get(col)?).to_hex().to_string())
}

fn document(row: &Row<'_>) -> Result<Document> {
    Ok(Document {
        id: Id::from_bytes(row.get(0)?),
        path: row.get(1)?,
        kind: row.get(2)?,
        title: row.get(3)?,
        status: row.get(4)?,
        dependencies: read_ids(row, 5)?,
        source: row.get(6)?,
        digest: row.get(7)?,
        parent: row.get::<_, Option<_>>(8)?.map(Id::from_bytes),
        project: row.get::<_, Option<_>>(9)?.map(Id::from_bytes),
    })
}

fn receipt(row: &Row<'_>, identity: Identity) -> Result<Receipt> {
    Ok(Receipt {
        cursor: Cursor {
            identity,
            version: version(row, 0)?,
            digest: digest(row, 4)?,
        },
        id: Id::from_bytes(row.get(1)?),
        fingerprint: digest(row, 2)?,
        parent_digest: digest(row, 3)?,
        events: read_ids(row, 5)?,
    })
}

fn put_document(
    db: &Connection,
    rows: &mut Rows,
    doc: &Document,
    before: Option<&Hash>,
) -> Result<()> {
    let dependencies = ids(&doc.dependencies);
    let values = params![
        doc.id.as_bytes(),
        doc.path,
        doc.kind,
        doc.title,
        doc.status,
        dependencies,
        doc.source,
        doc.digest,
        doc.parent.as_ref().map(Id::as_bytes),
        doc.project.as_ref().map(Id::as_bytes),
        before
    ];
    if before.is_some() {
        let mut update = db.prepare_cached(
            "UPDATE documents SET path=?2,kind=?3,title=?4,status=?5,dependencies=?6,source=?7,digest=?8
             ,parent=?9,project=?10 WHERE id=?1 AND digest=?11",
        )?;
        ensure!(update.execute(values)? == 1, "stale workspace document");
    } else {
        db.prepare_cached("INSERT INTO documents VALUES(?,?,?,?,?,?,?,?,?,?)")?
            .execute(&values[..10])?;
    }
    // The shared protocol derives every typed field from path and source,
    // and checks both against this digest when applying and opening. This
    // lets a replacement remove the old digest without reading old text.
    rows.toggle(b'D', &(doc.id, &doc.digest))
}

fn put_event(db: &Connection, rows: &mut Rows, event: &Event) -> Result<()> {
    db.prepare_cached("INSERT INTO events VALUES(?,?,?,?)")?
        .execute(params![
            event.id.as_bytes(),
            event.document.as_bytes(),
            event.kind,
            event.payload,
        ])?;
    rows.toggle(b'E', event)
}

impl Sqlite {
    fn attach(db: Connection, path: PathBuf, head: Cursor, floor: u64, rows: Rows) -> Result<Self> {
        let meta = regular(&path)?;
        let data_version = db.pragma_query_value(None, "data_version", |r| r.get(0))?;
        Ok(Self {
            db,
            path,
            inode: (meta.dev(), meta.ino()),
            data_version,
            head,
            floor,
            rows,
        })
    }

    // A live SQLite connection could otherwise keep writing to an unlinked file.
    fn check_owner(&self) -> Result<()> {
        let meta = regular(&self.path)?;
        ensure!(
            (meta.dev(), meta.ino()) == self.inode,
            "authority file replaced"
        );
        let version: i64 = self
            .db
            .pragma_query_value(None, "data_version", |r| r.get(0))?;
        ensure!(version == self.data_version, "out-of-band SQLite write");
        Ok(())
    }

    pub(super) fn create(dir: &Path, initial: &State) -> Result<Self> {
        ensure!(
            initial.head.version == 0 && initial.requests.is_empty(),
            "invalid genesis"
        );
        let path = dir.join(FILE);
        let mut db = connect(&path, true)?;
        let tx = db.transaction()?;
        tx.pragma_update(None, "application_id", APPLICATION_ID)?;
        tx.pragma_update(None, "user_version", FORMAT)?;
        tx.execute_batch(SCHEMA)?;
        let mut rows = Rows::default();
        for doc in initial.documents.values() {
            put_document(&tx, &mut rows, doc, None)?;
        }
        for event in initial.events.values() {
            put_event(&tx, &mut rows, event)?;
        }
        let h = &initial.head;
        tx.execute(
            "INSERT INTO metadata VALUES(1,?,?,?,0,?,0,?)",
            params![
                h.identity.workspace.as_bytes(),
                h.identity.epoch.as_bytes(),
                h.identity.mode == Mode::Managed,
                h.digest,
                rows.seal(h, 0)?,
            ],
        )?;
        tx.commit()?;
        File::open(dir)?.sync_all()?;
        Self::attach(db, path, h.clone(), 0, rows)
    }

    pub(super) fn open(dir: &Path) -> Result<(Self, State, u64)> {
        let path = dir.join(FILE);
        let db = connect(&path, false)?;
        let (h, floor, seal) = head(&db)?;
        let mut state = State {
            head: h.clone(),
            documents: BTreeMap::new(),
            requests: BTreeMap::new(),
            events: BTreeMap::new(),
        };
        let mut sums = Rows::default();
        {
            let mut q = db.prepare("SELECT * FROM documents")?;
            let mut rows = q.query([])?;
            while let Some(row) = rows.next()? {
                let doc = document(row)?;
                sums.toggle(b'D', &(doc.id, &doc.digest))?;
                state.documents.insert(doc.id, doc);
            }
        }
        {
            let mut q = db.prepare("SELECT id,document,kind,payload FROM events")?;
            let mut rows = q.query([])?;
            while let Some(row) = rows.next()? {
                let event = Event {
                    id: Id::from_bytes(row.get(0)?),
                    document: Id::from_bytes(row.get(1)?),
                    kind: row.get(2)?,
                    payload: row.get(3)?,
                };
                sums.toggle(b'E', &event)?;
                state.events.insert(event.id, event);
            }
        }
        {
            // History bytes are the canonical request encoding hashed by the
            // shared protocol. Check them directly without replay or parsing.
            let mut q = db.prepare(
                "SELECT r.*,h.request FROM requests r LEFT JOIN history h USING(version)
                 ORDER BY r.version",
            )?;
            let mut rows = q.query([])?;
            while let Some(row) = rows.next()? {
                let proof = receipt(row, h.identity)?;
                ensure!(
                    proof.cursor.version == state.requests.len() as u64 + 1,
                    "missing request version"
                );
                if proof.cursor.version > floor {
                    let body = row
                        .get_ref(6)?
                        .as_blob()
                        .context("missing workspace history")?;
                    ensure!(hash(body) == proof.fingerprint, "damaged workspace history");
                }
                sums.toggle(b'R', &proof)?;
                state.requests.insert(proof.id, proof);
            }
        }
        let retained: i64 = db.query_row("SELECT count(*) FROM history", [], |r| r.get(0))?;
        ensure!(
            h.version.checked_sub(floor) == Some(u64::try_from(retained)?),
            "invalid retained history"
        );
        ensure!(sums.seal(&h, floor)? == seal, "damaged authority state");
        Ok((Self::attach(db, path, h, floor, sums)?, state, floor))
    }

    pub(super) fn append(&mut self, commits: &[Commit]) -> Result<()> {
        self.check_owner()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut sums = self.rows;
        let mut parent = &self.head;
        for c in commits {
            ensure!(&c.request.parent == parent, "stale workspace batch");
            for change in &c.request.changes {
                if let Some(before) = &change.before {
                    sums.toggle(b'D', &(change.id, before))?;
                    if change.after.is_none() {
                        let mut delete =
                            tx.prepare_cached("DELETE FROM documents WHERE id=? AND digest=?")?;
                        ensure!(
                            delete.execute(params![change.id.as_bytes(), before])? == 1,
                            "stale workspace document"
                        );
                    }
                }
                if let Some(doc) = &change.after {
                    put_document(&tx, &mut sums, doc, change.before.as_ref())?;
                }
            }
            for e in &c.request.events {
                put_event(&tx, &mut sums, e)?;
            }
            let r = &c.receipt;
            tx.prepare_cached("INSERT INTO requests VALUES (?,?,?,?,?,?)")?
                .execute(params![
                    i64::try_from(r.cursor.version)?,
                    r.id.as_bytes(),
                    blake3::Hash::from_hex(&r.fingerprint)?.as_bytes(),
                    blake3::Hash::from_hex(&r.parent_digest)?.as_bytes(),
                    blake3::Hash::from_hex(&r.cursor.digest)?.as_bytes(),
                    ids(&r.events),
                ])?;
            sums.toggle(b'R', r)?;
            tx.prepare_cached("INSERT INTO history VALUES (?,?)")?
                .execute(params![
                    i64::try_from(r.cursor.version)?,
                    serde_json::to_vec(&c.request)?
                ])?;
            parent = &r.cursor;
        }
        ensure!(
            tx.prepare_cached(
                "UPDATE metadata SET version=?, digest=?, seal=? WHERE singleton=1 AND seal=?"
            )?
            .execute(params![
                i64::try_from(parent.version)?,
                parent.digest,
                sums.seal(parent, self.floor)?,
                self.rows.seal(&self.head, self.floor)?
            ])? == 1,
            "stale workspace head"
        );
        interrupt("sqlite-staged");
        tx.commit()?;
        interrupt("sqlite-committed");
        self.check_owner()?;
        self.rows = sums;
        self.head = parent.clone();
        Ok(())
    }

    pub(super) fn read(&mut self, after: u64, limit: usize) -> Result<Vec<Commit>> {
        self.check_owner()?;
        ensure!(
            after >= self.floor && after <= self.head.version,
            "unavailable replay range"
        );
        let mut q = self.db.prepare_cached(
            "SELECT r.*,h.request FROM requests r JOIN history h USING(version)
            WHERE r.version>? ORDER BY r.version LIMIT ?",
        )?;
        let mut rows = q.query(params![
            i64::try_from(after)?,
            i64::try_from(limit).unwrap_or(i64::MAX)
        ])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let proof = receipt(row, self.head.identity)?;
            ensure!(
                proof.cursor.version == after + result.len() as u64 + 1,
                "workspace version gap"
            );
            // Authority::read checks the digest, chain and in-memory receipt.
            result.push(Commit {
                receipt: proof,
                request: serde_json::from_slice(row.get_ref(6)?.as_blob()?)?,
            });
        }
        ensure!(
            (self.head.version - after).min(limit as u64) == result.len() as u64,
            "incomplete workspace history"
        );
        Ok(result)
    }

    pub(super) fn checkpoint(&mut self, state: &State) -> Result<()> {
        ensure!(state.head == self.head, "wrong checkpoint head");
        self.check_owner()?;
        let busy: i32 = self
            .db
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
        ensure!(busy == 0, "SQLite checkpoint busy");
        interrupt("sqlite-checkpoint");
        Ok(())
    }

    pub(super) fn compact(&mut self, state: &State) -> Result<()> {
        ensure!(state.head == self.head, "wrong compaction head");
        self.check_owner()?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM history", [])?;
        ensure!(
            tx.execute(
                "UPDATE metadata SET floor=version,seal=? WHERE singleton=1 AND seal=?",
                params![
                    self.rows.seal(&self.head, self.head.version)?,
                    self.rows.seal(&self.head, self.floor)?
                ]
            )? == 1,
            "stale compaction"
        );
        interrupt("sqlite-prune");
        tx.commit()?;
        self.floor = self.head.version;
        interrupt("sqlite-pruned");
        self.db.execute_batch("VACUUM")?;
        self.checkpoint(state)?;
        interrupt("sqlite-compacted");
        Ok(())
    }
}

mod tests {
    use super::*;

    fn item(id: Id, title: &str) -> Result<Document> {
        Document::from_source(
            format!("work-items/{id}.md"),
            format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\n---\n\n# {title}\n"),
        )
    }

    fn seeded(dir: &Path) -> Result<(Authority, Id)> {
        let identity = Identity {
            workspace: Id::new_v4(),
            epoch: Id::new_v4(),
            mode: Mode::Managed,
        };
        let id = Id::new_v4();
        let mut owner = Authority::create(dir, Engine::Sqlite, identity, vec![item(id, "First")?])?;
        owner.submit(vec![Request {
            id: Id::new_v4(),
            parent: owner.head().clone(),
            origin: Origin::Application,
            changes: vec![Change {
                id,
                before: Some(owner.documents()[&id].digest.clone()),
                after: Some(item(id, "Changed")?),
            }],
            events: vec![Event {
                id: Id::new_v4(),
                document: id,
                kind: "rename".into(),
                payload: "Changed".into(),
            }],
        }])?;
        Ok((owner, id))
    }

    #[test]
    fn close_keeps_the_wal_until_an_explicit_checkpoint() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("authority");
        let (owner, id) = seeded(&dir)?;
        let expected = owner.head().clone();
        let stale = owner.cursor(0)?.clone();
        let wal = dir.join(format!("{FILE}-wal"));
        let bytes = fs::read(&wal)?;
        assert!(!bytes.is_empty());
        drop(owner);
        assert_eq!(fs::read(&wal)?, bytes);
        assert!(
            Authority::open(&dir, &stale)
                .err()
                .unwrap()
                .to_string()
                .starts_with("head mismatch:")
        );
        assert_eq!(fs::read(&wal)?, bytes);
        let mut reopened = Authority::open(&dir, &expected)?;
        assert_eq!(reopened.documents()[&id].title, "Changed");
        reopened.checkpoint()?;
        assert_eq!(fs::metadata(&wal)?.len(), 0);
        drop(reopened);
        assert_eq!(
            Authority::open(&dir, &expected)?.documents()[&id].title,
            "Changed"
        );
        Ok(())
    }

    #[test]
    fn rejected_open_does_not_discard_a_torn_wal() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("authority");
        let (owner, _) = seeded(&dir)?;
        let expected = owner.head().clone();
        drop(owner);
        let wal = dir.join(format!("{FILE}-wal"));
        let mut damaged = fs::read(&wal)?;
        damaged.pop();
        fs::write(&wal, &damaged)?;
        let main = fs::read(dir.join(FILE))?;
        for rebuild in [false, true] {
            if rebuild {
                fs::remove_file(dir.join(format!("{FILE}-shm")))?;
            }
            let error = Authority::open(&dir, &expected).err().unwrap();
            assert!(error.to_string().starts_with("head mismatch:"), "{error:#}");
            assert_eq!(fs::read(&wal)?, damaged);
            assert_eq!(fs::read(dir.join(FILE))?, main);
        }
        Ok(())
    }

    #[test]
    fn out_of_band_write_fences_the_live_owner() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("authority");
        let (mut owner, _) = seeded(&dir)?;
        let db = Connection::open(dir.join(FILE))?;
        db.execute("UPDATE events SET payload='corrupt'", [])?;
        let base = owner.cursor(0)?.clone();
        assert!(owner.read(&base, 1).is_err());
        assert!(owner.snapshot(chrono_tz::UTC).is_err());
        assert!(owner.checkpoint().is_err());
        assert!(owner.compact().is_err());
        Ok(())
    }

    #[test]
    fn reopen_checks_retained_history_and_typed_rows_after_pruning() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        for (i, (edit, expected)) in [
            ("DELETE FROM history", "missing workspace history"),
            (
                "UPDATE history SET request=X'7b7d'",
                "damaged workspace history",
            ),
            (
                "UPDATE requests SET parent_digest=zeroblob(32)",
                "damaged authority state",
            ),
            ("UPDATE metadata SET floor=0", "missing workspace history"),
            (
                "UPDATE events SET payload='changed'",
                "damaged authority state",
            ),
            (
                "UPDATE documents SET title='changed'",
                "inconsistent typed document",
            ),
            (
                "UPDATE documents SET source=?1, title=?2, digest=?3",
                "damaged authority state",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let dir = tmp.path().join(i.to_string());
            let (mut owner, id) = seeded(&dir)?;
            let cursor = owner.head().clone();
            owner.checkpoint()?;
            drop(owner);
            let mut owner = Authority::open(&dir, &cursor)?;
            if !edit.contains("history") {
                owner.compact()?;
                drop(owner);
                owner = Authority::open(&dir, &cursor)?;
            }
            drop(owner);
            let db = Connection::open(dir.join(FILE))?;
            if edit.contains("?1") {
                let forged = item(id, "Forged")?;
                db.execute(edit, params![forged.source, forged.title, forged.digest])?;
            } else {
                db.execute(edit, [])?;
            }
            drop(db);
            let error = Authority::open(&dir, &cursor).err().unwrap();
            assert!(error.to_string().starts_with(expected), "{edit}: {error:#}");
        }
        Ok(())
    }
}
