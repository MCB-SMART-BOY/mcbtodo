//! Scope Shell inputs. Native programs own their threads. Only Desk can bind
//! suggestions to the observed work and ask the resident to publish a draft.
mod control;
pub use control::AgentApproval;
pub(super) use control::Control;
#[cfg(target_os = "linux")]
mod codex;
#[cfg(target_os = "linux")]
mod native;
#[cfg(target_os = "linux")]
mod opencode;
use super::{Desk, FocusEdit, Message, PlanRequest, Tool, split};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeMap, fmt, path::PathBuf, sync::Arc};

#[cfg(target_os = "linux")]
mod process;
mod stream;
#[cfg(test)]
mod tests;

const LIMIT: usize = 64 * 1024;
const FILE: &str = "shell-agents.toml";

#[derive(Clone)]
pub(super) struct Adapter {
    name: String,
    profile: Arc<Profile>,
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

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Profile {
    program: PathBuf,
    #[serde(default)]
    args: Vec<String>,
    timeout_ms: Option<u64>,
    model: Option<String>,
    endpoint: Option<String>,
    #[serde(skip)]
    existing: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    #[serde(default)]
    message: String,
    #[serde(default)]
    edits: Vec<FocusEdit>,
}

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

impl Desk {
    pub fn shares_focus(input: &str) -> bool {
        let (command, args) = split(input.trim());
        command == "/ask" && split(args).0 == "--focus"
    }

    pub fn agent_name(&self) -> &str {
        self.agent.as_ref().map_or("local", |a| a.name.as_str())
    }

    pub fn active_model(&self) -> Option<(&str, bool)> {
        let profile = &self.agent.as_ref()?.profile;
        if let Some(label) = &profile.existing {
            Some((label, true))
        } else {
            Some((profile.model.as_deref()?, false))
        }
    }

    fn profiles(&self) -> Result<BTreeMap<String, Profile>> {
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let path = paths.config_path().with_file_name(FILE);
        let data = paths
            .read_optional_config_file(&path)?
            .unwrap_or_else(|| "[agents]".into());
        ensure!(data.len() <= LIMIT, "{FILE} 超过 64 KiB");
        let profiles: Profiles =
            toml::from_str(&data).map_err(|_| anyhow::anyhow!("{FILE} 配置格式无效"))?;
        for (name, profile) in &profiles.agents {
            ensure!(
                (1..=32).contains(&name.len())
                    && name != "local"
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')),
                "{FILE} 名称须为 1 至 32 个字母、数字、- 或 _，local 保留"
            );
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
        #[cfg(target_os = "linux")]
        {
            native::discover(self, profiles.agents)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Ok(profiles.agents)
        }
    }

    pub fn agent_choices(&self) -> Vec<String> {
        std::iter::once("local".into())
            .chain(self.profiles().unwrap_or_default().into_keys())
            .collect()
    }

    pub(super) fn select_agent(&mut self, name: &str) -> Result<()> {
        let name = if let Some(name) = name.strip_suffix(" --existing") {
            self.use_existing(name, &self.existing_model(name)?)?;
            name
        } else if let Some(name) = name.strip_suffix(" --local") {
            self.restore_local(name)?;
            name
        } else {
            name
        };
        if name == "local" {
            self.agent = None;
            self.say("已切回 local · 本对话仅本地输入。");
        } else if name.is_empty() {
            let profiles = self.profiles()?;
            let choices = if profiles.is_empty() {
                format!("请在 ~/.config/mcbtodo/{FILE} 添加本机 Agent")
            } else {
                format!(
                    "可选 {} · /agent 名称 切换",
                    profiles.keys().cloned().collect::<Vec<_>>().join("、")
                )
            };
            self.say(format!(
                "当前 {} · {choices} · /agent local 关闭。",
                self.agent_name()
            ));
        } else {
            let profile = self.profiles()?.remove(name).context(
                "未找到程序。请安装到 /usr/bin 或在 shell-agents.toml 配置，再重新选择。",
            )?;
            if let Some(expected) = &profile.existing {
                ensure!(
                    &self.existing_model(name)? == expected,
                    "原程序的模型或服务已变化，请重新选择"
                );
            }
            self.agent = Some(Adapter {
                name: name.into(),
                profile: Arc::new(profile),
            });
            let memory = match self.active_model() {
                Some((label, true)) => format!("已有设置 {label}，可能联网计费，仅对话与草稿。"),
                _ if matches!(name, "codex" | "opencode") => "该程序会保留本对话的前文。".into(),
                _ => String::new(),
            };
            self.say(format!("已选择 {name} · 主体 {}。{memory}/ask 提问，/ask --focus 附上工作和日期，可生成草稿。", self.user_name()));
        }
        Ok(())
    }

    fn payload(&self, arg: &str) -> Result<(Vec<u8>, bool)> {
        let (flag, text) = split(arg);
        let focus = flag == "--focus";
        let prompt = if focus { text } else { arg };
        ensure!(!prompt.is_empty(), "请输入 /ask [--focus] 问题");
        let data = if focus {
            let row = self.chosen()?;
            json!({
                "prompt": prompt, "date": self.view.date, "timezone": self.zone.name(),
                "focus": {
                    "title": row.item.title, "due": row.item.due,
                    "block": row.item.block, "ready": row.ready
                }
            })
        } else {
            json!({"prompt":prompt})
        };
        let mut encoded = serde_json::to_vec(&data)?;
        encoded.push(b'\n');
        ensure!(encoded.len() <= LIMIT, "发送内容超过 64 KiB");
        Ok((encoded, focus))
    }

    pub(super) fn ask_agent(&mut self, arg: &str) -> Result<()> {
        let adapter = self
            .agent
            .as_ref()
            .context("请先用 /agent 名称 选择本机 Agent")?;
        let name = adapter.name.clone();
        ensure!(
            self.profiles()?.get(&name) == Some(&*adapter.profile),
            "Agent 配置已变化，请重新选择"
        );
        let (payload, focus) = self.payload(arg)?;
        let check = || -> Result<()> {
            let info = self.identity()?;
            ensure!(
                !focus || info.cursor == self.view.cursor,
                "工作区已更新，请核对所选工作后重试"
            );
            Ok(())
        };
        check()?;
        let _turn = self.turn.start()?;
        let execute = || -> Result<(Response, Vec<Tool>)> {
            #[cfg(target_os = "linux")]
            if matches!(name.as_str(), "codex" | "opencode") {
                return native::run(self, adapter, &payload, focus);
            }
            let mut decoder = stream::Decoder::default();
            adapter.profile.run(
                &payload,
                |bytes| {
                    if decoder.feed(bytes)? {
                        if self.user.as_ref().is_some_and(|user| !user.owner) {
                            check()?;
                        }
                        *self.stream.lock().expect("stream") = Some(decoder.preview(&name));
                    }
                    Ok(())
                },
                &self.turn,
            )?;
            decoder.finish(focus)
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
                if let Some(mut msg) = last
                    && self.identity().is_ok()
                {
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
                    msg.text = format!("本轮未完成 · {error}\n{body}").trim_end().into();
                    self.messages.push(msg);
                }
                return Err(error);
            }
        };
        drop(_turn);
        let text = if message.trim().is_empty() {
            name.clone()
        } else {
            format!("{name} · {}", message.trim())
        };
        if edits.is_empty() {
            self.say(text);
        } else {
            let edits = edits
                .into_iter()
                .map(|e| e.bind(self))
                .collect::<Result<_>>()?;
            let source = format!("agent:{name}");
            let access = self.access.with_input(&source);
            self.change_as(PlanRequest::Draft { source, edits }, access, None)?;
        }
        if let Some(reply) = self.messages.last_mut() {
            reply.actor = Some(name);
            reply.tools = tools;
        }
        Ok(())
    }
}

#[cfg(not(target_os = "linux"))]
impl Profile {
    fn run(&self, _: &[u8], _: impl FnMut(&[u8]) -> Result<()>, _: &Control) -> Result<()> {
        anyhow::bail!("本机 Agent 输入目前仅支持 Linux")
    }
}

#[cfg(not(target_os = "linux"))]
impl Desk {
    pub fn native_program(&self, _: &str) -> Result<()> {
        anyhow::bail!("原生 Agent 目前仅支持 Linux")
    }
    fn restore_local(&self, _: &str) -> Result<()> {
        anyhow::bail!("原生 Agent 目前仅支持 Linux")
    }
    pub fn existing_model(&self, _: &str) -> Result<String> {
        anyhow::bail!("原生 Agent 目前仅支持 Linux")
    }
    pub fn use_existing(&self, _: &str, _: &str) -> Result<()> {
        anyhow::bail!("原生 Agent 目前仅支持 Linux")
    }
    pub fn uses_existing(&self, _: &str) -> bool {
        false
    }
    pub fn available_models(_: &str) -> Result<Vec<String>> {
        anyhow::bail!("本机 Agent 输入目前仅支持 Linux")
    }
    pub fn local_model(&self, _: &str) -> Option<(String, String)> {
        None
    }
    pub fn set_local_model(&self, _: &str, _: &str, _: &str) -> Result<()> {
        anyhow::bail!("本机 Agent 输入目前仅支持 Linux")
    }
}
