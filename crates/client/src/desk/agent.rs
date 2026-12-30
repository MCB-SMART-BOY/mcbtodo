//! Scope Shell inputs. Native programs own their threads. Only Desk can bind
//! suggestions to the observed work and ask the resident to publish a draft.
pub(super) mod attachments;
mod control;
mod failure;
pub use attachments::{ImageUnsupported, TurnAttachment};
mod project;
pub use project::AgentProject;
#[cfg(all(target_os = "linux", feature = "native-agent"))]
mod resource;
#[cfg(all(target_os = "linux", feature = "native-agent"))]
pub use resource::ResourceTurn;
mod skills;
pub use control::{
    AgentApproval, AgentOption, AgentQuestion, AgentQuestions, AgentTurnInfo, Quota, Supplement,
    TokenUsage, TurnMetrics,
};
pub(super) use control::{Control, QuestionReply};
pub use skills::{AgentProgram, VaultSkill};
#[cfg(all(target_os = "linux", feature = "native-agent"))]
pub(super) mod background;
#[cfg(all(target_os = "linux", feature = "native-agent"))]
mod codex;
#[cfg(all(target_os = "linux", feature = "native-agent"))]
mod native;
#[cfg(all(target_os = "linux", feature = "native-agent"))]
mod opencode;
use super::Message;
use super::{AgentSelection, Desk, FocusEdit, PlanRequest, Tool, split};
#[cfg_attr(
    not(all(target_os = "linux", feature = "native-agent")),
    allow(dead_code)
)]
mod selection;
use anyhow::{Context, Result, ensure};
use selection::Choice;
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, fmt, path::PathBuf, sync::Arc};

#[cfg(all(target_os = "linux", feature = "native-agent"))]
mod process;
#[cfg(all(target_os = "linux", feature = "native-agent"))]
mod programs;
#[cfg(any(test, all(target_os = "linux", feature = "native-agent")))]
mod stream;
#[cfg(test)]
mod tests;

const LIMIT: usize = 64 * 1024;
const FILE: &str = "shell-agents.toml";

/// Evidence about a single question, independent of storage or publication.
/// The first successful write of prompt bytes makes a replay unsafe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuestionProgress {
    #[default]
    NotSent,
    Unknown,
    Received,
}

/// The native protocol stream closed before its expected reply. The cause is
/// deliberately unknown. Only QuestionProgress can say whether a prompt left.
/// These hints contain no stderr, paths, models or third-party messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AgentProcessExit {
    #[error("Agent 提前退出。请检查受限环境（bubblewrap）、程序和模型连接。")]
    Restricted,
    #[error("Agent 提前退出。请在同一项目目录检查本机程序的配置、登录和权限。")]
    Project,
}

/// Shared settings model. On hosts without the native sandbox, local
/// conversation and workspace commands remain available but services do not.
#[derive(Clone, Debug, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelService {
    pub id: mcbtodo_domain::Id,
    pub name: String,
    pub endpoint: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
}

#[derive(Clone)]
pub(super) struct Adapter {
    name: String,
    profile: Arc<Profile>,
    skills: Vec<VaultSkill>,
    // Bind each conversation to the reviewed destination. Editing a default
    // in another window must never redirect a question already being typed.
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    picked: Option<Model>,
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    continuity: process::Continuity,
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
#[derive(Clone)]
enum Model {
    Project(Box<AgentProject>),
    Local {
        endpoint: String,
        id: String,
        service: Option<mcbtodo_domain::Id>,
    },
    Existing(String),
}

impl Adapter {
    fn model(&self) -> Option<(&str, bool)> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        if let Some(picked) = &self.picked {
            return Some(match picked {
                Model::Project(_) => return None,
                Model::Existing(label) => (label, true),
                Model::Local { id, .. } => (id, false),
            });
        }
        Some((self.profile.model.as_deref()?, false))
    }

    fn endpoint(&self) -> Option<&str> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        if let Some(picked) = &self.picked {
            return match picked {
                Model::Local { endpoint, .. } => Some(endpoint),
                Model::Existing(_) | Model::Project(_) => None,
            };
        }
        self.profile.endpoint.as_deref()
    }
}

impl fmt::Debug for Adapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Adapter").field(&self.name).finish()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Profiles {
    #[serde(default)]
    agents: BTreeMap<String, Profile>,
}

#[derive(Clone, Copy, Default, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Protocol {
    #[default]
    Json,
    Text,
    Pi,
    Omp,
    Cli,
    Acp,
    Tui,
    // Resolve the two historical names once at the configuration boundary.
    #[serde(skip_deserializing)]
    Codex,
    #[serde(skip_deserializing)]
    OpenCode,
}

impl Protocol {
    fn managed(self) -> bool {
        matches!(self, Self::Codex | Self::OpenCode)
    }

    fn conversational(self) -> bool {
        self.managed() || self == Self::Acp
    }

    // Local RPC agents have fixed executables and a fresh, tool-free home.
    // They can share a device endpoint, never the other program's account.
    fn local_rpc(self) -> Option<&'static str> {
        match self {
            Self::Pi => Some("pi"),
            Self::Omp => Some("omp"),
            _ => None,
        }
    }

    fn plain(self) -> bool {
        self == Self::Text || self.local_rpc().is_some()
    }
}

#[derive(Clone, Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Profile {
    program: PathBuf,
    #[serde(default)]
    protocol: Protocol,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    env: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    tools: bool,
    timeout_ms: Option<u64>,
    model: Option<String>,
    endpoint: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    #[serde(default)]
    message: String,
    #[serde(default)]
    edits: Vec<FocusEdit>,
}

#[cfg(any(test, all(target_os = "linux", feature = "native-agent")))]
impl Response {
    #[cfg(test)]
    fn decode(bytes: &[u8], focus: bool) -> Result<Self> {
        let mut stream = stream::Decoder::default();
        stream.feed(bytes)?;
        Ok(stream.finish(focus)?.0)
    }

    fn validate(self, focus: bool) -> Result<Self> {
        let response = self;
        ensure!(response.edits.len() <= 3, "一次最多草拟 3 项修改");
        ensure!(
            focus || response.edits.is_empty(),
            "仅 /ask --focus 可以草拟当前工作的修改"
        );
        ensure!(
            !response.message.trim().is_empty() || !response.edits.is_empty(),
            "Agent 未提供建议"
        );
        ensure!(
            response
                .message
                .chars()
                .all(|c| !c.is_control() || c == '\n'),
            "Agent 回复包含控制字符"
        );
        Ok(response)
    }
}

impl Profiles {
    fn read(paths: &mcbtodo_platform::WorkspacePaths) -> Result<BTreeMap<String, Profile>> {
        let path = paths.config_path().with_file_name(FILE);
        let data = paths
            .read_optional_config_file(&path)?
            .unwrap_or_else(|| "[agents]".into());
        ensure!(data.len() <= LIMIT, "{FILE} 超过 64 KiB");
        let mut profiles: Profiles =
            toml::from_str(&data).map_err(|_| anyhow::anyhow!("{FILE} 配置格式无效"))?;
        for (name, profile) in &mut profiles.agents {
            ensure!(
                (1..=32).contains(&name.len())
                    && name != "local"
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
                "{FILE} 名称须为 1 至 32 个字母、数字、- 或 _，local 保留"
            );
            ensure!(
                !matches!(name.as_str(), "codex" | "opencode")
                    || profile.protocol == Protocol::Json,
                "Codex 和 OpenCode 使用各自的原生协议"
            );
            profile.protocol = match name.as_str() {
                "codex" => Protocol::Codex,
                "opencode" => Protocol::OpenCode,
                _ => profile.protocol,
            };
            ensure!(
                !profile.tools || profile.protocol == Protocol::Acp,
                "{name} 仅 ACP 可设置 tools"
            );
            ensure!(
                profile.env.is_empty() || matches!(profile.protocol, Protocol::Cli | Protocol::Acp),
                "{name} 仅 cli 和 acp 可指定模型环境变量"
            );
            ensure!(
                profile.env.len() <= 8
                    && profile.env.iter().all(|v| v.len() <= 80
                        && v.bytes()
                            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                        && !v.starts_with("MCB")
                        && (v.ends_with("_API_KEY")
                            || matches!(
                                v.as_str(),
                                "GH_TOKEN" | "COPILOT_GITHUB_TOKEN" | "ANTHROPIC_AUTH_TOKEN"
                            ))),
                "{name} 请只填写所需的模型密钥环境变量名，如 GEMINI_API_KEY"
            );
            ensure!(
                profile.args.iter().all(|s| !s.contains('\0'))
                    && !profile
                        .program
                        .as_os_str()
                        .as_encoded_bytes()
                        .iter()
                        .any(|c| c.is_ascii_control()),
                "{name} 的程序路径或参数无效"
            );
            if matches!(
                profile.protocol,
                Protocol::Tui | Protocol::Cli | Protocol::Acp
            ) {
                ensure!(
                    profile.endpoint.is_none()
                        && (profile.model.is_none() || profile.protocol == Protocol::Acp),
                    "{name} 由程序管理服务，只有 ACP 可指定 model"
                );
                ensure!(
                    profile.timeout_ms.is_none() || profile.protocol != Protocol::Tui,
                    "交互终端由用户退出，不能设置 timeout_ms"
                );
                #[cfg(all(target_os = "linux", feature = "native-agent"))]
                if let Some(model) = &profile.model {
                    native::validate_acp_model(model)?;
                }
            }
            ensure!(
                profile.program.is_absolute(),
                "请为 {name} 配置程序的绝对路径"
            );
            ensure!(
                profile
                    .timeout_ms
                    .is_none_or(|ms| (1..=600_000).contains(&ms)),
                "{name} 的 timeout_ms 需在 1 至 600000 之间"
            );
        }
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        {
            Ok(programs::discover(paths, profiles.agents))
        }
        #[cfg(not(all(target_os = "linux", feature = "native-agent")))]
        {
            Ok(profiles.agents)
        }
    }
}

impl Desk {
    pub fn shares_focus(input: &str) -> bool {
        let (command, args) = split(input.trim());
        command == "/ask" && split(args).0 == "--focus"
    }

    pub fn agent_name(&self) -> &str {
        self.agent.as_ref().map_or("local", |a| a.name.as_str())
    }

    /// Whether the selected protocol can carry single-work edits. The caller
    /// must additionally attach work and check the effective draft policy.
    pub fn accepts_focus_edits(&self) -> bool {
        self.agent.as_ref().is_some_and(|a| {
            a.profile.protocol.conversational()
                || matches!(a.profile.protocol, Protocol::Json | Protocol::Cli)
        })
    }

    pub fn active_model(&self) -> Option<(&str, bool)> {
        self.agent.as_ref()?.model()
    }

    /// No network, login, provider startup or workspace changes. An open chat
    /// keeps its own model, but cannot use a removed or redirected service.
    pub fn validate_active_service(&self) -> Result<()> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        if let Some(adapter) = &self.agent {
            self.check_service(adapter)?;
        }
        Ok(())
    }

    /// The local endpoint the open conversation is bound to. Never substitute
    /// a re-read device default while the user is choosing a model.
    pub fn active_endpoint(&self) -> Option<&str> {
        let adapter = self.agent.as_ref()?;
        let (_, personal) = adapter.model()?;
        if personal
            || (!adapter.profile.protocol.managed()
                && adapter.profile.protocol.local_rpc().is_none())
        {
            return None;
        }
        let endpoint = adapter.endpoint()?;
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        native::validate_endpoint(endpoint).ok()?;
        Some(endpoint)
    }

    fn profiles(&self) -> Result<BTreeMap<String, Profile>> {
        if !cfg!(all(target_os = "linux", feature = "native-agent")) {
            return Ok(BTreeMap::new());
        }
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        Profiles::read(paths)
    }

    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub(super) fn agent_is_acp(&self) -> bool {
        self.agent
            .as_ref()
            .is_some_and(|a| a.profile.protocol == Protocol::Acp)
    }

    pub(super) fn agent_has_sessions(&self) -> bool {
        self.agent
            .as_ref()
            .is_some_and(|a| a.profile.protocol.conversational())
    }

    pub(super) fn agent_can_approve(&self) -> bool {
        self.agent
            .as_ref()
            .is_some_and(|a| match a.profile.protocol {
                Protocol::Acp => a.profile.tools,
                mode if mode.managed() => {
                    self.agent_project().is_some() || matches!(a.model(), Some((_, false)))
                }
                _ => false,
            })
    }

    pub fn agent_choices(&self) -> Vec<String> {
        std::iter::once("local".into())
            .chain(
                self.profiles()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|(n, p)| (p.protocol != Protocol::Tui).then_some(n)),
            )
            .collect()
    }

    pub(super) fn select_agent(&mut self, name: &str) -> Result<()> {
        let (name, options) = split(name);
        self.select_profile(name, Choice::text(options)?)
    }

    pub(super) fn select_agent_choice(&mut self, selection: AgentSelection) -> Result<()> {
        let (agent, choice) = Choice::typed(&selection)?;
        self.select_profile(agent, choice)
    }

    fn select_profile(&mut self, name: &str, choice: Choice<'_>) -> Result<()> {
        ensure!(!self.agent_running(), "请先停止当前回复再切换模型");
        ensure!(!name.contains(char::is_whitespace), "程序名称无效");
        ensure!(
            matches!(choice, Choice::Default) || (!name.is_empty() && name != "local"),
            "该接入方式请在程序或 shell-agents.toml 中选择模型"
        );
        if name == "local" {
            self.agent = None;
            self.say("已切回 local · 本对话仅本地输入。");
        } else if name.is_empty() {
            let mut profiles = self.profiles()?;
            profiles.retain(|_, p| p.protocol != Protocol::Tui);
            let choices = if profiles.is_empty() {
                format!("请在 ~/.config/mcbtodo/{FILE} 添加本机 Agent")
            } else {
                format!(
                    "可选 {} · /agent 名称 切换",
                    profiles.keys().cloned().collect::<Vec<_>>().join("、")
                )
            };
            self.say(format!(
                "当前 {} · {choices} · /agent local 关闭。/agent-tui 列出独立终端。",
                self.agent_name()
            ));
        } else {
            ensure!(
                cfg!(all(target_os = "linux", feature = "native-agent")),
                "原生 Agent 需要在 Linux 上启用 native-agent"
            );
            let profile = self.profiles()?.remove(name).context(
                "未找到程序。请安装到 /usr/bin 或在 shell-agents.toml 配置，再重新选择。",
            )?;
            ensure!(
                matches!(choice, Choice::Default)
                    || profile.protocol.managed()
                    || (profile.protocol.local_rpc() == Some(name)
                        && matches!(choice, Choice::Model { .. })),
                "该接入方式请在程序或 shell-agents.toml 中选择模型"
            );
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            let picked = if profile.protocol.managed() || profile.protocol.local_rpc() == Some(name)
            {
                let picked = self.choose_model(name, choice, &profile)?;
                if profile.protocol.local_rpc().is_some() {
                    profile.check_rpc_program()?;
                    if picked.is_none() {
                        profile.rpc_settings()?;
                    }
                }
                picked
            } else {
                if profile.protocol.local_rpc().is_some() {
                    profile.rpc_settings()?;
                }
                None
            };
            #[cfg(not(all(target_os = "linux", feature = "native-agent")))]
            ensure!(
                matches!(choice, Choice::Default),
                "原生 Agent 需要在 Linux 上启用 native-agent"
            );
            let mode = profile.protocol;
            ensure!(
                mode != Protocol::Tui,
                "请用 /agent-tui {name} 打开独立终端，不能向它发送 /ask 或后台工作"
            );
            let plain = mode.plain();
            self.agent = Some(Adapter {
                name: name.into(),
                profile: Arc::new(profile),
                skills: vec![],
                #[cfg(all(target_os = "linux", feature = "native-agent"))]
                picked,
                #[cfg(all(target_os = "linux", feature = "native-agent"))]
                continuity: Default::default(),
            });
            let memory = match self.active_model() {
                Some((label, true)) => format!("已有设置 {label}，可能联网计费，仅对话与草稿。"),
                Some((id, false)) if mode.managed() => {
                    format!("本机模型 {id}。切回原模型可继续之前的对话。")
                }
                Some((id, false)) if mode.local_rpc().is_some() => {
                    format!("本机模型 {id}。默认仅发送本轮内容，可在会话里保留纯文字对话。")
                }
                Some((id, false)) if plain => format!("本机模型 {id}。仅发送本轮内容。"),
                _ if mode.managed() => "该程序会保留本对话的前文。".into(),
                _ if mode == Protocol::Acp => {
                    "隔离的 ACP 会话，按程序能力恢复前文，不挂载 Vault。".into()
                }
                _ if mode == Protocol::Cli => "独立命令行，仅发送本轮内容。".into(),
                _ => String::new(),
            };
            let capability = if plain {
                "只接收文字回答。"
            } else {
                "可生成草稿。"
            };
            let notice = format!(
                "已选择 {name} · 主体 {}。{memory}/ask 提问，/ask --focus 附上工作和日期。{capability}",
                self.user_name()
            );
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            let notice = if mode.managed() {
                notice + self.root_hint()
            } else {
                notice
            };
            self.say(notice);
        }
        Ok(())
    }

    fn payload(&self, prompt: &str, focus: bool) -> Result<Vec<u8>> {
        ensure!(!prompt.trim().is_empty(), "请输入 /ask [--focus] 问题");
        let data = if focus {
            let row = self.chosen()?;
            let mut data = json!({
                "prompt": prompt, "date": self.view.date, "timezone": self.zone.name(),
                "focus": {
                    "title": row.item.title, "due": row.item.due,
                    "block": row.item.block, "ready": row.ready
                }
            });
            if !row.item.extra_blocks.is_empty() {
                data["focus"]["extra_blocks"] = json!(row.item.extra_blocks);
            }
            data
        } else {
            json!({"prompt":prompt})
        };
        let mut encoded = serde_json::to_vec(&data)?;
        encoded.push(b'\n');
        ensure!(encoded.len() <= LIMIT, "发送内容超过 64 KiB");
        Ok(encoded)
    }

    /// Progress of the last checked question on this worker clone.
    pub fn question_progress(&self) -> QuestionProgress {
        self.question
    }

    pub(super) fn prepare_question(
        &self,
        prompt: &str,
        focus: bool,
        skills: &[VaultSkill],
    ) -> Result<Vec<u8>> {
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        {
            ensure!(!self.agent_running(), "当前对话正在回复");
            self.verify_dispatch()?;
            let adapter = self.agent.as_ref().context("请先选择 Agent")?;
            if self.agent_project().is_some() {
                let access = self.authorize_agent(focus)?;
                self.check_agent_rules(access)?;
                ensure!(access.tools, "已关闭工具，请核对项目权限");
                return self.skill_payload(self.payload(prompt.trim(), focus)?, skills);
            }
            adapter.profile.executable()?;
            if adapter.profile.protocol.local_rpc().is_some() {
                adapter.execution_profile().rpc_settings()?;
            }
            if !skills.is_empty() || adapter.profile.protocol != Protocol::Json {
                ensure!(
                    std::path::Path::new("/usr/bin/bwrap").is_file(),
                    "缺少隔离环境"
                );
            }
            if adapter.profile.protocol.managed() {
                self.native_program(&adapter.name)?;
            }
            self.check_agent_rules(self.authorize_agent(focus)?)?;
            self.skill_payload(self.payload(prompt.trim(), focus)?, skills)
        }
        #[cfg(not(all(target_os = "linux", feature = "native-agent")))]
        {
            let _ = (prompt, focus, skills);
            Self::unsupported_agent()
        }
    }

    pub(super) fn ask_question(
        &mut self,
        prompt: &str,
        focus: bool,
        checked: bool,
        interactive: bool,
        parts: &[TurnAttachment],
    ) -> Result<()> {
        self.reset_turn_progress();
        let adapter = self
            .agent
            .as_ref()
            .context("请先用 /agent 名称 选择本机 Agent")?;
        let name = adapter.name.clone();
        ensure!(
            checked || self.agent_project().is_none(),
            "请在本机项目中核对后提问"
        );
        ensure!(
            self.agent_project().is_some()
                || self.profiles()?.get(&name) == Some(&*adapter.profile),
            "Agent 配置已变化，请重新选择"
        );
        let policy = self.authorize_agent(focus)?;
        self.check_attachments(parts)?;
        ensure!(parts.is_empty() || policy.focus, "当前范围不允许发送附件");
        let payload = attachments::augment(
            self.skill_payload(self.payload(prompt, focus)?, &adapter.skills)?,
            parts,
        )?;
        let check = || -> Result<()> {
            if matches!(adapter.profile.protocol, Protocol::Cli | Protocol::Acp)
                || adapter.profile.protocol.local_rpc().is_some()
            {
                ensure!(
                    self.profiles()?.get(&name) == Some(&*adapter.profile),
                    "Agent 配置已变化，请重新选择"
                );
            }
            self.validate_active_service()?;
            self.check_agent_rules(policy)?;
            let info = self.identity()?;
            ensure!(
                !policy.tools
                    || info
                        .rights
                        .contains(&mcbtodo_domain::workspace::access::Right::Tool),
                "当前范围的 tool 权限已撤销"
            );
            ensure!(
                !focus || info.cursor == self.view.cursor,
                "工作区已更新，请核对所选工作后重试"
            );
            Ok(())
        };
        self.validate_active_service()?;
        let _turn = self.start_turn()?;
        if interactive {
            self.turn.enable_input(self);
        }
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        let mut pending_connection = None;
        #[allow(unused_mut)]
        let mut execute = || -> Result<(Response, Vec<Tool>)> {
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            if adapter.profile.protocol.conversational() {
                return native::run(
                    self,
                    adapter,
                    &payload,
                    focus,
                    policy,
                    native::Dispatch::Conversation(parts),
                );
            }
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            {
                // Only direct text can enter an opted-in local program's memory.
                // Never retain a selected task, material, skill or background job.
                if interactive
                    && !focus
                    && parts.is_empty()
                    && adapter.skills.is_empty()
                    && let Some(result) = adapter.continued_text(self, prompt, &check)
                {
                    return result.map(|(reply, connection)| {
                        pending_connection = Some(connection);
                        reply
                    });
                }
                adapter.custom(self, &payload, focus, false, policy.draft, check)
            }
            #[cfg(not(all(target_os = "linux", feature = "native-agent")))]
            {
                let _ = payload;
                Self::unsupported_agent()
            }
        };
        let result = execute();
        let last = self.stream.lock().expect("stream").take();
        let (Response { message, edits }, tools) = match result.and_then(|reply| {
            self.turn.check()?;
            check()?;
            Ok(reply)
        }) {
            Ok(reply) => reply,
            Err(error) => {
                if self.turn.sent() {
                    self.question = QuestionProgress::Unknown;
                }
                if self.question == QuestionProgress::Unknown && self.identity().is_ok() {
                    let mut msg = last.unwrap_or_else(|| Message {
                        model: None,
                        user: false,
                        text: String::new(),
                        plan: None,
                        actor: Some(name.clone()),
                        tools: vec![],
                    });
                    for tool in &mut msg.tools {
                        if tool.status == "pending" {
                            tool.status = "cancelled".into();
                        } else if tool.status == "running" {
                            tool.status = "unknown".into();
                        }
                    }
                    let body = msg
                        .text
                        .strip_prefix(&format!("{name} · "))
                        .unwrap_or(&msg.text);
                    msg.text = format!("本轮未完成 · 请先核对工具和共享计划。\n{body}")
                        .trim_end()
                        .into();
                    self.messages.push(msg);
                }
                return Err(error);
            }
        };
        #[cfg(all(target_os = "linux", feature = "native-agent"))]
        if let Some(connection) = pending_connection {
            connection.accept();
        }
        drop(_turn);
        self.question = QuestionProgress::Received;
        let text = if message.trim().is_empty() {
            name.clone()
        } else {
            format!("{name} · {}", message.trim())
        };
        // Keep the private answer independent of publishing an optional draft.
        // A bind error or a lost plan receipt must not resurrect an older turn.
        let received = Message {
            user: false,
            text,
            actor: Some(name.clone()),
            model: last.and_then(|preview| preview.model),
            tools,
            plan: None,
        };
        if !message.trim().is_empty() || !received.tools.is_empty() {
            self.remember_reply(received.clone());
        }
        let edits_allowed = edits.is_empty() || policy.draft;
        let draft = !edits.is_empty() && policy.draft;
        let result = if draft {
            (|| {
                let edits = edits
                    .into_iter()
                    .map(|e| e.bind(self))
                    .collect::<Result<_>>()?;
                let source = format!("agent:{name}");
                self.check_agent_rules(policy)?;
                self.change_as(
                    PlanRequest::Draft {
                        source: source.clone(),
                        edits,
                    },
                    Some(&source),
                    None,
                )
            })()
        } else {
            Ok(())
        };
        if draft && result.is_ok() {
            let published = self.last_reply_mut().expect("posted draft");
            if !message.trim().is_empty() {
                published.text = format!("{}\n{}", received.text, published.text);
            }
            published.actor = received.actor;
            published.model = received.model;
            published.tools = received.tools;
        } else {
            let mut reply = received;
            if !edits_allowed {
                reply
                    .text
                    .push_str("\n当前范围不允许 Agent 起草共享计划，建议未保存为草案。");
            }
            self.post_message(reply);
        }
        result
    }
}

#[cfg(not(all(target_os = "linux", feature = "native-agent")))]
impl Desk {
    fn unsupported_agent<T>() -> Result<T> {
        anyhow::bail!("原生 Agent 需要在 Linux 上启用 native-agent")
    }
    pub fn native_program(&self, _: &str) -> Result<()> {
        Self::unsupported_agent()
    }
    pub fn existing_model(&self, _: &str) -> Result<String> {
        Self::unsupported_agent()
    }
    pub fn existing_models(&self, _: &str) -> Result<Vec<String>> {
        Self::unsupported_agent()
    }
    pub fn uses_existing(&self, _: &str) -> bool {
        false
    }
    pub fn available_models(_: &str) -> Result<Vec<String>> {
        Self::unsupported_agent()
    }
    pub fn local_model(&self, _: &str) -> Option<(String, String)> {
        None
    }
    pub fn services(&self, _: &str) -> Result<Vec<ModelService>> {
        Self::unsupported_agent()
    }
    pub fn service_options(&self, _: &str) -> Result<Vec<(ModelService, Vec<String>)>> {
        Self::unsupported_agent()
    }
    pub fn save_service_binding(
        &self,
        _: &str,
        _: Option<&ModelService>,
        _: &ModelService,
        _: &[String],
    ) -> Result<ModelService> {
        Self::unsupported_agent()
    }
    pub fn save_service(
        &self,
        _: &str,
        _: Option<&ModelService>,
        _: &str,
        _: &str,
        _: &str,
        _: bool,
    ) -> Result<ModelService> {
        Self::unsupported_agent()
    }
    pub fn delete_service(&self, _: &str, _: &ModelService) -> Result<()> {
        Self::unsupported_agent()
    }
    pub fn clear_model_default(&self, _: &str) -> Result<()> {
        Self::unsupported_agent()
    }
    pub fn clear_existing_default(&self, _: &str, _: &str) -> Result<()> {
        Self::unsupported_agent()
    }
    pub fn default_existing(&self, _: &str) -> Option<String> {
        None
    }
    pub fn set_default_existing(&self, _: &str, _: &str) -> Result<()> {
        Self::unsupported_agent()
    }
    pub fn active_service_id(&self) -> Option<mcbtodo_domain::Id> {
        None
    }
}
