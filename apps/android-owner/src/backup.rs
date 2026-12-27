//! The host can capture only the selected vault. The caller holds both the
//! setup and device-ledger locks from the journal scan through this call.
use anyhow::{Context, Result};
use mcbtodo_mobile::handoff::Failure;
use mcbtodo_platform::WorkspacePaths;
use std::path::Path;

pub(super) fn snapshot(paths: &WorkspacePaths, backup: &Path) -> Result<()> {
    let root = paths.vault_root();
    #[cfg(target_os = "android")]
    {
        // A stopped worker is never an invitation to reopen its database.
        let _attached =
            mcbtodo_protocol::workspace::Attached::existing(&paths.socket_path(), &root)
                .context(Failure::OwnerUnavailable)?;
        live::snapshot(&root, backup)
    }
    #[cfg(not(target_os = "android"))]
    {
        // Only the host-side Activity tests use an offline, unlocked root.
        mcbtodo_application::workspace::Workspace::backup_root(&root, backup)
            .context(Failure::Snapshot)?;
        Ok(())
    }
}

#[cfg(any(target_os = "android", test))]
pub(super) mod live {
    use super::Failure;
    use anyhow::{Context, Result, ensure};
    use mcbtodo_application::workspace::Resident;
    use mcbtodo_domain::workspace::service::{Command, FailureCode, Reply};
    use std::{
        collections::BTreeMap,
        path::{Path, PathBuf},
        sync::{Arc, Mutex, TryLockError, Weak},
    };

    type Owner = Mutex<Resident>;
    // Only the protocol worker owns this handle between commands. Never
    // prolong a retired worker's lifetime or bind another root to its state.
    static OWNERS: Mutex<BTreeMap<PathBuf, Weak<Owner>>> = Mutex::new(BTreeMap::new());

    pub(crate) fn register(root: &Path, resident: Resident) -> Result<Arc<Owner>> {
        let owner = Arc::new(Mutex::new(resident));
        let mut owners = OWNERS.lock().map_err(|_| Failure::Poisoned)?;
        owners.retain(|_, value| value.strong_count() != 0);
        ensure!(!owners.contains_key(root), Failure::OwnerBusy);
        owners.insert(root.to_owned(), Arc::downgrade(&owner));
        Ok(owner)
    }

    pub(super) fn snapshot(root: &Path, dest: &Path) -> Result<()> {
        let owner = OWNERS
            .lock()
            .map_err(|_| Failure::Poisoned)?
            .get(root)
            .and_then(Weak::upgrade)
            .context(Failure::OwnerUnavailable)?;
        let mut resident = owner.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => Failure::OwnerBusy,
            TryLockError::Poisoned(_) => Failure::Poisoned,
        })?;
        ensure!(!resident.uncertain(), Failure::RecoveryRequired);
        // Re-evaluate the local binding and grant after the system picker
        // returns. The menu may have been opened before a revocation.
        let identity = resident.handle(Command::Whoami).map_err(|e| {
            let issue = match e.downcast_ref::<FailureCode>() {
                Some(FailureCode::Authentication | FailureCode::PermissionDenied) => {
                    Failure::IdentityDenied
                }
                _ => Failure::IdentityUnavailable,
            };
            e.context(issue)
        })?;
        let Reply::Identity(id) = identity else {
            return Err(Failure::IdentityUnavailable.into());
        };
        ensure!(
            id.user.owner && id.session.is_none() && id.scope == id.cursor.root,
            Failure::IdentityDenied
        );
        resident.backup(dest).context(Failure::Snapshot)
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
    use mcbtodo_platform::{private_file::open_private_file, workspace::location};
    use serde_json::{Value, json};
    use std::fs;

    #[test]
    fn live_handoff_distinguishes_contention_revocation_poison_and_retirement() -> Result<()> {
        use mcbtodo_domain::workspace::{
            access::{Admin, Right, Subject},
            service::{Command, FailureCode, Reply},
        };
        use mcbtodo_mobile::handoff::with_owner;

        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.prepare_state()?;
        let root = paths.vault_root();
        let db = Workspace::create(&root, "Local")?;
        let state = db.current()?;
        let grant = state
            .management_grant(state.local_user().unwrap().id)
            .unwrap()
            .id;
        let owner = live::register(&root, Resident::new(db, 64)?)?;
        let attempt = || {
            let reply = with_owner(home.path(), r#"{"op":"backup"}"#, |paths, dest| {
                live::snapshot(&paths.vault_root(), dest)
            });
            assert!(!home.path().join("workspace.out.tar").exists());
            serde_json::from_str::<Value>(&reply)
        };
        {
            let mut resident = owner.lock().unwrap();
            assert_eq!(
                attempt()?,
                json!({"ok":false,"code":"busy","stage":"owner"})
            );
            // Transfer management and retire the original local binding after
            // the picker opened. The prior authority cannot be reused.
            let Reply::User(other) = resident.handle(Command::Admin(Admin::AddUser {
                name: "private fixture".into(),
            }))?
            else {
                panic!("expected a new user")
            };
            resident.handle(Command::Admin(Admin::Grant {
                subject: Subject::User(other.id),
                rights: [Right::Manage].into(),
                via: None,
            }))?;
            let id = Id::new_v4();
            resident.handle(Command::Admin(Admin::OpenManagement {
                id,
                user: other.id,
                verifier: id.simple().to_string().repeat(2),
            }))?;
            resident.handle(Command::Admin(Admin::Revoke { id: grant }))?;
        }
        let cause = live::snapshot(&root, &home.path().join("unused")).unwrap_err();
        assert_eq!(
            cause.downcast_ref::<FailureCode>(),
            Some(&FailureCode::Authentication)
        );
        assert_eq!(
            attempt()?,
            json!({"ok":false,"code":"identity_denied","stage":"identity"})
        );
        let poisoned = owner.clone();
        assert!(
            std::thread::spawn(move || {
                let _guard = poisoned.lock().unwrap();
                panic!("interrupt owner");
            })
            .join()
            .is_err()
        );
        assert_eq!(
            attempt()?,
            json!({"ok":false,"code":"poisoned","stage":"owner"})
        );
        drop(owner);
        assert_eq!(
            attempt()?,
            json!({"ok":false,"code":"owner_unavailable","stage":"owner"})
        );
        Ok(())
    }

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
        assert_eq!(
            backup()?,
            json!({"ok":false, "code":"pending", "stage":"ledger"})
        );
        assert_eq!(fs::read(&journal)?, b"pending\n");
        fs::remove_file(&journal)?;
        std::os::unix::fs::symlink("missing", &journal)?;
        assert_eq!(
            backup()?,
            json!({"ok":false, "code":"state_unreadable", "stage":"ledger"})
        );
        fs::remove_file(&journal)?;
        paths.write_state_file(&journal, b"")?;
        for name in ["android-backup.lock", "android-open.lock", ".settings.lock"] {
            let lock = open_private_file(&paths.state_dir().join(name))?;
            lock.lock()?;
            assert_eq!(
                backup()?,
                json!({"ok":false, "code":"busy", "stage":"setup"})
            );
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
        assert_eq!(
            backup()?,
            json!({"ok":false, "code":"workspace_changed", "stage":"setup"})
        );
        location::select(&paths, &root, root_id)?;
        assert!(!out.exists());
        // Android never opens an unowned vault. The host Activity tests may
        // exercise only the offline branch, including its exclusive lock.
        #[cfg(target_os = "android")]
        assert_eq!(
            backup()?,
            json!({"ok":false,"code":"owner_unavailable","stage":"owner"})
        );
        #[cfg(not(target_os = "android"))]
        {
            let db = Workspace::open(&root)?;
            assert_eq!(
                backup()?,
                json!({"ok":false,"code":"snapshot_failed","stage":"snapshot"})
            );
            drop(db);
            fs::create_dir(&out)?;
            assert_eq!(
                backup()?,
                json!({"ok":false,"code":"publish_failed","stage":"publish"})
            );
            assert!(out.is_dir());
            fs::remove_dir(&out)?;
            let result = backup()?;
            assert_eq!(result["ok"], true);
            assert_eq!(result["count"], 0);
            assert_eq!(result["sha256"].as_str().unwrap().len(), 64);
            assert!(out.is_file());
        }
        Ok(())
    }
}
