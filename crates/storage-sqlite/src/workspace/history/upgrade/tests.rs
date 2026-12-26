use super::*;
use mcbtodo_platform::workspace::manifest::LOCAL_RELATIONS_SOURCE;
use std::os::unix::fs::PermissionsExt;

// Bind the fixture's typed rows, decisions and confirmation to the exact
// earlier contract. These test histories contain commits only, no restores.
fn previous(control: &Path, owner: &OwnerLock) -> Result<(Cursor, String)> {
    let root = Facts::root(Id::new_v4(), "previous")?;
    Store::create(control, owner, root)?;
    bind_fixture(control, owner, LOCAL_RELATIONS_SOURCE)
}

fn bind_fixture(control: &Path, owner: &OwnerLock, source: &str) -> Result<(Cursor, String)> {
    let db = Connection::open(control.join("workspace.sqlite3"))?;
    let (mut head, _) = inspect(&db)?;
    if source == LOCAL_RELATIONS_SOURCE {
        db.execute_batch("DROP TABLE citations")?;
    }
    let mut seal = String::new();
    head.digest.clear();
    for seq in 0..=i64::try_from(head.seq)? {
        let (result, hash, changes): (Vec<u8>, String, Vec<u8>) = db.query_row(
            "SELECT r.result,r.request_hash,c.payload FROM receipts r JOIN changes c ON c.seq=r.seq WHERE r.seq=?1",
            [seq],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let mut receipt: Receipt = serde_json::from_slice(&result)?;
        bind_commit(source, &head.digest, &hash, &mut receipt, &changes)?;
        let result = serde_json::to_vec(&receipt)?;
        seal = decision_seal(&seal, &hash, &result)?;
        db.execute(
            "UPDATE receipts SET result=?1 WHERE seq=?2",
            params![result, seq],
        )?;
        db.execute(
            "UPDATE commits SET parent_hash=?1,digest=?2 WHERE seq=?3",
            params![head.digest, receipt.cursor.digest, seq],
        )?;
        head.digest = receipt.cursor.digest;
    }
    db.execute(
        "UPDATE vault SET contract=?1,head_hash=?2,seal=?3",
        params![source, head.digest, seal],
    )?;
    db.close().map_err(|(_, e)| e)?;
    fs::remove_file(control.join("confirmed"))?;
    Confirmation::install(control, owner, head.seq + 1, &seal)?;
    Ok((head, seal))
}

#[test]
fn private_citation_upgrade_preserves_collections_without_promoting_existing_grants() -> Result<()>
{
    use crate::workspace::tests::{accept_admin, accept_batch};
    use access::{Grant, Right, Subject};

    for attempt in ["workspace", "backup", "invalid grant"] {
        let dir = tempfile::tempdir()?;
        let control = dir.path().canonicalize()?;
        fs::set_permissions(&control, fs::Permissions::from_mode(0o700))?;
        let owner = OwnerLock::acquire(&control)?;
        let [root, reader, edge, grant] = std::array::from_fn(|_| Id::new_v4());
        Store::create(&control, &owner, Facts::root(root, "private")?)?;
        let mut r = Store::open(&control, owner)?;
        let issuer = r.state.local_user().unwrap().id;
        accept_admin(
            &mut r,
            Change::User(access::User {
                id: reader,
                name: "reader".into(),
            }),
            Id::new_v4(),
        )?;
        let extra = if attempt == "invalid grant" {
            Right::Citations
        } else {
            Right::Notes
        };
        accept_admin(
            &mut r,
            Change::Grant(Grant {
                id: grant,
                issuer,
                subject: Subject::User(reader),
                scope: root,
                rights: [Right::Read, extra].into(),
                parent: None,
                revoked: false,
            }),
            Id::new_v4(),
        )?;
        accept_batch(
            &mut r,
            vec![
                Action::Cite {
                    id: edge,
                    item: root,
                    target: Id::new_v4(),
                    binding: Binding {
                        vault: Id::new_v4(),
                        epoch: Id::new_v4(),
                        kind: TargetKind::Resource,
                        pin: None,
                    },
                },
                Action::Collect {
                    scope: root,
                    item: edge,
                },
            ],
            Id::new_v4(),
            None,
        )?;
        let expected = r.state.snapshot(r.store.head().clone());
        drop(r);
        let owner = OwnerLock::acquire(&control)?;
        let (old, seal) = bind_fixture(&control, &owner, PRIVATE_CITATIONS_SOURCE)?;
        if attempt == "backup" {
            fs::remove_file(control.join("confirmed"))?;
            let db = Connection::open(control.join("workspace.sqlite3"))?;
            db.pragma_update(None, "journal_mode", "DELETE")?;
            db.close().map_err(|(_, e)| e)?;
            Store::upgrade_backup(&control, &owner, PRIVATE_CITATIONS_SOURCE, &old, &seal)?;
        } else {
            let converted = Store::upgrade_copy(&control, &owner, None, PRIVATE_CITATIONS_SOURCE);
            if attempt == "invalid grant" {
                assert!(
                    converted
                        .unwrap_err()
                        .to_string()
                        .contains("unexpected citation grant")
                );
                let db = Connection::open(control.join("workspace.sqlite3"))?;
                assert_eq!(inspect_head(&db, PRIVATE_CITATIONS_SOURCE)?, (old, seal));
                continue;
            }
            assert_eq!(converted?, old);
        }
        let r = Store::open(&control, owner)?;
        assert_eq!(r.state.snapshot(r.store.head().clone()), expected);
        assert!(r.state.collects(root, edge));
        assert_eq!(
            r.state.grant(grant).unwrap().rights,
            [Right::Read, Right::Notes].into()
        );
    }
    Ok(())
}

#[test]
fn previous_workspace_requires_offline_conversion_and_keeps_its_manager() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let control = dir.path().canonicalize()?;
    fs::set_permissions(&control, fs::Permissions::from_mode(0o700))?;
    let owner = OwnerLock::acquire(&control)?;
    let (original, _) = previous(&control, &owner)?;
    let db = Connection::open(control.join("workspace.sqlite3"))?;
    let manager: [u8; 16] = db.query_row("SELECT user FROM local_binding", [], |r| r.get(0))?;
    assert!(inspect(&db).is_err());
    db.close().map_err(|(_, e)| e)?;
    assert_eq!(
        Store::upgrade_copy(&control, &owner, None, LOCAL_RELATIONS_SOURCE)?,
        original
    );
    let converted = Store::open(&control, owner)?;
    let head = converted.store.head();
    assert_eq!(
        (head.root, head.epoch, head.seq),
        (original.root, original.epoch, original.seq)
    );
    assert_ne!(head.digest, original.digest);
    assert_eq!(
        converted.state.local_user().unwrap().id,
        Id::from_bytes(manager)
    );
    assert_eq!(converted.state.grants().count(), 1);
    Ok(())
}

#[test]
fn previous_backup_needs_its_original_cursor_and_decision_seal() -> Result<()> {
    for attempt in ["valid", "wrong cursor", "wrong seal"] {
        let dir = tempfile::tempdir()?;
        let control = dir.path().canonicalize()?;
        fs::set_permissions(&control, fs::Permissions::from_mode(0o700))?;
        let owner = OwnerLock::acquire(&control)?;
        let (mut original, mut seal) = previous(&control, &owner)?;
        fs::remove_file(control.join("confirmed"))?;
        // A backup is a standalone file, never a live database with a WAL.
        let db = Connection::open(control.join("workspace.sqlite3"))?;
        db.pragma_update(None, "journal_mode", "DELETE")?;
        db.close().map_err(|(_, e)| e)?;
        match attempt {
            "wrong cursor" => original.seq += 1,
            "wrong seal" => seal = digest(b"another decision"),
            _ => (),
        }
        let staged =
            Store::upgrade_backup(&control, &owner, LOCAL_RELATIONS_SOURCE, &original, &seal);
        if attempt == "valid" {
            let (head, rebound) = staged?;
            let converted = Store::open(&control, owner)?;
            assert_eq!(head.root, original.root);
            assert_ne!(head.digest, original.digest);
            assert_eq!(converted.store.head(), &head);
            assert_eq!(converted.store.seal(), rebound);
            assert_ne!(seal, rebound);
        } else {
            assert!(
                staged
                    .unwrap_err()
                    .to_string()
                    .contains("backup cursor or decision mismatch")
            );
            assert!(!control.join("confirmed").try_exists()?);
        }
    }
    Ok(())
}

#[test]
fn conversion_rejects_a_missing_or_invalid_original_confirmation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let control = dir.path().canonicalize()?;
    fs::set_permissions(&control, fs::Permissions::from_mode(0o700))?;
    let owner = OwnerLock::acquire(&control)?;
    previous(&control, &owner)?;
    let convert = || Store::upgrade_copy(&control, &owner, None, LOCAL_RELATIONS_SOURCE);
    fs::remove_file(control.join("confirmed"))?;
    assert!(convert().is_err());
    Confirmation::install(&control, &owner, 1, &digest(b"another genesis"))?;
    assert!(convert().is_err());
    let db = Connection::open(control.join("workspace.sqlite3"))?;
    inspect_head(&db, LOCAL_RELATIONS_SOURCE)?;
    assert!(!db.table_exists(None, "citations")?);
    Ok(())
}
