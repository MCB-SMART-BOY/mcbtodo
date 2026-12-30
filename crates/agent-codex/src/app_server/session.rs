//! Codex rust-v0.180.0: tui/src/app_server_session.rs (request IDs,
//! turn_start, turn_steer, turn_interrupt), tui/src/app/thread_routing.rs,
//! app-server/src/{request_processors/turn_processor,bespoke_event_handling}.rs.
use super::*;
use std::time::{Duration, Instant};

/// One stdio reader serves multiple active Codex threads. Each thread owns
/// its live inbox and its own display-only recovery buffer.
#[derive(Default)]
pub struct Session {
    sequence: u64,
    pub(super) running: BTreeMap<String, routing::Running>,
    initialized: Option<Value>,
    loaded: BTreeMap<String, Value>,
    pub(super) probes: BTreeMap<String, Option<String>>,
    pub(super) steering: BTreeMap<String, u64>,
}

impl Session {
    pub fn next_id(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    pub fn initialize(&mut self, io: &mut impl Stdio, version: &str) -> Result<Value> {
        if let Some(init) = &self.initialized {
            return Ok(init.clone());
        }
        let id = self.next_id();
        let result = self.exchange(
            io,
            json!({"id":id,"method":"initialize","params":{
                "clientInfo":{"name":"mcbtodo","version":version},
                "capabilities":{"experimentalApi":true}
            }}),
            None,
        )?;
        io.send(json!({"method":"initialized"}))?;
        let init = json!({"userAgent":result["userAgent"]});
        self.initialized = Some(init.clone());
        Ok(init)
    }

    pub fn open_thread(
        &mut self,
        io: &mut impl Stdio,
        params: Value,
        session: Option<&str>,
        ephemeral: bool,
        tool: Option<Value>,
    ) -> Result<Value> {
        if !ephemeral
            && let Some(id) = session
            && let Some(loaded) = self.loaded.get(id)
        {
            return Ok(loaded.clone());
        }
        let req = thread_request(self.next_id(), params, session, ephemeral, tool)?;
        let result = self.exchange(io, req, None)?;
        if !ephemeral {
            let id = string(&result["thread"]["id"])?;
            ensure!(
                session.is_some() || !self.loaded.contains_key(id),
                "Codex 返回已占用的会话"
            );
            self.loaded.insert(id.into(),json!({
                "thread":{"id":id,"ephemeral":result["thread"]["ephemeral"]},
                "cwd":result["cwd"],"model":result["model"],
                "approvalPolicy":result["approvalPolicy"],"approvalsReviewer":result["approvalsReviewer"],
                "sandbox":{"type":result["sandbox"]["type"],"networkAccess":result["sandbox"]["networkAccess"]}
            }));
        }
        Ok(result)
    }

    pub fn start_turn(
        &mut self,
        io: &mut impl Stdio,
        thread: &str,
        input: Vec<Value>,
        message_id: Option<&str>,
    ) -> Result<Started> {
        ensure!(
            !self.running.contains_key(thread) && self.running.len() < 32,
            "该 Codex 会话正在运行或已达到并发上限"
        );
        let mut params = json!({"threadId":thread,"input":input});
        if let Some(id) = message_id {
            ensure!(!id.is_empty(), "Codex 消息标识为空");
            params["clientUserMessageId"] = json!(id);
        }
        let slot = self.running.entry(thread.into()).or_default();
        slot.replay = message_id.map(|id| Replay::new(thread, id));
        let mut pending = Vec::new();
        let id = self.next_id();
        let result = self.exchange(
            io,
            json!({"id":id,"method":"turn/start","params":params}),
            Some(&mut pending),
        )?;
        let ack = started(result, thread, pending)?;
        let slot = self.running.get_mut(thread).context("Codex 轮次已失效")?;
        slot.turn = Some(ack.id.clone());
        if let Some(replay) = &mut slot.replay {
            replay.bind(&ack.id);
        }
        Ok(ack)
    }

    pub fn cache_text(&mut self, frame: &Value, text: &str) -> Result<()> {
        let thread = string(&frame["params"]["threadId"])?;
        let slot = self
            .running
            .get_mut(thread)
            .context("Codex 消息不属于已知会话")?;
        if let Some(replay) = &mut slot.replay {
            replay.push(frame, text)?;
        }
        Ok(())
    }

    pub(super) fn exchange(
        &mut self,
        io: &mut impl Stdio,
        request: Value,
        mut pending: Option<&mut Vec<Value>>,
    ) -> Result<Value> {
        let id = request["id"].as_u64().context("Codex 请求缺少序号")?;
        let starting = request["method"] == "turn/start";
        let current = request["params"]["threadId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        io.send(request)?;
        loop {
            let frame = match io.recv() {
                Err(error) if starting && io.cancelled() => {
                    // turn/start was fully written. Wait briefly for its exact
                    // receipt so a stop cannot hit another loaded thread.
                    let deadline = Instant::now() + Duration::from_millis(1500);
                    let confirmed = self.interrupt_starting(io, &current, id, deadline);
                    return Err(error.context(InterruptReceipt::from_exchange(confirmed)));
                }
                result => result?,
            };
            if self.route_other(&current, &frame)? || self.discard_late_probe(&frame) {
                continue;
            }
            if frame.get("method").is_some() {
                self.observe_notification(&frame)?;
                if let Some(queue) = &mut pending {
                    ensure!(queue.len() < 128, "Codex 在启动前发送了过多事件");
                    queue.push(frame);
                }
                continue;
            }
            return rpc_response(frame, id);
        }
    }

    fn interrupt_starting(
        &mut self,
        io: &mut impl Stdio,
        thread: &str,
        id: u64,
        deadline: Instant,
    ) -> Result<()> {
        while Instant::now() < deadline {
            let frame = io.recv_interrupt(deadline)?;
            if self.route_other(thread, &frame)? || self.discard_late_probe(&frame) {
                continue;
            }
            if frame.get("method").is_some() {
                self.observe_notification(&frame)?;
                continue;
            }
            let receipt = rpc_response(frame, id)?;
            let turn = &receipt["turn"];
            ensure!(
                turn["status"] == "inProgress" && turn["error"].is_null(),
                "Codex 没有活动轮次"
            );
            return self.interrupt(io, thread, string(&turn["id"])?, deadline);
        }
        anyhow::bail!("Codex 中断确认超时")
    }

    pub fn observe_notification(&mut self, frame: &Value) -> Result<()> {
        ensure!(
            frame.get("id").is_none()
                && frame.get("result").is_none()
                && frame.get("error").is_none(),
            "Codex 通知混入请求或应答"
        );
        let method = string(&frame["method"])?;
        let p = &frame["params"];
        if (matches!(
            method,
            "thread/closed" | "thread/archived" | "model/rerouted"
        ) || (method == "thread/status/changed" && p["status"]["type"] == "notLoaded"))
            && let Some(id) = p["threadId"].as_str()
        {
            self.loaded.remove(id);
        }
        Ok(())
    }

    pub fn track_steer(&mut self, thread: &str, id: Option<u64>) {
        if let Some(id) = id {
            self.steering.insert(thread.into(), id);
        } else {
            self.steering.remove(thread);
        }
    }

    pub fn track_probe(&mut self, thread: &str, id: String) {
        self.probes.insert(id, Some(thread.into()));
    }

    pub fn discard_late_probe(&mut self, frame: &Value) -> bool {
        frame.get("method").is_none()
            && frame["id"]
                .as_str()
                .is_some_and(|id| self.probes.remove(id).is_some())
    }

    pub fn retire(&mut self) {
        self.initialized = None;
    }

    pub fn reusable(&self) -> bool {
        self.initialized.is_some()
            && self.steering.is_empty()
            && self.running.is_empty()
            && self.loaded.len() < 32
            && self.probes.len() < 8
    }

    /// A successful RPC alone can also mean that normal completion won the race.
    /// Consume both frames in either order. Never retarget another active turn.
    pub fn interrupt(
        &mut self,
        io: &mut impl Stdio,
        thread: &str,
        turn: &str,
        deadline: Instant,
    ) -> Result<()> {
        ensure!(
            !turn.is_empty() && Instant::now() < deadline,
            "Codex 中断缺少轮次或已超时"
        );
        let id = self.next_id();
        io.send(
            json!({"id":id,"method":"turn/interrupt","params":{"threadId":thread,"turnId":turn}}),
        )?;
        let mut ack = false;
        let mut interrupted = false;
        while !ack || !interrupted {
            ensure!(Instant::now() < deadline, "Codex 中断未确认");
            let frame = io.recv_interrupt(deadline)?;
            if self.route_other(thread, &frame)? || self.discard_late_probe(&frame) {
                continue;
            }
            // An in-flight steer may resolve after cancellation. It is
            // neither the interrupt receipt nor permission to resend input.
            if let Some(&wire) = self.steering.get(thread)
                && accepted(&frame, turn, wire).is_some()
            {
                self.steering.remove(thread);
                continue;
            }
            if frame.get("method").is_none() {
                ensure!(
                    !ack && rpc_response(frame, id)? == json!({}),
                    "Codex 中断回执无效"
                );
                ack = true;
            } else {
                self.observe_notification(&frame)?;
                let p = &frame["params"];
                if frame["method"] == "turn/completed"
                    && p["threadId"] == thread
                    && p["turn"]["id"] == turn
                {
                    ensure!(
                        !interrupted && p["turn"]["status"] == "interrupted",
                        "Codex 轮次已结束，未确认中断"
                    );
                    interrupted = true;
                }
            }
        }
        Ok(())
    }
}
