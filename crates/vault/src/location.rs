//! Device-local choice of workspace. A missing or replaced selection must not
//! turn a write into a new workspace or a Markdown edit at another location.
use crate::{is_workspace, workspace::workspace_id};
use anyhow::{Context, Result, ensure};
use mcbtodo_domain::Id;
use mcbtodo_platform::WorkspacePaths;
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    path: PathBuf,
    root: Id,
}

fn file(paths: &WorkspacePaths) -> PathBuf {
    paths.state_dir().join("workspace.json")
}

pub fn has_selection(paths: &WorkspacePaths) -> Result<bool> {
    Ok(file(paths).try_exists()?)
}

pub fn alternate(paths: &WorkspacePaths) -> PathBuf {
    paths.data_dir().join("desktop-workspace")
}

/// Explicit roots never depend on, or change, the local selection.
pub fn resolve(paths: &WorkspacePaths, requested: Option<&Path>) -> Result<PathBuf> {
    if let Some(root) = requested {
        return Ok(root.to_owned());
    }
    let selection = file(paths);
    match fs::symlink_metadata(&selection) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        other => {
            other?;
            let chosen: Selection = serde_json::from_str(&paths.read_state_file(&selection)?)
                .context("invalid workspace selection, select a workspace explicitly")?;
            ensure!(
                chosen.path.is_absolute(),
                "expected an absolute workspace path"
            );
            let id = workspace_id(&chosen.path)
                .with_context(|| format!("cannot open selected workspace {}. Select an existing workspace or use --vault PATH", chosen.path.display()))?;
            ensure!(
                id == chosen.root,
                "selected workspace identity changed at {}. Select it again explicitly",
                chosen.path.display()
            );
            return Ok(chosen.path);
        }
    }
    let default = paths.vault_root();
    let other = alternate(paths);
    if !is_workspace(&default)? && is_workspace(&other)? {
        return Ok(other);
    }
    Ok(default)
}

/// Remember only a root already verified by a successful open.
pub fn select(paths: &WorkspacePaths, root: &Path, expected: Id) -> Result<()> {
    let path = root.canonicalize()?;
    ensure!(
        workspace_id(&path)? == expected,
        "workspace changed during selection"
    );
    let selection = Selection {
        path,
        root: expected,
    };
    paths.write_state_file(&file(paths), &serde_json::to_vec(&selection)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;

    #[test]
    fn explicit_selection_survives_restart_and_never_redirects_to_another_root() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().into());
        let default = paths.vault_root();
        let other = alternate(&paths);
        assert_eq!(resolve(&paths, None)?, default);
        assert!(!paths.data_dir().exists());
        let id = Workspace::create(&other, "work")?.head().root;
        assert_eq!(resolve(&paths, None)?, other);
        Workspace::create(&default, "main")?;
        assert_eq!(resolve(&paths, None)?, default);
        select(&paths, &other, id)?;
        assert_eq!(resolve(&paths, None)?, other.canonicalize()?);
        fs::rename(&other, home.path().join("moved"))?;
        assert!(resolve(&paths, None).is_err());
        Workspace::create(&other, "replacement")?;
        assert!(resolve(&paths, None).is_err());
        assert_eq!(resolve(&paths, Some(&default))?, default);
        assert!(select(&paths, &other, id).is_err());
        Ok(())
    }
}
