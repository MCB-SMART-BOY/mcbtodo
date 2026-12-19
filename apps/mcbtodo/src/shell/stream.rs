//! A live turn owns command dispatch. In plain pipes the reader stays queued:
//! previously supplied lines can never answer permission prompts.
use super::{Desk, Result, emit};
use mcbtodo_client::desk::Message;
use serde_json::json;
use std::{
    io::{self, BufRead, Write},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

type Lines = Receiver<(Instant, io::Result<String>)>;

pub(super) fn input() -> Lines {
    let (tx, rx) = mpsc::sync_channel(4);
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            if tx.send((Instant::now(), line)).is_err() {
                break;
            }
        }
    });
    rx
}

pub(super) struct Output {
    tty: bool,
    events: bool,
    last: Option<Message>,
    pending: Option<(u64, Instant)>,
}

impl Output {
    pub(super) fn new(tty: bool, events: bool) -> Self {
        Self {
            tty,
            events,
            last: None,
            pending: None,
        }
    }

    pub(super) fn ask(&mut self, desk: &mut Desk, line: &str, lines: &Lines) -> Result<()> {
        let observer = desk.clone();
        thread::scope(|scope| {
            let worker = scope.spawn(|| desk.send_line(line));
            let mut stop = false;
            while !worker.is_finished() {
                if let Err(error) = self.poll(&observer, lines, &mut stop) {
                    observer.cancel_agent();
                    return Err(error);
                }
                if stop {
                    observer.cancel_agent();
                }
                thread::sleep(Duration::from_millis(20));
            }
            worker
                .join()
                .map_err(|_| anyhow::anyhow!("本轮中断，请检查操作结果"))?
        })
    }

    fn poll(&mut self, desk: &Desk, lines: &Lines, stop: &mut bool) -> Result<()> {
        if !self.events && !self.tty {
            if let Some(request) = desk.agent_approval() {
                desk.answer_agent(request.id, false);
            }
            return Ok(());
        }
        if let Some(msg) = desk.streaming()
            && self.last.as_ref() != Some(&msg)
        {
            if self.tty {
                for tool in &msg.tools {
                    if tool.status != "pending"
                        && !self
                            .last
                            .as_ref()
                            .is_some_and(|old| old.tools.contains(tool))
                    {
                        let status = match tool.status.as_str() {
                            "running" => "处理中",
                            "completed" => "已完成",
                            "denied" => "已拒绝",
                            "failed" => "失败",
                            _ => "状态未知",
                        };
                        let name = match tool.name.as_str() {
                            "commandExecution" | "shell" => "命令",
                            "fileChange" => "文件变更",
                            _ => tool.name.as_str(),
                        };
                        println!(
                            "\n  {} · {status}   {}",
                            safe(name),
                            safe(&tool.detail).replace('\n', "\n  ")
                        );
                    }
                }
                let prior = self.last.as_ref().map_or("", |old| old.text.as_str());
                print!(
                    "{}",
                    safe(msg.text.strip_prefix(prior).unwrap_or(&msg.text))
                );
                io::stdout().flush()?;
            } else {
                emit(json!({"event":"progress","message":msg}))?;
            }
            self.last = Some(msg);
        }
        if let Some(request) = desk.agent_approval()
            && self.pending.is_none()
        {
            let id = request.id;
            // Capture the boundary before publishing the event, as a reader
            // can reply as soon as stdout is flushed.
            self.pending = Some((id, Instant::now()));
            if self.tty {
                println!(
                    "\n  请求 · {}\n  {}",
                    safe(&request.name),
                    safe(&request.detail).replace('\n', "\n  ")
                );
                println!("  /allow {id} 仅此一次   /deny {id} 拒绝   /stop 停止");
                io::stdout().flush()?;
            } else {
                emit(
                    json!({"event":"approval","id":id,"name":request.name,"detail":request.detail}),
                )?;
            }
        }
        match lines.try_recv() {
            Ok((at, line)) => {
                let line = line?;
                if line.trim() == "/stop" {
                    *stop = true;
                } else if let Some((id, start)) = self.pending
                    && at >= start
                    && let Some(allow) = decision(&line, id)
                {
                    desk.answer_agent(id, allow);
                    self.pending = None;
                } else if self.tty {
                    println!("回复期间仅接受 /stop 或本次工具的批准与拒绝。");
                } else {
                    // Never interpret a malformed or early answer as consent.
                    *stop = true;
                }
            }
            Err(TryRecvError::Disconnected) => {
                if let Some((id, _)) = self.pending.take() {
                    desk.answer_agent(id, false);
                }
            }
            Err(TryRecvError::Empty) => {}
        }
        Ok(())
    }

    pub(super) fn finish(&self, message: &str) {
        let shown = self.last.as_ref().map_or("", |m| m.text.as_str());
        if let Some(rest) = message.strip_prefix(shown) {
            println!("{}", safe(rest));
        } else {
            println!("\n{}", safe(message));
        }
    }
    pub(super) fn error(&self, error: &str) {
        if self.last.is_some() {
            println!();
        }
        eprintln!("{}", safe(error));
    }
}

fn decision(line: &str, id: u64) -> Option<bool> {
    let mut args = line.split_whitespace();
    let allow = match args.next()? {
        "/allow" => true,
        "/deny" => false,
        _ => return None,
    };
    (args.next()? == id.to_string() && args.next().is_none()).then_some(allow)
}

fn safe(s: &str) -> String {
    s.chars()
        .filter(|c| {
            (!c.is_control() || *c == '\n')
                && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .collect()
}

#[test]
fn terminal_and_decisions_are_unambiguous() {
    assert_eq!(safe("a\x1b[2J\n\u{202e}b\r"), "a[2J\nb");
    assert_eq!(decision("/allow 7", 7), Some(true));
    assert_eq!(decision("/deny 7", 7), Some(false));
    for bad in ["/allow 6", "/allow", "/allow 7 later", "yes", "/allow 07"] {
        assert_eq!(decision(bad, 7), None);
    }
}
