use super::*;
use std::{env, process::Command};

#[test]
fn interrupted_publication_preserves_one_complete_directory_or_none() -> Result<()> {
    const HOME: &str = "MCB_TEST_TRANSFER_DIR";
    const OP: &str = "MCB_TEST_TRANSFER_ACTION";
    if let Some(root) = env::var_os(HOME) {
        let root = Path::new(&root);
        if env::var(OP).as_deref() == Ok("backup") {
            Workspace::backup_root(&root.join("source"), &root.join("backup"))?;
        } else {
            Workspace::restore(&root.join("backup"), &root.join("restore"))?;
        }
        anyhow::bail!("interruption not reached");
    }
    for action in ["backup", "restore"] {
        for phase in ["portable", "published"] {
            let tmp = tempfile::tempdir()?;
            let source = tmp.path().join("source");
            let backup = tmp.path().join("backup");
            let target = tmp.path().join(action);
            let original = Workspace::create(&source, "before")?.head().clone();
            fs::write(source.join("note"), "draft")?;
            if action == "restore" {
                Workspace::backup_root(&source, &backup)?;
            }
            let child = Command::new(env::current_exe()?)
                .args(["--exact", "workspace::portable::tests::interrupted_publication_preserves_one_complete_directory_or_none"])
                .env(HOME, tmp.path())
                .env(OP, action)
                .env("MCB_TEST_INTERRUPT_RESOURCE", phase)
                .output()?;
            assert_eq!(child.status.code(), Some(74), "{child:?}");
            assert_eq!(target.exists(), phase == "published");
            assert_eq!(Workspace::open(&source)?.head(), &original);
            let retry = if action == "backup" {
                Workspace::backup_root(&source, &target).map(drop)
            } else {
                Workspace::restore(&backup, &target).map(drop)
            };
            if phase == "portable" {
                retry?;
            } else {
                assert!(retry.is_err());
            }
            assert_eq!(Workspace::verify_backup(&backup)?.cursor, original);
            if action == "restore" {
                let ws = Workspace::open(&target)?;
                assert_eq!(ws.head().root, original.root);
                assert_ne!(ws.head().epoch, original.epoch);
                assert_eq!(fs::read(target.join("note"))?, b"draft");
            }
        }
    }
    Ok(())
}

#[test]
fn destination_appearing_during_copy_is_untouched() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let source = temp.path().join("source");
    fs::create_dir(&source)?;
    let target = temp.path().join("target");
    let attempt = stage(&source, Some(&target), |stage| {
        fs::write(stage.join("result"), "never published")?;
        fs::create_dir(&target)?;
        Ok(())
    });
    assert!(attempt.is_err());
    assert_eq!(fs::read_dir(&target)?.count(), 0);
    Ok(())
}
