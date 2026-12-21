//! Device settings for the classic terminal and its startup/repair path.
//! Drafts and key bindings belong to the UI. Persist settings against the
//! exact snapshot read by that editor, including invalid files under repair.
use anyhow::Result;
use mcbtodo_platform::{AppConfig, AppConfigSnapshot, ConfigSnapshot, WorkspacePaths};
use std::{io, path::Path};

#[cfg(target_os = "linux")]
use mcbtodo_platform::{
    agent_policy::{AgentBackend, AgentPolicyEdit, AgentPolicySnapshot},
    codex_config::CodexConfig,
};

/// Only startup with the default vault initializes missing directories.
pub fn app_config(paths: &WorkspacePaths, initialize: bool) -> Result<AppConfigSnapshot> {
    if initialize {
        paths.initialize_config_snapshot()
    } else {
        paths.read_app_config_snapshot()
    }
}

pub fn save_app_config(
    paths: &WorkspacePaths,
    observed: &AppConfigSnapshot,
    draft: AppConfig,
) -> Result<bool> {
    paths.save_config(observed, draft)
}

/// The SDK fixes the file location. The terminal supplies its key vocabulary.
pub struct KeymapSnapshot<T>(ConfigSnapshot<T>);

impl<T> KeymapSnapshot<T> {
    pub fn read(
        paths: &WorkspacePaths,
        parse: impl FnOnce(&str, &Path) -> Result<T>,
    ) -> Result<Self>
    where
        T: Default,
    {
        paths
            .read_config_snapshot(paths.keymap_path(), parse)
            .map(Self)
    }

    pub fn value(&self) -> Result<&T, &anyhow::Error> {
        self.0.value()
    }

    pub fn into_value(self) -> Result<T> {
        self.0.into_value()
    }

    pub fn save(
        &self,
        paths: &WorkspacePaths,
        draft: &T,
        encode: impl FnOnce(&T) -> Result<String>,
    ) -> Result<bool>
    where
        T: PartialEq,
    {
        self.0.save(paths, draft, encode)
    }
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
pub fn agents(
    paths: &WorkspacePaths,
) -> (
    Result<AgentPolicySnapshot>,
    crate::agent_discovery::Discovery,
) {
    let original = paths.read_agent_policy_snapshot();
    let discovery = crate::agent_discovery::Discovery::from_policy(
        original.as_ref().and_then(AgentPolicySnapshot::policy),
    );
    (original, discovery)
}

/// An endpoint edit leaves the default provider unchanged.
#[cfg(target_os = "linux")]
pub fn save_agent_policy(
    paths: &WorkspacePaths,
    observed: &AgentPolicySnapshot,
    backend: AgentBackend,
    endpoint: Option<&str>,
) -> Result<bool> {
    let edit = match endpoint {
        Some(path) => AgentPolicyEdit::Endpoint { backend, path },
        None => AgentPolicyEdit::Default(backend),
    };
    paths.save_agent_policy(observed, edit)
}

#[cfg(target_os = "linux")]
pub fn codex(paths: &WorkspacePaths) -> Result<ConfigSnapshot<Option<CodexConfig>>> {
    paths.read_config_snapshot(paths.codex_provider_path(), |text, _| {
        CodexConfig::parse(text).map(Some)
    })
}

#[cfg(target_os = "linux")]
pub fn save_codex(
    paths: &WorkspacePaths,
    observed: &ConfigSnapshot<Option<CodexConfig>>,
    draft: CodexConfig,
) -> Result<bool> {
    observed.save(paths, &Some(draft), |config| {
        config.as_ref().expect("save supplies a draft").encode()
    })
}

/// Absence selects the default view. All other read errors reach the caller.
pub fn last_view(paths: &WorkspacePaths) -> Result<Option<String>> {
    match paths.read_state_file(&paths.last_view_path()) {
        Ok(saved) => Ok(Some(saved)),
        Err(error)
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == io::ErrorKind::NotFound) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Keep the existing last-session-wins policy for this navigation hint.
pub fn save_last_view(paths: &WorkspacePaths, name: &str) -> Result<()> {
    paths.write_state_file(&paths.last_view_path(), name.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_platform::{ConfigConflict, TuiTheme};

    #[test]
    fn stale_settings_edits_cannot_overwrite_a_newer_terminal() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let first = app_config(&paths, true)?;
        let second = app_config(&paths, false)?;
        let mut config = first.preferences().unwrap();
        config.tui_theme = TuiTheme::Monochrome;
        assert!(save_app_config(&paths, &first, config)?);
        config.tui_theme = TuiTheme::HighContrast;
        let conflict = save_app_config(&paths, &second, config).unwrap_err();
        assert!(conflict.is::<ConfigConflict>(), "{conflict:#}");
        assert_eq!(
            app_config(&paths, false)?.preferences().unwrap().tui_theme,
            TuiTheme::Monochrome
        );
        Ok(())
    }
}
