//! Android's GPUI host. The caller supplies its own app-private files directory.
//! No HOME mutation, background service, network listener or external executable.
#[cfg(any(target_os = "android", test))]
use anyhow::{Result, ensure};
#[cfg(any(target_os = "android", test))]
use std::fs;
use std::path::Path;

mod backup;
#[cfg(target_os = "android")]
mod desk;
#[cfg(target_os = "android")]
pub use desk::{open, open_or_create};

/// The old APK used workspace, workspace.selected, workspace.copy-*, and
/// workspace.preview. Even a dangling entry is evidence of an earlier install.
#[cfg(any(target_os = "android", test))]
fn check_fresh(files: &Path) -> Result<()> {
    // After a cross-package import the tar is disposable. Until approval
    // the review directory may be the only remaining sign of the import.
    let review = files.join(".mcbtodo/android-handoff");
    ensure!(
        matches!(review.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
        "仍有待核对的迁移记录"
    );
    for entry in fs::read_dir(files)? {
        let name = entry?.file_name();
        ensure!(
            name != "workspace" && !name.as_encoded_bytes().starts_with(b"workspace."),
            "仍有旧版工作区或导入记录，请先核对"
        );
    }
    Ok(())
}

/// Run all requests through the same validator. The Activity provides no
/// snapshot path, caller identity or arbitrary workspace command.
pub fn handoff(files: &Path, request: &str) -> String {
    mcbtodo_mobile::handoff::with_owner(files, request, backup::snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_platform::WorkspacePaths;
    use serde_json::{Value, json};

    #[test]
    fn old_roots_or_import_progress_never_authorize_an_empty_store() -> Result<()> {
        let home = tempfile::tempdir()?;
        check_fresh(home.path())?;
        let review = home.path().join(".mcbtodo/android-handoff");
        fs::create_dir_all(&review)?;
        assert!(check_fresh(home.path()).is_err());
        fs::remove_dir(&review)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("missing", &review)?;
            assert!(check_fresh(home.path()).is_err());
            fs::remove_file(&review)?;
        }
        for name in [
            "workspace",
            "workspace.selected",
            "workspace.copy-missing",
            "workspace.preview",
            "workspace.in.tar",
        ] {
            let path = home.path().join(name);
            fs::write(&path, b"retained")?;
            assert!(check_fresh(home.path()).is_err());
            assert_eq!(fs::read(&path)?, b"retained");
            fs::remove_file(path)?;
        }
        Ok(())
    }

    #[test]
    fn lab_export_rejects_unresolved_and_unreadable_ledgers() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.prepare_state()?;
        let journal = paths.state_dir().join("desktop-daily-fixture");
        paths.write_state_file(&journal, b"")?;
        let export =
            || serde_json::from_str::<Value>(&handoff(home.path(), r#"{"op":"export_lab"}"#));
        let lock = mcbtodo_platform::private_file::open_private_file(
            &paths.state_dir().join(".settings.lock"),
        )?;
        lock.lock()?;
        assert_eq!(
            export()?,
            json!({"ok":false, "code":"busy", "stage":"setup"})
        );
        drop(lock);
        paths.write_state_file(&journal, b"pending\n")?;
        let result = export()?;
        assert_eq!(
            result,
            json!({"ok":false, "code":"pending", "stage":"ledger"})
        );
        assert!(!home.path().join("workspace.out.tar").exists());
        assert_eq!(fs::read(&journal)?, b"pending\n");
        fs::remove_file(&journal)?;
        fs::create_dir(&journal)?;
        assert_eq!(
            export()?,
            json!({"ok":false, "code":"state_unreadable", "stage":"ledger"})
        );
        Ok(())
    }
}
