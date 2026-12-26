#![cfg(any(
    windows,
    target_os = "linux",
    target_os = "android",
    target_vendor = "apple"
))]

use anyhow::Result;
use mcbtodo_domain::{
    Id,
    workspace::{Action, Request},
};
use mcbtodo_vault::workspace::{BACKUP_MANIFEST, Workspace};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
#[cfg(all(unix, not(target_vendor = "apple")))]
use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
use std::{fs, path::Path};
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
fn receipt_for_matches_the_exact_request_across_restore_without_replaying_it() -> Result<()> {
    let tmp = tempdir()?;
    let source = tmp.path().join("source");
    let archive = tmp.path().join("archive");
    let restored = tmp.path().join("restored");
    let mut ws = Workspace::create(&source, "Original")?;
    let resource = Id::new_v4();
    let req = request(&ws, vec![put(ws.head().root, resource, "accepted")]);
    assert!(ws.receipt_for(&req)?.is_none());
    let decision = ws.submit(&req)?;
    ws.backup(&archive)?;
    drop(ws);
    let snapshot = Workspace::restore(&archive, &restored)?;
    let mut ws = Workspace::open(&restored)?;
    assert_ne!(req.base.epoch, ws.head().epoch);
    assert_eq!(ws.receipt_for(&req)?, Some(decision));
    let mut different = req.clone();
    different.actions = vec![put(req.base.root, resource, "changed")];
    assert!(ws.receipt_for(&different).is_err());
    different = req.clone();
    different.base.epoch = ws.head().epoch;
    assert!(ws.receipt_for(&different).is_err());
    different.base.root = Id::new_v4();
    different.request_id = Id::new_v4();
    assert!(ws.receipt_for(&different).is_err());
    assert!(ws.submit(&req).is_err());
    assert_eq!(ws.head(), &snapshot.head);
    Ok(())
}

#[test]
fn restoring_a_citation_preserves_the_foreign_epoch_without_copying_its_bytes() -> Result<()> {
    use mcbtodo_domain::workspace::{Binding, TargetKind};
    let tmp = tempdir()?;
    let root = tmp.path().join("workspace");
    let target = tmp.path().join("restored");
    let archive = tmp.path().join("archive");
    let mut ws = Workspace::create(&root, "Home")?;
    let binding = Binding {
        vault: Id::new_v4(),
        epoch: Id::new_v4(),
        kind: TargetKind::Resource,
        pin: Some("aa".repeat(32)),
    };
    let req = request(
        &ws,
        vec![Action::Cite {
            id: Id::new_v4(),
            item: ws.head().root,
            target: Id::new_v4(),
            binding: binding.clone(),
        }],
    );
    let receipt = ws.submit(&req)?;
    drop(ws);
    let mut ws = Workspace::open(&root)?;
    assert_eq!(ws.submit(&req)?, receipt);
    let expected = ws.snapshot()?.relations;
    drop(ws);
    let info = Workspace::backup_root(&root, &archive)?;
    assert_eq!((info.revisions, info.objects, info.object_bytes), (0, 0, 0));
    assert_eq!(Workspace::verify_backup(&archive)?, info);
    let restored = Workspace::restore(&archive, &target)?;
    let mut ws = Workspace::open(&target)?;
    assert_eq!(ws.head(), &restored.head);
    assert_ne!(ws.head().epoch, info.cursor.epoch);
    assert_eq!(ws.receipt(req.request_id)?, Some(receipt));
    assert!(ws.submit(&req).is_err());
    let snapshot = ws.snapshot()?;
    assert_eq!(snapshot.relations, expected);
    assert_eq!(snapshot.relations[0].binding, Some(binding));
    assert!(snapshot.resources.is_empty());
    Ok(())
}

#[test]
fn two_transfers_preserve_decisions_revisions_and_unaccepted_working_files() -> Result<()> {
    let tmp = tempdir()?;
    let a = tmp.path().join("A");
    let b = tmp.path().join("B");
    let c = tmp.path().join("C");
    let mut ws = Workspace::create(&a, "Workspace")?;
    let root = ws.head().root;
    let (r1, r2, item) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    ws.submit(&request(
        &ws,
        vec![
            put(root, r1, "first"),
            put(root, r2, "first"),
            Action::Add {
                id: item,
                home: root,
                title: "work".into(),
                requires: vec![],
            },
        ],
    ))?;
    let old = ws.resource(r1)?.unwrap();
    ws.submit(&request(
        &ws,
        vec![put(root, r1, "accepted"), put(root, r2, "accepted")],
    ))?;
    let done = ws.submit(&request(&ws, vec![Action::Done { items: vec![item] }]))?;
    let first = ws.backup(&tmp.path().join("before"))?;
    let noop = ws.submit(&request(&ws, vec![Action::Done { items: vec![item] }]))?;
    assert!(noop.commit.is_none());
    fs::write(
        a.join(".mcb/objects/sha256").join("0".repeat(64)),
        "incidental",
    )?;
    fs::write(a.join(".mcb/device-only"), "credentials")?;
    assert!(
        ws.backup(&tmp.path().join("refused"))
            .unwrap_err()
            .to_string()
            .contains("device-only")
    );
    fs::remove_file(a.join(".mcb/device-only"))?;
    fs::create_dir_all(a.join("notes/empty"))?;
    fs::write(a.join("notes/草稿.md"), b"unaccepted\r\n")?;
    #[cfg(windows)]
    let script = Path::new("notes/计划.cmd");
    // APFS rejects raw 0xff in a filename. Keep the executable-mode and
    // byte-preservation checks on a name the source volume can create.
    #[cfg(target_vendor = "apple")]
    let script = Path::new("notes/计划.sh");
    #[cfg(all(unix, not(target_vendor = "apple")))]
    let script = Path::new(OsStr::from_bytes(b"notes/run-\xff.sh"));
    fs::write(a.join(script), b"echo dangerous\0")?;
    #[cfg(unix)]
    fs::set_permissions(a.join(script), fs::Permissions::from_mode(0o755))?;
    let archive = tmp.path().join("export");
    let info = ws.backup(&archive)?;
    assert_eq!(info.cursor, first.cursor);
    assert_ne!(info.seal, first.seal);
    assert_eq!(info.revisions, 4);
    assert_eq!(info.objects, 2);
    assert_eq!(info.object_bytes, 13);
    assert_eq!(fs::read_dir(archive.join("objects/sha256"))?.count(), 2);
    assert_eq!(fs::read_dir(&archive)?.count(), 5);
    assert!(Workspace::open(&archive).is_err());
    assert!(mcbtodo_vault::require_markdown(&archive).is_err());
    let db = archive.join("workspace.sqlite3");
    let bytes = fs::read(&db)?;
    let original = fs::metadata(&db)?;
    assert_eq!(Workspace::verify_backup(&archive)?, info);
    let restored = Workspace::restore(&archive, &b)?;
    assert_eq!(restored.snapshot, info);
    assert_eq!(restored.head.root, root);
    assert_ne!(restored.head.epoch, info.cursor.epoch);
    assert_eq!(fs::metadata(&db)?.modified()?, original.modified()?);
    assert_eq!(fs::read(db)?, bytes);
    assert_eq!(fs::read_dir(&archive)?.count(), 5);
    assert_eq!(ws.head(), &info.cursor);
    drop(ws);
    let ws = Workspace::open(&b)?;
    assert_eq!(ws.head(), &restored.head);
    assert_eq!(ws.receipt(noop.request_id)?.as_ref(), Some(&noop));
    assert!(!b.join(".mcb/device-only").exists());
    let second = tmp.path().join("export-b");
    ws.backup(&second)?;
    drop(ws);
    Workspace::restore(&second, &c)?;
    let ws = Workspace::open(&c)?;
    assert_ne!(ws.head().epoch, restored.head.epoch);
    assert_eq!(ws.receipt(noop.request_id)?, Some(noop));
    assert_eq!(ws.receipt(done.request_id)?, Some(done));
    assert_eq!(ws.read(r1, Some(old.revision))?, b"first");
    assert_eq!(ws.read(r2, None)?, b"accepted");
    assert!(c.join("notes/empty").is_dir());
    assert_eq!(fs::read(c.join("notes/草稿.md"))?, b"unaccepted\r\n");
    assert_eq!(fs::read(c.join(script))?, b"echo dangerous\0");
    #[cfg(unix)]
    assert_eq!(fs::metadata(c.join(script))?.mode() & 0o777, 0o600);
    Ok(())
}

#[test]
fn loss_corruption_or_an_extra_entry_prevents_installation_without_consuming_the_backup()
-> Result<()> {
    let tmp = tempdir()?;
    let a = tmp.path().join("source");
    let archive = tmp.path().join("archive");
    let target = tmp.path().join("new");
    let mut ws = Workspace::create(&a, "source")?;
    let r = Id::new_v4();
    ws.submit(&request(&ws, vec![put(ws.head().root, r, "old")]))?;
    let old = ws.resource(r)?.unwrap();
    ws.submit(&request(&ws, vec![put(ws.head().root, r, "new")]))?;
    fs::write(a.join("draft"), b"open")?;
    let info = ws.backup(&archive)?;
    let refused = || {
        assert!(Workspace::verify_backup(&archive).is_err());
        assert!(Workspace::restore(&archive, &target).is_err());
        assert!(!target.exists());
    };
    for name in [
        BACKUP_MANIFEST,
        "workspace.sqlite3",
        "files.jsonl",
        "files/draft",
        &format!("objects/sha256/{}", old.hash),
    ] {
        let path = archive.join(name);
        let original = fs::read(&path)?;
        let mut modified = original.clone();
        modified[0] ^= 1;
        fs::write(&path, modified)?;
        refused();
        fs::write(&path, original)?;
        fs::rename(&path, tmp.path().join("saved"))?;
        refused();
        #[cfg(unix)]
        {
            symlink(tmp.path().join("saved"), &path)?;
            refused();
            fs::remove_file(&path)?;
        }
        fs::rename(tmp.path().join("saved"), &path)?;
    }
    for name in [
        "workspace.sqlite3-wal",
        "objects/extra",
        "objects/sha256/orphan",
        "files/extra",
    ] {
        let path = archive.join(name);
        fs::write(&path, [])?;
        #[cfg(unix)]
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
        refused();
        fs::remove_file(path)?;
    }
    let file = archive.join(BACKUP_MANIFEST);
    let raw = fs::read(&file)?;
    let mut metadata = info.clone();
    metadata.seal = "0".repeat(64);
    fs::write(&file, serde_json::to_vec(&metadata)?)?;
    refused();
    fs::write(&file, raw)?;
    #[cfg(unix)]
    {
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644))?;
        refused();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600))?;
    }
    fs::hard_link(&file, tmp.path().join("alias"))?;
    refused();
    fs::remove_file(tmp.path().join("alias"))?;
    assert_eq!(Workspace::restore(&archive, &target)?.snapshot, info);
    Ok(())
}

#[test]
fn matching_outer_checksums_do_not_excuse_changed_sqlite_facts() -> Result<()> {
    use sha2::{Digest, Sha256};
    let tmp = tempdir()?;
    let a = tmp.path().join("A");
    let bundle = tmp.path().join("bundle");
    let target = tmp.path().join("B");
    let ws = Workspace::create(&a, "original")?;
    ws.backup(&bundle)?;
    let db = bundle.join("workspace.sqlite3");
    let digest = || -> Result<String> { Ok(hex::encode(Sha256::digest(fs::read(&db)?))) };
    let before = digest()?;
    rusqlite::Connection::open(&db)?.execute("UPDATE scopes SET name = 'forged'", [])?;
    let after = digest()?;
    assert_ne!(before, after);
    let path = bundle.join(BACKUP_MANIFEST);
    let forged = fs::read_to_string(&path)?.replace(&before, &after);
    assert!(forged.contains(&after));
    fs::write(path, forged)?;
    let error = Workspace::verify_backup(&bundle).unwrap_err();
    assert!(!format!("{error:#}").contains("database digest mismatch"));
    assert!(Workspace::restore(&bundle, &target).is_err());
    assert!(!target.exists());
    assert_eq!(digest()?, after);
    Ok(())
}

#[test]
fn source_aliases_nested_roots_and_existing_destinations_are_never_traversed_or_replaced()
-> Result<()> {
    let tmp = tempdir()?;
    let root = tmp.path().join("live");
    let ws = Workspace::create(&root, "source")?;
    let path = tmp.path().join("backup");
    fs::create_dir(root.join("notes"))?;
    fs::write(tmp.path().join("secret"), "outside")?;
    let link = root.join("notes/shortcut");
    #[cfg(unix)]
    {
        symlink(tmp.path().join("secret"), &link)?;
        let err = ws.backup(&path).unwrap_err();
        assert!(format!("{err:#}").contains("notes/shortcut"));
        fs::remove_file(&link)?;
    }
    fs::hard_link(tmp.path().join("secret"), &link)?;
    assert!(ws.backup(&path).is_err());
    fs::remove_file(link)?;
    for name in [".mcb", ".mcb-init", BACKUP_MANIFEST] {
        let dir = root.join("notes").join(name);
        fs::create_dir(&dir)?;
        assert!(ws.backup(&path).is_err());
        fs::remove_dir(dir)?;
    }
    assert!(!path.exists());
    ws.backup(&path)?;
    let empty = tmp.path().join("exists");
    fs::create_dir(&empty)?;
    #[cfg(unix)]
    let alias = tmp.path().join("alias");
    #[cfg(unix)]
    symlink(&root, &alias)?;
    for target in [
        path.clone(),
        empty,
        root.join("inner"),
        root.join(".mcb/db"),
        #[cfg(unix)]
        alias.join("notes/duplicate"),
        #[cfg(windows)]
        root.with_file_name("LIVE").join("notes/duplicate"),
        path.join("files/copy"),
    ] {
        assert!(ws.backup(&target).is_err(), "{}", target.display());
        assert!(
            Workspace::restore(&path, &target).is_err(),
            "{}",
            target.display()
        );
    }
    assert!(Workspace::verify_backup(&path).is_ok());
    assert_eq!(fs::read(tmp.path().join("secret"))?, b"outside");
    Ok(())
}

#[test]
fn offline_backup_holds_one_owner_and_rejects_a_ticket_among_drafts() -> Result<()> {
    let tmp = tempdir()?;
    let a = tmp.path().join("A");
    let bundle = tmp.path().join("bundle");
    let mut ws = Workspace::create(&a, "source")?;
    let cursor = ws.head().clone();
    let ticket = serde_json::json!({
        "id":Id::new_v4(), "scope":cursor.root, "root":cursor.root, "epoch":cursor.epoch,
        "secret":"do-not-carry-this"
    });
    fs::write(a.join("unknown-name"), serde_json::to_vec(&ticket)?)?;
    ws.submit(&request(
        &ws,
        vec![put(cursor.root, Id::new_v4(), "stored")],
    ))?;
    let owner = Workspace::backup_root(&a, &bundle).unwrap_err();
    assert!(format!("{owner:#}").contains("workspace owner"));
    drop(ws);
    let error = Workspace::backup_root(&a, &bundle).unwrap_err();
    let message = format!("{error:#}");
    assert!(
        message.contains("unknown-name") && message.contains("session ticket"),
        "{message}"
    );
    assert!(!message.contains("do-not-carry-this"));
    assert!(!bundle.exists());
    fs::remove_file(a.join("unknown-name"))?;
    let saved = Workspace::backup_root(&a, &bundle)?;
    assert_eq!(saved.objects, 1);
    assert_eq!(Workspace::verify_backup(&bundle)?, saved);
    Ok(())
}
