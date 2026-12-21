//! One newline-delimited JSON stream, ending in exactly one result. Tool
//! reports describe the provider's work; no field dispatches a local action.
use super::{Message, Response, Tool};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, untagged)]
enum Frame {
    Delta { delta: String },
    Report { tool: Tool },
    Final(Response),
}

#[derive(Default)]
pub(super) struct Decoder {
    pending: Vec<u8>,
    text: String,
    tools: Vec<Tool>,
    result: Option<Response>,
}

impl Decoder {
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub fn feed_text(&mut self, bytes: &[u8]) -> Result<bool> {
        self.pending.extend_from_slice(bytes);
        let consumed = match std::str::from_utf8(&self.pending) {
            Ok(text) => text.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => anyhow::bail!("纯文本 Agent 必须输出 UTF-8"),
        };
        let text = std::str::from_utf8(&self.pending[..consumed])?;
        let text = text.replace('\r', "").replace('\t', "    ");
        ensure!(readable(&text), "Agent 回复包含控制字符");
        self.text.push_str(&text);
        self.pending.drain(..consumed);
        Ok(consumed != 0)
    }

    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub fn finish_text(self) -> Result<(Response, Vec<Tool>)> {
        ensure!(self.pending.is_empty(), "Agent 回复包含不完整的 UTF-8");
        let reply = Response {
            message: self.text.trim().to_owned(),
            edits: vec![],
        };
        Ok((reply.validate(false)?, vec![]))
    }

    /// Read arbitrary pipe chunks, including partial multi-byte characters.
    pub fn feed(&mut self, chunk: &[u8]) -> Result<bool> {
        let mut changed = false;
        for part in chunk.split_inclusive(|&b| b == b'\n') {
            self.pending.extend_from_slice(part);
            if part.ends_with(b"\n") {
                changed |= self.frame()?;
            }
        }
        Ok(changed)
    }

    fn frame(&mut self) -> Result<bool> {
        if self.pending.iter().all(u8::is_ascii_whitespace) {
            self.pending.clear();
            return Ok(false);
        }
        ensure!(self.result.is_none(), "Agent 在最终答复后继续输出");
        let frame: Frame = serde_json::from_slice(&self.pending)
            .map_err(|_| anyhow::anyhow!("Agent 回复格式无效，请检查输出协议"))?;
        self.pending.clear();
        match frame {
            Frame::Delta { delta } => {
                ensure!(readable(&delta), "Agent 回复包含控制字符");
                self.text.push_str(&delta);
            }
            Frame::Report { tool } => self.report(tool)?,
            Frame::Final(response) => {
                self.result = Some(response);
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn report(&mut self, tool: Tool) -> Result<()> {
        let label =
            |s: &str| !s.trim().is_empty() && s.len() <= 128 && !s.chars().any(char::is_control);
        ensure!(
            label(&tool.id) && label(&tool.name) && readable(&tool.detail),
            "工具调用信息无效"
        );
        if let Some(old) = self.tools.iter_mut().find(|t| t.id == tool.id) {
            ensure!(
                old.status == "running"
                    && old.name == tool.name
                    && matches!(tool.status.as_str(), "completed" | "failed"),
                "工具调用结束事件与起始事件不一致"
            );
            *old = tool;
        } else {
            ensure!(
                tool.status == "running" && self.tools.len() < 64,
                "工具调用缺少起始事件或超过 64 项"
            );
            self.tools.push(tool);
        }
        Ok(())
    }

    pub fn preview(&self, name: &str) -> Message {
        Message {
            plan: None,
            user: false,
            text: format!("{name} · {}", self.text),
            tools: self.tools.clone(),
            actor: Some(name.into()),
            model: None,
        }
    }

    pub fn finish(mut self, focus: bool) -> Result<(Response, Vec<Tool>)> {
        self.frame()?;
        ensure!(
            !self.tools.iter().any(|t| t.status == "running"),
            "工具调用未结束"
        );
        let mut response = self.result.context("Agent 缺少最终答复")?;
        response.message.insert_str(0, &self.text);
        Ok((response.validate(focus)?, self.tools))
    }
}

fn readable(text: &str) -> bool {
    text.chars().all(|c| !c.is_control() || c == '\n')
}
