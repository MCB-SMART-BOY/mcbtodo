//! Device-local choice of workspace. A missing or replaced selection must not
//! turn a write into a new workspace or a Markdown edit at another location.
use super::{is_workspace, manifest::workspace_id};
use crate::WorkspacePaths;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use uuid::Uuid as Id;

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
    // Migration and explicit CLI selection share one snapshot and device
    // lock. Do not overwrite a choice made while checking the target root.
    let state = file(paths);
    let previous = crate::private_file::metadata_if_present(&state)?
        .map(|_| paths.read_state_file(&state))
        .transpose()?;
    let path = root.canonicalize()?;
    ensure!(
        workspace_id(&path)? == expected,
        "workspace changed during selection"
    );
    let selection = Selection {
        path,
        root: expected,
    };
    paths.compare_write_state(
        &state,
        previous.as_deref(),
        &serde_json::to_vec(&selection)?,
    )
}
