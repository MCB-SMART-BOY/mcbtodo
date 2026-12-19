//! Explicit, single-turn Scope Shell inputs. Profiles are device-local and
//! selected per conversation. A provider receives no session and cannot issue commands.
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

    fn profiles(&self) -> Result<BTreeMap<String, Profile>> {
        let paths = self.paths.as_ref().context("请先打开工作区")?;
        let path = paths.config_path().with_file_name(FILE);
        let Some(data) = paths.read_optional_config_file(&path)? else {
            return Ok(BTreeMap::new());
        };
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
                    .is_none_or(|ms| (1..=60_000).contains(&ms)),
                "{name} 的 timeout_ms 需在 1 至 60000 之间"
            );
        }
        Ok(profiles.agents)
    }

    pub(super) fn select_agent(&mut self, name: &str) -> Result<()> {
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
            let profile = self
                .profiles()?
                .remove(name)
                .context("未配置这个 Agent，请输入 /agent 查看")?;
            self.agent = Some(Adapter {
                name: name.into(),
                profile: Arc::new(profile),
            });
            self.say(format!("本对话已选择 {name} · 主体仍为 {}。/ask 问题 仅发送本条。/ask --focus 问题 还会分享所选工作和日期，可生成共享草稿。", self.user_name()));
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
        let mut decoder = stream::Decoder::default();
        let result = adapter.profile.run(&payload, |bytes| {
            if decoder.feed(bytes)? {
                if self.user.as_ref().is_some_and(|user| !user.owner) {
                    check()?;
                }
                *self.stream.lock().expect("stream") = Some(decoder.preview(&name));
            }
            Ok(())
        });
        *self.stream.lock().expect("stream") = None;
        result?;
        check()?;
        let (Response { message, edits }, tools) = decoder.finish(focus)?;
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
            self.change_as(
                PlanRequest::Draft { source, edits },
                access,
                Some(text),
                None,
            )?;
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
    fn run(&self, _: &[u8], _: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        anyhow::bail!("本机 Agent 输入目前仅支持 Linux")
    }
}
