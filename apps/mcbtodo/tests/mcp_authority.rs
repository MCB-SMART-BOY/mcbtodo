//! The owner, the MCP process and the SQLite service are separate processes.
//! Never inherit a user's root, credentials or daemon from the environment.
#![cfg(all(target_os = "linux", feature = "meros-graph"))]

use anyhow::{Result, ensure};
use mcbtodo_platform::WorkspacePaths;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[path = "mcp_authority/disconnect.rs"]
mod disconnect;

const PRIVATE: &str = "PRIVATE_FIXTURE_CONTENT";

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn command(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mcbtodo"));
    cmd.env_clear()
        .env("HOME", home)
        .current_dir(home)
        .arg("--vault")
        .arg(WorkspacePaths::from_home(home.to_owned()).vault_root());
    cmd
}

fn cli(mut cmd: Command, args: &[&str], input: Option<Value>) -> Result<String> {
    let mut child = cmd
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    if let Some(input) = input {
        writeln!(child.stdin.take().unwrap(), "{input}")?;
    }
    let output = child.wait_with_output()?;
    ensure!(output.status.success(), "CLI exited with {}", output.status);
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

struct Fixture {
    service: Process,
    home: tempfile::TempDir,
    scope: String,
    member: String,
    ticket: PathBuf,
    grant: String,
}

impl Fixture {
    fn new(rights: &str) -> Result<Self> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        cli(command(root), &["workspace", "init", "Publication"], None)?;
        let mut service = Process(command(root).arg("serve").stdout(Stdio::null()).spawn()?);
        let socket = WorkspacePaths::from_home(root.to_owned()).socket_path();
        let limit = Instant::now() + Duration::from_secs(10);
        while UnixStream::connect(&socket).is_err() {
            ensure!(
                service.0.try_wait()?.is_none() && Instant::now() < limit,
                "service unavailable"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let owner = |args: &[&str]| -> Result<Value> {
            Ok(serde_json::from_str(&cli(command(root), args, None)?)?)
        };
        let scope = owner(&["workspace", "scope", "Editing"])?["created"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let member = owner(&["user", "add", "Contributor"])?["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let grant = owner(&["--scope", &scope, "grant", &member, "--rights", rights])?["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let ticket = root.join("fixture.session");
        owner(&[
            "--scope",
            &scope,
            "session",
            "open",
            &member,
            "--out",
            ticket.to_str().unwrap(),
        ])?;
        Ok(Self {
            service,
            home,
            scope,
            member,
            ticket,
            grant,
        })
    }

    fn scoped(&self) -> Command {
        let mut cmd = command(self.home.path());
        cmd.args(["--scope", &self.scope]);
        cmd
    }

    fn peer(&self) -> Command {
        let mut cmd = self.scoped();
        cmd.env("MCB_SESSION", &self.ticket);
        cmd
    }

    fn json(&self, args: &[&str]) -> Result<Value> {
        Ok(serde_json::from_str(&cli(self.scoped(), args, None)?)?)
    }

    fn apply(&self, action: Value) -> Result<Value> {
        let request = json!({"base":self.json(&["workspace","head"])?,"request_id":Uuid::new_v4(),"actions":[action]});
        Ok(serde_json::from_str(&cli(
            self.scoped(),
            &["workspace", "apply"],
            Some(request),
        )?)?)
    }

    fn prepare_and_apply(&self, args: &[&str]) -> Result<()> {
        let head = self.json(&["workspace", "head"])?;
        let mut prepare = vec!["--prepare", "workspace"];
        prepare.extend_from_slice(args);
        let request = self.json(&prepare)?;
        assert_eq!(request["base"], head);
        assert_eq!(self.json(&["workspace", "head"])?, head);
        let key = request["request_id"].as_str().unwrap().to_owned();
        let applied: Value =
            serde_json::from_str(&cli(self.scoped(), &["workspace", "apply"], Some(request))?)?;
        assert_eq!(applied["request_id"], key);
        assert_eq!(applied, self.json(&["workspace", "receipt", &key])?);
        Ok(())
    }

    fn assign(&self, item: &str, executor: Value) -> Result<()> {
        self.apply(json!({"op":"assign","id":item,"assignment":{"executor":executor,"reviewer":"me","observers":[{"person":PRIVATE}]}}))?;
        Ok(())
    }

    fn mcp(&self, args: &[&str]) -> Result<Channel> {
        let mut child = Process(
            self.peer()
                .args(["mcp", "serve"])
                .args(args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let output = BufReader::new(child.0.stdout.take().unwrap());
        Ok(Channel {
            child,
            output,
            id: 0,
        })
    }
}

struct Channel {
    child: Process,
    output: BufReader<ChildStdout>,
    id: u32,
}

impl Channel {
    fn rpc(&mut self, method: &str, mut params: Value) -> Result<Value> {
        self.id += 1;
        params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}});
        let frame = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        writeln!(self.child.0.stdin.as_mut().unwrap(), "{frame}")?;
        let mut line = String::new();
        ensure!(
            self.output.read_line(&mut line)? > 0,
            "MCP exited before replying"
        );
        assert!(!line.contains(PRIVATE));
        let reply: Value = serde_json::from_str(&line)?;
        assert_eq!(reply["id"], self.id);
        assert_eq!(reply["jsonrpc"], "2.0");
        Ok(reply)
    }

    fn call(&mut self, name: &str, args: Value) -> Result<Value> {
        self.rpc("tools/call", json!({"name":name,"arguments":args}))
    }

    fn success(&mut self, name: &str, args: Value) -> Result<Value> {
        let mut reply = self.call(name, args)?;
        assert!(reply.get("error").is_none());
        let r = &mut reply["result"];
        assert_eq!(r["resultType"], "complete");
        assert_ne!(
            r["isError"], true,
            "{name} failed: {}",
            r["structuredContent"]
        );
        assert!(r["structuredContent"].is_object());
        Ok(r["structuredContent"].take())
    }

    fn unavailable(&mut self, name: &str) -> Result<()> {
        let reply = self.call(name, json!({}))?;
        assert_eq!(reply["error"]["code"], -32602);
        assert!(reply.get("result").is_none());
        Ok(())
    }

    fn failed(&mut self, name: &str, args: Value) -> Result<Value> {
        let mut reply = self.call(name, args)?;
        assert!(reply.get("error").is_none());
        assert_eq!(reply["result"]["isError"], true);
        let data = reply["result"]["structuredContent"].take();
        assert!(data["code"].is_string() && data["action"].is_string());
        Ok(data)
    }
}

#[test]
fn a_drafter_cannot_publish_or_see_execution_details() -> Result<()> {
    let f = Fixture::new("read,draft")?;
    let first = cli(f.scoped(), &["add", "Proofread", "--ids"], None)?;
    let next = cli(
        f.scoped(),
        &["add", "Print", "--after", &first, "--ids"],
        None,
    )?;
    let outside = cli(command(f.home.path()), &["add", PRIVATE, "--ids"], None)?;
    f.assign(&first, json!({"agent":PRIVATE}))?;
    let mut peer = f.mcp(&[])?;
    let who = peer.success("daily_whoami", json!({}))?;
    assert_eq!(who["user"]["id"], f.member);
    assert_eq!(who["scope"], f.scope);
    for name in [
        "workspace_submit",
        "workspace_changes",
        "daily_plan_apply",
        "daily_plan_undo",
        "run_status",
        "run_start",
    ] {
        peer.unavailable(name)?;
    }
    let shown = peer.success("daily_show", json!({"target":first}))?;
    assert_eq!(shown["rows"][0]["item"]["id"], first);
    assert!(shown["rows"][0]["item"].get("execution").is_none());
    let why = peer.success("daily_why", json!({"target":next}))?;
    assert_eq!(why["rows"][0]["blocked_by"], json!([first]));
    peer.failed("daily_show", json!({"target":outside}))?;
    let draft=peer.success("daily_plan_draft",json!({"edits":[{"action":"create","key":"check","title":"Check attachments","requires":[]}]}))?;
    assert_eq!(draft["status"], "draft");
    let mut enabled = f.mcp(&["--allow-plan-decisions"])?;
    let denial = enabled.failed(
        "daily_plan_apply",
        json!({"id":draft["id"],"proof":draft["proof"]}),
    )?;
    assert_eq!(denial["code"], "permission_denied");
    let id = draft["id"].as_str().unwrap();
    let reviewed = f.json(&["plan", "show", id, "--json"])?;
    assert_eq!(reviewed["status"], "draft");
    assert_eq!(reviewed["proof"], draft["proof"]);
    let decision = f.json(&[
        "plan",
        "apply",
        id,
        "--proof",
        reviewed["proof"].as_str().unwrap(),
        "--json",
    ])?;
    assert_eq!(decision["status"], "applied");
    cli(command(f.home.path()), &["revoke", &f.grant], None)?;
    assert_eq!(
        peer.failed("daily_next", json!({}))?["code"],
        "permission_denied"
    );
    Ok(())
}

#[test]
fn the_run_channel_has_a_closed_catalog() -> Result<()> {
    let f = Fixture::new("read,write")?;
    let item = cli(f.scoped(), &["add", "Check", "--ids"], None)?;
    f.assign(&item, json!({"member":f.member}))?;
    let mut peer = f.mcp(&["--allow-run", &item])?;
    let list = peer.rpc("tools/list", json!({}))?;
    let mut names: Vec<_> = list["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "run_finish",
            "run_receipt",
            "run_start",
            "run_status",
            "run_stop"
        ]
    );
    for name in [
        "workspace_submit",
        "daily_whoami",
        "daily_next",
        "daily_plan_apply",
        "scope_notes",
        "run_review",
        "run_assign",
        "daily_done",
    ] {
        peer.unavailable(name)?;
    }
    Ok(())
}

#[test]
fn run_mode_requires_a_named_scope_and_cannot_be_combined_with_other_tools() -> Result<()> {
    let f = Fixture::new("read,write")?;
    let item = cli(f.scoped(), &["add", "Proofread", "--ids"], None)?;
    f.assign(&item, json!({"member":f.member}))?;
    let refused = |cmd: &mut Command| -> Result<()> {
        let out = cmd.stdin(Stdio::null()).output()?;
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains(PRIVATE));
        Ok(())
    };
    let args = ["mcp", "serve", "--allow-run", &item];
    refused(f.scoped().args(args))?;
    // Exercise the real local default first, so a refusal cannot be due to
    // a missing local service. Require TLS even when a local ticket would work.
    let default_root = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mcbtodo"));
        cmd.env_clear()
            .env("HOME", f.home.path())
            .current_dir(f.home.path())
            .args(["--scope", &f.scope]);
        cmd
    };
    let local = default_root()
        .env("MCB_SESSION", &f.ticket)
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    assert!(local.status.success());
    refused(default_root().arg("--require-remote").args(args))?;
    refused(
        default_root()
            .env("MCB_SESSION", &f.ticket)
            .arg("--require-remote")
            .args(args),
    )?;
    refused(
        command(f.home.path())
            .env("MCB_SESSION", &f.ticket)
            .args(args),
    )?;
    for flag in [
        "--allow-scope-notes",
        "--allow-work-changes",
        "--allow-plan-decisions",
        "--allow-daily-writes",
    ] {
        refused(f.peer().args(args).arg(flag))?;
    }
    let mut ordinary = f.mcp(&["--allow-work-changes"])?;
    ordinary.unavailable("run_status")?;
    let base = f.json(&["workspace", "head"])?;
    for action in [
        json!({"op":"assign","id":item,"assignment":{"executor":"me"}}),
        json!({"op":"run","update":{"item":item,"run":Uuid::new_v4(),"operation":"start","executor":{"member":f.member},"at":"2020-01-01T00:00:00Z"}}),
    ] {
        let denied = ordinary.failed(
            "workspace_submit",
            json!({"request":{"base":base,"request_id":Uuid::new_v4(),"actions":[action]}}),
        )?;
        assert_eq!(denied["code"], "invalid_arguments");
    }
    assert_eq!(f.json(&["workspace", "head"])?, base);
    Ok(())
}

#[test]
fn only_a_ready_member_can_start_and_the_owner_decides_after_submission() -> Result<()> {
    let f = Fixture::new("read,write")?;
    let first = cli(f.scoped(), &["add", PRIVATE, "--ids"], None)?;
    let item = cli(
        f.scoped(),
        &["add", "Print", "--after", &first, "--ids"],
        None,
    )?;
    let args = ["--allow-run", item.as_str()];
    f.prepare_and_apply(&["assign", &item, &f.member])?;
    let mut peer = f.mcp(&args)?;
    let blocked = peer.success("run_status", json!({}))?;
    assert_eq!(blocked["item"], item);
    assert_eq!(blocked["scope"], f.scope);
    assert_eq!(blocked["user"], f.member);
    assert_eq!(blocked["can_start"], false);
    assert_eq!(blocked["ready"], false);
    let denied = peer.failed(
        "run_start",
        json!({"request_id":Uuid::new_v4(),"run":Uuid::new_v4(),"base":blocked["base"]}),
    )?;
    assert_eq!(denied["outcome"], "rejected");
    assert_eq!(f.json(&["workspace", "head"])?, blocked["base"]);
    cli(f.scoped(), &["done", &first], None)?;
    let status = peer.success("run_status", json!({}))?;
    assert_eq!(status["can_start"], true);
    let run = Uuid::new_v4();
    let key = Uuid::new_v4();
    let start = json!({"base":status["base"],"request_id":key,"run":run});
    for extra in ["item", "user", "executor", "at", "actions"] {
        let mut bad = start.clone();
        bad[extra] = json!(PRIVATE);
        assert_eq!(peer.failed("run_start", bad)?["code"], "invalid_arguments");
    }
    let started = peer.success("run_start", start)?;
    assert_eq!(started["status"], "running");
    assert_eq!(started["request_id"], json!(key));
    assert_eq!(started["operation"], "start");
    assert_eq!(started["run"], json!(run));
    assert_eq!(started["item"], item);
    assert!(started["commit"].is_string());
    drop(peer);
    // A second process knows only the saved keys. It never resends a write.
    let mut peer = f.mcp(&args)?;
    let query = json!({"operation":"start","request_id":key,"run":run});
    assert_eq!(peer.success("run_receipt", query.clone())?, started);
    for (field, wrong) in [
        ("operation", json!("finish")),
        ("request_id", json!(Uuid::new_v4())),
        ("run", json!(Uuid::new_v4())),
    ] {
        let mut bad = query.clone();
        bad[field] = wrong;
        let unknown = peer.failed("run_receipt", bad)?;
        assert_eq!(unknown["outcome"], "unknown");
        assert_eq!(unknown["action"], "check_receipt");
        assert!(unknown.get("commit").is_none());
    }
    let current = peer.success("run_status", json!({}))?;
    assert_eq!(current["base"], started["cursor"]);
    assert_eq!(current["run"], json!(run));
    assert_eq!(current["can_finish"], true);
    assert_eq!(current["can_start"], false);
    let finish_key = Uuid::new_v4();
    let finish = json!({"base":current["base"],"request_id":finish_key,"run":run,"success":true,"result":PRIVATE});
    let mut wrong = finish.clone();
    wrong["run"] = json!(Uuid::new_v4());
    wrong["request_id"] = json!(Uuid::new_v4());
    assert_eq!(peer.failed("run_finish", wrong)?["outcome"], "rejected");
    let submitted = peer.success("run_finish", finish)?;
    assert_eq!(submitted["status"], "pending_review");
    assert_eq!(submitted["request_id"], json!(finish_key));
    let show = || f.json(&["show", &item, "--json"]);
    let pending = show()?;
    let work = &pending["rows"][0]["item"];
    assert_eq!(work["status"], "todo");
    let history = &work["execution"]["runs"][0];
    assert_eq!(history["started_by"], f.member);
    assert_eq!(history["result"], PRIVATE);
    assert_eq!(history["status"], "pending_review");
    f.prepare_and_apply(&["run", "review", &item, &run.to_string(), "approve"])?;
    let approved = show()?;
    assert_eq!(
        approved["rows"][0]["item"]["execution"]["runs"][0]["status"],
        "approved"
    );
    assert_eq!(approved["rows"][0]["item"]["status"], "todo");
    let checked = peer.success(
        "run_receipt",
        json!({"operation":"finish","run":run,"request_id":finish_key}),
    )?;
    assert_eq!(checked, submitted);
    assert_eq!(peer.success("run_receipt", query)?, started);
    Ok(())
}

#[test]
fn another_assignment_session_or_revoked_grant_cannot_recover_a_run() -> Result<()> {
    let mut f = Fixture::new("read,write")?;
    let item = cli(f.scoped(), &["add", "Print", "--ids"], None)?;
    let other = cli(f.scoped(), &["add", PRIVATE, "--ids"], None)?;
    let args = ["--allow-run", item.as_str()];
    f.assign(&item, json!({"agent":"Contributor"}))?;
    let mut peer = f.mcp(&args)?;
    assert_eq!(
        peer.failed("run_status", json!({}))?["code"],
        "permission_denied"
    );
    f.assign(&item, json!({"member":f.member}))?;
    f.assign(&other, json!({"member":f.member}))?;
    let current = peer.success("run_status", json!({}))?;
    let key = Uuid::new_v4();
    let run = Uuid::new_v4();
    let start = peer.success(
        "run_start",
        json!({"base":current["base"],"request_id":key,"run":run}),
    )?;
    let query = json!({"operation":"start","request_id":key,"run":run});
    let mut unrelated = f.mcp(&["--allow-run", &other])?;
    assert_eq!(
        unrelated.failed("run_receipt", query.clone())?["outcome"],
        "unknown"
    );
    let other_ticket = f.home.path().join("other.session");
    f.json(&[
        "session",
        "open",
        &f.member,
        "--out",
        other_ticket.to_str().unwrap(),
    ])?;
    f.ticket = other_ticket;
    let mut other_session = f.mcp(&args)?;
    assert_eq!(
        other_session.failed("run_receipt", query.clone())?["outcome"],
        "unknown"
    );
    assert_eq!(peer.success("run_receipt", query.clone())?, start);
    let current = peer.success("run_status", json!({}))?;
    let stopped = peer.success(
        "run_stop",
        json!({"base":current["base"],"request_id":Uuid::new_v4(),"run":run,"reason":PRIVATE}),
    )?;
    assert_eq!(stopped["status"], "stopped");
    let saved = f.json(&["show", &item, "--json"])?;
    assert_eq!(
        saved["rows"][0]["item"]["execution"]["runs"][0]["result"],
        PRIVATE
    );
    cli(command(f.home.path()), &["revoke", &f.grant], None)?;
    for (name, args) in [
        ("run_status", json!({})),
        ("run_receipt", query),
        (
            "run_start",
            json!({"base":stopped["cursor"],"request_id":Uuid::new_v4(),"run":Uuid::new_v4()}),
        ),
    ] {
        let denial = peer.failed(name, args)?;
        assert_eq!(denial["code"], "permission_denied");
        assert!(denial.get("commit").is_none());
    }
    Ok(())
}

#[test]
fn a_dropped_reply_is_recovered_by_reading_only_the_original_receipt() -> Result<()> {
    let f = Fixture::new("read,write")?;
    let item = cli(f.scoped(), &["add", "Check", "--ids"], None)?;
    f.assign(&item, json!({"member":f.member}))?;
    let launch = ["--allow-run", item.as_str()];
    let mut peer = f.mcp(&launch)?;
    let ready = peer.success("run_status", json!({}))?;
    let key = Uuid::new_v4();
    let run = Uuid::new_v4();
    let frame = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},
        "name":"run_start","arguments":{"base":ready["base"],"run":run,"request_id":key}
    }});
    // The client discards stdout. Process success cannot attest to a tool result.
    let mut sender = Process(
        f.peer()
            .args(["mcp", "serve"])
            .args(launch)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?,
    );
    writeln!(sender.0.stdin.take().unwrap(), "{frame}")?;
    assert!(sender.0.wait()?.success());
    let receipt = peer.success(
        "run_receipt",
        json!({"request_id":key,"run":run,"operation":"start"}),
    )?;
    assert_eq!(receipt["status"], "running");
    assert_eq!(receipt["request_id"], json!(key));
    assert_eq!(receipt["run"], json!(run));
    assert_eq!(receipt["item"], item);
    let after = f.json(&["workspace", "head"])?;
    assert_eq!(after, receipt["cursor"]);
    assert_eq!(
        after["seq"].as_u64().unwrap(),
        ready["base"]["seq"].as_u64().unwrap() + 1
    );
    let wrong=peer.failed("run_finish",json!({"base":ready["base"],"run":run,"request_id":Uuid::new_v4(),"success":false,"result":PRIVATE}))?;
    assert_eq!(wrong["reason"], "stale_version");
    for (name, field, value) in [
        ("run_finish", "result", "文".repeat(2731)),
        ("run_finish", "result", format!("ok\0{PRIVATE}")),
        ("run_stop", "reason", format!("blocked\0{PRIVATE}")),
    ] {
        let mut args = json!({"base":after,"run":run,"request_id":Uuid::new_v4()});
        if name == "run_finish" {
            args["success"] = json!(false);
        }
        args[field] = json!(value);
        let rejected = peer.failed(name, args)?;
        assert_eq!(rejected["outcome"], "not_sent");
        assert_eq!(rejected["field"], field);
    }
    assert_eq!(after, f.json(&["workspace", "head"])?);
    let failed=peer.success("run_finish",json!({"base":after,"run":run,"request_id":Uuid::new_v4(),"success":false,"result":PRIVATE}))?;
    assert_eq!(failed["status"], "failed");
    Ok(())
}
