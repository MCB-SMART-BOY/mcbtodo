//! Re-export the same device selection rules used by the SDK.
pub use mcbtodo_platform::workspace::location::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::Workspace;
    use anyhow::Result;
    use mcbtodo_platform::WorkspacePaths;
    use std::fs;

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
