//! Real stdio connections for the line-oriented Shell and MCP JSON-RPC.
//! Do not import the server's parser.
use serde_json::json;
use std::{
    io::{BufRead, BufReader},
    sync::mpsc::{Receiver, sync_channel},
};

use super::*;

enum Protocol {
    Metadata,
    Handshake,
    Codex(Value),
}

pub(super) struct Lines {
    child: Daemon,
    replies: Receiver<std::io::Result<String>>,
}

impl Lines {
    pub(super) fn spawn(mut command: Command) -> Result<Self> {
        let mut child = Daemon(
            command
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let stream = child.0.stdout.take().context("missing session stdout")?;
        let (tx, replies) = sync_channel(8);
        thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self { child, replies })
    }

    pub(super) fn send(&mut self, message: impl std::fmt::Display) -> Result<()> {
        let input = self.child.0.stdin.as_mut().context("session closed")?;
        writeln!(input, "{message}")?;
        Ok(())
    }

    pub(super) fn receive(&self, deadline: Instant) -> Result<Value> {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .context("session timed out")?;
        let line = self.replies.recv_timeout(remaining)??;
        Ok(serde_json::from_str(&line)?)
    }

    pub(super) fn turn(&mut self, input: &str) -> Result<Value> {
        self.send(input)?;
        self.receive(Instant::now() + Duration::from_secs(15))
            .with_context(|| format!("waiting for {input}"))
    }

    pub(super) fn finish(mut self) -> Result<()> {
        drop(self.child.0.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(status) = self.child.0.try_wait()? {
                ensure!(status.success(), "session exited with {status}");
                return Ok(());
            }
            ensure!(Instant::now() < deadline, "session did not close");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

pub(super) struct Session {
    io: Lines,
    id: u64,
    protocol: Protocol,
}

impl Session {
    fn spawn(command: Command, protocol: Protocol) -> Result<Self> {
        Ok(Self {
            io: Lines::spawn(command)?,
            id: 0,
            protocol,
        })
    }

    fn request(&mut self, method: &str, mut params: Value, denied: bool) -> Result<Value> {
        if matches!(self.protocol, Protocol::Metadata) {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion":"2026-07-28",
                "io.modelcontextprotocol/clientCapabilities":{}
            });
        }
        self.id += 1;
        self.io
            .send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}))?;
        let deadline = Instant::now() + Duration::from_secs(40);
        loop {
            let mut msg = self
                .io
                .receive(deadline)
                .with_context(|| format!("waiting for {method}"))?;
            if msg.get("id").is_none() && msg["method"].is_string() {
                continue;
            }
            ensure!(msg["id"] == self.id, "mismatched {method} reply: {msg}");
            if denied {
                ensure!(
                    msg["error"]["code"] == -32602 && msg.get("result").is_none(),
                    "expected tool denial: {msg}"
                );
                return Ok(Value::Null);
            }
            ensure!(
                msg.get("error").is_none() && msg.get("result").is_some(),
                "{method} failed: {msg}"
            );
            return Ok(msg["result"].take());
        }
    }

    fn rpc(&mut self, method: &str, params: Value) -> Result<Value> {
        self.request(method, params, false)
    }

    pub(super) fn reader(ws: &Workspace) -> Result<Self> {
        let mut cmd = ws.command("mcbtodo");
        cmd.args(["mcp", "serve"]);
        Self::spawn(cmd, Protocol::Metadata)
    }

    pub(super) fn planner(ws: &Workspace) -> Result<Self> {
        let mut cmd = ws.command("mcbtodo");
        cmd.args(["mcp", "serve", "--allow-plan-decisions"]);
        Self::spawn(cmd, Protocol::Metadata)
    }
    pub(super) fn project_planner(ws: &Workspace) -> Result<Self> {
        let mut cmd = ws.command("mcbtodo");
        cmd.args([
            "mcp",
            "serve",
            "--allow-plan-decisions",
            "--allow-scope-notes",
        ]);
        Self::spawn(cmd, Protocol::Metadata)
    }

    pub(super) fn scoped(ws: &Workspace, scope: &str, work_changes: bool) -> Result<Self> {
        let mut cmd = ws.command("mcbtodo");
        cmd.args(["mcp", "serve", "--scope", scope]);
        if work_changes {
            cmd.arg("--allow-work-changes");
        }
        Self::spawn(cmd, Protocol::Metadata)
    }

    pub(super) fn handshake(ws: &Workspace, edits: bool) -> Result<Self> {
        let mut cmd = ws.command("mcbtodo");
        cmd.args(["mcp", "serve"]);
        if edits {
            cmd.arg("--allow-daily-writes");
        }
        let mut s = Self::spawn(cmd, Protocol::Handshake)?;
        let version = "2025-11-25";
        let hello = s.rpc(
            "initialize",
            json!({"protocolVersion":version,
            "capabilities":{},"clientInfo":{"name":"mcbtodo-smoke","version":"1"}}),
        )?;
        ensure!(
            hello["protocolVersion"] == version,
            "MCP initialization failed"
        );
        s.io.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        Ok(s)
    }

    pub(super) fn inventory(&mut self) -> Result<Value> {
        let result = self.rpc("tools/list", json!({}))?;
        if matches!(self.protocol, Protocol::Metadata) {
            ensure!(
                result["cacheScope"] == "private" && result["ttlMs"] == 0,
                "capability inventory must stay private"
            );
        }
        let mut tools = json!({});
        for t in list(&result["tools"])? {
            let name = text(&t["name"])?;
            ensure!(tools.get(name).is_none(), "duplicate tool {name}");
            tools[name] = t.clone();
        }
        Ok(tools)
    }

    pub(super) fn denied(&mut self, name: &str, args: Value) -> Result<()> {
        self.request("tools/call", json!({"name":name,"arguments":args}), true)
            .with_context(|| format!("denying {name}"))?;
        Ok(())
    }

    pub(super) fn rejected(&mut self, name: &str, args: Value, reason: &str) -> Result<Value> {
        let mut r = self.rpc("tools/call", json!({"name":name,"arguments":args}))?;
        let error = r["structuredContent"].take();
        ensure!(
            r["isError"] == true
                && matches!(
                    error["outcome"].as_str(),
                    Some("rejected" | "not_sent" | "read_failed")
                )
                && error["code"].is_string()
                && error["action"].is_string()
                && error.get("reason").unwrap_or(&error["code"]) == reason
                && !text(&r["content"][0]["text"])?.is_empty(),
            "{name} expected {reason}, got {error}"
        );
        Ok(error)
    }

    pub(super) fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        let mut r = match &self.protocol {
            Protocol::Codex(id) => {
                let server = if name == "daily_add" {
                    "mcbtodo_edits"
                } else {
                    "mcbtodo"
                };
                self.rpc(
                    "mcpServer/tool/call",
                    json!({"threadId":id,"server":server,"tool":name,"arguments":args}),
                )?
            }
            _ => self.rpc("tools/call", json!({"name":name,"arguments":args}))?,
        };
        ensure!(
            r["isError"] != true && r["structuredContent"].is_object(),
            "{name}: {r}"
        );
        ensure!(
            !text(&r["content"][0]["text"])?.is_empty(),
            "missing {name} text"
        );
        Ok(r["structuredContent"].take())
    }

    // Explicit opt-in with an absolute app-server executable. Only tool calls,
    // no model request. Both HOME and CODEX_HOME belong to this fixture.
    pub(super) fn codex(ws: &Workspace, binary: &Path, edits: bool) -> Result<Self> {
        ensure!(
            binary.is_absolute(),
            "--codex requires an absolute executable path"
        );
        let home = ws.paths.home_dir();
        let root = home.join(".codex");
        fs::create_dir(&root)?;
        let mut config = String::from("check_for_update_on_startup = false\n");
        let mut server = |name: &str, args: &str| {
            config.push_str(&format!(
                "[mcp_servers.{name}]\ncommand = {}\nargs = {args}\nenv = {{ HOME = {} }}\n",
                json!(ws.bin.join("mcbtodo")),
                json!(home)
            ));
        };
        server("mcbtodo", r#"["mcp","serve"]"#);
        if edits {
            server("mcbtodo_edits", r#"["mcp","serve","--allow-daily-writes"]"#);
        }
        fs::write(root.join("config.toml"), config)?;
        let mut cmd = ws.command(binary.to_str().context("codex path")?);
        cmd.arg("app-server");
        let mut s = Self::spawn(cmd, Protocol::Codex(Value::Null))?;
        s.rpc("initialize",json!({"clientInfo":{"name":"mcbtodo-smoke","version":"1"},"capabilities":{"experimentalApi":true}}))?;
        s.io.send(json!({"jsonrpc":"2.0","method":"initialized","params":{}}))?;
        let thread=s.rpc("thread/start",json!({"ephemeral":true,"cwd":home,"approvalPolicy":"never","sandbox":"read-only","model":"gpt-5"}))?;
        let id = text(&thread["thread"]["id"])?;
        let inventory = s.rpc(
            "mcpServerStatus/list",
            json!({"threadId":id,"serverName":"mcbtodo"}),
        )?;
        let server = list(&inventory["data"])?
            .iter()
            .find(|s| s["name"] == "mcbtodo")
            .context("no mcbtodo MCP service")?;
        let tools = &server["tools"];
        ensure!(
            tools["daily_review"].is_object()
                && tools["daily_plan_draft"].is_object()
                && tools.get("daily_done").is_none()
                && tools.get("daily_plan_apply").is_none(),
            "unexpected Codex MCP permissions"
        );
        s.protocol = Protocol::Codex(json!(id));
        Ok(s)
    }

    pub(super) fn finish(self) -> Result<()> {
        self.io.finish()
    }
}
