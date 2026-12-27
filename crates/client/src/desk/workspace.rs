//! Prepare exactly the location inspected by the owner. Retry a failed
//! connection using the created target or the reviewed migration.
use super::{BACKUP_MANIFEST, Desk, WorkspacePaths, is_workspace, location, requires_upgrade};
#[cfg(not(target_os = "android"))]
use crate::host::installed;
#[cfg(not(target_os = "android"))]
mod migration;
#[cfg(any(not(target_os = "android"), test))]
use anyhow::bail;
use anyhow::{Context as _, Result, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
#[cfg(target_os = "linux")]
use mcbtodo_platform::service::{Purpose, inspect};
use mcbtodo_platform::workspace::SetupFailure as LocalFailure;
use mcbtodo_protocol::{ProtocolError, workspace::FailureCode};
#[cfg(not(target_os = "android"))]
pub use migration::{Migration, Prepared, Review};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Empty,
    Current,
    Upgrade,
    Backup,
    Other,
    Unavailable,
}

fn classify(root: &Path) -> Result<Kind> {
    let meta = match fs::symlink_metadata(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Kind::Empty),
        other => other?,
    };
    ensure!(
        meta.is_dir() || meta.is_symlink() && root.is_dir(),
        "工作区目录不存在或无法访问"
    );
    if root.join(BACKUP_MANIFEST).try_exists()? {
        ensure!(
            !root.join(".mcb").try_exists()?,
            "工作区和备份混在同一个目录，请分别保留"
        );
        return Ok(Kind::Backup);
    }
    if is_workspace(root)? {
        ensure!(
            !root.join(".mcb-init").try_exists()?,
            "上次建库中断。请保留原目录，选择另一空目录或从备份恢复。"
        );
        return Ok(
            if requires_upgrade(root).context(
                "无法确认工作区格式与此版本兼容。请保留原目录，使用创建此库的配套版本并核对清单",
            )? {
                Kind::Upgrade
            } else {
                Kind::Current
            },
        );
    }
    Ok(
        if fs::read_dir(root)?.next().transpose()?.is_none() && meta.is_dir() {
            Kind::Empty
        } else {
            Kind::Other
        },
    )
}

// Normal service discovery rejects a selection from an older contract. Only
// onboarding may offer it for offline conversion. Recheck the persisted UUID
// as well as the exact supported manifest before showing the location.
fn setup_root(paths: &WorkspacePaths, path: Option<&Path>) -> Result<PathBuf> {
    match location::resolve(paths, path) {
        Err(error) if path.is_none() => {
            if let Ok(root) = selected_upgrade(paths) {
                return Ok(root);
            }
            Err(error)
        }
        result => result,
    }
}

fn selected_upgrade(paths: &WorkspacePaths) -> Result<PathBuf> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Selection {
        path: PathBuf,
        root: mcbtodo_domain::Id,
    }
    let selection: Selection =
        serde_json::from_str(&paths.read_state_file(&paths.state_dir().join("workspace.json"))?)?;
    ensure!(
        selection.path.is_absolute() && classify(&selection.path)? == Kind::Upgrade,
        "请选择已知的旧工作区"
    );
    let (id, _) =
        mcbtodo_platform::workspace::manifest::manifest_text(&selection.path.join(".mcb"))?;
    ensure!(id == selection.root, SetupIssue::RootChanged);
    Ok(selection.path)
}

#[derive(Clone)]
pub struct Target {
    pub root: PathBuf,
    pub kind: Kind,
    pub preserved: Option<PathBuf>,
}

impl Target {
    pub fn discover(paths: &WorkspacePaths, path: Option<&Path>) -> Result<Self> {
        ensure!(
            paths.home_dir().is_absolute(),
            crate::ClientError::InvalidRequest
        );
        let root = setup_root(paths, path)?;
        let kind = classify(&root)?;
        if path.is_none() && kind == Kind::Other && root == paths.vault_root() {
            let other = location::alternate(paths);
            return Ok(Self {
                kind: classify(&other)?,
                root: other,
                preserved: Some(root),
            });
        }
        Ok(Self {
            root,
            kind,
            preserved: None,
        })
    }

    /// Suggested base name only. A migration plan reserves no storage and
    /// reports its exact, unoccupied name through `Migration::destination`.
    pub fn destination(&self, paths: &WorkspacePaths) -> PathBuf {
        match self.kind {
            Kind::Upgrade => paths.data_dir().join("upgraded-workspace"),
            Kind::Backup => paths.data_dir().join("restored-workspace"),
            _ => self.root.clone(),
        }
    }

    // Only the APK host can create or import data. The SDK never links
    // a store, runs a CLI or silently converts a failed connection.
    #[cfg(target_os = "android")]
    fn prepare(&self, paths: &WorkspacePaths, _initial_name: &str) -> Result<Self> {
        ensure!(
            paths.home_dir().is_absolute(),
            crate::ClientError::InvalidRequest
        );
        ensure!(
            self.kind == Kind::Current && classify(&self.root)? == Kind::Current,
            "请先在应用私有目录建立当前格式的工作区"
        );
        Ok(self.clone())
    }

    #[cfg(not(target_os = "android"))]
    fn prepare(&self, paths: &WorkspacePaths, initial_name: &str) -> Result<Self> {
        ensure!(
            paths.home_dir().is_absolute(),
            crate::ClientError::InvalidRequest
        );
        ensure!(classify(&self.root)? == self.kind, "目录已变化，请重新选择");
        if self.kind == Kind::Current {
            return Ok(self.clone());
        }
        ensure!(
            std::env::var_os("MCB_SESSION").is_none(),
            "请由设备所有者创建或恢复工作区"
        );
        match self.kind {
            Kind::Empty => {}
            Kind::Upgrade | Kind::Backup => {
                bail!("请先核对迁移计划和新位置，检查生成的副本后再确认切换")
            }
            _ => bail!("请先选择一个可用的目录"),
        }
        let core = installed()?;
        let mut cli = core.workspace_command(paths);
        let root = self.root.clone();
        // A user manager may be associated with the process HOME. Reject
        // mismatched managed services before creating or restoring anything.
        // Startup repeats this check before it may start the unit.
        #[cfg(target_os = "linux")]
        inspect(
            paths.home_dir(),
            core.path(),
            Purpose::Workspace(Some(&root)),
        )
        .state?;
        cli.arg("--vault")
            .arg(&root)
            .args(["workspace", "init", "--", initial_name]);
        let result = cli
            .output()
            .context("无法运行 mcbtodo，请检查安装是否完整")?;
        check_preparation(self.kind, result)?;
        ensure!(classify(&root)? == Kind::Current, "新工作区尚未就绪");
        Ok(Self {
            root,
            kind: Kind::Current,
            preserved: None,
        })
    }
}

#[cfg(any(not(target_os = "android"), test))]
fn check_preparation(kind: Kind, result: std::process::Output) -> Result<Vec<u8>> {
    if result.status.success() {
        return Ok(result.stdout);
    }
    match LocalFailure::from_status(result.status) {
        Some(LocalFailure::OwnerBusy) => bail!(LocalFailure::OwnerBusy),
        Some(LocalFailure::SourceUnavailable) if kind == Kind::Upgrade => {
            bail!(LocalFailure::SourceUnavailable)
        }
        _ => Err(anyhow::Error::msg(result.status).context(SetupIssue::PreparationUnconfirmed)),
    }
}

/// Actionable host failures. Callers decide how to present these using their
/// own installation and workspace-selection controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum SetupIssue {
    #[error("core executable not found")]
    MissingCore,
    #[error("core executable permission denied")]
    CorePermission,
    #[error("incompatible workspace protocol or contract")]
    Incompatible,
    #[error("missing local service credential")]
    MissingCredential,
    #[error("workspace root or epoch changed")]
    RootChanged,
    #[error("workspace preparation was not confirmed. Check the destination before trying again")]
    PreparationUnconfirmed,
    #[error("upgrade source unavailable")]
    SourceUnavailable,
    #[error("another workspace owner is active")]
    OwnerBusy,
    #[error("destination already exists")]
    DestinationExists,
    #[error("unable to read the service unit")]
    UnitRead,
    #[error("service unit does not match the selected installation or workspace")]
    UnitMismatch,
}

impl SetupIssue {
    pub fn classify(error: &anyhow::Error) -> Option<Self> {
        if let Some(issue) = error.downcast_ref::<Self>() {
            return Some(*issue);
        }
        if error.is::<mcbtodo_platform::workspace::manifest::UpgradeRequired>()
            || matches!(
                error.downcast_ref::<crate::ClientError>(),
                Some(crate::ClientError::Incompatible | crate::ClientError::UpgradeRequired)
            )
        {
            return Some(Self::Incompatible);
        }
        if let Some(core) = error.downcast_ref::<crate::host::CoreError>() {
            use crate::host::CoreError;
            return match core {
                CoreError::Missing => Some(Self::MissingCore),
                CoreError::Permission => Some(Self::CorePermission),
                CoreError::Incompatible => Some(Self::Incompatible),
                CoreError::Unavailable => None,
            };
        }
        #[cfg(target_os = "linux")]
        if let Some(unit) = error.downcast_ref::<mcbtodo_platform::service::UnitError>() {
            use mcbtodo_platform::service::UnitError;
            return Some(match unit {
                UnitError::Read(_) => Self::UnitRead,
                UnitError::Mismatch => Self::UnitMismatch,
            });
        }
        if let Some(local) = error.downcast_ref::<LocalFailure>() {
            return Some(match local {
                LocalFailure::SourceUnavailable => Self::SourceUnavailable,
                LocalFailure::OwnerBusy => Self::OwnerBusy,
            });
        }
        match error.downcast_ref::<ProtocolError>() {
            Some(ProtocolError::UnsupportedVersion(_) | ProtocolError::UnsupportedContract) => {
                Some(Self::Incompatible)
            }
            Some(ProtocolError::MissingDaemonCredential) => Some(Self::MissingCredential),
            Some(ProtocolError::WorkspaceFailure(failure))
                if failure.code == FailureCode::RootChanged =>
            {
                Some(Self::RootChanged)
            }
            _ if error.downcast_ref::<crate::ClientError>()
                == Some(&crate::ClientError::RootChanged) =>
            {
                Some(Self::RootChanged)
            }
            _ => None,
        }
    }
}

impl Target {
    /// Create or connect using one device home. The name is used only for
    /// an empty target. Upgrades and restores require a reviewed migration.
    pub fn connect(
        self,
        paths: &WorkspacePaths,
        zone: Option<Tz>,
        date: Option<NaiveDate>,
        initial_name: &str,
    ) -> (Self, Result<Desk>) {
        self.connect_as(
            paths,
            zone,
            date,
            initial_name,
            super::Frontend::Desktop,
            None,
        )
    }

    /// Keep the terminal's conversation and receipt namespace during setup.
    /// Only a reviewed directory can become the default, after an authenticated open.
    #[cfg(target_os = "linux")]
    pub fn connect_terminal(
        self,
        paths: &WorkspacePaths,
        zone: Tz,
        date: Option<NaiveDate>,
        expected: Option<mcbtodo_domain::Id>,
    ) -> (Self, Result<Desk>) {
        if !matches!(
            (self.kind, expected),
            (Kind::Empty, None) | (Kind::Current, Some(_))
        ) || std::env::var_os("MCB_SESSION").is_some()
        {
            return (self, Err(crate::ClientError::InvalidRequest.into()));
        }
        self.connect_as(
            paths,
            Some(zone),
            date,
            "我的工作",
            super::Frontend::Terminal,
            expected,
        )
    }

    fn connect_as(
        self,
        paths: &WorkspacePaths,
        zone: Option<Tz>,
        date: Option<NaiveDate>,
        initial_name: &str,
        frontend: super::Frontend,
        expected: Option<mcbtodo_domain::Id>,
    ) -> (Self, Result<Desk>) {
        if let Some(root) = expected
            && crate::host::workspace_id(&self.root).ok() != Some(root)
        {
            return (self, Err(SetupIssue::RootChanged.into()));
        }
        let ready = match self.prepare(paths, initial_name) {
            Ok(ready) => ready,
            Err(e) => return (self, Err(e)),
        };
        let result = (|| {
            let zone = match zone {
                Some(zone) => zone,
                None => paths.workspace_timezone()?,
            };
            let open = |expected: Option<mcbtodo_domain::Id>| -> Result<Desk> {
                let desk = Desk::connect_interactive(
                    paths,
                    ready.root.clone(),
                    zone,
                    date,
                    None,
                    frontend,
                )?;
                ensure!(
                    expected.is_none_or(|root| root == desk.view.cursor.root),
                    SetupIssue::RootChanged
                );
                #[cfg(target_os = "linux")]
                if matches!(frontend, super::Frontend::Terminal) {
                    ensure!(
                        desk.is_owner() && desk.session_id().is_none(),
                        crate::ClientError::PermissionDenied
                    );
                    desk.verify_member_launch()?;
                }
                Ok(desk)
            };
            if std::env::var_os("MCB_SESSION").is_some() {
                return open(expected);
            }
            #[cfg(not(target_os = "android"))]
            {
                let previous = migration::selection(paths)?;
                let root = crate::host::workspace_id(&ready.root)?;
                ensure!(
                    expected.is_none_or(|id| id == root),
                    SetupIssue::RootChanged
                );
                migration::open_selected(paths, &ready.root, root, previous.as_deref(), || {
                    open(Some(root))
                })
            }
            #[cfg(target_os = "android")]
            {
                let desk = open(expected)?;
                if location::resolve(paths, None).ok().as_deref() != Some(&ready.root)
                    || !location::has_selection(paths)?
                {
                    location::select(paths, &ready.root, desk.view.cursor.root)?;
                }
                Ok(desk)
            }
        })();
        (ready, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn create_control(root: &Path) -> Result<()> {
        fs::create_dir_all(root)?;
        #[cfg(windows)]
        mcbtodo_platform::private_file::create_private_dir(&root.join(".mcb"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .mode(0o700)
                .create(root.join(".mcb"))?;
        }
        Ok(())
    }

    #[test]
    fn selected_previous_contract_opens_the_upgrade_wizard_without_changing_the_selection()
    -> Result<()> {
        use mcbtodo_domain::Id;
        use mcbtodo_platform::workspace::manifest::{
            CURRENT_CONTRACT, PERSONAL_SOURCE, manifest_for,
        };
        let temp = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(temp.path().canonicalize()?);
        let source = paths.home_dir().join("prior");
        let manifest = source.join(".mcb/manifest.toml");
        create_control(&source)?;
        let id = Id::new_v4();
        fs::write(&manifest, manifest_for(id, CURRENT_CONTRACT))?;
        location::select(&paths, &source, id)?;
        let selection = paths.state_dir().join("workspace.json");
        let before = fs::read(&selection)?;
        fs::write(&manifest, manifest_for(id, PERSONAL_SOURCE))?;
        let target = Target::discover(&paths, None)?;
        assert_eq!(target.kind, Kind::Upgrade);
        assert_eq!(target.root, source);
        assert!(location::resolve(&paths, None).is_err());
        fs::write(&manifest, manifest_for(Id::new_v4(), PERSONAL_SOURCE))?;
        assert!(Target::discover(&paths, None).is_err());
        fs::write(&manifest, manifest_for(id, "unknown"))?;
        assert!(Target::discover(&paths, None).is_err());
        assert_eq!(fs::read(selection)?, before);
        Ok(())
    }

    #[test]
    fn setup_rejects_relative_home_before_discovery_or_preparation() -> Result<()> {
        let paths = WorkspacePaths::from_home("relative".into());
        let temp = tempfile::tempdir()?;
        let target = Target {
            root: temp.path().join("empty"),
            kind: Kind::Empty,
            preserved: None,
        };
        assert!(Target::discover(&paths, Some(&target.root)).is_err());
        let (_, connected) = target.connect(&paths, Some(Tz::UTC), None, "New workspace");
        assert_eq!(
            connected
                .err()
                .unwrap()
                .downcast_ref::<crate::ClientError>(),
            Some(&crate::ClientError::InvalidRequest)
        );
        assert_eq!(fs::read_dir(temp.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn shortcuts_only_recognize_an_existing_private_markdown_home() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        assert!(paths.existing_markdown_config()?.is_none());
        assert_eq!(fs::read_dir(home.path())?.count(), 0);
        paths.initialize()?;
        assert!(paths.existing_markdown_config()?.is_some());
        fs::create_dir(paths.vault_root().join(".mcb-init"))?;
        assert!(paths.existing_markdown_config()?.is_none());
        fs::remove_dir_all(paths.vault_root())?;
        assert!(paths.existing_markdown_config()?.is_none());
        assert!(!paths.vault_root().try_exists()?);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(paths.state_dir(), paths.vault_root())?;
            assert!(paths.existing_markdown_config().is_err());
        }
        Ok(())
    }

    #[test]
    fn setup_recognizes_a_missing_credential_without_masking_other_failures() {
        let missing = anyhow::Error::new(ProtocolError::MissingDaemonCredential).context("重试");
        assert_eq!(
            SetupIssue::classify(&missing),
            Some(SetupIssue::MissingCredential)
        );
        assert_eq!(
            SetupIssue::classify(&anyhow::anyhow!("different root")),
            None
        );
    }

    #[test]
    fn setup_classifies_workspace_changes_by_code_and_preserves_other_context() {
        use mcbtodo_protocol::workspace::{Failure, FailureCode};
        let failure = Failure::rejected(FailureCode::RootChanged, None);
        for error in [
            anyhow::Error::new(ProtocolError::WorkspaceFailure(failure)),
            anyhow::Error::new(crate::ClientError::RootChanged),
        ] {
            assert_eq!(
                SetupIssue::classify(&error.context("打开失败")),
                Some(SetupIssue::RootChanged)
            );
        }
        for diagnostic in [
            "serving a different root",
            "another workspace owner",
            "upgrade needs the original SQLite database and its WAL",
        ] {
            let error = anyhow::anyhow!(diagnostic).context("无关命令");
            assert_eq!(SetupIssue::classify(&error), None);
        }
    }

    #[test]
    fn core_discovery_does_not_depend_on_local_diagnostics() {
        use crate::host::CoreError;
        for (core, expected) in [
            (CoreError::Permission, SetupIssue::CorePermission),
            (CoreError::Missing, SetupIssue::MissingCore),
            (CoreError::Incompatible, SetupIssue::Incompatible),
        ] {
            let failure = anyhow::Error::new(core).context("unrelated");
            assert_eq!(SetupIssue::classify(&failure), Some(expected));
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn service_read_failure_and_mismatched_unit_are_distinct() {
        use mcbtodo_platform::service::UnitError;
        for (error, expected) in [
            (
                UnitError::Read(io::Error::from(io::ErrorKind::PermissionDenied)),
                SetupIssue::UnitRead,
            ),
            (UnitError::Mismatch, SetupIssue::UnitMismatch),
        ] {
            let wrapped = anyhow::Error::new(error).context("无关说明");
            assert_eq!(SetupIssue::classify(&wrapped), Some(expected));
        }
    }

    #[test]
    fn preparation_only_interprets_statuses_for_the_relevant_operation() {
        #[cfg(unix)]
        use std::os::unix::process::ExitStatusExt;
        #[cfg(windows)]
        use std::os::windows::process::ExitStatusExt;
        let issue = |kind, code| {
            let output = std::process::Output {
                #[cfg(unix)]
                status: std::process::ExitStatus::from_raw(code << 8),
                #[cfg(windows)]
                status: std::process::ExitStatus::from_raw(code),
                stderr: b"unrelated: another workspace owner".to_vec(),
                stdout: vec![],
            };
            let error = check_preparation(kind, output).unwrap_err();
            assert!(!format!("{error:#}").contains("unrelated"));
            SetupIssue::classify(&error)
        };
        assert_eq!(
            issue(Kind::Upgrade, 66),
            Some(SetupIssue::SourceUnavailable)
        );
        for kind in [Kind::Empty, Kind::Backup, Kind::Upgrade] {
            assert_eq!(issue(kind, 69), Some(SetupIssue::OwnerBusy));
            assert_eq!(issue(kind, 75), Some(SetupIssue::PreparationUnconfirmed));
            assert_eq!(issue(kind, 1), Some(SetupIssue::PreparationUnconfirmed));
        }
        assert_eq!(
            issue(Kind::Backup, 66),
            Some(SetupIssue::PreparationUnconfirmed)
        );
    }

    #[test]
    fn setup_identifies_version_and_profile_mismatches_through_context() {
        for error in [
            ProtocolError::UnsupportedContract,
            ProtocolError::UnsupportedVersion(10),
        ] {
            let error = anyhow::Error::new(error).context("opening the selected workspace");
            assert_eq!(SetupIssue::classify(&error), Some(SetupIssue::Incompatible));
        }
    }

    #[test]
    fn occupied_missing_and_interrupted_directories_are_not_initialization_requests() -> Result<()>
    {
        let root = std::env::temp_dir().join(format!("mcb-setup-{}", mcbtodo_domain::Id::new_v4()));
        let paths = WorkspacePaths::from_home(root.clone());
        assert_eq!(classify(&paths.vault_root())?, Kind::Empty);
        assert!(!root.exists());
        fs::create_dir_all(paths.vault_root())?;
        fs::write(paths.vault_root().join("notes.md"), "Hi")?;
        let preserved = Target::discover(&paths, None)?;
        assert_eq!(preserved.root, location::alternate(&paths));
        assert_eq!(classify(&paths.vault_root())?, Kind::Other);
        fs::create_dir(paths.vault_root().join(".mcb-init"))?;
        assert!(Target::discover(&paths, None).is_err());
        fs::rename(
            paths.vault_root().join(".mcb-init"),
            paths.vault_root().join(".mcb"),
        )?;
        assert!(classify(&paths.vault_root()).is_err());
        fs::remove_dir_all(&root)?;
        Ok(())
    }
}
