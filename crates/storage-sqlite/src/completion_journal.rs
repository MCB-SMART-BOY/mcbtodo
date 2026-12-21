use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use mcbtodo_domain::{Id, WorkUnitCompleted};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};

#[cfg(test)]
mod tests;

// Keep the rollback-mode database beside the Markdown so backup captures both
// under the Vault writer lock, including a hot rollback journal after a crash.
const DATABASE: &str = ".mcbtodo-events.sqlite3";
const APPLICATION_ID: i32 = 0x4d434245; // MCBE

const FORMAT: i32 = 3;
const PENDING_INDEX: &str = "CREATE UNIQUE INDEX one_pending_completion
    ON work_unit_completions(pending) WHERE pending = 1";
const EVENT_INDEX: &str = "CREATE UNIQUE INDEX completion_event_identity
    ON work_unit_completions(json_extract(event, '$.event_id'))";
const DELIVERY_INDEX: &str =
    "CREATE INDEX completion_workflow_delivery ON work_unit_completions(sequence)
    WHERE pending = 0 AND trigger_workflows = 1";
const UPGRADE_REQUIRED: &str =
    "unsupported completion store format, stop writers and run mcbtodo vault upgrade-completions";

#[derive(Debug, serde::Serialize)]
pub struct CompletionUpgrade {
    pub source_version: i32,
    pub target_version: i32,
    pub requires_upgrade: bool,
    pub applied: bool,
}

/// Durable completion intents and committed facts for a single Markdown Vault.
///
/// The Vault owns the writer lock and coordinates intent publication with
/// Markdown. This adapter does not read or modify Markdown.
pub struct CompletionJournal(Connection);

/// One member of an ordered, durable Vault decision. No separate SQLite
/// pending row is needed: the multi-document decision survives until COMMIT.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletionFact {
    pub event: WorkUnitCompleted,
    pub before: String,
    pub after: String,
    pub origin: Option<Id>,
}

/// Tail observed under the Vault lock, before publishing a batch decision.
#[derive(Debug, Copy, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletionBase {
    sequence: i64,
    event: Option<Id>,
}

/// A committed fact with its journal-local cursor and source document revision.
#[derive(serde::Serialize, PartialEq, Eq)]
pub struct CompletionEventRecord {
    pub sequence: i64,
    /// SHA-256 of the WorkUnit Markdown bytes immediately before completion.
    pub observed_revision: String,
    /// Local installation identity recorded when preparing the completion.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_device_id: Option<Id>,
    pub event: WorkUnitCompleted,
}

/// A prepared fact whose publication is decided by the Vault.
pub struct PendingCompletion {
    pub event: WorkUnitCompleted,
    pub before: String,
    pub after: String,
}

/// Completion history and prepared intents observed in a stable Vault snapshot.
#[derive(serde::Serialize, PartialEq, Eq)]
pub struct CompletionSnapshotEntry {
    #[serde(flatten)]
    pub record: CompletionEventRecord,
    pub resulting_revision: String,
    pub pending: bool,
    pub trigger_workflows: bool,
}

impl CompletionJournal {
    /// The caller holds the Vault writer lock for the lifetime of the connection.
    pub fn open(root: &Path, create: bool) -> Result<Option<Self>> {
        let existing = Self::open_inner(root, true)?;
        if existing.is_some() || !create {
            return Ok(existing);
        }
        crate::new_database::create(root, DATABASE, |stage| {
            let db =
                Self::open_inner(stage, true)?.context("missing staged completion database")?;
            db.0.close().map_err(|(_, error)| error)?;
            ensure!(
                check_sidecars(root)?.is_none(),
                "rollback journal has no completion database"
            );
            Ok(())
        })?;
        Self::open_for_recovery(root).map(Some)
    }

    /// A durable decision always names an already initialized database.
    pub fn open_for_recovery(root: &Path) -> Result<Self> {
        Self::open_inner(root, false)?.context("missing completion database")
    }

    fn connect(root: &Path) -> Result<Option<Connection>> {
        let path = root.join(DATABASE);
        let rollback = check_sidecars(root)?;
        if !database_file_exists(&path)? {
            ensure!(
                rollback.is_none(),
                "rollback journal has no completion database"
            );
            return Ok(None);
        }
        if let Some(rollback) = rollback {
            reject_super_journal_footer(&rollback)?;
        }
        let db = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .with_context(|| format!("opening {}", path.display()))?;
        db.pragma_update(None, "trusted_schema", false)?;
        db.pragma_update(None, "synchronous", "EXTRA")?;
        let mode: String = db.pragma_query_value(None, "journal_mode", |row| row.get(0))?;
        // Reject WAL before changing anything. TRUNCATE is connection-local
        // and reuses the rollback file across prepare and commit. Keep EXTRA
        // and allow recovery from the same database + rollback file pair.
        ensure!(
            mode == "delete",
            "expected a rollback-mode completion store"
        );
        let mode: String =
            db.pragma_update_and_check(None, "journal_mode", "TRUNCATE", |row| row.get(0))?;
        ensure!(mode == "truncate", "could not enable TRUNCATE journal mode");
        Ok(Some(db))
    }

    fn format(db: &Connection) -> Result<(i32, i32)> {
        Ok((
            db.pragma_query_value(None, "application_id", |row| row.get::<_, i32>(0))?,
            db.pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))?,
        ))
    }

    fn open_inner(root: &Path, initialize: bool) -> Result<Option<Self>> {
        let Some(mut db) = Self::connect(root)? else {
            return Ok(None);
        };
        match Self::format(&db)? {
            (APPLICATION_ID, FORMAT) => {
                read_ledger(&db).context(UPGRADE_REQUIRED)?;
            }
            (APPLICATION_ID, 1 | 2) => anyhow::bail!(UPGRADE_REQUIRED),
            (0, 0) if initialize => {
                let tx = db.transaction()?;
                let objects: i64 =
                    tx.query_row("SELECT count(*) FROM sqlite_schema", [], |row| row.get(0))?;
                ensure!(objects == 0, "completion store has an unexpected schema");
                tx.execute_batch(
                    "CREATE TABLE work_unit_completions (
                        sequence INTEGER PRIMARY KEY,
                        event TEXT NOT NULL,
                        before_digest TEXT NOT NULL,
                        after_digest TEXT NOT NULL,
                        pending INTEGER NOT NULL CHECK (pending IN (0, 1)),
                        origin_device_id TEXT,
                        trigger_workflows INTEGER NOT NULL CHECK (trigger_workflows IN (0, 1))
                    ) STRICT;",
                )?;
                tx.execute(PENDING_INDEX, [])?;
                create_ledger(&tx)?;
                tx.pragma_update(None, "application_id", APPLICATION_ID)?;
                initialize_event_identity(&tx)?;
                tx.commit()?;
            }
            _ => anyhow::bail!("unsupported completion store format"),
        }
        Ok(Some(Self(db)))
    }

    /// Explicit offline maintenance. Apply requires the caller's exclusive Vault lock.
    /// Preview performs the same schema and row checks on a private copy.
    pub fn upgrade(
        root: &Path,
        apply: bool,
        validate_pending: impl FnOnce(PendingCompletion) -> Result<()>,
    ) -> Result<CompletionUpgrade> {
        let copy = if apply {
            None
        } else {
            Some(Self::snapshot_copy(root)?.context("missing completion database")?)
        };
        let path = copy.as_ref().map_or(root, |dir| dir.path());
        let mut db = Self::connect(path)?.context("missing completion database")?;
        let tx = db.transaction()?;
        let (APPLICATION_ID, version @ (1..=FORMAT)) = Self::format(&tx)? else {
            anyhow::bail!("unsupported completion store format");
        };
        if version < FORMAT {
            upgrade_schema(&tx, version)?;
        }
        let missing_identity = !tx.table_exists(None, "completion_ledger")?;
        if missing_identity {
            create_ledger(&tx)?;
        }
        read_ledger(&tx)?;
        if let Some(pending) = Self::validate_rows(&tx)? {
            validate_pending(pending)?;
        }
        // Rehearse COMMIT too. For a preview this transaction belongs solely
        // to the disposable copy, which stays alive until the connection closes.
        tx.commit()?;
        let requires_upgrade = version < FORMAT || missing_identity;
        Ok(CompletionUpgrade {
            source_version: version,
            target_version: FORMAT,
            requires_upgrade,
            applied: apply && requires_upgrade,
        })
    }

    pub fn validate_snapshot(root: &Path) -> Result<Option<PendingCompletion>> {
        let Some(copy) = Self::snapshot_copy(root)? else {
            return Ok(None);
        };
        let journal =
            Self::open(copy.path(), false)?.context("missing copied completion database")?;
        Self::validate_rows(&journal.0)
    }

    fn validate_rows(db: &Connection) -> Result<Option<PendingCompletion>> {
        // integrity_check only checks existing indexes. A missing or replaced
        // index can allow duplicate facts or ambiguous recovery.
        let indexes = db.prepare("SELECT sql FROM sqlite_schema WHERE type='index' AND tbl_name='work_unit_completions' AND sql IS NOT NULL")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for expected in [PENDING_INDEX, EVENT_INDEX, DELIVERY_INDEX] {
            ensure!(
                indexes
                    .iter()
                    .any(|sql| sql.split_whitespace().eq(expected.split_whitespace())),
                "unexpected completion journal indexes"
            );
        }
        let mut pending = None;
        let mut ids = std::collections::HashSet::new();
        Self::inspect_rows(db, |entry| {
            ensure!(
                entry.record.sequence > 0 && ids.insert(entry.record.event.event_id),
                "invalid completion sequence or duplicate event identity"
            );
            if entry.pending {
                pending = Some(PendingCompletion {
                    event: entry.record.event,
                    before: entry.record.observed_revision,
                    after: entry.resulting_revision,
                });
            }
            Ok(())
        })?;
        Ok(pending)
    }

    /// Reads the journal from a stable Vault directory without opening SQLite
    /// on the source or acquiring a Vault writer lock.
    pub fn inspect_snapshot(
        root: &Path,
        inspect: impl FnMut(CompletionSnapshotEntry) -> Result<()>,
    ) -> Result<()> {
        let Some(copy) = Self::snapshot_copy(root)? else {
            return Ok(());
        };
        let journal =
            Self::open(copy.path(), false)?.context("missing copied completion database")?;
        Self::inspect_rows(&journal.0, inspect)
    }

    fn snapshot_copy(root: &Path) -> Result<Option<tempfile::TempDir>> {
        ensure!(fs::metadata(root)?.is_dir(), "expected a Vault directory");
        let database = root.join(DATABASE);
        let rollback = check_sidecars(root)?;
        if !database_file_exists(&database)? {
            ensure!(
                rollback.is_none(),
                "rollback journal has no completion database"
            );
            return Ok(None);
        }

        // Opening SQLite can recover a hot journal or initialize an empty store.
        // Even a file staged with read-only permissions can be recovered here.
        let scratch = std::env::temp_dir().canonicalize()?;
        ensure!(
            !scratch.starts_with(root.canonicalize()?),
            "completion journal scratch directory must be outside the Vault"
        );
        let mut builder = tempfile::Builder::new();
        builder.prefix("mcbtodo-completion-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let copy = builder.tempdir_in(scratch)?;
        copy_database_file(&database, copy.path())?;
        if let Some(rollback) = rollback {
            copy_database_file(&rollback, copy.path())?;
        }
        Ok(Some(copy))
    }

    fn inspect_rows(
        db: &Connection,
        mut inspect: impl FnMut(CompletionSnapshotEntry) -> Result<()>,
    ) -> Result<()> {
        let integrity: String = db.pragma_query_value(None, "integrity_check", |row| row.get(0))?;
        ensure!(
            integrity == "ok",
            "completion database integrity check failed: {integrity}"
        );
        let mut query = db.prepare(
            "SELECT sequence, before_digest, event, origin_device_id,
                    after_digest, pending, trigger_workflows
             FROM work_unit_completions ORDER BY sequence",
        )?;
        let mut rows = query.query([])?;
        let mut pending_seen = false;
        while let Some(row) = rows.next()? {
            let record = read_event(row).context("decoding WorkUnit completion event")?;
            let resulting_revision: String = row.get(4)?;
            ensure!(
                is_revision_digest(&record.observed_revision)
                    && is_revision_digest(&resulting_revision)
                    && record.observed_revision != resulting_revision,
                "invalid completion revision digests"
            );
            let pending = match row.get::<_, i64>(5)? {
                0 => false,
                1 if !pending_seen => true,
                1 => anyhow::bail!("multiple pending completions"),
                _ => anyhow::bail!("invalid completion publication state"),
            };
            pending_seen |= pending;
            let trigger_workflows = match row.get::<_, i64>(6)? {
                0 => false,
                1 => true,
                _ => anyhow::bail!("invalid completion workflow delivery state"),
            };
            inspect(CompletionSnapshotEntry {
                record,
                resulting_revision,
                pending,
                trigger_workflows,
            })?;
        }
        Ok(())
    }

    pub fn prepare(
        &self,
        event: &WorkUnitCompleted,
        before: &str,
        after: &str,
        origin_device_id: Option<Id>,
        trigger_workflows: bool,
    ) -> Result<()> {
        self.0.execute(
            "INSERT INTO work_unit_completions(
                event, before_digest, after_digest, pending, origin_device_id, trigger_workflows
             ) VALUES (?1, ?2, ?3, 1, ?4, ?5)",
            params![
                serde_json::to_string(event)?,
                before,
                after,
                origin_device_id.map(|id| id.to_string()),
                trigger_workflows,
            ],
        )?;
        Ok(())
    }

    /// An empty tail alone cannot distinguish unrelated journals.
    pub fn bind_batch(&self) -> Result<(Id, CompletionBase)> {
        Ok((self.ledger_id()?, self.batch_base()?))
    }

    pub fn ledger_id(&self) -> Result<Id> {
        read_ledger(&self.0)
    }

    pub fn batch_base(&self) -> Result<CompletionBase> {
        ensure!(self.pending()?.is_none(), "unreconciled completion");
        let row=self.0.query_row(
            "SELECT sequence, json_extract(event,'$.event_id') FROM work_unit_completions ORDER BY sequence DESC LIMIT 1",[],
            |row| Ok((row.get(0)?,row.get::<_,String>(1)?))
        ).optional()?;
        Ok(match row {
            Some((sequence, id)) => CompletionBase {
                sequence,
                event: Some(id.parse()?),
            },
            None => CompletionBase {
                sequence: 0,
                event: None,
            },
        })
    }

    /// Accept only the original tail or its exact, already committed extension.
    /// Called before recovery publishes any path and again inside the transaction.
    pub fn batch_present(&self, base: CompletionBase, facts: &[CompletionFact]) -> Result<bool> {
        ensure!(!facts.is_empty(), "empty completion decision");
        let tail = self.batch_base()?;
        if tail == base {
            return Ok(false);
        }
        ensure!(
            base.sequence.checked_add(facts.len() as i64) == Some(tail.sequence),
            "completion journal no longer matches the decision"
        );
        if let Some(id) = base.event {
            ensure!(
                self.committed_event(id)?
                    .is_some_and(|r| r.sequence == base.sequence),
                "different completion journal history"
            );
        } else {
            ensure!(base.sequence == 0, "invalid completion baseline");
        }
        let mut read=self.0.prepare(
            "SELECT event, before_digest, after_digest, origin_device_id, trigger_workflows, sequence
             FROM work_unit_completions WHERE sequence > ?1 ORDER BY sequence"
        )?;
        let mut rows = read.query([base.sequence])?;
        for (i, fact) in facts.iter().enumerate() {
            let row = rows.next()?.context("incomplete completion suffix")?;
            ensure!(
                row.get::<_, i64>(5)? == base.sequence + 1 + i as i64
                    && serde_json::from_str::<WorkUnitCompleted>(row.get_ref(0)?.as_str()?)?
                        == fact.event
                    && row.get_ref(1)?.as_str()? == fact.before
                    && row.get_ref(2)?.as_str()? == fact.after
                    && read_origin(row, 3)? == fact.origin
                    && row.get::<_, i64>(4)? == 1,
                "different completion already recorded for {}",
                fact.event.event_id
            );
        }
        Ok(true)
    }

    /// Commit the complete suffix in one transaction, including on replay.
    pub fn append_batch(&self, base: CompletionBase, facts: &[CompletionFact]) -> Result<()> {
        let tx = self.0.unchecked_transaction()?;
        if !self.batch_present(base, facts)? {
            let mut insert = tx.prepare(
                "INSERT INTO work_unit_completions
                 (event, before_digest, after_digest, pending, origin_device_id, trigger_workflows)
                 VALUES (?1, ?2, ?3, 0, ?4, 1)",
            )?;
            for fact in facts {
                insert.execute(params![
                    serde_json::to_string(&fact.event)?,
                    fact.before,
                    fact.after,
                    fact.origin.map(|id| id.to_string())
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pending(&self) -> Result<Option<PendingCompletion>> {
        self.0
            .query_row(
                "SELECT event, before_digest, after_digest FROM work_unit_completions WHERE pending = 1",
                [],
                |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .map(|(event, before, after)| {
                Ok(PendingCompletion {
                    event: serde_json::from_str(&event)?,
                    before,
                    after,
                })
            })
            .transpose()
    }

    pub fn commit(&self) -> Result<()> {
        let changed = self.0.execute(
            "UPDATE work_unit_completions SET pending = 0 WHERE pending = 1",
            [],
        )?;
        ensure!(changed == 1, "missing prepared completion");
        Ok(())
    }

    pub fn abort(&self) -> Result<()> {
        self.0
            .execute("DELETE FROM work_unit_completions WHERE pending = 1", [])?;
        Ok(())
    }

    pub fn watermark(&self) -> Result<i64> {
        Ok(self.0.query_row(
            "SELECT coalesce(max(sequence), 0) FROM work_unit_completions WHERE pending = 0",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn committed_event(&self, id: Id) -> Result<Option<CompletionEventRecord>> {
        let mut query = self.0.prepare(
            "SELECT sequence, before_digest, event, origin_device_id FROM work_unit_completions
             WHERE json_extract(event, '$.event_id') = ?1 AND pending = 0",
        )?;
        let mut rows = query.query([id.to_string()])?;
        rows.next()?.map(read_event).transpose()
    }

    pub fn page(&self, after: i64, workflow_only: bool) -> Result<Vec<CompletionEventRecord>> {
        let sql = if workflow_only {
            "SELECT sequence, before_digest, event, origin_device_id FROM work_unit_completions
             WHERE sequence > ?1 AND pending = 0 AND trigger_workflows = 1
             ORDER BY sequence LIMIT 64"
        } else {
            "SELECT sequence, before_digest, event, origin_device_id FROM work_unit_completions
             WHERE sequence > ?1 AND pending = 0 ORDER BY sequence LIMIT 64"
        };
        let mut query = self.0.prepare(sql)?;
        let mut rows = query.query([after])?;
        let mut events = Vec::new();
        while let Some(row) = rows.next()? {
            events.push(read_event(row)?);
        }
        Ok(events)
    }

    pub fn events(&self) -> Result<Vec<WorkUnitCompleted>> {
        let mut events = self.0.prepare(
            "SELECT event FROM work_unit_completions WHERE pending = 0 ORDER BY sequence",
        )?;
        let mut rows = events.query([])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            result.push(serde_json::from_str(row.get_ref(0)?.as_str()?)?);
        }
        Ok(result)
    }
}

fn upgrade_schema(tx: &rusqlite::Transaction<'_>, version: i32) -> Result<()> {
    let columns = tx
        .prepare("PRAGMA table_xinfo(work_unit_completions)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut expected = vec![
        "sequence",
        "event",
        "before_digest",
        "after_digest",
        "pending",
    ];
    if version == 2 {
        expected.push("origin_device_id");
    }
    ensure!(columns == expected, "unsupported completion store format");
    if version == 1 {
        tx.execute(
            "ALTER TABLE work_unit_completions ADD COLUMN origin_device_id TEXT",
            [],
        )?;
    }
    tx.execute_batch(
        "ALTER TABLE work_unit_completions ADD COLUMN trigger_workflows INTEGER
            NOT NULL DEFAULT 1 CHECK (trigger_workflows IN (0, 1));",
    )?;
    initialize_event_identity(tx)
}

fn read_ledger(db: &Connection) -> Result<Id> {
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT identity FROM completion_ledger WHERE singleton=1",
            [],
            |row| row.get(0),
        )
        .context("missing completion ledger identity")?;
    Ok(Id::from_slice(&bytes)?)
}

fn create_ledger(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "CREATE TABLE completion_ledger (
                     singleton INTEGER PRIMARY KEY CHECK(singleton = 1),
                     identity BLOB NOT NULL CHECK(length(identity) = 16)
                 ) STRICT;
                 INSERT INTO completion_ledger VALUES (1, randomblob(16));",
    )?;
    Ok(())
}

fn initialize_event_identity(tx: &rusqlite::Transaction<'_>) -> Result<()> {
    tx.execute(EVENT_INDEX, [])?;
    tx.execute(DELIVERY_INDEX, [])?;
    tx.pragma_update(None, "user_version", FORMAT)?;
    Ok(())
}

fn read_event(row: &rusqlite::Row<'_>) -> Result<CompletionEventRecord> {
    Ok(CompletionEventRecord {
        sequence: row.get(0)?,
        observed_revision: row.get(1)?,
        event: serde_json::from_str(row.get_ref(2)?.as_str()?)?,
        origin_device_id: read_origin(row, 3)?,
    })
}

fn read_origin(row: &rusqlite::Row<'_>, column: usize) -> Result<Option<Id>> {
    row.get::<_, Option<String>>(column)?
        .map(|text| Id::parse_str(&text).context("invalid completion origin device identity"))
        .transpose()
}

fn check_sidecars(root: &Path) -> Result<Option<PathBuf>> {
    for suffix in ["-wal", "-shm"] {
        let sidecar = root.join(format!("{DATABASE}{suffix}"));
        ensure!(
            !database_file_exists(&sidecar)?,
            "unexpected SQLite sidecar at {}",
            sidecar.display()
        );
    }
    let rollback = root.join(format!("{DATABASE}-journal"));
    Ok(database_file_exists(&rollback)?.then_some(rollback))
}

fn database_file_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            check_database_file(path, &metadata)?;
            Ok(true)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

fn copy_database_file(source: &Path, directory: &Path) -> Result<()> {
    let destination = directory.join(source.file_name().context("missing database filename")?);
    io::copy(&mut File::open(source)?, &mut File::create(&destination)?)?;
    Ok(())
}

fn reject_super_journal_footer(path: &Path) -> Result<()> {
    const JOURNAL_MAGIC: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
    let mut journal = File::open(path)?;
    // SQLite only looks for a super-journal name when this magic ends a
    // footer of at least 16 bytes. Reject the framing without reading any name.
    // Vault transactions use a single database, so they need no super-journal.
    if journal.metadata()?.len() >= 16 {
        journal.seek(SeekFrom::End(-8))?;
        let mut magic = [0; 8];
        journal.read_exact(&mut magic)?;
        ensure!(
            magic != JOURNAL_MAGIC,
            "unexpected SQLite super-journal footer"
        );
    }
    Ok(())
}

fn is_revision_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn check_database_file(path: &Path, metadata: &fs::Metadata) -> Result<()> {
    ensure!(
        metadata.is_file(),
        "expected a regular file at {}",
        path.display()
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(
            metadata.nlink() == 1,
            "refusing a hard-linked database file at {}",
            path.display()
        );
    }
    Ok(())
}
