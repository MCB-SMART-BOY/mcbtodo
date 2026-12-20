//! Device-local preferences. The desktop owns display formats and
//! inheritance. The terminal adapter also handles explicit configuration
//! edits, separately from the presentation-only keys below.
use anyhow::Result;
use mcbtodo_domain::Id;
use mcbtodo_platform::WorkspacePaths;
use std::{io, path::PathBuf};
pub mod terminal;

/// User defaults follow the user across restores of the same root. Narrower
/// layers are specific to an epoch, and never keyed by a display name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preference {
    /// Application-owned device preferences. Only single-component names
    /// within the device preference namespace are accepted.
    Device(&'static str),
    User {
        root: Id,
        user: Id,
    },
    Vault {
        root: Id,
        epoch: Id,
        user: Id,
    },
    Scope {
        root: Id,
        epoch: Id,
        user: Id,
        scope: Id,
    },
    Chat {
        root: Id,
        epoch: Id,
        user: Id,
        scope: Id,
        chat: Id,
    },
}

impl Preference {
    fn file(self, paths: &WorkspacePaths) -> Result<PathBuf> {
        let name = match self {
            Self::Device(key) => {
                // Keep the state directory's credentials, locks, and ledgers
                // out of the presentation API.
                anyhow::ensure!(
                    key.len() <= 96
                        && key
                            .bytes()
                            .all(|c| c.is_ascii_lowercase() || c == b'-' || c.is_ascii_digit())
                        && key.split_once('-').is_some_and(|(app, setting)| {
                            !app.is_empty()
                                && !setting.is_empty()
                                && !matches!(app, "mcbtodo" | "prefs" | "workspace")
                        }),
                    "invalid device preference name"
                );
                key.to_owned()
            }
            Self::User { root, user } => format!("prefs-user-{root}-{user}.json"),
            Self::Vault { root, epoch, user } => format!("prefs-vault-{root}-{epoch}-{user}.json"),
            Self::Scope {
                root,
                epoch,
                user,
                scope,
            } => format!("prefs-scope-{root}-{epoch}-{user}-{scope}.json"),
            Self::Chat {
                root,
                epoch,
                user,
                scope,
                chat,
            } => format!("prefs-chat-{root}-{epoch}-{user}-{scope}-{chat}.json"),
        };
        Ok(paths.state_dir().join(name))
    }

    /// Only a missing file selects the default. Preserve all other errors.
    pub fn read(self, paths: &WorkspacePaths) -> Result<Option<String>> {
        match paths.read_state_file(&self.file(paths)?) {
            Ok(text) => Ok(Some(text)),
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    /// Supply the exact value previously read. On conflict reload before
    /// choosing whether to apply the edit to the new value.
    #[cfg(any(unix, windows))]
    pub fn save(self, paths: &WorkspacePaths, observed: Option<&str>, value: &str) -> Result<()> {
        paths.compare_write_state(&self.file(paths)?, observed, value.as_bytes())
    }
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    use super::*;

    #[test]
    fn two_windows_cannot_overwrite_a_newer_preference() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        for key in [
            "../session",
            "/etc/config",
            "mcbtodo-daemon",
            "workspace.json",
            "a/b",
            "",
        ] {
            assert!(Preference::Device(key).read(&paths).is_err());
            assert!(Preference::Device(key).save(&paths, None, "bad").is_err());
        }
        let root = Id::new_v4();
        let user = Id::new_v4();
        let epoch = Id::new_v4();
        let scope = Id::new_v4();
        let chat = Id::new_v4();
        let key = Preference::Chat {
            root,
            epoch,
            user,
            scope,
            chat,
        };
        assert_eq!(
            key.file(&paths)?,
            paths.state_dir().join(format!(
                "prefs-chat-{root}-{epoch}-{user}-{scope}-{chat}.json"
            ))
        );
        for key in [
            Preference::Device("example-preferences"),
            Preference::User { root, user },
            Preference::Vault { root, epoch, user },
            Preference::Scope {
                root,
                epoch,
                user,
                scope,
            },
            key,
        ] {
            assert_eq!(key.read(&paths)?, None);
            key.save(&paths, None, "a")?;
            let first = key.read(&paths)?;
            let second = key.read(&paths)?;
            key.save(&paths, first.as_deref(), "b")?;
            assert!(key.save(&paths, second.as_deref(), "c").is_err());
            assert_eq!(key.read(&paths)?.as_deref(), Some("b"));
        }
        assert_eq!(
            (Preference::Chat {
                root,
                epoch: Id::new_v4(),
                user,
                scope,
                chat
            })
            .read(&paths)?,
            None
        );
        assert!(!paths.vault_root().exists());
        Ok(())
    }
}
