//! Offline, owner-only migration. Neither discovery nor preparation selects
//! the result. Only a separate, explicit acceptance can change the default.
use super::*;
use crate::host::{InstalledCore, workspace_id};
use mcbtodo_domain::{
    Id,
    workspace::{
        Cursor,
        access::{Grant, Identity, Right, SessionInfo, UserView},
    },
};
use mcbtodo_platform::{
    owner_lock::OwnerLock,
    private_file::{metadata_if_present, read_private_file},
    workspace::manifest::manifest_text,
};
use serde::{Deserialize, de::DeserializeOwned};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{fs::File, io::Read, process::Command};

#[cfg_attr(windows, path = "migration/copy_windows.rs")]
mod copy;

fn destination(path: PathBuf) -> Result<PathBuf> {
    let mut candidate = path.clone();
    for n in 2..=1001 {
        if metadata_if_present(&candidate)?.is_none() {
            return Ok(candidate);
        }
        let mut next = path.clone().into_os_string();
        next.push(format!("-{n}"));
        candidate = next.into();
    }
    bail!(SetupIssue::DestinationExists)
}

pub(super) fn selection(paths: &WorkspacePaths) -> Result<Option<String>> {
    let path = paths.state_dir().join("workspace.json");
    metadata_if_present(&path)?
        .map(|_| paths.read_state_file(&path))
        .transpose()
}

#[derive(Clone, PartialEq, Eq)]
enum Source {
    Workspace(Id, String),
    Backup(serde_json::Value),
}

fn source(root: &Path, kind: Kind) -> Result<Source> {
    ensure!(classify(root)? == kind, SetupIssue::RootChanged);
    match kind {
        Kind::Upgrade => {
            let (id, manifest) = manifest_text(&root.join(".mcb"))?;
            Ok(Source::Workspace(id, manifest))
        }
        Kind::Backup => {
            let mut data = Vec::new();
            read_private_file(&root.join(BACKUP_MANIFEST))?
                .take(4097)
                .read_to_end(&mut data)?;
            ensure!(data.len() <= 4096, "备份清单无效");
            Ok(Source::Backup(
                serde_json::from_slice(&data).context("无法解析备份清单")?,
            ))
        }
        _ => bail!("请选择旧工作区或工作区备份"),
    }
}

/// A read-only preview. Names and the previous default are fixed before
/// consent; changed sources, occupied names and concurrent choices fail closed.
#[derive(Clone)]
pub struct Migration {
    source: PathBuf,
    kind: Kind,
    original: Source,
    previous: Option<String>,
    destination: PathBuf,
    backup: Option<PathBuf>,
}

impl Migration {
    pub fn plan(target: &Target, paths: &WorkspacePaths) -> Result<Self> {
        ensure!(
            paths.home_dir().is_absolute(),
            crate::ClientError::InvalidRequest
        );
        ensure!(
            std::env::var_os("MCB_SESSION").is_none(),
            crate::ClientError::PermissionDenied
        );
        let root = target.root.canonicalize()?;
        let data = paths.home_dir().canonicalize()?.join(".mcbtodo");
        root.to_str()
            .context("原工作区或备份路径需要有效的 UTF-8")?;
        data.to_str().context("工作区目标路径需要有效的 UTF-8")?;
        ensure!(!data.starts_with(&root), "不能在原目录内备份或转换");
        for ancestor in data.ancestors() {
            ensure!(!is_workspace(ancestor)?, "新位置不能嵌套在工作区中");
        }
        let original = source(&root, target.kind)?;
        Ok(Self {
            source: root,
            kind: target.kind,
            original,
            previous: selection(paths)?,
            destination: destination(target.destination(paths))?,
            backup: (target.kind == Kind::Upgrade)
                .then(|| destination(paths.data_dir().join("pre-upgrade-workspace")))
                .transpose()?,
        })
    }

    pub fn destination(&self) -> &Path {
        &self.destination
    }

    /// Only an upgrade needs an additional cold copy. Restore already has
    /// its own immutable source archive.
    pub fn backup(&self) -> Option<&Path> {
        self.backup.as_deref()
    }

    fn check(&self, paths: &WorkspacePaths) -> Result<()> {
        ensure!(
            std::env::var_os("MCB_SESSION").is_none(),
            crate::ClientError::PermissionDenied
        );
        ensure!(
            self.destination.parent() == Some(&paths.data_dir()),
            "本机目录已变化"
        );
        ensure!(
            selection(paths)? == self.previous,
            "默认工作区已变化，请重新选择"
        );
        Ok(())
    }

    /// Build both outputs in private scratch space, verify them and publish
    /// with no replacement. Never open a source SQLite database in the SDK.
    pub fn prepare(&self, paths: &WorkspacePaths, manager: Option<Id>) -> Result<Prepared> {
        self.check(paths)?;
        ensure!(
            source(&self.source, self.kind)? == self.original,
            SetupIssue::RootChanged
        );
        for path in [Some(self.destination()), self.backup()]
            .into_iter()
            .flatten()
        {
            ensure!(
                metadata_if_present(path)?.is_none(),
                SetupIssue::DestinationExists
            );
        }
        let core = installed()?;
        paths.prepare_state()?;
        #[cfg(windows)]
        let _data = mcbtodo_platform::private_file::pin_local_directory(&paths.data_dir(), true)?;
        let _daemon = paths.lock_daemon_state()?;
        self.check(paths)?;
        #[cfg(unix)]
        let staging = tempfile::Builder::new()
            .prefix(".mcb-migration-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir_in(paths.data_dir())?;
        #[cfg(windows)]
        let staging = mcbtodo_platform::private_file::private_tempdir_in(
            &paths.data_dir(),
            ".mcb-migration-",
        )?;
        #[cfg(windows)]
        let _staging = mcbtodo_platform::private_file::private_directory(staging.path())?;
        let old = staging.path().join("old");
        let new = staging.path().join("new");
        let owner = match &self.original {
            Source::Workspace(_, _) => {
                let lock = OwnerLock::acquire_existing(&self.source.join(".mcb"))?;
                copy::workspace(&self.source, &old)?;
                lock.check(&self.source.join(".mcb"))?;
                ensure!(
                    source(&old, self.kind)? == self.original,
                    SetupIssue::RootChanged
                );
                Some(lock)
            }
            Source::Backup(manifest) => {
                let verified: serde_json::Value = read(
                    self.kind,
                    core.workspace_command(paths)
                        .args(["backup", "--verify"])
                        .arg(&self.source),
                )
                .context("无法核验备份。旧版备份需使用原版核心恢复到独立目录，再转换该目录")?;
                ensure!(&verified == manifest, "备份清单已变化");
                None
            }
        };
        let mut cmd = core.workspace_command(paths);
        match self.kind {
            Kind::Upgrade => cmd.arg("upgrade").arg(&old),
            _ => cmd.arg("restore").arg(&self.source),
        };
        cmd.arg(&new);
        if let Some(id) = manager {
            cmd.arg("--manager").arg(id.to_string());
        }
        let report = self.report(&mut cmd)?;
        let review = inspect_copy(paths, &core, &new, report, manager)?;
        self.check(paths)?;
        if let Some(lock) = &owner {
            lock.check(&self.source.join(".mcb"))?;
        }
        if let Some(backup) = self.backup() {
            publish(&old, backup)?;
        }
        publish(&new, self.destination())?;
        Ok(Prepared {
            plan: self.clone(),
            review,
            owner,
        })
    }

    fn report(&self, cmd: &mut Command) -> Result<Report> {
        #[derive(Deserialize)]
        struct Restored {
            snapshot: serde_json::Value,
            head: Cursor,
        }
        #[derive(Deserialize)]
        struct Snapshot {
            cursor: Cursor,
            revisions: usize,
        }
        let report: Report = match &self.original {
            Source::Workspace(id, _) => {
                let report: Report = read(self.kind, cmd)?;
                ensure!(report.source.root == *id, SetupIssue::RootChanged);
                report
            }
            Source::Backup(manifest) => {
                let restored: Restored = read(self.kind, cmd)?;
                ensure!(&restored.snapshot == manifest, "恢复时备份已变化");
                let snapshot: Snapshot = serde_json::from_value(restored.snapshot)?;
                Report {
                    source: snapshot.cursor,
                    head: restored.head,
                    revisions: snapshot.revisions,
                }
            }
        };
        ensure!(
            report.source.root == report.head.root
                && report.source.epoch != report.head.epoch
                && report.source.seq.checked_add(1) == Some(report.head.seq),
            "核心报告的工作区标识、数据版本或历史序号不一致"
        );
        Ok(report)
    }
}

fn publish(from: &Path, to: &Path) -> Result<()> {
    let context = || format!("无法发布 {}，请检查目录并重新选择", to.display());
    #[cfg(unix)]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        let parent = File::open(to.parent().context("缺少迁移目标目录")?)?;
        renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).with_context(context)?;
        parent
            .sync_all()
            .with_context(|| format!("已生成 {}，请检查目录同步状态", to.display()))?;
    }
    #[cfg(windows)]
    mcbtodo_platform::private_file::publish(from, to).with_context(context)?;
    Ok(())
}

fn read<T: DeserializeOwned>(kind: Kind, command: &mut Command) -> Result<T> {
    let data = check_preparation(kind, command.output().context("无法启动本机核心")?)?;
    serde_json::from_slice(&data).context("无法核对核心返回的迁移结果")
}

#[derive(Deserialize)]
struct Report {
    source: Cursor,
    head: Cursor,
    revisions: usize,
}

/// Counts reflect the actual restored access list. A previous session or
/// ordinary grant that remains usable is a failed migration.
pub struct Review {
    pub source: Cursor,
    pub head: Cursor,
    pub revisions: usize,
    pub users: usize,
    pub manager: UserView,
    pub management_grants: usize,
    pub inactive_grants: usize,
    pub closed_sessions: usize,
}

fn inspect_copy(
    paths: &WorkspacePaths,
    core: &InstalledCore,
    root: &Path,
    report: Report,
    manager: Option<Id>,
) -> Result<Review> {
    let command = || {
        let mut cmd = core.workspace_command(paths);
        cmd.arg("--vault").arg(root);
        cmd
    };
    let users: Vec<UserView> = read(Kind::Current, command().args(["user", "list"]))?;
    let grants: Vec<Grant> = read(Kind::Current, command().arg("grants"))?;
    let sessions: Vec<SessionInfo> = read(Kind::Current, command().args(["session", "list"]))?;
    let me: Identity = read(Kind::Current, command().arg("whoami"))?;
    ensure!(
        workspace_id(root)? == report.head.root && me.cursor == report.head,
        SetupIssue::RootChanged
    );
    ensure!(
        me.user.owner
            && me.session.is_none()
            && me.scope == report.head.root
            && me.rights.contains(&Right::Manage)
            && users.contains(&me.user)
            && manager.is_none_or(|id| me.user.id == id),
        "无法核对本机根管理员"
    );
    ensure!(
        sessions.iter().all(|session| session.closed),
        "发现仍有效的旧会话，已停止切换"
    );
    ensure!(
        grants.iter().all(|grant| grant.revoked
            || grant.scope == report.head.root
                && grant.rights.contains(&Right::Manage)
                && Right::valid_set(&grant.rights, true)),
        "发现仍有效的普通授权，已停止切换"
    );
    let management_grants = grants.iter().filter(|g| !g.revoked).count();
    ensure!(management_grants != 0, "没有有效根管理授权");
    Ok(Review {
        source: report.source,
        head: report.head,
        revisions: report.revisions,
        users: users.len(),
        manager: me.user,
        management_grants,
        inactive_grants: grants.len() - management_grants,
        closed_sessions: sessions.len(),
    })
}

/// A prepared migration is retryable without re-import. While the review
/// is visible the original owner lock prevents the two roots diverging.
pub struct Prepared {
    plan: Migration,
    review: Review,
    owner: Option<OwnerLock>,
}

impl Prepared {
    pub fn review(&self) -> &Review {
        &self.review
    }

    pub fn target(&self) -> Target {
        Target {
            root: self.plan.destination.clone(),
            kind: Kind::Current,
            preserved: None,
        }
    }

    pub fn connect(
        &self,
        paths: &WorkspacePaths,
        zone: Tz,
        date: Option<NaiveDate>,
    ) -> Result<Desk> {
        self.connect_as(paths, zone, date, super::super::Frontend::Desktop)
    }

    /// Confirm the prepared generation without changing the terminal input identity.
    #[cfg(target_os = "linux")]
    pub fn connect_terminal(
        &self,
        paths: &WorkspacePaths,
        zone: Tz,
        date: Option<NaiveDate>,
    ) -> Result<Desk> {
        self.connect_as(paths, zone, date, super::super::Frontend::Terminal)
    }

    fn connect_as(
        &self,
        paths: &WorkspacePaths,
        zone: Tz,
        date: Option<NaiveDate>,
        frontend: super::super::Frontend,
    ) -> Result<Desk> {
        self.plan.check(paths)?;
        let root = self.plan.destination();
        ensure!(
            workspace_id(root)? == self.review.head.root,
            SetupIssue::RootChanged
        );
        if let Some(owner) = &self.owner {
            owner.check(&self.plan.source.join(".mcb"))?;
        }
        let core = installed()?;
        let head: Cursor = read(
            Kind::Current,
            core.workspace_command(paths)
                .arg("--vault")
                .arg(root)
                .args(["workspace", "head"]),
        )?;
        ensure!(head == self.review.head, SetupIssue::RootChanged);
        self.select_after(paths, || {
            let desk =
                Desk::connect_interactive(paths, root.to_owned(), zone, date, None, frontend)?;
            ensure!(desk.view.cursor == head, SetupIssue::RootChanged);
            ensure!(
                desk.is_owner()
                    && desk.user_id() == self.review.manager.id
                    && desk.session_id().is_none()
                    && desk.has_right(Right::Manage),
                crate::ClientError::PermissionDenied
            );
            #[cfg(target_os = "linux")]
            desk.verify_member_launch()?;
            Ok(desk)
        })
    }

    fn select_after<T>(
        &self,
        paths: &WorkspacePaths,
        open: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        open_selected(
            paths,
            self.plan.destination(),
            self.review.head.root,
            self.plan.previous.as_deref(),
            open,
        )
    }
}

/// An owner may also reopen a published copy after closing the wizard.
/// Both paths must use the same snapshot and a verified explicit root.
pub(super) fn open_selected<T>(
    paths: &WorkspacePaths,
    destination: &Path,
    root: Id,
    previous: Option<&str>,
    open: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let file = paths.state_dir().join("workspace.json");
    let path = destination.canonicalize()?;
    let text = path.to_str().context("工作区选择路径需要有效的 UTF-8")?;
    let selected = serde_json::to_string(&serde_json::json!({"path": text, "root": root}))?;
    let publish = || -> Result<()> {
        ensure!(workspace_id(&path)? == root, SetupIssue::RootChanged);
        paths.compare_write_state(&file, previous, selected.as_bytes())
    };
    let current = location::resolve(paths, None);
    if previous.is_some() && current.as_deref().ok() == Some(path.as_path()) {
        let result = open()?;
        ensure!(
            selection(paths)?.as_deref() == previous,
            SetupIssue::RootChanged
        );
        return Ok(result);
    }
    // A managed login unit resolves the remembered root before it starts.
    // A stale default must be replaced first. Do not keep a window or undo
    // a concurrent selection made while the service was starting.
    #[cfg(target_os = "linux")]
    if let Some(before) = previous
        && current.is_err()
    {
        publish()?;
        let result = open();
        ensure!(
            selection(paths)?.as_deref() == Some(selected.as_str()),
            SetupIssue::RootChanged
        );
        if result.is_err() {
            paths
                .compare_write_state(&file, Some(&selected), before.as_bytes())
                .context("未能恢复原选择，请检查当前默认工作区")?;
        }
        return result;
    }
    let result = open()?;
    publish()?;
    Ok(result)
}
#[cfg(test)]
mod tests;
