//! Android's GPUI host. The caller supplies its own app-private files directory.
//! No HOME mutation, background service, network listener or external executable.
use anyhow::{Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use serde_json::{Value, json};
use std::{fs, path::Path};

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

// The SDK journal is device state, outside the portable workspace. Empty
// ledgers mean resolved. Never turn an unreadable ledger into an empty one.
fn export_ready(files: &Path) -> Result<()> {
    ensure!(files.is_absolute() && files.is_dir() && !files.is_symlink());
    let paths = WorkspacePaths::from_home(files.to_owned());
    let state = paths.state_dir();
    ensure!(!paths.data_dir().is_symlink() && !state.is_symlink());
    if state.try_exists()? {
        for entry in fs::read_dir(state)? {
            let entry = entry?;
            if entry
                .file_name()
                .as_encoded_bytes()
                .starts_with(b"desktop-daily-")
            {
                ensure!(paths.read_state_file(&entry.path())?.is_empty());
            }
        }
    }
    Ok(())
}

/// The native preview and GPUI must use the same validator and publication
/// point. The running Desktop owns its snapshot and checks the SDK ledger.
pub fn handoff(files: &Path, request: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(request) else {
        return json!({"ok":false, "error":"无法读取迁移请求。"}).to_string();
    };
    if value == json!({"op":"backup"}) {
        return backup::export(files).unwrap_or_else(|_| {
            json!({"ok":false,"error":"未能备份本机工作区。请先核对待处理操作，确认工作区已打开且存储空间充足，再重试。"})
        }).to_string();
    }
    if value["op"] == "export_lab" && export_ready(files).is_err() {
        return json!({"ok":false, "error":"Lab 有待核对的操作或状态目录无法读取。已停止迁出，请保留应用及数据。"}).to_string();
    }
    mcbtodo_mobile::handoff::dispatch(files, request)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        export_ready(home.path())?;
        paths.write_state_file(&journal, b"pending\n")?;
        let result: Value = serde_json::from_str(&handoff(home.path(), r#"{"op":"export_lab"}"#))?;
        assert_eq!(result["ok"], false);
        assert!(!home.path().join("workspace.out.tar").exists());
        assert_eq!(fs::read(&journal)?, b"pending\n");
        fs::remove_file(&journal)?;
        fs::create_dir(&journal)?;
        assert!(export_ready(home.path()).is_err());
        Ok(())
    }
}
