//! Capture a private, consistent workspace backup before starting the much
//! longer archive verification and SAF transfer. No destination comes from UI.
use anyhow::{Result, ensure};
use mcbtodo_platform::{WorkspacePaths, private_file::open_private_file, workspace::location};
use serde_json::Value;
use std::path::Path;

pub(super) fn export(files: &Path) -> Result<Value> {
    ensure!(std::env::var_os("MCB_SESSION").is_none());
    ensure!(files.is_absolute() && files.symlink_metadata()?.is_dir());
    let paths = WorkspacePaths::from_home(files.canonicalize()?);
    paths.prepare_state()?;
    let state = paths.state_dir();
    let export = open_private_file(&state.join("android-backup.lock"))?;
    export.try_lock()?;
    let work = tempfile::tempdir_in(paths.data_dir())?;
    let backup = work.path().join("backup");
    {
        let setup = open_private_file(&state.join("android-open.lock"))?;
        setup.try_lock()?;
        // Desk records every pending ID with compare_write_state *before*
        // submission. Keep its lock from the ledger scan through capture.
        let settings = open_private_file(&state.join(".settings.lock"))?;
        settings.try_lock()?;
        super::export_ready(paths.home_dir())?;
        let root = paths.vault_root();
        ensure!(root.symlink_metadata()?.is_dir() && location::resolve(&paths, None)? == root);
        #[cfg(target_os = "android")]
        {
            // A missing or stopped owner is never an invitation to reopen
            // the database, even if its OS lock has already been released.
            let _attached =
                mcbtodo_protocol::workspace::Attached::existing(&paths.socket_path(), &root)?;
            live::snapshot(&root, &backup)?;
        }
        // The host-side Activity tests have no Android SDK worker. Only an
        // offline, unlocked current root is eligible for this rehearsal.
        #[cfg(not(target_os = "android"))]
        mcbtodo_application::workspace::Workspace::backup_root(&root, &backup)?;
    }
    mcbtodo_mobile::handoff::export_gpui(paths.home_dir(), &backup)
}

#[cfg(any(target_os = "android", test))]
pub(super) mod live {
    use anyhow::{Context, Result, ensure};
    use mcbtodo_application::workspace::Resident;
    use mcbtodo_domain::workspace::service::{Command, Reply};
    use std::{
        collections::BTreeMap,
        path::{Path, PathBuf},
        sync::{Arc, Mutex, Weak},
    };

    type Owner = Mutex<Resident>;
    // Only the protocol worker owns this handle between commands. Never
    // prolong a retired worker's lifetime or bind another root to its state.
    static OWNERS: Mutex<BTreeMap<PathBuf, Weak<Owner>>> = Mutex::new(BTreeMap::new());

    pub(crate) fn register(root: &Path, resident: Resident) -> Result<Arc<Owner>> {
        let owner = Arc::new(Mutex::new(resident));
        let mut owners = OWNERS.lock().ok().context("owner registry")?;
        owners.retain(|_, value| value.strong_count() != 0);
        ensure!(!owners.contains_key(root), "owner still running");
        owners.insert(root.to_owned(), Arc::downgrade(&owner));
        Ok(owner)
    }

    pub(super) fn snapshot(root: &Path, dest: &Path) -> Result<()> {
        let owner = OWNERS
            .lock()
            .ok()
            .context("owner registry")?
            .get(root)
            .and_then(Weak::upgrade)
            .context("no active owner")?;
        let mut resident = owner.try_lock().ok().context("owner busy or unavailable")?;
        ensure!(!resident.uncertain(), "workspace needs recovery");
        // Re-evaluate the local binding and grant after the system picker
        // returns. The menu may have been opened before a revocation.
        ensure!(
            matches!(
                resident.handle(Command::Whoami)?,
                Reply::Identity(id) if id.user.owner && id.session.is_none() && id.scope == id.cursor.root
            ),
            "local manager required"
        );
        resident.backup(dest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_application::workspace::{Resident, Workspace};
    use mcbtodo_domain::{
        Id,
        workspace::{Action, Request},
    };
    use std::fs;

    #[test]
    fn snapshot_borrows_only_the_live_idle_owner_of_this_root() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path().join("current");
        let backup = home.path().join("backup");
        let restored = home.path().join("restored");
        let mut db = Workspace::create(&root, "Local")?;
        let request = Request {
            request_id: Id::new_v4(),
            base: db.head().clone(),
            actions: vec![Action::Add {
                id: Id::new_v4(),
                home: db.head().root,
                title: "accepted".into(),
                requires: vec![],
            }],
        };
        let receipt = db.submit(&request)?;
        let head = db.head().clone();
        let owner = live::register(&root, Resident::new(db, 64)?)?;
        assert!(Workspace::backup_root(&root, &backup).is_err());
        assert!(live::snapshot(&restored, &backup).is_err());
        {
            let _writing = owner.lock().unwrap();
            assert!(live::snapshot(&root, &backup).is_err());
        }
        assert!(!backup.exists());
        fs::write(root.join("draft"), "original")?;
        live::snapshot(&root, &backup)?;
        fs::write(root.join("draft"), "later")?;
        let copy = Workspace::restore(&backup, &restored)?;
        assert_eq!(copy.snapshot.cursor, head);
        assert_ne!(copy.head.epoch, head.epoch);
        assert_eq!(fs::read(restored.join("draft"))?, b"original");
        let recovered = Workspace::open(&restored)?;
        assert_eq!(recovered.receipt_for(&request)?, Some(receipt));
        assert_eq!(recovered.current()?.items().count(), 1);
        drop(owner);
        assert!(live::snapshot(&root, &home.path().join("absent")).is_err());
        assert_eq!(Workspace::open(&root)?.head(), &head);
        Ok(())
    }

    #[test]
    fn backup_refuses_pending_unreadable_or_concurrently_changing_state() -> Result<()> {
        let home = tempfile::tempdir()?;
        let files = home.path();
        let paths = WorkspacePaths::from_home(files.to_owned());
        paths.prepare_state()?;
        let root = paths.vault_root();
        let root_id = Workspace::create(&root, "Local")?.head().root;
        location::select(&paths, &root, root_id)?;
        let journal = paths.state_dir().join("desktop-daily-other-window");
        let out = files.join("workspace.out.tar");
        let backup = || -> Result<Value> {
            Ok(serde_json::from_str(&crate::handoff(
                files,
                r#"{"op":"backup"}"#,
            ))?)
        };
        paths.write_state_file(&journal, b"pending\n")?;
        assert_eq!(backup()?["ok"], false);
        assert_eq!(fs::read(&journal)?, b"pending\n");
        fs::remove_file(&journal)?;
        std::os::unix::fs::symlink("missing", &journal)?;
        assert_eq!(backup()?["ok"], false);
        fs::remove_file(&journal)?;
        paths.write_state_file(&journal, b"")?;
        for name in ["android-backup.lock", "android-open.lock", ".settings.lock"] {
            let lock = open_private_file(&paths.state_dir().join(name))?;
            lock.lock()?;
            assert_eq!(backup()?["ok"], false);
            if name == ".settings.lock" {
                assert_eq!(location::resolve(&paths, None)?, root);
                assert!(
                    paths
                        .compare_write_state(&journal, Some(""), b"pending\n")
                        .is_err()
                );
                assert!(paths.read_state_file(&journal)?.is_empty());
            }
        }
        let other = files.join("other");
        let other_id = Workspace::create(&other, "Other")?.head().root;
        location::select(&paths, &other, other_id)?;
        assert_eq!(backup()?["ok"], false);
        location::select(&paths, &root, root_id)?;
        assert!(!out.exists());
        // Android never opens an unowned vault. The host Activity tests may
        // exercise only the offline branch, including its exclusive lock.
        #[cfg(target_os = "android")]
        assert_eq!(backup()?["ok"], false);
        #[cfg(not(target_os = "android"))]
        {
            let db = Workspace::open(&root)?;
            assert_eq!(backup()?["ok"], false);
            drop(db);
            let result = backup()?;
            assert_eq!(result["ok"], true);
            assert_eq!(result["count"], 0);
            assert_eq!(result["sha256"].as_str().unwrap().len(), 64);
            assert!(out.is_file());
        }
        Ok(())
    }
}
