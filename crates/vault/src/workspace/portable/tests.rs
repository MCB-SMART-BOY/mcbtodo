use super::*;
use std::{env, process::Command};

mod previous;

#[test]
fn interrupted_publication_preserves_one_complete_directory_or_none() -> Result<()> {
    const HOME: &str = "MCB_TEST_TRANSFER_DIR";
    const OP: &str = "MCB_TEST_TRANSFER_ACTION";
    if let Some(root) = env::var_os(HOME) {
        let root = Path::new(&root);
        transfer(&env::var(OP)?, root)?;
        anyhow::bail!("interruption not reached");
    }
    for action in ["backup", "restore", "upgrade", "restore-previous"] {
        for phase in ["portable", "published"] {
            let tmp = tempfile::tempdir()?;
            let source = tmp.path().join("source");
            let backup = tmp.path().join("backup");
            let target = tmp.path().join(action);
            let previous = matches!(action, "upgrade" | "restore-previous");
            let original = if !previous {
                let ws = Workspace::create(&source, "before")?;
                fs::write(source.join("note"), "draft")?;
                if action == "restore" {
                    ws.backup(&backup)?;
                }
                ws.head().clone()
            } else {
                previous::prepare(&source, &backup)?
            };
            let before = previous::contents(&source)?;
            let child = Command::new(env::current_exe()?)
                .args(["--exact", "workspace::portable::tests::interrupted_publication_preserves_one_complete_directory_or_none"])
                .env(HOME, tmp.path())
                .env(OP, action)
                .env("MCB_TEST_INTERRUPT_RESOURCE", phase)
                .output()?;
            assert_eq!(child.status.code(), Some(74), "{child:?}");
            assert_eq!(target.exists(), phase == "published");
            if previous {
                assert_eq!(previous::contents(&source)?, before);
            }
            let retry = transfer(action, tmp.path());
            if phase == "portable" {
                retry?;
            } else {
                assert!(retry.is_err());
            }
            assert_eq!(Workspace::verify_backup(&backup)?.cursor, original);
            if previous {
                assert_eq!(previous::contents(&source)?, before);
            } else {
                assert_eq!(Workspace::open(&source)?.head(), &original);
            }
            if action != "backup" {
                let ws = Workspace::open(&target)?;
                assert_eq!(ws.head().root, original.root);
                assert_ne!(ws.head().epoch, original.epoch);
                assert_eq!(fs::read(target.join("note"))?, b"draft");
            }
        }
    }
    Ok(())
}

fn transfer(action: &str, root: &Path) -> Result<()> {
    let source = root.join("source");
    let backup = root.join("backup");
    match action {
        "backup" => Workspace::backup_root(&source, &backup).map(drop),
        "restore" | "restore-previous" => Workspace::restore(&backup, &root.join(action)).map(drop),
        "upgrade" => Workspace::upgrade(&source, &root.join("upgrade")).map(drop),
        _ => anyhow::bail!("unexpected action"),
    }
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
