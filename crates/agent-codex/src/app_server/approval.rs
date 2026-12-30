//! rust-v0.180.0 app-server v2 ServerRequestResolvedNotification names a
//! thread and an exact JSON-RPC request id. TurnCompleted names a nested turn.
//! Inspect ahead of the UI without consuming frames owned by the regular router.
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::io::{ErrorKind, Read};

const BYTES: usize = 2 * 1024 * 1024;
const FRAMES: usize = 1024;

pub struct ApprovalWatch {
    thread: String,
    turn: String,
    request: Value,
    item: String,
    start: usize,
    scanned: usize,
    count: usize,
    terminal: bool,
}

impl ApprovalWatch {
    /// Construct after Approvals::claim, including for MCP elicitation where
    /// the reviewed item id is resolved by the host.
    pub fn new(thread: &str, turn: &str, request: &Value, item: &str) -> Self {
        Self {
            thread: thread.into(),
            turn: turn.into(),
            request: request.clone(),
            item: item.into(),
            start: 0,
            scanned: 0,
            count: 0,
            terminal: false,
        }
    }

    pub fn terminal(&self) -> bool {
        self.terminal
    }

    pub fn inspect(&mut self, frame: &Value) -> Result<()> {
        self.count += 1;
        ensure!(self.count <= FRAMES, "Codex 审批期间事件积压");
        let p = &frame["params"];
        if p["threadId"] != self.thread {
            return Ok(());
        }
        let same_turn = p.get("turnId").is_none_or(|id| id == &self.turn);
        let expired = match frame["method"].as_str() {
            Some("serverRequest/resolved") => same_turn && p["requestId"] == self.request,
            Some("turn/completed") if p["turn"]["id"] == self.turn => {
                ensure!(
                    frame.get("id").is_none()
                        && frame.get("error").is_none()
                        && frame.get("result").is_none(),
                    "Codex 轮次通知无效"
                );
                self.terminal = true;
                // Preserve the protocol's existing interrupted/failed diagnostics.
                super::Turn::new(&self.thread, &self.turn).observe(frame)?;
                true
            }
            Some("thread/closed" | "thread/archived") => true,
            Some("thread/status/changed") => p["status"]["type"] == "notLoaded",
            Some("item/completed") => same_turn && p["item"]["id"] == self.item,
            Some("item/fileChange/patchUpdated") => same_turn && p["itemId"] == self.item,
            _ => false,
        };
        ensure!(!expired, "Codex 工具审批已失效，请核对本轮结果");
        Ok(())
    }

    /// Same nonblocking reader and buffer as recv. False means an incomplete
    /// line: keep checking cancellation and deadlines, never release a decision.
    pub fn poll(
        &mut self,
        output: &mut impl Read,
        buf: &mut Vec<u8>,
        remaining: &mut usize,
    ) -> Result<bool> {
        let mut chunk = [0; 16384];
        loop {
            ensure!(buf.len() <= BYTES, "Codex 审批期间事件积压");
            while let Some(n) = buf[self.scanned..].iter().position(|&b| b == b'\n') {
                let end = self.scanned + n;
                let frame = serde_json::from_slice(&buf[self.start..end])
                    .context("无法识别 Agent 返回的数据")?;
                self.inspect(&frame)?;
                self.start = end + 1;
                self.scanned = self.start;
            }
            self.scanned = buf.len();
            match output.read(&mut chunk) {
                Ok(0) => bail!(std::io::Error::from(ErrorKind::UnexpectedEof)),
                Ok(n) => {
                    *remaining = remaining.checked_sub(n).context("本轮通信超过 16 MiB")?;
                    buf.extend_from_slice(&chunk[..n]);
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(self.start == buf.len()),
                Err(e) => return Err(e.into()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn watch() -> ApprovalWatch {
        ApprovalWatch::new("a", "turn", &json!(5), "item")
    }

    #[test]
    fn only_matching_request_item_or_session_can_expire_the_approval() -> Result<()> {
        let mut live = watch();
        for frame in [
            json!({"method":"serverRequest/resolved","params":{"threadId":"b","requestId":5}}),
            json!({"method":"serverRequest/resolved","params":{"threadId":"a","requestId":"5"}}),
            json!({"method":"serverRequest/resolved","params":{"threadId":"a","turnId":"old","requestId":5}}),
            json!({"method":"turn/completed","params":{"threadId":"a","turn":{"id":"old"}}}),
            json!({"method":"turn/completed","params":{"threadId":"b","turn":{"id":"turn"}}}),
            json!({"method":"item/completed","params":{"threadId":"a","turnId":"turn","item":{"id":"different"}}}),
            json!({"method":"error","params":{"threadId":"a","turnId":"turn","willRetry":true}}),
        ] {
            live.inspect(&frame)?;
        }
        assert!(!live.terminal());
        for frame in [
            json!({"method":"serverRequest/resolved","params":{"threadId":"a","requestId":5}}),
            json!({"method":"item/completed","params":{"threadId":"a","turnId":"turn","item":{"id":"item"}}}),
            json!({"method":"thread/closed","params":{"threadId":"a"}}),
            json!({"method":"thread/status/changed","params":{"threadId":"a","status":{"type":"notLoaded"}}}),
            json!({"method":"item/fileChange/patchUpdated","params":{"threadId":"a","turnId":"turn","itemId":"item"}}),
        ] {
            assert!(watch().inspect(&frame).is_err());
        }
        for status in ["completed", "failed", "interrupted"] {
            let mut guard = watch();
            assert!(guard.inspect(&json!({"method":"turn/completed","params":{"threadId":"a","turn":{"id":"turn","status":status}}})).is_err());
            assert!(guard.terminal());
        }
        Ok(())
    }

    struct Available<'a>(&'a [u8]);
    impl Read for Available<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() {
                return Err(ErrorKind::WouldBlock.into());
            }
            self.0.read(buf)
        }
    }

    #[test]
    fn fragmented_frames_are_scanned_once_and_preserved_for_routing() -> Result<()> {
        let mut guard = watch();
        let other = json!({"method":"item/tool/call","id":5,"params":{"threadId":"b","turnId":"t","callId":"other"}});
        let mut buf = format!("{other}\n").into_bytes();
        let mut left = 1000;
        let revoke =
            json!({"method":"serverRequest/resolved","params":{"threadId":"a","requestId":5}});
        let bytes = revoke.to_string();
        for part in bytes.as_bytes().chunks(3) {
            assert!(!guard.poll(&mut Available(part), &mut buf, &mut left)?);
        }
        assert_eq!(guard.count, 1);
        assert!(
            guard
                .poll(&mut Available(b"\n"), &mut buf, &mut left)
                .is_err()
        );
        assert_eq!(left, 1000 - bytes.len() - 1);
        assert_eq!(buf, format!("{other}\n{revoke}\n").as_bytes());
        Ok(())
    }

    #[test]
    fn lookahead_fails_closed_on_eof_invalid_data_and_backlog() {
        let mut left = BYTES;
        let eof = watch()
            .poll(&mut std::io::empty(), &mut vec![], &mut left)
            .unwrap_err();
        assert_eq!(
            eof.downcast_ref::<std::io::Error>().unwrap().kind(),
            ErrorKind::UnexpectedEof
        );
        for mut buf in [
            vec![b' '; BYTES + 1],
            b"{}\n".repeat(FRAMES + 1),
            b"invalid\n".to_vec(),
        ] {
            assert!(
                watch()
                    .poll(&mut Available(&[]), &mut buf, &mut left)
                    .is_err()
            );
        }
        assert!(
            watch()
                .poll(&mut Available(b"{}\n"), &mut vec![], &mut 2)
                .is_err()
        );
    }
}
