//! A device grant for one owner and one physical Vault. The root and epoch
//! are part of the rules key. The grant never comes from a file in the Vault.
use super::{AgentAccess, CliMode, Desk, Id, Right, RootTrust};
use anyhow::{Context, Result, bail, ensure};
use mcbtodo_platform::workspace::manifest::workspace_id;
use rustix::fs::{Mode, OFlags, open};
use std::{
    fs::File,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::PathBuf,
};

const NOTICE: &str = "请先核对 Vault 内容。授权后，Codex 和 OpenCode 每轮在 /work 读取根目录的只读副本，包括 AGENTS.md、.agents/skills 和普通文件，屏蔽 .mcb。即使未附加当前工作，文件内容也可能发往模型服务。";
const CHANGED: &str =
    "Vault 根目录已变化，未授权新位置。请先用 /agent-root off 撤销，核对目录后再决定是否信任。";

impl RootTrust {
    /// Keep the verified descriptor for the launcher. Reopening a path after
    /// checking its inode would let a concurrent rename change the source.
    fn open(desk: &Desk, id: Id) -> Result<(Self, File)> {
        let path = desk.root.canonicalize().context("无法定位 Vault 根目录")?;
        let paths = desk.paths.as_ref().context("请先打开工作区")?;
        ensure!(
            !paths.state_dir().canonicalize()?.starts_with(&path),
            "Vault 包含本机状态目录，不能交给 Agent"
        );
        let file = File::from(open(
            &path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::empty(),
        )?);
        let metadata = file.metadata()?;
        let handle = PathBuf::from(format!("/proc/self/fd/{}", file.as_raw_fd()));
        ensure!(
            !id.is_nil()
                && handle.canonicalize()? == path
                && workspace_id(&handle)? == desk.view.cursor.root,
            CHANGED
        );
        Ok((
            Self {
                id,
                path,
                device: metadata.dev(),
                inode: metadata.ino(),
            },
            file,
        ))
    }

    fn verified(&self, desk: &Desk) -> Result<File> {
        let (current, file) = Self::open(desk, self.id)?;
        ensure!(*self == current, CHANGED);
        Ok(file)
    }
}

impl Desk {
    // A single, explicitly selected Markdown attachment does not grant access
    // to the root. Never use this descriptor for an agent mount.
    pub(in crate::desk) fn skill_source(&self) -> Result<File> {
        ensure!(
            self.is_owner() && self.session_id().is_none(),
            "仅本机库主可附加 Vault 技能"
        );
        let info = self.identity()?;
        ensure!(
            info.user.owner && info.session.is_none(),
            "请重新核对工作区所有者身份"
        );
        if let Some(grant) = self.root_preference() {
            return grant.verified(self);
        }
        Ok(RootTrust::open(self, Id::new_v4())?.1)
    }

    fn root_owner(&self) -> bool {
        self.scope == self.view.cursor.root && self.is_owner() && self.session_id().is_none()
    }

    fn require_root_owner(&self) -> Result<()> {
        ensure!(self.root_owner(), "仅本机所有者可在根范围设置信任");
        // The bound session also checks the user, root, epoch and scope.
        let info = self.identity()?;
        ensure!(
            info.user.owner && info.session.is_none() && info.rights.contains(&Right::Read),
            "未能核对工作区所有者身份"
        );
        Ok(())
    }

    fn root_preference(&self) -> Option<&RootTrust> {
        self.agent_rules.as_ref()?.trusted_root.as_ref()
    }

    pub(in crate::desk) fn root_hint(&self) -> &'static str {
        if !self.root_owner() {
            return "";
        }
        match self.root_preference() {
            Some(grant)
                if self.accepted_root == Some(grant.id) && self.cli_preference().is_some() =>
            {
                " 已信任 Vault 文件并配置原生 CLI。日程和文件内容可能发往模型。用 /agent-cli 核对。"
            }
            Some(grant) if self.accepted_root == Some(grant.id) => {
                " 当前可读取 Vault 根目录的只读副本，文件内容可能发往模型。用 /agent-root off 关闭。"
            }
            Some(_) => " 本窗口尚未确认目录访问，请用 /agent-root 核对。",
            None => " 用 /agent-root 查看工作目录与信任设置。",
        }
    }

    pub(in crate::desk) fn load_root_preference(&mut self) {
        if self.root_owner() {
            self.accepted_root = self.root_preference().map(|r| r.id);
        }
    }

    fn desktop_permissions(&mut self) -> Result<bool> {
        if !self.capture_feedback || self.frontend != crate::desk::Frontend::Desktop {
            return Ok(false);
        }
        let path = self.root.canonicalize()?;
        let (files, cli) = if let Some(grant) = self.root_preference() {
            grant.verified(self)?;
            let cli = match self.cli_preference() {
                None => "关闭",
                Some(CliMode::Read) => "仅查询",
                Some(CliMode::Write) => "查询，逐次审批写入",
            };
            if self.accepted_root == Some(grant.id) {
                ("只读", cli)
            } else {
                ("此窗口尚未确认", "此窗口未启用")
            }
        } else {
            ("关闭", "关闭")
        };
        let hint =
            if self.cli_preference().is_some() && self.cli_access(self.agent_access()).is_none() {
                "需选择本机模型服务并允许附上工作与使用工具。"
            } else {
                ""
            };
        self.say(format!(
            "{}\n文件访问{files} · CLI {cli}。{hint}已授权的文件与日程可能发往模型。",
            path.display()
        ));
        Ok(true)
    }

    fn cli_preference(&self) -> Option<CliMode> {
        self.root_preference()?;
        self.agent_rules.as_ref()?.cli
    }

    pub(in crate::desk) fn cli_access(&self, access: AgentAccess) -> Option<bool> {
        let grant = self.root_preference()?;
        if !self.root_owner()
            || self.agent_project().is_some()
            || self.agent_is_acp()
            || self.accepted_root != Some(grant.id)
            || !access.send
            || !access.tools
            || !access.focus
        {
            return None;
        }
        self.cli_preference().map(|mode| mode == CliMode::Write)
    }

    fn set_cli(&mut self, mode: Option<CliMode>) -> Result<()> {
        ensure!(!self.agent_running() || mode.is_none(), "请先停止当前回复");
        let mut grant = self
            .root_preference()
            .context("请先核对 /agent-root 并信任当前 Vault")?
            .clone();
        if mode.is_some() {
            grant.verified(self)?;
        }
        // Rotating the grant also isolates native history. An older window
        // must not silently consent to a different CLI permission.
        if self.cli_preference() != mode {
            grant.id = Id::new_v4();
        }
        let id = grant.id;
        self.update_agent_rules(|rules| {
            rules.trusted_root = Some(grant);
            rules.cli = mode;
        })?;
        self.accepted_root = Some(id);
        Ok(())
    }

    pub(in crate::desk) fn agent_cli_command(&mut self, arg: &str) -> Result<()> {
        if arg.is_empty() && !self.root_owner() {
            self.say("原生 CLI 已关闭。仅本机所有者可在根范围开启。");
            return Ok(());
        }
        self.require_root_owner()?;
        match arg {
            "" => {
                self.refresh_agent_access();
            }
            "read" => self.set_cli(Some(CliMode::Read))?,
            "write" => self.set_cli(Some(CliMode::Write))?,
            "off" if self.root_preference().is_none() => {}
            "off" => self.set_cli(None)?,
            _ => bail!("使用 /agent-cli 查看状态，read 只读，write 逐次批准变更，off 关闭"),
        }
        self.agent_rules
            .as_ref()
            .context("无法核对本机 Agent 权限")?;
        if self.desktop_permissions()? {
            return Ok(());
        }
        let description = match self.cli_preference() {
            None => "原生 CLI 已关闭。先用 /agent-root 核对文件授权。".to_owned(),
            Some(mode) => {
                let grant = self.root_preference().unwrap();
                grant.verified(self)?;
                let state = if self.accepted_root != Some(grant.id) {
                    "本窗口未确认，请输入对应的 /agent-cli read 或 /agent-cli write。"
                } else if self.cli_access(self.agent_access()).is_none() {
                    "当前未连接。请选择本机模型服务的 Codex 或 OpenCode，并开启当前工作和工具权限。"
                } else {
                    "当前可用。"
                };
                let label = match mode {
                    CliMode::Read => "只读",
                    CliMode::Write => "读写，每次写入须批准",
                };
                format!(
                    "原生 CLI 已设置为{label}。{state}\n库 {:?} · {} · {}。附上工作时只读。",
                    grant.path,
                    self.scope_label(),
                    self.zone.name()
                )
            }
        };
        self.say(format!("{description}\n/agent-cli read 允许查询，/agent-cli write 可申请写入，/agent-cli off 关闭。可见日程、依赖及计划可能随请求发往模型。"));
        Ok(())
    }

    fn trust_root(&mut self) -> Result<()> {
        ensure!(!self.agent_running(), "请先停止当前回复再信任 Vault");
        let grant = if let Some(saved) = self.root_preference() {
            ensure!(
                self.cli_preference().is_none() || self.accepted_root == Some(saved.id),
                "其他窗口已启用 CLI，请用 /agent-cli 核对并确认模式，或 /agent-cli off 关闭"
            );
            saved.verified(self)?;
            saved.clone()
        } else {
            RootTrust::open(self, Id::new_v4())?.0
        };
        let id = grant.id;
        self.update_agent_rules(|rules| rules.trusted_root = Some(grant))?;
        self.accepted_root = Some(id);
        Ok(())
    }

    fn revoke_root(&mut self) -> Result<()> {
        // Revocation must also work when the original directory disappeared.
        self.update_agent_rules(|rules| {
            rules.trusted_root = None;
            rules.cli = None;
        })?;
        self.accepted_root = None;
        Ok(())
    }

    pub(in crate::desk) fn agent_root_command(&mut self, arg: &str) -> Result<()> {
        if arg.is_empty() && !self.root_owner() {
            self.say(
                "Vault 根目录访问已关闭，/work 使用独立目录。仅本机所有者可在根范围设置信任。",
            );
            return Ok(());
        }
        self.require_root_owner()?;
        match arg {
            "" => {
                self.refresh_agent_access();
            }
            "trust" => self.trust_root()?,
            "off" => self.revoke_root()?,
            _ => bail!("使用 /agent-root 查看状态，trust 开启，off 关闭"),
        }
        self.agent_rules
            .as_ref()
            .context("无法读取本机 Agent 权限，已停止外发")?;
        if self.desktop_permissions()? {
            return Ok(());
        }
        let message = if let Some(grant) = self.root_preference() {
            grant.verified(self)?;
            if self.accepted_root != Some(grant.id) {
                format!(
                    "本机已开启，本窗口尚未确认 {:?}。\n{NOTICE}\n本窗口使用前请输入 /agent-root trust，撤销请用 /agent-root off。",
                    grant.path
                )
            } else {
                format!(
                    "本机已开启 Vault 根目录访问，/work 对应 {:?}。\n{NOTICE}\n用 /agent-root off 撤销，已发送的内容无法收回。",
                    grant.path
                )
            }
        } else if arg == "off" {
            "本机已关闭 Vault 根目录访问，/work 使用独立目录。已发送的内容无法收回。".to_owned()
        } else {
            format!(
                "本机已关闭 Vault 根目录访问，/work 使用独立目录。\n当前 Vault {:?}\n{NOTICE}\n确认后输入 /agent-root trust。",
                self.root.canonicalize()?
            )
        };
        let cli = match self.cli_preference() {
            Some(CliMode::Write) => "可查询，写入须逐次批准",
            Some(CliMode::Read) => "只读",
            None => "关闭",
        };
        self.say(format!(
            "{message}\n原生 CLI 设置为{cli}。用 /agent-cli 核对。"
        ));
        Ok(())
    }

    pub(in crate::desk) fn trusted_agent_root(
        &self,
        access: AgentAccess,
    ) -> Result<Option<(Id, File)>> {
        if !self.root_owner() {
            return Ok(None);
        }
        self.check_agent_rules(access)?;
        let Some(grant) = self.root_preference() else {
            return Ok(None);
        };
        ensure!(
            access.send && self.accepted_root == Some(grant.id),
            "本窗口尚未确认当前 Vault 的根目录访问，请用 /agent-root 核对"
        );
        self.require_root_owner()?;
        Ok(Some((grant.id, grant.verified(self)?)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::{Cursor, access::UserView as User, service::View};
    use mcbtodo_platform::{
        WorkspacePaths,
        workspace::manifest::{CURRENT_CONTRACT, manifest_for},
    };
    use mcbtodo_protocol::workspace::Access;
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    fn vault(path: &Path, id: Id) -> Result<()> {
        fs::create_dir_all(path.join(".mcb"))?;
        fs::write(
            path.join(".mcb/manifest.toml"),
            manifest_for(id, CURRENT_CONTRACT),
        )?;
        Ok(())
    }

    fn owner(home: &Path) -> Result<Desk> {
        let paths = WorkspacePaths::from_home(home.to_owned());
        paths.prepare_state()?;
        let root = Id::new_v4();
        vault(&paths.vault_root(), root)?;
        let mut desk = Desk::from_view(
            paths.socket_path(),
            paths.vault_root(),
            chrono_tz::UTC,
            None,
            View {
                cursor: Cursor {
                    root,
                    epoch: Id::new_v4(),
                    seq: 1,
                    digest: "test".into(),
                },
                date: "2026-12-21".parse()?,
                timezone: "UTC".into(),
                rows: vec![],
            },
        );
        desk.paths = Some(paths);
        desk.user = Some(User {
            id: Id::new_v4(),
            name: "owner".into(),
            owner: true,
        });
        Ok(desk)
    }

    #[test]
    fn a_polled_grant_is_not_consent_and_off_invalidates_active_turns() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut desk = owner(home.path())?;
        let mut window = desk.independent_view();
        let isolated = window.agent_access();
        assert!(desk.trusted_agent_root(isolated)?.is_none());
        desk.trust_root()?;
        let first = desk.accepted_root.unwrap();
        let active = desk.agent_access();
        assert!(window.check_agent_rules(isolated).is_err());
        assert!(window.trust_root().is_err(), "stale preference");
        assert!(window.refresh_agent_access());
        assert!(window.trusted_agent_root(window.agent_access()).is_err());
        assert_eq!(window.accepted_root, None);
        window.trust_root()?;
        assert_eq!(window.accepted_root, Some(first));
        assert_eq!(window.agent_access().revision, active.revision);
        let mut fresh = desk.clone();
        fresh.accepted_root = None;
        fresh.load_root_preference();
        assert_eq!(fresh.accepted_root, Some(first));
        desk.revoke_root()?;
        assert!(window.check_agent_rules(active).is_err());
        assert!(desk.trusted_agent_root(desk.agent_access())?.is_none());
        let settings = fs::read_to_string(desk.agent_rules_path()?)?;
        assert!(!settings.contains("trusted_root"));
        desk.trust_root()?;
        assert_ne!(desk.accepted_root, Some(first));
        assert!(window.refresh_agent_access());
        assert!(window.trusted_agent_root(window.agent_access()).is_err());
        assert!(window.check_agent_rules(active).is_err());
        Ok(())
    }

    #[test]
    fn existing_device_limits_and_root_consent_are_independent() -> Result<()> {
        use super::super::AgentCapability;
        let home = tempfile::tempdir()?;
        let mut desk = owner(home.path())?;
        let path = desk.agent_rules_path()?;
        let legacy = serde_json::json!({
            "revision":Id::new_v4(),
            "block_send":false, "block_focus":true, "block_draft":false, "block_tools":true
        });
        desk.paths.as_ref().unwrap().compare_write_state(
            &path,
            None,
            &serde_json::to_vec(&legacy)?,
        )?;
        assert!(desk.refresh_agent_access());
        assert!(desk.root_preference().is_none());
        desk.trust_root()?;
        let active = desk.agent_access();
        assert!(active.send && !active.focus && !active.draft && !active.tools);
        assert_eq!(
            AgentCapability::ALL.map(|c| active.enabled(c)),
            [Some(true), Some(false), Some(true), Some(false)]
        );
        let trust = desk.root_preference().cloned();
        desk.update_agent_rules(|r| r.block_send = true)?;
        assert!(desk.check_agent_rules(active).is_err());
        assert_eq!(desk.root_preference(), trust.as_ref());
        desk.revoke_root()?;
        assert!(!desk.agent_access().send);
        assert!(!fs::read_to_string(path)?.contains("trusted_root"));
        Ok(())
    }

    #[test]
    fn only_local_owner_at_root_can_request_mount_and_commands_are_ephemeral() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut desk = owner(home.path())?;
        desk.trust_root()?;
        let mut delegated = desk.clone();
        let (bytes, _) = Access::issue(&desk.view.cursor, Id::new_v4(), desk.scope);
        let ticket = home.path().join("test-ticket");
        fs::write(&ticket, bytes)?;
        fs::set_permissions(&ticket, fs::Permissions::from_mode(0o600))?;
        delegated.access = Access::from_file(&ticket, "shell")?;
        let mut child = desk.clone();
        child.scope = Id::new_v4();
        let mut other = desk.clone();
        other.user.as_mut().unwrap().owner = false;
        for mut restricted in [child, other, delegated] {
            assert!(!restricted.root_owner());
            assert!(
                restricted
                    .trusted_agent_root(restricted.agent_access())?
                    .is_none()
            );
            restricted.send("/agent-root")?;
            assert!(restricted.messages.last().unwrap().text.contains("关闭"));
            assert_eq!(restricted.conversations()[0].count, 0);
            assert!(restricted.send("/agent-root trust").is_err());
            assert!(restricted.send("/agent-root off").is_err());
        }
        // Even a cached local owner must prove a live binding before launch.
        assert!(desk.trusted_agent_root(desk.agent_access()).is_err());
        let mut restored = desk.clone();
        std::sync::Arc::make_mut(&mut restored.view).cursor.epoch = Id::new_v4();
        assert!(restored.refresh_agent_access());
        assert!(restored.root_preference().is_none());
        Ok(())
    }

    #[test]
    fn replacement_with_identical_manifest_cannot_reuse_an_approved_directory() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut desk = owner(home.path())?;
        desk.trust_root()?;
        let trust = desk.root_preference().unwrap().clone();
        let pinned = trust.verified(&desk)?;
        let old = home.path().join("moved");
        fs::rename(&desk.root, &old)?;
        vault(&desk.root, desk.view.cursor.root)?;
        assert_eq!(pinned.metadata()?.ino(), fs::metadata(&old)?.ino());
        assert!(trust.verified(&desk).is_err());
        assert!(desk.trust_root().is_err());
        desk.root = old;
        assert!(trust.verified(&desk).is_err(), "same inode, different path");
        desk.revoke_root()?;
        assert!(desk.root_preference().is_none());
        Ok(())
    }
    #[test]
    fn cli_requires_its_own_consent_and_every_grant_is_isolated() -> Result<()> {
        let home = tempfile::tempdir()?;
        let mut desk = owner(home.path())?;
        assert!(desk.set_cli(Some(CliMode::Read)).is_err());
        desk.trust_root()?;
        let mut window = desk.clone();
        let mut access = desk.agent_access();
        access.tools = true;
        assert_eq!(desk.cli_access(access), None);
        let original = desk.accepted_root;
        desk.set_cli(Some(CliMode::Read))?;
        assert_ne!(desk.accepted_root, original);
        assert_eq!(desk.cli_access(access), Some(false));
        assert!(window.refresh_agent_access());
        assert_eq!(window.cli_access(access), None);
        assert!(window.trust_root().is_err());
        let read = desk.accepted_root;
        desk.set_cli(Some(CliMode::Write))?;
        assert_ne!(desk.accepted_root, read);
        assert_eq!(desk.cli_access(access), Some(true));
        access.focus = false;
        assert_eq!(desk.cli_access(access), None);
        access.focus = true;
        access.tools = false;
        assert_eq!(desk.cli_access(access), None);
        desk.revoke_root()?;
        desk.trust_root()?;
        assert!(desk.cli_preference().is_none());
        Ok(())
    }
}
