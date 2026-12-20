//! Device-private receipt lookups, never a queue of actions to replay.
use crate::{Pending, session::Context};
use anyhow::{Context as _, Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use std::{io, path::PathBuf};

// A single bounded file per identity. An empty file contains no pending IDs.
// Staying within the state API preserves permission, link and size checks.
fn path(paths: &WorkspacePaths, c: Context) -> PathBuf {
    paths.state_dir().join(format!(
        "desktop-daily-{}-{}-{}-{}-{}",
        c.root,
        c.epoch,
        c.user,
        c.session.map(|s| s.to_string()).unwrap_or_default(),
        c.scope,
    ))
}

fn read(paths: &WorkspacePaths, context: Context) -> Result<(Option<String>, Vec<Pending>)> {
    let raw = match paths.read_state_file(&path(paths, context)) {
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
        let pending: Pending = line.parse().context("无法读取桌面待核对记录")?;
        ensure!(
            pending.context == context,
            "桌面待核对记录的身份或范围不匹配"
        );
        entries.push(pending);
    }
    Ok((Some(raw), entries))
}

pub(super) fn load(paths: &WorkspacePaths, context: Context) -> Result<Vec<Pending>> {
    Ok(read(paths, context)?.1)
}

pub(super) fn remember(paths: &WorkspacePaths, pending: &Pending) -> Result<()> {
    update(paths, pending, true)
}

pub(super) fn forget(paths: &WorkspacePaths, pending: &Pending) -> Result<()> {
    update(paths, pending, false)
}

fn update(paths: &WorkspacePaths, pending: &Pending, add: bool) -> Result<()> {
    let file = path(paths, pending.context);
    let mut retries = 3;
    loop {
        let (raw, mut entries) = read(paths, pending.context)?;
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
            Err(e) if retries == 0 || read(paths, pending.context)?.0 == raw => return Err(e),
            Err(_) => retries -= 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EpochId, RequestId, RootId, ScopeId, SessionId, UserId};
    use mcbtodo_domain::Id;
    use std::{fs, os::unix::fs::PermissionsExt};

    fn sample() -> Pending {
        Pending {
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
        assert!(load(&paths, c)?.is_empty());
        remember(&paths, &a)?;
        remember(&paths, &b)?;
        remember(&paths, &a)?;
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
            assert!(load(&paths, other)?.is_empty());
        }
        let reopened = WorkspacePaths::from_home(home.path().into());
        assert_eq!(load(&reopened, c)?, [a, b]);
        forget(&reopened, &a)?;
        forget(&paths, &a)?;
        let file = path(&paths, c);
        assert_eq!(fs::metadata(&file)?.permissions().mode() & 0o077, 0);
        assert_eq!(fs::read_to_string(&file)?, format!("{b}\n"));
        forget(&paths, &b)?;
        assert!(load(&reopened, c)?.is_empty());
        Ok(())
    }

    #[test]
    fn malformed_or_misplaced_records_are_not_replayed_or_overwritten() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().into());
        let a = sample();
        let file = path(&paths, a.context);
        for data in ["truncated".to_owned(), sample().to_string()] {
            paths.write_state_file(&file, data.as_bytes())?;
            assert!(load(&paths, a.context).is_err());
            assert!(remember(&paths, &a).is_err());
            assert!(forget(&paths, &a).is_err());
            assert_eq!(fs::read_to_string(&file)?, data);
        }
        Ok(())
    }
}
