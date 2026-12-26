//! Device-local ceilings for outbound Scope Shell turns. They do not grant
//! workspace rights, govern other Users, or alter MCP and worker policies.
use super::{Desk, Id, Right, split};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};

#[cfg(all(target_os = "linux", feature = "native-agent"))]
mod root;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentCapability {
    Send,
    Focus,
    Draft,
    Tools,
}

impl AgentCapability {
    pub const ALL: [Self; 4] = [Self::Send, Self::Focus, Self::Draft, Self::Tools];

    fn name(self) -> &'static str {
        match self {
            Self::Send => "send",
            Self::Focus => "focus",
            Self::Draft => "draft",
            Self::Tools => "tools",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rules {
    // A disable followed by re-enable must not revive an old approval.
    revision: Id,
    block_send: bool,
    block_focus: bool,
    block_draft: bool,
    block_tools: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trusted_root: Option<RootTrust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cli: Option<CliMode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum CliMode {
    Read,
    Write,
}

// Keep the binding opaque to other platforms and SDKs without native agents.
// Updating a different switch must preserve it but never activate it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RootTrust {
    id: Id,
    path: std::path::PathBuf,
    device: u64,
    inode: u64,
}

impl Rules {
    fn switches(&self) -> [bool; 4] {
        [
            !self.block_send,
            !self.block_focus,
            !self.block_draft,
            !self.block_tools,
        ]
    }

    fn denied(&mut self, cap: AgentCapability) -> &mut bool {
        match cap {
            AgentCapability::Send => &mut self.block_send,
            AgentCapability::Focus => &mut self.block_focus,
            AgentCapability::Draft => &mut self.block_draft,
            AgentCapability::Tools => &mut self.block_tools,
        }
    }
}

/// Effective projection for display. Dispatch always reloads the local rules
/// and the resident's identity before sending a prompt or honoring an approval.
#[derive(Clone, Copy, Debug)]
pub struct AgentAccess {
    pub send: bool,
    pub focus: bool,
    pub draft: bool,
    pub tools: bool,
    switches: Option<[bool; 4]>,
    pub(in crate::desk) revision: Id,
}

impl AgentAccess {
    /// A switch reflects only the device setting. Its parent or the resident
    /// may still deny the action.
    pub fn enabled(self, cap: AgentCapability) -> Option<bool> {
        self.switches.map(|flags| flags[cap as usize])
    }

    pub fn blocked(self, focus: bool) -> Option<&'static str> {
        let Some(send) = self.enabled(AgentCapability::Send) else {
            return Some("无法核实本机 Agent 权限，已停止外发。");
        };
        if !send {
            Some("此范围已关闭向 Agent 发送消息，请检查「能力与权限」。")
        } else if !self.send {
            Some("没有当前范围的读取权限，未发送。")
        } else if focus && !self.focus {
            Some("此范围已关闭工作附件，请移除附件或检查「能力与权限」。")
        } else {
            None
        }
    }
}

impl Desk {
    fn agent_rules_path(&self) -> Result<std::path::PathBuf> {
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let cursor = &self.view.cursor;
        Ok(paths.state_dir().join(format!(
            "agent-access-{}-{}-{}-{}.json",
            cursor.root,
            cursor.epoch,
            self.user_id(),
            self.scope
        )))
    }

    fn read_agent_rules(&self) -> Result<(Rules, Option<String>)> {
        let path = self.agent_rules_path()?;
        match self
            .paths
            .as_ref()
            .context("请先打开工作区")?
            .read_state_file(&path)
        {
            Ok(data) => {
                let rules: Rules =
                    serde_json::from_str(&data).context("本机 Agent 权限文件无效，已停止外发")?;
                ensure!(
                    !rules.revision.is_nil(),
                    "本机 Agent 权限版本无效，已停止外发"
                );
                Ok((rules, Some(data)))
            }
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                Ok((Rules::default(), None))
            }
            Err(_) => bail!("无法读取本机 Agent 权限，已停止外发"),
        }
    }

    pub(super) fn device_rules(&self) -> Option<Rules> {
        self.read_agent_rules().ok().map(|(rules, _)| rules)
    }

    pub fn refresh_agent_access(&mut self) -> bool {
        let next = self.device_rules();
        let changed = self.agent_rules != next;
        self.agent_rules = next;
        changed
    }

    fn effective(
        &self,
        rules: Option<&Rules>,
        rights: &std::collections::BTreeSet<Right>,
    ) -> AgentAccess {
        let send = rights.contains(&Right::Read) && rules.is_some_and(|r| !r.block_send);
        let focus = send && rules.is_some_and(|r| !r.block_focus);
        let draft =
            focus && rights.contains(&Right::Draft) && rules.is_some_and(|r| !r.block_draft);
        let tools = send
            && rights.contains(&Right::Tool)
            && rules.is_some_and(|r| !r.block_tools)
            && matches!(self.agent_name(), "opencode" | "codex")
            && matches!(self.active_model(), Some((_, false)));
        AgentAccess {
            send,
            focus,
            draft,
            tools,
            switches: rules.map(Rules::switches),
            revision: rules.map_or(Id::nil(), |r| r.revision),
        }
    }

    pub fn agent_access(&self) -> AgentAccess {
        self.effective(self.agent_rules.as_ref(), &self.rights)
    }

    /// A local preference never mutates the Vault. Compare with the exact
    /// snapshot shown before changing even one switch.
    pub fn set_agent_capability(&mut self, cap: AgentCapability, enabled: bool) -> Result<()> {
        self.identity()?;
        self.update_agent_rules(|rules| {
            *rules.denied(cap) = !enabled;
        })
    }

    fn update_agent_rules(&mut self, edit: impl FnOnce(&mut Rules)) -> Result<()> {
        let (mut rules, source) = self.read_agent_rules()?;
        ensure!(
            Some(&rules) == self.agent_rules.as_ref(),
            "权限已在其他会话更改，请重新核对"
        );
        edit(&mut rules);
        if Some(&rules) == self.agent_rules.as_ref() {
            return Ok(());
        }
        rules.revision = Id::new_v4();
        self.paths
            .as_ref()
            .context("请先打开工作区")?
            .compare_write_state(
                &self.agent_rules_path()?,
                source.as_deref(),
                &serde_json::to_vec(&rules)?,
            )?;
        self.agent_rules = Some(rules);
        Ok(())
    }

    pub(super) fn agent_access_command(&mut self, arg: &str) -> Result<()> {
        if !arg.is_empty() {
            let (name, choice) = split(arg);
            let cap = AgentCapability::ALL
                .into_iter()
                .find(|cap| cap.name() == name)
                .context("使用 /agent-access send|focus|draft|tools on|off")?;
            let enable = match choice {
                "on" => true,
                "off" => false,
                _ => bail!("请指定 on 或 off"),
            };
            self.set_agent_capability(cap, enable)?;
        }
        let info = self.identity()?;
        self.refresh_agent_access();
        let access = self.effective(self.agent_rules.as_ref(), &info.rights);
        let mut message = format!(
            "{} · {} · 本机 Agent 设置",
            self.user_name(),
            self.scope_label()
        );
        for cap in AgentCapability::ALL {
            let enabled = access
                .enabled(cap)
                .context("无法读取本机 Agent 权限，已停止外发")?;
            message.push_str(&format!(
                "\n{} {}",
                cap.name(),
                if enabled { "on" } else { "off" }
            ));
            let reason = match cap {
                AgentCapability::Draft if !info.rights.contains(&Right::Draft) => " · 未获草拟权限",
                AgentCapability::Tools if !info.rights.contains(&Right::Tool) => {
                    " · 未获工具审批权限"
                }
                AgentCapability::Focus | AgentCapability::Tools if !access.send => " · 外发已关闭",
                AgentCapability::Draft if !access.focus => " · 需要允许附加工作",
                AgentCapability::Tools if enabled && !access.tools => " · 当前连接不可用",
                _ => "",
            };
            message.push_str(reason);
        }
        message.push_str("\n仅限制你在当前范围的 Agent。每次审批请求都需单独确认。");
        self.say(message);
        Ok(())
    }

    pub(super) fn authorize_agent(&self, focus: bool) -> Result<AgentAccess> {
        let identity = self.identity()?;
        ensure!(
            !focus || identity.cursor == self.view.cursor,
            "工作区已更新，请核对所选工作后重试"
        );
        let (rules, _) = self.read_agent_rules()?;
        let access = self.effective(Some(&rules), &identity.rights);
        if let Some(reason) = access.blocked(focus) {
            bail!(reason);
        }
        Ok(access)
    }

    pub(super) fn check_agent_rules(&self, started: AgentAccess) -> Result<()> {
        let (rules, _) = self.read_agent_rules()?;
        ensure!(
            started.revision == rules.revision
                && self.agent_rules.as_ref().and_then(|r| r.cli) == rules.cli
                && started.switches == Some(rules.switches())
                && self
                    .agent_rules
                    .as_ref()
                    .and_then(|r| r.trusted_root.as_ref())
                    == rules.trusted_root.as_ref(),
            "本机 Agent 权限已变化，本轮已停止。已发出的内容和已运行的工具无法撤回。"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::{Cursor, access::UserView as User, service::View};
    use mcbtodo_platform::WorkspacePaths;

    #[test]
    fn device_rules_are_private_fail_closed_and_never_expand_workspace_authority() -> Result<()> {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().to_owned());
        let mut desk = Desk::from_view(
            paths.socket_path(),
            paths.vault_root(),
            chrono_tz::UTC,
            None,
            View {
                cursor: Cursor {
                    root: Id::new_v4(),
                    epoch: Id::new_v4(),
                    seq: 1,
                    digest: "head".into(),
                },
                date: "2026-12-19".parse()?,
                timezone: "UTC".into(),
                rows: Vec::new(),
            },
        );
        desk.user = Some(User {
            id: Id::new_v4(),
            name: "reader".into(),
            owner: false,
        });
        desk.rights = [Right::Read].into();
        desk.paths = Some(paths.clone());
        desk.refresh_agent_access();
        let original = desk.agent_access();
        assert!(original.send && original.focus && !original.draft && !original.tools);
        let path = desk.agent_rules_path()?;
        let rules = Rules {
            revision: Id::new_v4(),
            block_send: true,
            ..Default::default()
        };
        paths.compare_write_state(&path, None, &serde_json::to_vec(&rules)?)?;
        assert!(desk.check_agent_rules(original).is_err());
        assert!(desk.refresh_agent_access());
        assert!(!desk.agent_access().send && !desk.agent_access().focus);
        let mut other = desk.clone();
        other.scope = Id::new_v4();
        assert!(other.refresh_agent_access() && other.agent_access().send);
        let mut other = desk.clone();
        other.user.as_mut().unwrap().id = Id::new_v4();
        assert!(other.refresh_agent_access() && other.agent_access().send);
        let mut restored = desk.clone();
        std::sync::Arc::make_mut(&mut restored.view).cursor.epoch = Id::new_v4();
        assert!(restored.refresh_agent_access() && restored.agent_access().send);
        std::fs::write(&path, b"not-json")?;
        assert!(desk.refresh_agent_access());
        let broken = desk.agent_access();
        assert!(broken.blocked(false).is_some());
        assert_eq!(broken.enabled(AgentCapability::Send), None);
        assert!(!broken.send && !broken.focus && !broken.draft && !broken.tools);
        Ok(())
    }
}
