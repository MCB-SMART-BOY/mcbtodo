//! Only process I/O lives here. Pi and OMP own their commands, acknowledgements,
//! stream lifetimes and cancellation records in their respective crates.
use super::{
    super::{Control, TokenUsage, failure::Kind},
    *,
};
use serde_json::Value;
use std::{
    io::{BufRead, BufReader},
    process::{ChildStdin, ChildStdout},
};

const FRAME: usize = 1 << 20;
const BUDGET: usize = 24 << 20;

pub(super) struct Pipes<'a> {
    pub input: &'a mut ChildStdin,
    pub output: &'a mut BufReader<ChildStdout>,
    pub deadline: Instant,
    pub control: &'a Control,
    pub verify: &'a dyn Fn() -> Result<()>,
    pub checked: Instant,
    pub on_text: &'a mut dyn FnMut(&[u8]) -> Result<()>,
    pub read: usize,
    pub written: usize,
    pub reply: usize,
    pub model: &'a str,
    pub confirmed: bool,
    pub prompted: bool,
}

impl Pipes<'_> {
    fn validate(&mut self, dispatch: bool) -> Result<()> {
        self.control
            .check()
            .map_err(|_| Kind::Cancelled.at("已停止当前问答"))?;
        if Instant::now() >= self.deadline {
            return Err(Kind::Timeout.at("等待程序回复超时"));
        }
        if dispatch || self.checked.elapsed() >= Duration::from_millis(300) {
            (self.verify)()?;
            self.checked = Instant::now();
        }
        Ok(())
    }

    fn ready(&mut self, output: bool) -> Result<()> {
        loop {
            self.validate(false)?;
            let mut interest = if output {
                PollFd::new(self.output.get_ref(), PollFlags::IN)
            } else {
                PollFd::new(&*self.input, PollFlags::OUT)
            };
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            let delay = Timespec::try_from(remaining.min(Duration::from_millis(50)))?;
            match poll(std::slice::from_mut(&mut interest), Some(&delay)) {
                Ok(0) | Err(Errno::INTR) => {}
                Ok(_) => return Ok(()),
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub fn write_frame(&mut self, frame: &Value, question: bool) -> Result<()> {
        // A metadata request may never turn a failed handshake into a
        // potentially delivered user question.
        if question {
            ensure!(
                self.confirmed && !self.prompted,
                "程序尚未确认模型或提问已发出"
            );
        }
        let mut bytes = serde_json::to_vec(frame)?;
        bytes.push(b'\n');
        self.written += bytes.len();
        ensure!(
            bytes.len() <= FRAME && self.written <= BUDGET,
            "程序请求超过上限"
        );
        self.validate(question)?;
        let mut pending = &bytes[..];
        while !pending.is_empty() {
            self.ready(false)?;
            match self.input.write(pending) {
                Ok(0) => return Err(Kind::Incomplete.at("程序已关闭输入")),
                Ok(n) => {
                    if question && !self.prompted {
                        self.control.mark_sent();
                        self.prompted = true;
                    }
                    pending = &pending[n..];
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    pub fn read_frame(&mut self) -> Result<Value> {
        let mut line = Vec::new();
        loop {
            self.validate(false)?;
            if self.output.buffer().is_empty() {
                self.ready(true)?;
            }
            let data = match self.output.fill_buf() {
                Ok([]) => return Err(Kind::Incomplete.at("程序在确认结果前退出")),
                Ok(buf) => buf,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            let end = data.iter().position(|&b| b == b'\n');
            let n = end.map_or(data.len(), |i| i + 1);
            self.read += n;
            ensure!(
                self.read <= BUDGET && line.len() + n <= FRAME,
                "程序事件超过上限"
            );
            line.extend_from_slice(&data[..n]);
            self.output.consume(n);
            if end.is_some() {
                return serde_json::from_slice(&line)
                    .map_err(|_| Kind::Protocol.at("程序返回了无法解析的记录"));
            }
        }
    }

    pub fn confirm(&mut self, model: &str) -> Result<()> {
        if self.model != model || self.prompted {
            return Err(Kind::Model.at("程序尚未确认所选模型"));
        }
        self.confirmed = true;
        Ok(())
    }

    pub fn preview(&mut self, text: &str) -> Result<()> {
        ensure!(self.prompted, "程序在提问前返回正文");
        self.reply += text.len();
        ensure!(self.reply <= LIMIT, "Agent 回复超过 64 KiB");
        (self.on_text)(text.as_bytes())
    }

    pub fn abort(&mut self, request: Value) {
        if self.prompted {
            // One nonblocking write shorter than PIPE_BUF. A full pipe must
            // not receive a truncated cancel record or stall window teardown.
            let bytes = format!("{request}\n");
            if bytes.len() <= 4096
                && self.input.write(bytes.as_bytes()).ok() == Some(bytes.len())
                && self.control.check().is_err()
            {
                // Give the child a bounded opportunity to handle the request.
                // No data read during cancellation is treated as an answer.
                let mut p = [PollFd::new(self.output.get_ref(), PollFlags::IN)];
                if let Ok(delay) = Timespec::try_from(Duration::from_millis(90)) {
                    let _ = poll(&mut p, Some(&delay));
                }
            }
        }
    }

    pub fn report(&self, input: u64, output: u64, cached: u64, cache_write: u64, total: u64) {
        // These providers report uncached input separately. The inspector's
        // "cached" figure is a subset of all input tokens.
        let Some(all_input) = input
            .checked_add(cached)
            .and_then(|v| v.checked_add(cache_write))
        else {
            return;
        };
        if total > 0 && all_input.checked_add(output) == Some(total) {
            self.control.report(|info| {
                info.tokens = Some(TokenUsage {
                    last_input: all_input,
                    last_cached: cached,
                    last_output: output,
                    last_total: total,
                    total,
                    window: None,
                })
            });
        }
    }
}
