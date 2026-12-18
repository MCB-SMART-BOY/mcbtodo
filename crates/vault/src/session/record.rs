//! Single-writer experiment, one changed file per operation. The sidecar
//! lives outside Markdown and can be discarded. Even a complete chain
//! cannot detect an unrecorded edit, loss of the entire tail plus its
//! cursor, or reconstruct the typed in-memory Vault after a process exit.
use super::experiments::fixture;
use crate::{Id, Revision, Vault, VaultStore, projection};
use anyhow::{Result, ensure};
use chrono_tz::UTC;
use mcbtodo_domain::time::Deadline;
use rusqlite::{Connection, OpenFlags, params};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    env, fs,
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Component, Path, PathBuf},
    process::Command,
    time::Instant,
};

const DB: &str = "changes.sqlite3";
const FIRST: &str = "projects/p0/units/1.md";
const SECOND: &str = "projects/p0/units/2.md";

pub(super) struct RecordLog {
    db: Connection,
    root: PathBuf,
}

fn identity(root: &Path) -> Result<String> {
    let m = fs::metadata(root)?;
    Ok(format!(
        "{}:{}:{}",
        projection::read_vault_id(root)?,
        m.dev(),
        m.ino()
    ))
}

fn link(previous: &[u8], seq: i64, name: &[u8], digest: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(previous)
        .chain_update(seq.to_le_bytes())
        .chain_update(name)
        .chain_update(digest)
        .finalize()
        .into()
}

impl RecordLog {
    pub(super) fn create(dir: &Path, root: &Path) -> Result<Self> {
        let root = fs::canonicalize(root)?;
        ensure!(!dir.canonicalize()?.starts_with(&root));
        let db = Connection::open(dir.join(DB))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=FULL;
             CREATE TABLE cursor(id INTEGER PRIMARY KEY CHECK(id=1), origin TEXT NOT NULL,
                                 seq INTEGER NOT NULL, head BLOB NOT NULL, pending BLOB);
             CREATE TABLE edits(seq INTEGER PRIMARY KEY, name BLOB NOT NULL, digest BLOB NOT NULL);"
        )?;
        db.execute(
            "INSERT INTO cursor VALUES(1,?1,0,zeroblob(32),NULL)",
            [identity(&root)?],
        )?;
        Ok(Self { db, root })
    }

    // This autocommit must complete before any file can be replaced.
    pub(super) fn begin(&mut self, path: &Path) -> Result<()> {
        let name = path.strip_prefix(&self.root)?;
        ensure!(name.components().all(|c| matches!(c, Component::Normal(_))));
        ensure!(
            self.db.execute(
                "UPDATE cursor SET pending=?1 WHERE pending IS NULL",
                [name.as_os_str().as_bytes()]
            )? == 1,
            "unresolved intent"
        );
        Ok(())
    }

    // Use the writer's exact synced bytes. An error after publication
    // leaves an unresolved intent, never a request to retry a write.
    pub(super) fn commit(&mut self, path: &Path, bytes: &[u8]) -> Result<()> {
        let name = path.strip_prefix(&self.root)?.as_os_str().as_bytes();
        let digest = Sha256::digest(bytes);
        let tx = self.db.transaction()?;
        let (seq, previous): (i64, Vec<u8>) = tx.query_row(
            "SELECT seq+1,head FROM cursor WHERE pending=?1",
            [name],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let head = link(&previous, seq, name, &digest);
        tx.execute(
            "INSERT INTO edits VALUES(?1,?2,?3)",
            params![seq, name, &digest[..]],
        )?;
        tx.execute(
            "UPDATE cursor SET seq=?1,head=?2,pending=NULL",
            params![seq, head],
        )?;
        tx.commit()?;
        Ok(())
    }

    fn reopen(dir: &Path, root: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(dir.join(DB), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let root = root.canonicalize()?;
        let origin: String =
            db.query_row("SELECT origin FROM cursor WHERE id=1", [], |r| r.get(0))?;
        ensure!(origin == identity(&root)?, "wrong Vault");
        Ok(Self { db, root })
    }

    /// Verify a quiescent writer's log after exit. Check only the last
    /// after-image per recorded path, including non-UTF8 names.
    pub(super) fn check(&self) -> Result<&'static str> {
        let (last, expected, pending): (i64, Vec<u8>, bool) = self.db.query_row(
            "SELECT seq,head,pending IS NOT NULL FROM cursor WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut latest = BTreeMap::new();
        let mut stmt = self
            .db
            .prepare("SELECT seq,name,digest FROM edits ORDER BY seq")?;
        let mut rows = stmt.query([])?;
        let mut head = [0; 32];
        let mut count = 0i64;
        while let Some(row) = rows.next()? {
            count += 1;
            let seq: i64 = row.get(0)?;
            let name: Vec<u8> = row.get(1)?;
            let digest: Vec<u8> = row.get(2)?;
            ensure!(seq == count && digest.len() == 32, "record gap");
            head = link(&head, seq, &name, &digest);
            latest.insert(name, digest);
        }
        ensure!(
            count == last && head[..] == expected,
            "record chain mismatch"
        );
        if pending {
            return Ok("pending");
        }
        for (name, digest) in latest {
            let path = self.root.join(std::ffi::OsStr::from_bytes(&name));
            ensure!(path.starts_with(&self.root) && path.canonicalize()? == path && path.is_file());
            if Sha256::digest(fs::read(path)?)[..] != digest {
                return Ok("overwritten");
            }
        }
        Ok("recorded_paths_match")
    }
}

#[test]
fn missing_reordered_or_truncated_records_are_not_reusable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = tempfile::tempdir()?;
    fixture(root.path(), 2, 2)?;
    let path = root.path().join(FIRST);
    let mut log = RecordLog::create(dir.path(), root.path())?;
    for text in ["first", "second", "third"] {
        log.begin(&path)?;
        ensure!(log.begin(&path).is_err());
        fs::write(&path, text)?;
        log.commit(&path, text.as_bytes())?;
    }
    assert_eq!(log.check()?, "recorded_paths_match");
    for change in [
        "DELETE FROM edits WHERE seq=2",
        "DELETE FROM edits WHERE seq=3",
        "UPDATE edits SET seq=-seq; UPDATE edits SET seq=4+seq",
    ] {
        log.db.execute_batch("BEGIN")?;
        log.db.execute_batch(change)?;
        assert!(log.check().is_err());
        log.db.execute_batch("ROLLBACK")?;
    }
    drop(log);
    let other = tempfile::tempdir()?;
    projection::initialize_vault_id(other.path())?;
    assert!(RecordLog::reopen(dir.path(), other.path()).is_err());
    fs::File::create(dir.path().join(DB))?.set_len(16)?;
    assert!(RecordLog::reopen(dir.path(), root.path()).is_err());
    Ok(())
}

// process::exit deliberately skips destructors, including the SQLite close.
#[test]
fn interrupted_writer() -> Result<()> {
    let Some(state) = env::var_os("MCBTODO_TEST_CHANGE_LOG") else {
        return Ok(());
    };
    let root = PathBuf::from(env::var_os("MCBTODO_TEST_CHANGE_ROOT").unwrap());
    let path = root.join(FIRST);
    let revision = Revision::from_source(fs::read_to_string(&path)?);
    let mut log = RecordLog::create(Path::new(&state), &root)?;
    log.begin(&path)?;
    let doc = VaultStore::new(&root, UTC).try_set_deadline(
        Id::from_u128(1),
        Some(Deadline::Date {
            value: "2027-01-01".parse()?,
        }),
        &revision.digest(),
    )?;
    if env::var("MCBTODO_TEST_CHANGE_PHASE")? != "pending" {
        log.commit(&path, doc.revision.source_bytes().as_bytes())?;
    }
    std::process::exit(73)
}

fn restart(units: usize, samples: usize, report: bool) -> Result<()> {
    use crate::{CaptureMode, VaultSession};
    ensure!(units >= 2 && samples > 0);
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    fixture(&root, units, units)?;
    let first = root.join(FIRST);
    let second = root.join(SECOND);
    let before = fs::read(&first)?;
    let other = fs::read(&second)?;
    for sample in 0..samples {
        for case in ["committed", "pending", "overwritten", "untracked"] {
            let state = tempfile::tempdir()?;
            fs::write(&first, &before)?;
            fs::write(&second, &other)?;
            let child = Command::new(env::current_exe()?)
                .args([
                    "--exact",
                    "session::record::interrupted_writer",
                    "--nocapture",
                ])
                .env("MCBTODO_TEST_CHANGE_LOG", state.path())
                .env("MCBTODO_TEST_CHANGE_ROOT", &root)
                .env("MCBTODO_TEST_CHANGE_PHASE", case)
                .output()?;
            ensure!(
                child.status.code() == Some(73),
                "writer did not exit as expected: {} {}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
            ensure!(fs::read(&first)? != before, "expected a real publication");
            let edit = match case {
                "overwritten" => Some(&first),
                "untracked" => Some(&second),
                _ => None,
            };
            if let Some(path) = edit {
                fs::write(
                    path,
                    fs::read_to_string(path)?.replace("# Unit ", "# Edit "),
                )?;
            }

            let start = Instant::now();
            let log = RecordLog::reopen(state.path(), &root)?;
            let open = start.elapsed();
            let check = Instant::now();
            let status = projection::with_settled_read(&root, || log.check())??;
            let verify = check.elapsed();
            // The log is a set of hints. The previous typed state was lost.
            // Rebuild even when the recorded path still matches.
            let rebuild = Instant::now();
            let session = VaultSession::local_incremental();
            let observed = session.observe_local(&root, UTC, CaptureMode::Verify)?;
            let full = rebuild.elapsed();
            let total = start.elapsed();

            assert_eq!(
                status,
                match case {
                    "overwritten" | "pending" => case,
                    _ => "recorded_paths_match",
                }
            );
            let v = &observed.vault;
            assert!(observed.changes.base.is_none());
            assert_eq!(v.task_graph().order().len(), units);
            assert_eq!(
                v.deadline(Id::from_u128(1)).flatten(),
                Some(Deadline::Date {
                    value: "2027-01-01".parse()?
                })
            );
            for (i, path, changed) in [
                (1, &first, case == "overwritten"),
                (2, &second, case == "untracked"),
            ] {
                let id = Id::from_u128(i);
                assert_eq!(
                    v.revision(id).unwrap().source_bytes(),
                    fs::read_to_string(path)?
                );
                assert_eq!(
                    v.work_unit(id).unwrap().title,
                    format!("{} {i}", if changed { "Edit" } else { "Unit" })
                );
            }
            if report {
                println!(
                    "{}",
                    serde_json::json!({"case":case,"sample":sample,"units":units,
                    "status":status,"open_ns":open.as_nanos(),"verify_ns":verify.as_nanos(),
                    "full_ns":full.as_nanos(),"total_ns":total.as_nanos(),"timings":observed.timings})
                );
            } else {
                let fresh = Vault::load(&root, UTC)?;
                assert!(v.has_same_documents(&fresh));
                assert_eq!(v.task_graph().order(), fresh.task_graph().order());
                assert!(v.task_graph().edges().eq(fresh.task_graph().edges()));
            }
        }
    }
    Ok(())
}

#[test]
fn process_exit_requires_rebuild_even_for_an_intact_log() -> Result<()> {
    restart(3, 1, false)
}

#[test]
#[ignore = "release restart probe, emits JSON lines"]
fn record_restart() -> Result<()> {
    let sizes = env::var("MCBTODO_RESTART_SIZES").unwrap_or_else(|_| "128,1024,10000".into());
    let samples = env::var("MCBTODO_RESTART_SAMPLES")
        .unwrap_or_else(|_| "3".into())
        .parse()?;
    for size in sizes.split(',') {
        restart(size.parse()?, samples, true)?;
    }
    Ok(())
}
