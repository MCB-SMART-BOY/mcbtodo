//! Offline import of the released boolean-project contract. Only touch an
//! unpublished private copy. Normal recovery never accepts the old format.
use super::*;
use serde::Deserialize;
use std::{fs::File, os::unix::fs::FileExt};

// SHA-256 of the released sqlite_schema.sql entries in lexical order, joined by LF.
// The only DDL difference is the shape of the scopes table.
const SOURCE_DDL: &str = "364fc84eb0d298accf3f600dc813a996b595edffefcb8322c20dc279acf20058";

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Input {
    Scope { scope: InputScope },
    Other(Change),
}

#[derive(Deserialize, Serialize)]
struct InputScope {
    id: Id,
    home: Option<Id>,
    rev: u64,
    name: String,
    project: bool,
}

fn convert(bytes: &[u8]) -> Result<Vec<Change>> {
    ensure!(
        bytes.len() <= CHANGE_BATCH_BYTES,
        "oversized source payload"
    );
    let changes: Vec<Input> = serde_json::from_slice(bytes)?;
    ensure!(
        serde_json::to_vec(&changes)? == bytes,
        "noncanonical source payload"
    );
    changes
        .into_iter()
        .map(|change| {
            Ok(match change {
                Input::Scope { scope: s } => Change::Scope(Scope {
                    id: s.id,
                    home: s.home,
                    rev: s.rev,
                    name: s.name,
                    project: s.project.then(Project::default),
                }),
                Input::Other(
                    Change::Scope(_) | Change::RemovedItem(_) | Change::Restored { .. },
                ) => anyhow::bail!("unexpected change in source"),
                Input::Other(c) => c,
            })
        })
        .collect()
}

// Verify every old digest against the original bytes before re-encoding.
// Retain request hashes (intents), UUIDs, events and ordering, including
// decisions with no change payload and therefore no increment in sequence.
fn rebind(db: &Connection, old: &Cursor, expected: &str) -> Result<(u64, String, String)> {
    let mut read = db.prepare(
        "SELECT r.request_hash,r.result,c.parent_hash,c.digest,d.payload
         FROM receipts r LEFT JOIN commits c ON c.commit_id=r.commit_id
         LEFT JOIN changes d ON d.seq=c.seq WHERE r.position=?1",
    )?;
    let (mut prev, mut seal) = (String::new(), String::new());
    let (mut parent, mut digest) = (String::new(), String::new());
    let n: i64 = db.query_row("SELECT count(*) FROM receipts", [], |r| r.get(0))?;
    for pos in 1..=n {
        // Finish each read before updating its source tables.
        let (hash, result, before, after, bytes) = read.query_row([pos], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Vec<u8>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<Vec<u8>>>(4)?,
            ))
        })?;
        let mut receipt: Receipt = serde_json::from_slice(&result)?;
        ensure!(receipt.cursor.epoch == old.epoch, "unexpected source epoch");
        let changes = if let Some(bytes) = bytes {
            ensure!(
                before.as_ref() == Some(&prev) && after.as_ref() == Some(&receipt.cursor.digest),
                "source commit mismatch at {pos}"
            );
            let changes = convert(&bytes)?;
            bind_commit(UPGRADE_SOURCE, &prev, &hash, &mut receipt, &bytes)?;
            prev.clone_from(&receipt.cursor.digest);
            changes
        } else {
            ensure!(
                receipt.commit.is_none() && receipt.cursor.digest == prev,
                "source no-op mismatch"
            );
            Vec::new()
        };
        ensure!(
            serde_json::to_vec(&receipt)? == result,
            "source digest mismatch at {pos}"
        );
        seal = decision_seal(&seal, &hash, &result)?;
        receipt.cursor.digest.clone_from(&parent);
        let new = Decision::encode(&digest, &parent, &hash, &mut receipt, &changes)?;
        if let Some(id) = receipt.commit {
            ensure!(
                db.prepare_cached(
                    "UPDATE commits SET parent_hash=?1,digest=?2 WHERE commit_id=?3"
                )?
                .execute(params![parent, receipt.cursor.digest, id.as_bytes()])?
                    == 1,
                "missing source commit"
            );
            ensure!(
                db.prepare_cached("UPDATE changes SET payload=?1 WHERE seq=?2")?
                    .execute(params![new.payload, i64::try_from(receipt.cursor.seq)?])?
                    == 1,
                "missing source changes"
            );
        }
        db.prepare_cached("UPDATE receipts SET result=?1 WHERE position=?2")?
            .execute(params![new.result, pos])?;
        digest = new.seal;
        parent = receipt.cursor.digest;
    }
    ensure!(
        prev == old.digest && seal == expected,
        "source head or decision mismatch"
    );
    Ok((u64::try_from(n)?, parent, digest))
}

// SQLite can discard a damaged frame and open an internally consistent
// older prefix. Compare the original index, when present, against one rebuilt
// exclusively from the copied database and WAL. Never install the old index.
// WalIndexHdr stores two 48-byte copies. Bytes 12..40 describe the committed
// tail (including frame count, frame checksum and salt). The change counter
// and header checksum are local to a connection and do not survive rebuilds.
fn wal_tail(file: &File) -> Result<[u8; 28]> {
    let mut header = [0; 96];
    file.read_exact_at(&mut header, 0)?;
    ensure!(
        header[..48] == header[48..] && header[12] == 1,
        "unstable source WAL index"
    );
    Ok(header[12..40].try_into()?)
}

impl Store {
    /// Only for a freshly staged database and WAL pair, never a published
    /// workspace. No manifest or confirmation may exist yet. Re-open through
    /// the ordinary reader to verify every typed row before publication.
    pub fn upgrade_copy(control: &Path, owner: &OwnerLock, index: Option<&File>) -> Result<Cursor> {
        owner.check(control)?;
        ensure!(
            !control.join("manifest.toml").try_exists()?
                && !control.join("confirmed").try_exists()?,
            "expected unpublished conversion directory"
        );
        ensure!(
            !control.join("workspace.sqlite3-shm").try_exists()?,
            "expected no staged WAL index"
        );
        let (mut db, path, _) = connect(control, false)?;
        let (busy, frames): (i64, i64) =
            db.query_row("PRAGMA main.wal_checkpoint(NOOP)", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
        let page = u64::from(db.pragma_query_value(None, "page_size", |r| r.get::<_, u32>(0))?);
        let len = fs::metadata(path.with_extension("sqlite3-wal"))?.len();
        if let Some(original) = index {
            let rebuilt = File::open(path.with_extension("sqlite3-shm"))?;
            ensure!(
                wal_tail(original)? == wal_tail(&rebuilt)?,
                "source WAL and its recorded tail differ"
            );
        }
        // After a checkpoint SQLite may have reused only the front of a
        // longer WAL. Accept unused space only if the original index agrees.
        ensure!(
            busy == 0
                && frames > 0
                && len >= 32
                && (len - 32).is_multiple_of(page + 24)
                && (index.is_some() || (len - 32) / (page + 24) == u64::try_from(frames)?),
            "incomplete or ambiguous source WAL, preserve the original files"
        );
        db.pragma_update(None, "foreign_keys", false)?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            digest(schema(&tx)?.join("\n").as_bytes()) == SOURCE_DDL,
            "unexpected upgrade source schema"
        );
        let (old, seal) = inspect_head(&tx, UPGRADE_SOURCE)?;
        let (position, hash, converted) = rebind(&tx, &old, &seal)?;
        tx.execute_batch("CREATE TEMP TABLE original AS SELECT * FROM scopes; DROP TABLE scopes;")?;
        let scopes = rows::SCHEMA
            .split(';')
            .map(str::trim)
            .find(|s| s.starts_with("CREATE TABLE scopes("))
            .context("missing scope DDL")?;
        tx.execute_batch(scopes)?;
        tx.execute_batch("INSERT INTO scopes(id,name,project) SELECT id,name,project FROM original; DROP TABLE original;")?;
        tx.execute(
            "UPDATE vault SET contract=?1, head_hash=?2, seal=?3",
            params![contract(), hash, converted],
        )?;
        tx.commit()?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, false)?;
        db.close().map_err(|(_, e)| e)?;
        Confirmation::install(control, owner, position, &converted)?;
        Ok(old)
    }
}
