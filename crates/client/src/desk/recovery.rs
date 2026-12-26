//! Device-private receipt lookups, never a queue of actions to replay.
use super::Frontend;
use crate::{Pending, session::Context};
use anyhow::{Context as _, Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use std::{io, path::PathBuf};

// A single bounded file per identity. An empty file contains no pending IDs.
// Staying within the state API preserves permission, link and size checks.
impl Frontend {
    fn path(self, paths: &WorkspacePaths, c: Context) -> PathBuf {
        paths.state_dir().join(format!(
            "{}-daily-{}-{}-{}-{}-{}",
            match self {
                Self::Desktop => "desktop",
                Self::Shell | Self::Terminal => "shell",
            },
            c.root,
            c.epoch,
            c.user,
            c.session.map(|s| s.to_string()).unwrap_or_default(),
            c.scope,
        ))
    }

    fn read(
        self,
        paths: &WorkspacePaths,
        context: Context,
    ) -> Result<(Option<String>, Vec<Pending>)> {
        let raw = match paths.read_state_file(&self.path(paths, context)) {
            Ok(raw) => raw,
            Err(e)
                if e.downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                return Ok((None, Vec::new()));
            }
            Err(e) => return Err(e),
        };
        let mut entries = Vec::new();
        for line in raw.lines() {
            let pending: Pending = line.parse().context("无法读取待核对记录")?;
            ensure!(
                pending.context == context && pending.input == self.input(),
                "待核对记录的来源、身份或范围不匹配"
            );
            entries.push(pending);
        }
        Ok((Some(raw), entries))
    }

    pub(super) fn load(self, paths: &WorkspacePaths, context: Context) -> Result<Vec<Pending>> {
        Ok(self.read(paths, context)?.1)
    }

    pub(super) fn remember(self, paths: &WorkspacePaths, pending: &Pending) -> Result<()> {
        self.update(paths, pending, true)
    }

    pub(super) fn forget(self, paths: &WorkspacePaths, pending: &Pending) -> Result<()> {
        self.update(paths, pending, false)
    }

    fn update(self, paths: &WorkspacePaths, pending: &Pending, add: bool) -> Result<()> {
        let file = self.path(paths, pending.context);
        let mut retries = 3;
        loop {
            let (raw, mut entries) = self.read(paths, pending.context)?;
            if entries.contains(pending) == add {
                return Ok(());
            }
            if add {
                entries.push(*pending);
            } else {
                entries.retain(|item| item != pending);
            }
            let mut updated = String::new();
            for entry in entries {
                use std::fmt::Write;
                writeln!(updated, "{entry}")?;
            }
            match paths.compare_write_state(&file, raw.as_deref(), updated.as_bytes()) {
                Ok(()) => return Ok(()),
                // Only merge a concurrent change to this ledger. Never retry IPC.
                Err(e) if retries == 0 || self.read(paths, pending.context)?.0 == raw => {
                    return Err(e);
                }
                Err(_) => retries -= 1,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EpochId, RequestId, RootId, ScopeId, SessionId, UserId};
    use mcbtodo_domain::Id;
    use std::fs;

    fn sample() -> Pending {
        Pending {
            input: "sdk",
            context: Context {
                root: RootId(Id::new_v4()),
                epoch: EpochId(Id::new_v4()),
                user: UserId(Id::new_v4()),
                session: Some(SessionId(Id::new_v4())),
                scope: ScopeId(Id::new_v4()),
            },
            id: RequestId(Id::new_v4()),
        }
    }

    #[test]
    fn independent_windows_only_recover_their_own_receipt_ids() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().into());
        let a = sample();
        let b = Pending {
            id: sample().id,
            ..a
        };
        let c = a.context;
        assert!(Frontend::Desktop.load(&paths, c)?.is_empty());
        Frontend::Desktop.remember(&paths, &a)?;
        Frontend::Desktop.remember(&paths, &b)?;
        Frontend::Desktop.remember(&paths, &a)?;
        assert!(Frontend::Shell.load(&paths, c)?.is_empty());
        let new = sample().context;
        for other in [
            Context {
                root: new.root,
                ..c
            },
            Context {
                epoch: new.epoch,
                ..c
            },
            Context {
                user: new.user,
                ..c
            },
            Context {
                session: new.session,
                ..c
            },
            Context { session: None, ..c },
            Context {
                scope: new.scope,
                ..c
            },
        ] {
            assert!(Frontend::Desktop.load(&paths, other)?.is_empty());
        }
        let reopened = WorkspacePaths::from_home(home.path().into());
        assert_eq!(Frontend::Desktop.load(&reopened, c)?, [a, b]);
        Frontend::Desktop.forget(&reopened, &a)?;
        Frontend::Desktop.forget(&paths, &a)?;
        let file = Frontend::Desktop.path(&paths, c);
        mcbtodo_platform::private_file::check_private_file(&fs::metadata(&file)?, &file)?;
        assert_eq!(fs::read_to_string(&file)?, format!("{b}\n"));
        Frontend::Desktop.forget(&paths, &b)?;
        assert!(Frontend::Desktop.load(&reopened, c)?.is_empty());
        Ok(())
    }

    #[test]
    fn malformed_or_misplaced_records_are_not_replayed_or_overwritten() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().into());
        let a = sample();
        let file = Frontend::Desktop.path(&paths, a.context);
        for data in ["truncated".to_owned(), sample().to_string()] {
            paths.write_state_file(&file, data.as_bytes())?;
            assert!(Frontend::Desktop.load(&paths, a.context).is_err());
            assert!(Frontend::Desktop.remember(&paths, &a).is_err());
            assert!(Frontend::Desktop.forget(&paths, &a).is_err());
            assert_eq!(fs::read_to_string(&file)?, data);
        }
        Ok(())
    }
}
