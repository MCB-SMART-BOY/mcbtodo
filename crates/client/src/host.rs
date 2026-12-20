//! Explicit local device operations for applications that manage a workspace.
//! Discovery reads directory markers, the manifest and device preferences.
//! No database, lock, or program launch is needed. The running service must
//! still authenticate each connection and verify its root and epoch.
//! Choosing a default via [`location::select`] writes device state.
use crate::{Client, ClientError, Credentials, Endpoint};
use anyhow::{Result, ensure};
use std::path::{Path, PathBuf};

pub use mcbtodo_platform::{
    WorkspacePaths,
    workspace::{
        BACKUP_MANIFEST, is_workspace, location,
        manifest::{requires_upgrade, workspace_id},
    },
};

/// Connect to a running Linux service for an explicit absolute path or the
/// current device selection. This requires read access to the manifest.
/// Check that the path still identifies the same root after the handshake.
/// The returned client pins that root and the service's epoch for later IPC.
/// This function never initializes a store, starts a service or saves a choice.
pub fn connect(
    paths: &WorkspacePaths,
    requested: Option<&Path>,
    credentials: Credentials,
) -> Result<Client, ClientError> {
    if !paths.home_dir().is_absolute() || requested.is_some_and(|p| !p.is_absolute()) {
        return Err(ClientError::InvalidRequest);
    }
    let root = location::resolve(paths, requested).map_err(|_| ClientError::Unavailable)?;
    let expected = workspace_id(&root).map_err(|_| ClientError::Unavailable)?;
    let client = Client::connect(Endpoint::new(paths.socket_path(), &root), credentials)?;
    if client.capabilities().identity().cursor().root().0 != expected
        || workspace_id(&root).ok() != Some(expected)
    {
        return Err(ClientError::RootChanged);
    }
    Ok(client)
}

/// Locate the installed core. An explicit MCB_RUNTIME_DIR is authoritative.
/// This returns a candidate path. No program is executed or started from PATH.
pub fn installed() -> Result<PathBuf> {
    runtime_path(
        &std::env::current_exe()?,
        std::env::var_os("MCB_RUNTIME_DIR").map(PathBuf::from),
    )
}

fn runtime_path(executable: &Path, configured: Option<PathBuf>) -> Result<PathBuf> {
    let program = if let Some(dir) = configured {
        ensure!(dir.is_absolute(), "MCB_RUNTIME_DIR 需要指定绝对路径");
        dir.join("mcbtodo")
    } else {
        executable.with_file_name("mcbtodo")
    };
    ensure!(program.is_file(), "找不到核心程序 {}", program.display());
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_probe_does_not_open_or_initialize_the_store() -> Result<()> {
        use mcbtodo_domain::Id;
        use mcbtodo_platform::workspace::manifest::{
            CURRENT_CONTRACT, UPGRADE_SOURCE, manifest_for,
        };
        use std::{fs, os::unix::fs::symlink};

        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let control = root.join(".mcb");
        let manifest = control.join("manifest.toml");
        let id = Id::new_v4();
        assert!(!is_workspace(root)?);
        assert!(workspace_id(root).is_err());
        assert_eq!(fs::read_dir(root)?.count(), 0);

        fs::create_dir(&control)?;
        fs::write(&manifest, manifest_for(id, CURRENT_CONTRACT))?;
        assert!(is_workspace(root)?);
        assert!(!requires_upgrade(root)?);
        assert_eq!(workspace_id(root)?, id);
        assert_eq!(fs::read_dir(root)?.count(), 1);
        assert_eq!(fs::read_dir(&control)?.count(), 1);

        fs::write(&manifest, manifest_for(id, UPGRADE_SOURCE))?;
        assert!(requires_upgrade(root)?);
        assert!(workspace_id(root).is_err());
        fs::write(&manifest, manifest_for(id, "unsupported"))?;
        assert!(requires_upgrade(root).is_err());
        assert!(workspace_id(root).is_err());

        let original = root.join("original");
        fs::write(&original, manifest_for(id, CURRENT_CONTRACT))?;
        fs::remove_file(&manifest)?;
        symlink(&original, &manifest)?;
        assert!(workspace_id(root).is_err());
        fs::remove_file(&manifest)?;
        fs::hard_link(&original, &manifest)?;
        assert!(workspace_id(root).is_err());
        fs::remove_file(&original)?;
        fs::create_dir(root.join(".mcb-init"))?;
        assert!(workspace_id(root).is_err());
        assert!(requires_upgrade(root).is_err());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn host_checks_the_manifest_again_after_service_authentication() -> Result<()> {
        use mcbtodo_domain::{
            Id,
            workspace::{
                Cursor,
                access::{Identity, Right, User},
                service::{Capabilities, Capability, Command, Reply, WorkspaceKind},
            },
        };
        use mcbtodo_platform::workspace::manifest::{CURRENT_CONTRACT, manifest_for};
        use mcbtodo_protocol::workspace::{Access, read_authorized, write_result};
        use std::{fs, os::unix::net::UnixListener, thread};

        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        paths.prepare_state()?;
        let root = paths.vault_root();
        fs::create_dir_all(root.join(".mcb"))?;
        let manifest = root.join(".mcb/manifest.toml");
        let cursor = Cursor {
            root: Id::new_v4(),
            epoch: Id::new_v4(),
            seq: 1,
            digest: "head".into(),
        };
        fs::write(&manifest, manifest_for(cursor.root, CURRENT_CONTRACT))?;
        let session = Id::new_v4();
        let ticket = tempfile::NamedTempFile::new()?;
        let (bytes, _) = Access::issue(&cursor, session, cursor.root);
        fs::write(ticket.path(), bytes)?;
        let credentials = Credentials::from_file(ticket.path())?;
        assert!(matches!(
            connect(&paths, None, credentials.clone()),
            Err(ClientError::Unavailable)
        ));
        let listener = UnixListener::bind(paths.socket_path())?;
        let server = thread::spawn(move || -> Result<()> {
            for replace in [false, true] {
                let (mut stream, _) = listener.accept()?;
                let (_, command) = read_authorized(
                    &mut stream,
                    &root.canonicalize()?,
                    (cursor.root, cursor.epoch),
                    "",
                )?;
                assert_eq!(command, Command::Capabilities);
                if replace {
                    fs::write(&manifest, manifest_for(Id::new_v4(), CURRENT_CONTRACT))?;
                }
                let caps = Capabilities {
                    identity: Identity {
                        cursor: cursor.clone(),
                        user: User {
                            id: Id::new_v4(),
                            name: "guest".into(),
                            owner: false,
                        },
                        session: Some(session),
                        scope: cursor.root,
                        rights: [Right::Read].into(),
                    },
                    build: "test".into(),
                    workspace: WorkspaceKind::SingleRoot,
                    operations: vec![Capability::Board, Capability::Daily, Capability::Receipt],
                };
                write_result(&mut stream, Ok(Reply::Capabilities(Box::new(caps))))?;
            }
            Ok(())
        });
        connect(&paths, None, credentials.clone())?;
        assert!(matches!(
            connect(&paths, None, credentials),
            Err(ClientError::RootChanged)
        ));
        server.join().unwrap()?;
        assert!(!location::has_selection(&paths)?);
        Ok(())
    }

    #[test]
    fn runtime_dir_is_authoritative_and_legacy_binaries_are_ignored() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let gui = dir.path().join("mcbtodo-gui");
        for name in ["mcb", "mcbtodo-daemon", "mcbtodo-worker"] {
            std::fs::write(dir.path().join(name), "")?;
        }
        assert!(runtime_path(&gui, None).is_err());
        let core = dir.path().join("mcbtodo");
        std::fs::write(&core, "")?;
        assert_eq!(runtime_path(&gui, None)?, core);
        assert_eq!(runtime_path(&core, None)?, core);
        assert!(runtime_path(&gui, Some("relative".into())).is_err());
        let external = dir.path().join("elsewhere");
        assert!(runtime_path(&gui, Some(external.clone())).is_err());
        std::fs::create_dir(&external)?;
        let explicit = external.join("mcbtodo");
        std::fs::write(&explicit, "")?;
        assert_eq!(runtime_path(&gui, Some(external))?, explicit);
        Ok(())
    }
}
