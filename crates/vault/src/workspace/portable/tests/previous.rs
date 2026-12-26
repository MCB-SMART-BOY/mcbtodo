//! Use an actual 0.10.1 genesis on both Windows and Unix. Only the SQLite
//! page layout and OS permissions are supplied by the current platform.
use super::*;
use mcbtodo_platform::workspace::{SetupFailure, manifest::LOCAL_RELATIONS_SOURCE};

pub(super) fn prepare(source: &Path, backup: &Path) -> Result<Cursor> {
    let ws = Workspace::create(source, "fixture")?;
    fs::write(source.join("note"), "draft")?;
    let mut info = ws.backup(backup)?;
    drop(ws);

    let control = source.join(WORKSPACE_DIR);
    for path in [control.join(DATABASE), backup.join(DATABASE)] {
        let db = rusqlite::Connection::open(path)?;
        db.execute_batch(include_str!("previous.sql"))?;
        let (result, seal): (Vec<u8>, String) =
            db.query_row("SELECT result,seal FROM receipts,vault", [], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })?;
        info.cursor = serde_json::from_slice::<Receipt>(&result)?.cursor;
        info.seal = seal;
        db.close().map_err(|(_, error)| error)?;
    }
    info.contract = LOCAL_RELATIONS_SOURCE.into();
    info.database = Fingerprint::read(Directory::private(backup)?.file(DATABASE)?, io::sink())?;
    fs::write(backup.join(BACKUP_MANIFEST), serde_json::to_vec(&info)?)?;
    fs::write(
        control.join("manifest.toml"),
        manifest_for(info.cursor.root, LOCAL_RELATIONS_SOURCE),
    )?;
    // Copy the occupied confirmation slot from the same old release.
    let path = control.join("confirmed");
    let mut slots = fs::read(&path)?;
    hex::decode_to_slice(
        concat!(
            "0100000000000000",
            "ee828f509298705a492287011c518b221bb1780d6d0c0d0037b5ff5c99b015e8",
            "84e979febfd1f6dd8666f87245f9194b27c49753bc2d645c831e44e99aeb9704"
        ),
        &mut slots[4096..4168],
    )?;
    fs::write(path, slots)?;
    Ok(info.cursor)
}

pub(super) fn contents(path: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut entries = BTreeMap::new();
    for item in fs::read_dir(path)? {
        let path = item?.path();
        if path.is_dir() {
            entries.extend(contents(&path)?);
        } else {
            entries.insert(path.clone(), fs::read(path)?);
        }
    }
    Ok(entries)
}

#[test]
fn refused_conversion_leaves_both_inputs_intact_and_no_partial_destination() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    let backup = temp.path().join("backup");
    let target = temp.path().join("target");
    let before = prepare(&source, &backup)?;
    let files = contents(temp.path())?;
    assert!(requires_upgrade(&source)?);
    assert!(Workspace::open(&source).is_err());
    let control = source.join(WORKSPACE_DIR);
    let lock = OwnerLock::acquire_existing(&control)?;
    let error = Workspace::upgrade(&source, &target).unwrap_err();
    assert_eq!(error.downcast_ref(), Some(&SetupFailure::OwnerBusy));
    drop(lock);
    let wrong = Id::new_v4();
    assert!(Workspace::upgrade_as(&source, &target, Some(wrong)).is_err());
    assert!(Workspace::restore_as(&backup, &target, wrong).is_err());
    assert_eq!(contents(temp.path())?, files);
    assert_eq!(fs::read_dir(temp.path())?.count(), 2);
    let path = control.join("confirmed");
    fs::write(&path, b"damaged")?;
    assert!(Workspace::upgrade(&source, &target).is_err());
    assert!(!target.exists());
    assert_eq!(fs::read(&path)?, b"damaged");
    fs::write(&path, &files[&path])?;
    let path = control.join("manifest.toml");
    fs::write(&path, manifest_for(before.root, &"a".repeat(64)))?;
    assert!(requires_upgrade(&source).is_err());
    assert!(Workspace::upgrade(&source, &target).is_err());
    fs::write(&path, &files[&path])?;
    assert_eq!(contents(temp.path())?, files);
    assert_eq!(fs::read_dir(temp.path())?.count(), 2);
    let after = Workspace::upgrade(&source, &target)?;
    assert_eq!(after.source, before);
    assert_ne!(after.head.epoch, before.epoch);
    assert_eq!(Workspace::open(&target)?.head(), &after.head);
    assert_eq!(Workspace::verify_backup(&backup)?.cursor, before);
    Ok(())
}

#[cfg(windows)]
#[test]
fn missing_windows_lock_never_creates_a_source_file() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("source");
    let target = temp.path().join("target");
    prepare(&path, &temp.path().join("backup"))?;
    fs::remove_file(path.join(".mcb/owner.lock"))?;
    let before = contents(temp.path())?;
    assert!(Workspace::upgrade(&path, &target).is_err());
    assert!(Workspace::open(&path).is_err());
    assert_eq!(contents(temp.path())?, before);
    assert!(!target.exists());
    Ok(())
}

#[cfg(unix)]
#[test]
fn dangling_optional_sidecars_cannot_disappear_during_upgrade() -> Result<()> {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    let target = temp.path().join("new");
    prepare(&source, &temp.path().join("backup"))?;
    for name in ["workspace.sqlite3-wal", "workspace.sqlite3-shm"] {
        let path = source.join(WORKSPACE_DIR).join(name);
        symlink("absent", &path)?;
        assert!(Workspace::upgrade(&source, &target).is_err());
        assert!(!target.exists());
        assert_eq!(fs::read_link(&path)?, Path::new("absent"));
        fs::remove_file(&path)?;
    }
    Workspace::upgrade(&source, &target)?;
    Ok(())
}
