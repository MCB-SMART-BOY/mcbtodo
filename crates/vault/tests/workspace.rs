#![cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]

use anyhow::Result;
use mcbtodo_domain::{
    Id, WorkItemStatus,
    workspace::{Action, Cursor, Request},
};
use mcbtodo_vault::workspace::Workspace;
use std::{env, fs, os::unix::fs::symlink, process::Command, sync::Barrier, thread};
use tempfile::tempdir;

fn request(ws: &Workspace, actions: Vec<Action>) -> Request {
    Request {
        request_id: Id::new_v4(),
        base: ws.head().clone(),
        actions,
    }
}

fn put(home: Id, id: Id, text: &str) -> Action {
    Action::Put {
        id,
        home,
        media: "text/markdown".into(),
        text: text.into(),
    }
}

#[test]
fn concurrent_reopen_has_one_owner_and_drop_allows_immediate_reacquisition() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let head = Workspace::create(root, "workspace")?.head().clone();
    let start = Barrier::new(8);
    let mut owners = Vec::new();
    thread::scope(|group| {
        let attempts: Vec<_> = (0..8)
            .map(|_| {
                group.spawn(|| {
                    start.wait();
                    Workspace::open(root)
                })
            })
            .collect();
        // Hold all successful opens until every contender has returned.
        for attempt in attempts {
            match attempt.join().unwrap() {
                Ok(owner) => owners.push(owner),
                Err(e) => assert!(
                    format!("{e:#}").contains("another workspace owner"),
                    "{e:#}"
                ),
            }
        }
    });
    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].head(), &head);
    drop(owners);
    assert_eq!(Workspace::open(root)?.head(), &head);
    Ok(())
}

#[test]
fn process_opening_an_alias_observes_the_same_lock() -> Result<()> {
    const ALIAS: &str = "MCB_TEST_WORKSPACE_ALIAS";
    if let Some(path) = env::var_os(ALIAS) {
        match Workspace::open(path.as_ref()) {
            Ok(_) => std::process::exit(41),
            Err(e) if format!("{e:#}").contains("another workspace owner") => {
                std::process::exit(42)
            }
            Err(e) => return Err(e),
        }
    }
    let temp = tempdir()?;
    let root = temp.path().join("workspace");
    let alias = temp.path().join("alias");
    let owner = Workspace::create(&root, "workspace")?;
    symlink(&root, &alias)?;
    let child = || -> Result<Option<i32>> {
        let result = Command::new(env::current_exe()?)
            .args(["--exact", "process_opening_an_alias_observes_the_same_lock"])
            .env(ALIAS, &alias)
            .output()?;
        Ok(result.status.code())
    };
    assert_eq!(child()?, Some(42));
    drop(owner);
    assert_eq!(child()?, Some(41));
    assert_eq!(Workspace::open(&root)?.head().seq, 0);
    Ok(())
}

#[test]
fn initialization_never_adopts_existing_data_or_resumes_unpublished_state() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("workspace");
    assert!(Workspace::create(&root, "   ").is_err());
    assert!(!root.exists());
    fs::create_dir(&root)?;
    let note = root.join("note.md");
    fs::write(&note, "private")?;
    assert!(Workspace::create(&root, "workspace").is_err());
    assert_eq!(fs::read_to_string(&note)?, "private");
    assert_eq!(fs::read_dir(&root)?.count(), 1);
    fs::remove_file(note)?;
    let abandoned = root.join(".mcb-init");
    fs::create_dir(&abandoned)?;
    fs::write(abandoned.join("partial"), "preserve")?;
    assert!(Workspace::open(&root).is_err());
    assert!(Workspace::create(&root, "workspace").is_err());
    assert_eq!(fs::read_to_string(abandoned.join("partial"))?, "preserve");
    assert!(!root.join(".mcb").exists());
    let fresh = temp.path().join("fresh");
    drop(Workspace::create(&fresh, "test")?);
    symlink("missing", fresh.join(".mcb-init"))?;
    assert!(Workspace::open(&fresh).is_err());
    Ok(())
}

#[test]
fn a_swapped_manifest_or_control_directory_cannot_retarget_a_workspace() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let mut ws = Workspace::create(root, "workspace")?;
    let initial = ws.snapshot()?;
    let id = ws.head().root;
    let req = request(&ws, vec![put(id, Id::new_v4(), "note")]);
    let control = root.join(".mcb");
    let manifest = control.join("manifest.toml");
    let original = fs::read_to_string(&manifest)?;
    fs::write(
        &manifest,
        original.replace(&id.to_string(), &Id::new_v4().to_string()),
    )?;
    assert!(ws.snapshot().is_err());
    assert!(ws.submit(&req).is_err());
    drop(ws);
    let error = Workspace::open(root).err().unwrap();
    assert!(error.to_string().contains("root mismatch"), "{error}");
    fs::write(&manifest, original.replace("mcbtodo.vault", "unknown"))?;
    assert!(Workspace::open(root).is_err());
    fs::write(&manifest, original)?;
    let ws = Workspace::open(root)?;
    let moved = root.join("moved");
    fs::rename(&control, &moved)?;
    symlink(&moved, &control)?;
    assert!(ws.snapshot().is_err());
    fs::remove_file(&control)?;
    fs::rename(&moved, &control)?;
    drop(ws);
    let ws = Workspace::open(root)?;
    assert_eq!(ws.snapshot()?, initial);
    assert!(ws.receipt(req.request_id)?.is_none());
    Ok(())
}

#[test]
fn recovery_requires_old_bytes_and_shared_blobs_do_not_share_revision_identity() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let mut ws = Workspace::create(root, "workspace")?;
    let home = ws.head().root;
    let (a, b) = (Id::new_v4(), Id::new_v4());
    let write = |ws: &mut Workspace, text| {
        ws.submit(&request(ws, vec![put(home, a, text), put(home, b, text)]))
    };
    write(&mut ws, "old")?;
    let old = ws.resource(a)?.unwrap();
    let other = ws.resource(b)?.unwrap();
    assert_eq!(old.hash, other.hash);
    assert_ne!(old.revision, other.revision);
    write(&mut ws, "new")?;
    let head = ws.head().clone();
    drop(ws);
    let mut ws = Workspace::open(root)?;
    assert_eq!(ws.read(a, None)?, b"new");
    assert_eq!(ws.read(a, Some(old.revision))?, b"old");
    assert!(ws.read(b, Some(old.revision)).is_err());
    let blob = root.join(".mcb/objects/sha256").join(old.hash);
    fs::write(&blob, "bad")?;
    assert!(ws.read(a, Some(old.revision)).is_err());
    let refused = write(&mut ws, "unsafe").unwrap_err();
    assert!(refused.to_string().contains("repair and reopen"));
    assert_eq!(ws.read(a, None)?, b"new");
    drop(ws);
    assert!(Workspace::open(root).is_err());
    fs::remove_file(&blob)?;
    assert!(Workspace::open(root).is_err());
    fs::write(blob, "old")?;
    let ws = Workspace::open(root)?;
    assert_eq!(ws.head(), &head);
    assert_eq!(ws.read(b, Some(other.revision))?, b"old");
    Ok(())
}

#[test]
fn rejected_batch_does_not_publish_or_stage_any_bytes() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let mut ws = Workspace::create(root, "workspace")?;
    let initial = ws.snapshot()?;
    let id = Id::new_v4();
    let note = put(ws.head().root, id, "unpublished");
    let bad = request(
        &ws,
        vec![
            note.clone(),
            Action::Move {
                id,
                home: Id::new_v4(),
            },
        ],
    );
    assert!(ws.submit(&bad).is_err());
    assert_eq!(fs::read_dir(root.join(".mcb/objects/sha256"))?.count(), 0);
    drop(ws);
    let mut ws = Workspace::open(root)?;
    assert_eq!(ws.snapshot()?, initial);
    assert!(ws.receipt(bad.request_id)?.is_none());
    assert!(ws.read(id, None).is_err());
    ws.submit(&request(&ws, vec![note]))?;
    assert_eq!(ws.read(id, None)?, b"unpublished");
    Ok(())
}

#[test]
fn identity_binds_the_exact_request_and_a_new_request_needs_the_exact_head() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let mut ws = Workspace::create(root, "workspace")?;
    let home = ws.head().root;
    let id = Id::new_v4();
    let original = request(&ws, vec![put(home, id, "first")]);
    let reply = ws.submit(&original)?;
    drop(ws);
    let mut ws = Workspace::open(root)?;
    let mut reused = original.clone();
    reused.actions = vec![put(home, id, "second")];
    assert!(ws.submit(&reused).is_err());
    reused.base = ws.head().clone();
    assert!(ws.submit(&reused).is_err());
    let current = ws.head().clone();
    for base in [
        Cursor {
            root: Id::new_v4(),
            ..current.clone()
        },
        Cursor {
            epoch: Id::new_v4(),
            ..current.clone()
        },
        Cursor {
            seq: current.seq - 1,
            ..current.clone()
        },
        Cursor {
            digest: original.base.digest.clone(),
            ..current
        },
    ] {
        let mut req = request(&ws, reused.actions.clone());
        req.base = base;
        assert!(ws.submit(&req).is_err(), "{:?}", req.base);
        assert!(ws.receipt(req.request_id)?.is_none());
    }
    assert_eq!(ws.submit(&original)?, reply);
    assert_eq!(ws.head(), &reply.cursor);
    assert_eq!(ws.read(id, None)?, b"first");
    Ok(())
}

#[test]
fn retry_of_a_completion_or_a_no_op_after_undo_returns_the_original_decision() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let mut ws = Workspace::create(root, "workspace")?;
    let id = Id::new_v4();
    ws.submit(&request(
        &ws,
        vec![Action::Add {
            id,
            home: ws.head().root,
            title: "work".into(),
            requires: vec![],
        }],
    ))?;
    let done = request(&ws, vec![Action::Done { items: vec![id] }]);
    let completed = ws.submit(&done)?;
    let repeat = request(&ws, done.actions.clone());
    let unchanged = ws.submit(&repeat)?;
    assert!(unchanged.commit.is_none() && unchanged.events.is_empty());
    assert_eq!(unchanged.cursor, completed.cursor);
    drop(ws);
    let mut ws = Workspace::open(root)?;
    let undo = request(
        &ws,
        vec![Action::Undo {
            commit: completed.commit.unwrap(),
        }],
    );
    let reopened = ws.submit(&undo)?;
    assert_eq!(reopened.cursor.seq, completed.cursor.seq + 1);
    drop(ws);
    let mut ws = Workspace::open(root)?;
    for (req, reply) in [
        (done, completed),
        (repeat, unchanged),
        (undo, reopened.clone()),
    ] {
        assert_eq!(ws.receipt(req.request_id)?.unwrap(), reply);
        assert_eq!(ws.submit(&req)?, reply);
    }
    let after = ws.snapshot()?;
    assert_eq!(after.cursor, reopened.cursor);
    assert_eq!(after.events.len(), 2);
    assert_eq!(after.items[0].status, WorkItemStatus::Todo);
    Ok(())
}

#[test]
fn checkpointed_work_survives_external_inspection_and_an_empty_or_absent_wal() -> Result<()> {
    let tmp = tempdir()?;
    let mut ws = Workspace::create(tmp.path(), "root")?;
    let id = Id::new_v4();
    let req = request(&ws, vec![put(ws.head().root, id, "first")]);
    let receipt = ws.submit(&req)?;
    let path = tmp.path().join(".mcb/workspace.sqlite3-wal");
    let db = tmp.path().join(".mcb/workspace.sqlite3");
    let tool = rusqlite::Connection::open(&db)?;
    let busy: i64 = tool.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    assert_eq!(busy, 0);
    assert_eq!(path.metadata()?.len(), 0);
    assert_eq!(ws.submit(&req)?, receipt);
    drop(ws);
    drop(tool);
    assert!(!path.try_exists()?);
    for empty in [false, true] {
        if empty {
            fs::write(&path, [])?;
        }
        let tool = rusqlite::Connection::open(&db)?;
        assert_eq!(
            tool.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
            "ok"
        );
        drop(tool);
        assert_eq!(Workspace::open(tmp.path())?.head(), &receipt.cursor);
    }
    let mut ws = Workspace::open(tmp.path())?;
    assert_eq!(ws.submit(&req)?, receipt);
    assert_eq!(ws.read(id, None)?, b"first");
    Ok(())
}

#[test]
fn init_never_populates_the_control_directory_of_an_existing_root() -> Result<()> {
    let tmp = tempdir()?;
    drop(Workspace::create(tmp.path(), "root")?);
    let alias = tmp.path().join("alias");
    symlink(tmp.path().join(".mcb/objects"), &alias)?;
    assert!(Workspace::create(&alias.join("nested"), "nested").is_err());
    assert!(!alias.join("nested").exists());
    Ok(())
}

#[test]
fn live_owner_rejects_ambiguous_publication_and_truncated_wal() -> Result<()> {
    let dir = tempdir()?;
    let root = dir.path();
    let mut ws = Workspace::create(root, "live")?;
    let req = request(&ws, vec![put(ws.head().root, Id::new_v4(), "text")]);
    let init = root.join(".mcb-init");
    symlink("dangling", &init)?;
    assert!(ws.current().is_err());
    assert!(ws.submit(&req).is_err());
    fs::remove_file(init)?;
    let journal = root.join(".mcb/workspace.sqlite3-journal");
    fs::write(&journal, [])?;
    assert!(ws.current().is_err());
    fs::remove_file(journal)?;
    assert!(ws.current().is_ok());
    assert_eq!(ws.head(), &req.base);
    ws.submit(&req)?;
    let req = request(&ws, vec![put(ws.head().root, Id::new_v4(), "later")]);
    fs::OpenOptions::new()
        .write(true)
        .open(root.join(".mcb/workspace.sqlite3-wal"))?
        .set_len(0)?;
    assert!(ws.current().is_err());
    assert!(ws.submit(&req).is_err());
    Ok(())
}
