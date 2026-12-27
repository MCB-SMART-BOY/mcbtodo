use super::*;
use mcbtodo_storage_sqlite::workspace::UPGRADE_SOURCE;
use mcbtodo_vault::workspace::{requires_upgrade, workspace_id};
use rusqlite::{Connection, config::DbConfig, params};
use std::os::unix::fs::symlink;

/// Actual empty root, decision and result from a released CLI in a temporary
/// HOME. Reuse the unchanged tables, avoiding a second schema or binary blob.
fn released(home: &Path, corrupt: &str) -> Result<()> {
    read(home, &["init", "Fixture"])?;
    let control = home.join("data/.mcb");
    fs::remove_file(control.join("confirmed"))?;
    let db = Connection::open(control.join("workspace.sqlite3"))?;
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    let result = r#"{"actor":null,"request_id":"00000000-0000-0000-0000-000000000000","commit":"00e534ec-cc96-482c-8269-24545070c24a","cursor":{"root":"5781da4e-554c-45f4-89aa-fa1a54f7b205","epoch":"a3f221b3-11ea-4621-be04-4df090bdcff7","seq":0,"digest":"e40c0de7a792d88b001fd4a7c0bf1438c9562425a0d8509ab275e7e164330b7b"},"created":["5781da4e-554c-45f4-89aa-fa1a54f7b205","ac1c59e2-bfa4-45ff-b6eb-10883b8dc3ca"],"completed":[],"unlocked":[],"reopened":[],"events":[]}"#;
    let payload = br#"[{"scope":{"id":"5781da4e-554c-45f4-89aa-fa1a54f7b205","home":null,"rev":1,"name":"Empty","project":false}},{"user":{"id":"ac1c59e2-bfa4-45ff-b6eb-10883b8dc3ca","name":"owner","owner":true}}]"#;
    let receipt: Value = serde_json::from_str(result)?;
    let id = |v: &Value| {
        v.as_str()
            .unwrap()
            .parse::<uuid::Uuid>()
            .unwrap()
            .into_bytes()
    };
    let root = receipt["cursor"]["root"].as_str().unwrap();
    let hash = receipt["cursor"]["digest"].as_str().unwrap();
    let commit = id(&receipt["commit"]);
    db.execute_batch(
        "PRAGMA foreign_keys=OFF; BEGIN;
        DROP TABLE citations;
        DROP TABLE roster;
        DROP TABLE local_binding;
        DROP TABLE sessions;
        CREATE TABLE sessions(
    id BLOB PRIMARY KEY CHECK(length(id)=16),
    user BLOB NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED,
    scope BLOB NOT NULL REFERENCES scopes(id) DEFERRABLE INITIALLY DEFERRED,
    verifier BLOB UNIQUE NOT NULL CHECK(length(verifier)=32),
    closed INTEGER NOT NULL CHECK(closed IN (0,1))
) STRICT, WITHOUT ROWID;
        DROP TABLE users;
        CREATE TABLE users(
    id BLOB PRIMARY KEY CHECK(length(id)=16),
    name TEXT UNIQUE NOT NULL,
    owner INTEGER NOT NULL CHECK(owner IN (0,1))
) STRICT, WITHOUT ROWID;
CREATE UNIQUE INDEX single_owner ON users((1)) WHERE owner=1;
        INSERT INTO users VALUES(zeroblob(16),'owner',1);
        DROP TABLE grants;
        CREATE TABLE grants(
    id BLOB PRIMARY KEY CHECK(length(id)=16),
    issuer BLOB NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED,
    user BLOB NOT NULL REFERENCES users(id) DEFERRABLE INITIALLY DEFERRED,
    scope BLOB NOT NULL REFERENCES scopes(id) DEFERRABLE INITIALLY DEFERRED,
    rights TEXT NOT NULL CHECK(length(rights)>2),
    parent BLOB CHECK(parent IS NOT id),
    revoked INTEGER NOT NULL CHECK(revoked IN (0,1)),
    UNIQUE(id,user,scope),
    FOREIGN KEY(parent,issuer,scope) REFERENCES grants(id,user,scope) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;
        DROP TABLE scopes;
        CREATE TABLE scopes(
    id BLOB PRIMARY KEY REFERENCES objects(id) DEFERRABLE INITIALLY DEFERRED,
    name TEXT NOT NULL,
    project INTEGER NOT NULL CHECK(project IN (0,1))
) STRICT, WITHOUT ROWID;",
    )?;
    db.execute("UPDATE users SET id=?1", [id(&receipt["created"][1])])?;
    db.execute("UPDATE objects SET id=?1", [id(&receipt["created"][0])])?;
    db.execute("INSERT INTO scopes SELECT id,'Empty',0 FROM objects", [])?;
    db.execute(
        "UPDATE commits SET digest=?1,commit_id=?2",
        params![hash, commit],
    )?;
    db.execute("UPDATE changes SET payload=?1", [payload.as_slice()])?;
    db.execute(
        "UPDATE receipts SET result=?1,commit_id=?2",
        params![result.as_bytes(), commit],
    )?;
    db.execute(
        "UPDATE vault SET root=(SELECT id FROM scopes),epoch=?1,contract=?2,head_hash=?3,
        seal='7f7088306ab521ded2bf7cf0009a36b4a79b5ee7192bcf287932b111dbf54f3b'",
        params![id(&receipt["cursor"]["epoch"]), UPGRADE_SOURCE, hash],
    )?;
    db.execute_batch("COMMIT;")?;
    if !corrupt.is_empty() {
        let wal = control.join("workspace.sqlite3-wal");
        let len = wal.metadata()?.len();
        db.execute_batch(corrupt)?;
        drop(db);
        if corrupt == "UPDATE scopes SET name='truncated'" {
            fs::OpenOptions::new().write(true).open(wal)?.set_len(len)?;
        }
    }
    fs::write(
        control.join("manifest.toml"),
        format!(
            "format = \"mcbtodo.vault\"\nroot = \"{root}\"\nstore = \"sqlite\"\ncontract = \"sha256:{UPGRADE_SOURCE}\"\n"
        ),
    )?;
    fs::write(home.join("data/draft.md"), "unaccepted")?;
    Ok(())
}

#[test]
fn released_upgrade_preserves_source_and_never_opens_it_for_sqlite_writes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    released(home, "")?;
    let data = home.join("data");
    let target = home.join("new");
    assert!(requires_upgrade(&data)?);
    assert!(workspace_id(&data).is_err());
    let physical = || -> io::Result<Vec<_>> {
        [
            "manifest.toml",
            "workspace.sqlite3",
            "workspace.sqlite3-wal",
            "workspace.sqlite3-shm",
        ]
        .map(|name| fs::read(data.join(".mcb").join(name)))
        .into_iter()
        .collect()
    };
    let before = physical()?;
    let err = invoke(home, &["head"], b"", Stdio::piped())?;
    assert!(!err.status.success());
    let diagnostic = String::from_utf8_lossy(&err.stderr);
    assert!(
        diagnostic.starts_with("mcbtodo: upgrade_required:"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("mcbtodo upgrade SOURCE NEW_ROOT"));
    assert!(!diagnostic.contains(home.to_str().unwrap()));
    assert!(err.stdout.is_empty());
    let args = ["upgrade", "data", "new"];
    let restricted = mcb(home)
        .env("MCB_SESSION", "restricted")
        .args(args)
        .output()?;
    assert_eq!(restricted.status.code(), Some(1));
    assert!(!target.exists());
    let owner = mcbtodo_platform::owner_lock::OwnerLock::acquire(&data.join(".mcb"))?;
    let busy = mcb(home).args(args).output()?;
    assert_eq!(busy.status.code(), Some(69), "{busy:?}");
    assert!(!target.exists());
    drop(owner);
    let out = mcb(home).args(args).output()?;
    assert!(out.status.success(), "{out:?}");
    let report: Value = serde_json::from_slice(&out.stdout)?;
    assert_eq!(report["source"]["root"], report["head"]["root"]);
    assert_ne!(report["source"]["epoch"], report["head"]["epoch"]);
    assert_eq!(report["head"]["seq"], 1);
    assert!(!requires_upgrade(&target)?);
    assert_eq!(workspace_id(&target)?.to_string(), report["head"]["root"]);
    assert_eq!(fs::read(target.join("draft.md"))?, b"unaccepted");
    assert!(!mcb(home).args(args).output()?.status.success());
    assert_eq!(physical()?, before);
    assert!(
        mcb(home)
            .args(["--vault", "new", "add", "first"])
            .output()?
            .status
            .success()
    );
    Ok(())
}

#[test]
fn invalid_upgrade_cannot_publish_a_target() -> Result<()> {
    for corruption in [
        "UPDATE scopes SET name='altered'",
        "UPDATE vault SET seal='bad'",
        "UPDATE changes SET payload=x'00'",
        "UPDATE scopes SET name='truncated'",
    ] {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path();
        released(home, corruption)?;
        let out = mcb(home).args(["upgrade", "data", "new"]).output()?;
        assert_eq!(out.status.code(), Some(1), "{corruption:?}: {out:?}");
        assert!(!home.join("new").exists());
    }
    for missing in ["workspace.sqlite3", "workspace.sqlite3-wal"] {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path();
        released(home, "")?;
        fs::remove_file(home.join("data/.mcb").join(missing))?;
        let out = mcb(home).args(["upgrade", "data", "new"]).output()?;
        assert_eq!(out.status.code(), Some(66), "{missing}: {out:?}");
        assert!(!home.join("new").exists());
    }
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    read(home, &["init", "example"])?;
    let root = home.join("data");
    fs::rename(root.join(".mcb"), home.join("real"))?;
    symlink(home.join("real"), root.join(".mcb"))?;
    assert!(workspace_id(&root).is_err());
    assert!(requires_upgrade(&root).is_err());
    Ok(())
}
