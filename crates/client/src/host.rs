//! Explicit local device operations for applications that manage a workspace.
//! Workspace discovery reads directory markers, the manifest and device
//! preferences. Only explicit local core discovery runs `mcbtodo --build-info`.
//! The service must authenticate each connection and verify root and epoch.
//! Choosing a default via [`location::select`] writes device state.
use crate::{Client, ClientError, Credentials, Endpoint};
use anyhow::{Result, ensure};
use std::path::{Path, PathBuf};
use std::process::Command;

pub use mcbtodo_platform::{
    WorkspacePaths,
    workspace::{
        BACKUP_MANIFEST, is_workspace, location,
        manifest::{requires_upgrade, workspace_id},
    },
};

/// Connect to a running service. A remote ticket requires `requested = None`
/// and bypasses device selection. Local access uses an explicit absolute
/// path or the current device selection and requires a readable manifest.
/// On macOS and Windows this requires a live attached desktop in this process.
/// Check that the path still identifies the same root after the handshake.
/// The returned client pins that root and the service's epoch for later IPC.
/// This function never initializes a store, starts a service or saves a choice.
pub fn connect(
    paths: &WorkspacePaths,
    requested: Option<&Path>,
    credentials: Credentials,
) -> Result<Client, ClientError> {
    if credentials.is_remote() {
        if requested.is_some() {
            return Err(ClientError::InvalidRequest);
        }
        return Client::connect(Endpoint::remote(), credentials);
    }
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

/// Locate and probe the local core before a host operation. An explicit
/// MCB_RUNTIME_DIR is authoritative. Connecting to a service needs no probe.
pub fn installed() -> Result<InstalledCore> {
    let path = runtime_path(
        &std::env::current_exe()?,
        std::env::var_os("MCB_RUNTIME_DIR").map(PathBuf::from),
    )?;
    InstalledCore::verify(path)
}

/// On Linux the contract check and local commands use the same open executable,
/// even when a package manager replaces the directory entry in between.
#[derive(Debug)]
pub struct InstalledCore {
    path: PathBuf,
    #[cfg(target_os = "linux")]
    image: std::fs::File,
}

/// Local discovery evidence. The underlying I/O error stays available to the
/// host without including the program path or untrusted build-info output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CoreError {
    #[error("core executable not found")]
    Missing,
    #[error("core executable permission denied")]
    Permission,
    #[error("cannot inspect the core executable")]
    Unavailable,
    #[error("incompatible core executable")]
    Incompatible,
}

fn core_io(error: std::io::Error) -> anyhow::Error {
    use std::io::ErrorKind;
    let cause = match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => CoreError::Missing,
        ErrorKind::PermissionDenied => CoreError::Permission,
        _ => CoreError::Unavailable,
    };
    anyhow::Error::new(error).context(cause)
}

fn check_contract(data: &[u8]) -> Result<()> {
    #[derive(serde::Deserialize)]
    #[serde(tag = "program", deny_unknown_fields)]
    enum BuildInfo {
        #[serde(rename = "mcbtodo")]
        Core {
            version: String,
            workspace_ipc: u16,
            workspace_contract: Option<String>,
        },
    }

    let BuildInfo::Core {
        version,
        workspace_ipc,
        workspace_contract,
    } = serde_json::from_slice(data).map_err(|_| CoreError::Incompatible)?;
    ensure!(
        !version.trim().is_empty()
            && workspace_ipc == crate::WORKSPACE_IPC
            && workspace_contract.as_deref() == Some(crate::WORKSPACE_CONTRACT),
        CoreError::Incompatible
    );
    Ok(())
}

impl InstalledCore {
    fn verify(path: PathBuf) -> Result<Self> {
        let core = Self {
            #[cfg(target_os = "linux")]
            image: std::fs::File::open(&path).map_err(core_io)?,
            path,
        };
        let mut probe = core.command();
        probe.arg("--build-info").env_clear();
        #[cfg(unix)]
        probe.current_dir("/");
        #[cfg(windows)]
        probe.current_dir(core.path.parent().ok_or(CoreError::Missing)?);
        let output = probe.output().map_err(core_io)?;
        ensure!(output.status.success(), CoreError::Unavailable);
        check_contract(&output.stdout)?;
        Ok(core)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    // The root argument selects the database. HOME independently selects
    // the device state, including the socket, owner record and service lock.
    #[cfg(all(
        any(target_os = "linux", target_os = "macos", windows),
        feature = "interactive"
    ))]
    pub(crate) fn workspace_command(&self, paths: &WorkspacePaths) -> Command {
        let mut command = self.command();
        command.env("HOME", paths.home_dir());
        #[cfg(windows)]
        command.env("USERPROFILE", paths.home_dir());
        command
    }

    // Keep this handle alive until spawn. CLOEXEC closes the descriptor
    // after the kernel resolves it. Preserve argv[0] for CLI diagnostics.
    fn command(&self) -> Command {
        #[cfg(target_os = "linux")]
        {
            use std::os::{fd::AsRawFd, unix::process::CommandExt};
            let mut command = Command::new(format!("/proc/self/fd/{}", self.image.as_raw_fd()));
            command.arg0(&self.path);
            command
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut command = Command::new(&self.path);
            command.creation_flags(CREATE_NO_WINDOW);
            command
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        Command::new(&self.path)
    }
}

const CORE: &str = if cfg!(windows) {
    "mcbtodo.exe"
} else {
    "mcbtodo"
};

#[cfg(any(test, target_os = "macos"))]
fn app_sibling(executable: &Path) -> Option<PathBuf> {
    let bin = executable.parent()?;
    let contents = bin.parent()?;
    let app = contents.parent()?;
    if bin.ends_with("MacOS") && contents.ends_with("Contents") && app.extension()? == "app" {
        return Some(app.with_file_name(CORE));
    }
    None
}

fn runtime_path(executable: &Path, configured: Option<PathBuf>) -> Result<PathBuf> {
    let program = if let Some(dir) = configured {
        ensure!(dir.is_absolute(), "MCB_RUNTIME_DIR 需要指定绝对路径");
        dir.join(CORE)
    } else {
        let sibling = executable.with_file_name(CORE);
        #[cfg(target_os = "macos")]
        let sibling = if !sibling.try_exists().map_err(core_io)? {
            app_sibling(executable).unwrap_or(sibling)
        } else {
            sibling
        };
        sibling
    };
    ensure!(
        program.metadata().map_err(core_io)?.is_file(),
        CoreError::Missing
    );
    Ok(program)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_requires_an_explicit_contract_and_ignores_release_numbers() {
        use serde_json::json;
        let probe = |info: serde_json::Value| check_contract(&serde_json::to_vec(&info).unwrap());
        let ipc = crate::WORKSPACE_IPC;
        let mut info = json!({"program": "mcbtodo", "version": "12.3.45", "workspace_ipc": ipc, "workspace_contract":crate::WORKSPACE_CONTRACT});
        probe(info.clone()).unwrap();
        info["version"] = json!("13.0.0");
        probe(info.clone()).unwrap();
        for wrong in [
            json!(ipc - 1),
            json!(ipc + 1),
            json!(ipc.to_string()),
            json!(null),
        ] {
            let mut other = info.clone();
            other["workspace_ipc"] = wrong;
            assert!(probe(other).is_err());
        }
        let mut other = info.clone();
        other["workspace_contract"] = json!("different-profile");
        assert!(probe(other).is_err());
        for field in ["program", "version", "workspace_ipc", "workspace_contract"] {
            let mut missing = info.clone();
            missing.as_object_mut().unwrap().remove(field);
            assert!(probe(missing).is_err());
        }
        let mut extra = info.clone();
        extra["core"] = json!("13.0.0");
        assert!(probe(extra).is_err());
        info["program"] = json!("mcbtodo-desktop");
        assert!(probe(info).is_err());
        assert!(check_contract(b"mcbtodo 12.3.45").is_err());
    }

    #[cfg(unix)]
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
                access::{Identity, Right, UserView as User},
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
                    build: "42.1.0".into(),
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
        let gui = dir.path().join("mcbtodo-desktop");
        for name in ["mcb", "mcbtodo-daemon", "mcbtodo-worker"] {
            std::fs::write(dir.path().join(name), "")?;
        }
        let error = runtime_path(&gui, None).unwrap_err();
        assert_eq!(error.downcast_ref::<CoreError>(), Some(&CoreError::Missing));
        assert!(error.is::<std::io::Error>());
        assert!(!format!("{error:#}").contains(dir.path().to_str().unwrap()));
        let core = dir.path().join(CORE);
        std::fs::write(&core, "")?;
        #[cfg(unix)]
        {
            let error = InstalledCore::verify(core.clone()).unwrap_err();
            assert_eq!(
                error.downcast_ref::<CoreError>(),
                Some(&CoreError::Permission)
            );
            assert!(error.is::<std::io::Error>());
        }
        assert_eq!(runtime_path(&gui, None)?, core);
        assert_eq!(runtime_path(&core, None)?, core);
        assert!(runtime_path(&gui, Some("relative".into())).is_err());
        let external = dir.path().join("elsewhere");
        assert!(runtime_path(&gui, Some(external.clone())).is_err());
        std::fs::create_dir(&external)?;
        let explicit = external.join(CORE);
        std::fs::write(&explicit, "")?;
        assert_eq!(runtime_path(&gui, Some(external))?, explicit);
        Ok(())
    }

    #[test]
    fn only_an_application_bundle_has_a_second_sibling_location() {
        let app = Path::new("应用 程序/mcbtodo Desktop.app/Contents/MacOS/mcbtodo-desktop");
        assert_eq!(app_sibling(app), Some(Path::new("应用 程序").join(CORE)));
        assert!(app_sibling(Path::new("bin/Contents/MacOS/mcbtodo-desktop")).is_none());
        assert!(app_sibling(Path::new("bin/mcbtodo-desktop")).is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_replaced_path_cannot_switch_the_executable_between_probe_and_launch() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("mcbtodo");
        std::os::unix::fs::symlink("/usr/bin/true", &path)?;
        // A successful process exit with no contract is not a valid probe.
        assert!(InstalledCore::verify(path.clone()).is_err());
        let core = InstalledCore {
            image: std::fs::File::open(&path)?,
            path,
        };
        std::fs::remove_file(core.path())?;
        std::os::unix::fs::symlink("/usr/bin/false", core.path())?;
        assert!(core.command().status()?.success());
        Ok(())
    }
}
