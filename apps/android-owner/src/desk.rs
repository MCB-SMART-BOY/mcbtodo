use anyhow::{Context, Result, ensure};
use chrono_tz::Tz;
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_client::{
    desk::{
        Desk,
        workspace::{Kind, Target},
    },
    host::{WorkspacePaths, location, workspace_id},
};
use mcbtodo_domain::workspace::service::{FailureCode, FailureReason};
use mcbtodo_platform::private_file::open_private_file;
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{Attached, Failure},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Open the real desktop projection. A previously selected store must remain
/// at the same path with the same identity, even across application restarts.
pub fn open(paths: &WorkspacePaths, root: PathBuf, zone: Tz) -> Result<Desk> {
    open_checked(paths, root, zone, false)
}

/// Only after a fresh-install review and explicit user choice. Recheck the
/// private directory under the same lock as publication.
pub fn open_or_create(paths: &WorkspacePaths, root: PathBuf, zone: Tz) -> Result<Desk> {
    open_checked(paths, root, zone, true)
}

fn open_checked(paths: &WorkspacePaths, root: PathBuf, zone: Tz, create: bool) -> Result<Desk> {
    ensure!(
        std::env::var_os("MCB_SESSION").is_none(),
        "请使用本机所有者打开工作区"
    );
    let paths = device(paths)?;
    let root = private_root(&paths, &root)?;
    let lock = open_private_file(&paths.state_dir().join("android-open.lock"))?;
    lock.lock().context("locking Android workspace setup")?;
    if location::has_selection(&paths)? {
        ensure!(
            location::resolve(&paths, None)? == root,
            "工作区位置已变化，请保留原目录"
        );
    }
    let target = Target::discover(&paths, Some(&root))?;
    ensure!(
        matches!(target.kind, Kind::Empty | Kind::Current),
        "工作区需要单独升级或恢复，请保留原目录"
    );
    if target.kind == Kind::Empty {
        ensure!(
            create && root == paths.vault_root(),
            "未找到已核对的工作区，已停止打开"
        );
        // The first-launch choice can outlive the check in the Activity.
        let _state = mcbtodo_mobile::handoff::guard_new_vault(&paths)?;
        super::check_fresh(paths.home_dir())?;
        initialize(&root, "我的工作")?;
    }
    let ready = Target::discover(&paths, Some(&root))?;
    ensure!(ready.kind == Kind::Current, "新工作区尚未就绪");
    // Keep a strong handle until Desk acquires its own. Every independent
    // window then retains the same owner for the lifetime of its SDK view.
    let _owner = attach(&paths, &root)?;
    ready.connect(&paths, Some(zone), None, "我的工作").1
}

fn device(paths: &WorkspacePaths) -> Result<WorkspacePaths> {
    let home = paths.home_dir();
    ensure!(
        home.is_absolute() && home.is_dir() && !home.is_symlink(),
        "应用目录无效"
    );
    let paths = WorkspacePaths::from_home(home.canonicalize()?);
    paths.prepare_state()?;
    Ok(paths)
}

fn private_root(paths: &WorkspacePaths, root: &Path) -> Result<PathBuf> {
    ensure!(root.is_absolute() && !root.is_symlink(), "工作区路径无效");
    let parent = root
        .parent()
        .context("missing workspace parent")?
        .canonicalize()?;
    let path = parent.join(root.file_name().context("missing workspace name")?);
    ensure!(
        parent.starts_with(paths.home_dir())
            && path != paths.data_dir()
            && path != paths.state_dir()
            && !path.starts_with(paths.state_dir()),
        "工作区必须位于应用私有目录内"
    );
    Ok(path)
}

fn initialize(root: &Path, name: &str) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    let parent = root.parent().context("missing workspace parent")?;
    if root.try_exists()? {
        // Core checks that the directory is still empty and publishes
        // .mcb-init without replacing an existing workspace.
        drop(Workspace::create(root, name)?);
    } else {
        let stage = tempfile::Builder::new()
            .prefix(".mcb-first-open-")
            .tempdir_in(parent)?;
        drop(Workspace::create(stage.path(), name)?);
        renameat_with(CWD, stage.path(), CWD, root, RenameFlags::NOREPLACE)?;
        let _ = stage.keep();
    }
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}

fn attach(paths: &WorkspacePaths, root: &Path) -> Result<Attached> {
    let expected = workspace_id(root)?;
    Ok(Attached::start_in_process(
        &paths.socket_path(),
        root,
        move |root| {
            let err = |e: anyhow::Error| {
                let code = e
                    .downcast_ref::<FailureCode>()
                    .copied()
                    .unwrap_or(FailureCode::Unavailable);
                ProtocolError::WorkspaceFailure(Failure::rejected(code, None))
            };
            let workspace = Workspace::open(root).map_err(err)?;
            let identity = (workspace.head().root, workspace.head().epoch);
            if identity.0 != expected {
                return Err(Failure::rejected(FailureCode::RootChanged, None).into());
            }
            let resident = Resident::new(workspace, 64).map_err(err)?;
            let owner = super::backup::live::register(root, resident).map_err(err)?;
            Ok((identity, move |caller, command| {
                // A long snapshot must not trigger the SDK's request timeout
                // and stop the owner. Reject before admitting any command.
                let mut resident = match owner.try_lock() {
                    Ok(resident) => resident,
                    Err(std::sync::TryLockError::WouldBlock) => {
                        return Some(Err((Some(FailureCode::Unavailable), None)));
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => return None,
                };
                let result = resident.handle_as(caller, command);
                if resident.uncertain() {
                    return None;
                }
                Some(result.map_err(|e| {
                    (
                        e.downcast_ref::<FailureCode>().copied(),
                        e.downcast_ref::<FailureReason>().copied(),
                    )
                }))
            }))
        },
    )?)
}
