//! In-memory ACP peers. No child process, filesystem, network or credentials.
use super::*;
use std::{cell::RefCell, collections::VecDeque};

#[derive(Default)]
struct Peer {
    rx: VecDeque<Value>,
    tx: Vec<Value>,
    catalogs: RefCell<Vec<Vec<commands::Entry>>>,
    text: String,
    sessions: Vec<String>,
    models: Vec<String>,
    approvals: usize,
    denied: bool,
    reject: bool,
    background: bool,
}

impl Host for Peer {
    fn client_version(&self) -> &'static str {
        "test"
    }
    fn cwd(&self) -> &str {
        "/workspace"
    }
    fn send(&mut self, frame: Value) -> Result<()> {
        self.tx.push(frame);
        Ok(())
    }
    fn recv(&mut self) -> Result<Value> {
        self.rx.pop_front().context("missing frame")
    }
    fn blocks(&self, prompt: &str, _: bool) -> Result<Vec<Value>> {
        Ok(vec![json!({"type":"text","text":prompt})])
    }
    fn session(&mut self, id: &str) -> Result<()> {
        self.sessions.push(id.into());
        Ok(())
    }
    fn confirmed_model(&mut self, model: &str) -> Result<()> {
        self.models.push(model.into());
        Ok(())
    }
    fn foreground(&self) -> bool {
        !self.background
    }
    fn replace_completions(&self, entries: Vec<commands::Entry>) {
        self.catalogs.borrow_mut().push(entries)
    }
    fn delta(&mut self, text: &str) -> Result<()> {
        self.text.push_str(text);
        Ok(())
    }
    fn tool(&mut self, _: &str, _: &str, _: &str, _: &str) -> Result<()> {
        Ok(())
    }
    fn tools_allowed(&self) -> bool {
        true
    }
    fn denied(&self) -> bool {
        self.denied
    }
    fn approve(&mut self, id: &str, name: &str, detail: &str) -> Result<bool> {
        assert_eq!((id, name), ("t", "shell"));
        assert!(detail.contains("printf hello"));
        self.approvals += 1;
        self.denied = self.reject;
        Ok(!self.reject)
    }
    fn cli_failed(&self) -> Result<bool> {
        Ok(false)
    }
}

fn reply(id: u64, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}
fn hello() -> Value {
    reply(
        1,
        json!({"protocolVersion":1,"agentInfo":{"name":"OpenCode","version":"2.7.0"},
    "agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{}}}}),
    )
}
fn model() -> Value {
    reply(
        3,
        json!({"configOptions":[{"id":"model","currentValue":"local/test"}]}),
    )
}
fn end() -> Value {
    reply(4, json!({"stopReason":"end_turn"}))
}
fn update(id: &str, u: Value) -> Value {
    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":id,"update":u}})
}
fn commands(id: &str, label: &str) -> Value {
    update(
        id,
        json!({"sessionUpdate":"available_commands_update","availableCommands":[
    {"name":"test","description":label},{"name":"test","description":"skill"}]}),
    )
}
fn chunk(id: &str, text: &str) -> Value {
    update(
        id,
        json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}),
    )
}
fn peer(rx: impl IntoIterator<Item = Value>) -> Peer {
    Peer {
        rx: rx.into_iter().collect(),
        ..Peer::default()
    }
}

#[test]
fn native_prompt_replaces_same_name_during_each_request_and_isolates_sessions() -> Result<()> {
    let mut p = peer([
        hello(),
        commands("a", "old"),
        commands("a", "new"),
        commands("b", "foreign"),
        reply(2, json!({"sessionId":"a"})),
        commands("a", "model"),
        commands("b", "foreign"),
        model(),
        commands("a", "live"),
        commands("b", "foreign"),
        chunk("a", "你"),
        update(
            "a",
            json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"private"}}),
        ),
        chunk("a", "好"),
        end(),
    ]);
    let prompt = "/test  one\n  two";
    run(&mut p, None, prompt, "test")?;
    assert_eq!(p.sessions, ["a"]);
    assert_eq!(p.models, ["test"]);
    assert_eq!(p.text, "你好");
    assert_eq!(
        p.catalogs.into_inner(),
        ["new", "model", "live"].map(|s| vec![("/test".into(), s.into(), None)])
    );
    assert_eq!(p.tx.len(), 4);
    assert_eq!(p.tx[0]["method"], "initialize");
    assert_eq!(p.tx[0]["params"]["clientInfo"]["version"], "test");
    assert_eq!(p.tx[1]["method"], "session/new");
    assert_eq!(
        p.tx[1]["params"],
        json!({"cwd":"/workspace","mcpServers":[],"additionalDirectories":[]})
    );
    assert_eq!(p.tx[2]["method"], "session/set_config_option");
    assert_eq!(
        p.tx[2]["params"],
        json!({"sessionId":"a","configId":"model","value":"local/test"})
    );
    assert_eq!(p.tx[3]["method"], "session/prompt");
    assert_eq!(
        p.tx[3]["params"],
        json!({"sessionId":"a","prompt":[{"type":"text","text":prompt}]})
    );
    Ok(())
}

#[test]
fn resume_load_and_generic_acp_never_replay_or_retry() -> Result<()> {
    for resume in [true, false] {
        let mut h = hello();
        if !resume {
            h["result"]["agentCapabilities"] = json!({"loadSession":true});
        }
        let mut p = peer([
            h,
            chunk("a", "history"),
            commands("a", "old"),
            reply(2, json!({})),
            model(),
            chunk("a", "new"),
            end(),
        ]);
        p.background = true;
        run(&mut p, Some("a"), "hello", "test")?;
        assert_eq!(
            p.tx[1]["method"],
            if resume {
                "session/resume"
            } else {
                "session/load"
            }
        );
        assert!(p.catalogs.borrow().is_empty());
        assert_eq!(p.text, "new");
    }
    let mut p = peer([
        hello(),
        commands("a", "bad"),
        reply(2, json!({"sessionId":"b"})),
    ]);
    assert!(run(&mut p, Some("a"), "hello", "test").is_err());
    assert_eq!(p.tx.len(), 2);
    assert!(p.catalogs.borrow().is_empty());
    let mut p = peer([
        reply(1, json!({"protocolVersion":1})),
        reply(2, json!({"sessionId":"a"})),
        end(),
    ]);
    run_acp(&mut p, None, "hello", None)?;
    assert!(p.tx[1]["params"].get("additionalDirectories").is_none());
    assert_eq!(p.tx[2]["method"], "session/prompt");
    assert!(p.sessions.is_empty());
    Ok(())
}

#[test]
fn permissions_bind_to_announced_call_and_cannot_select_always() {
    let tool = json!({"toolCallId":"t","name":"shell","rawInput":{"command":"printf hello"}});
    let mut start = tool.clone();
    start["sessionUpdate"] = json!("tool_call");
    start["status"] = json!("pending");
    for mode in ["allow", "deny", "spoof", "child"] {
        let mut ask = json!({"jsonrpc":"2.0","id":4,"method":"session/request_permission","params":{
            "sessionId":"a","toolCall":tool,"options":[{"kind":"allow_once","optionId":"once"},{"kind":"reject_once","optionId":"reject"}]}});
        if mode == "spoof" {
            ask["params"]["options"][0]["optionId"] = json!("always");
        }
        if mode == "child" {
            ask["params"]["toolCall"]["_meta"] = json!({"opencode/child-session":"b"});
        }
        let mut p = peer([
            hello(),
            reply(2, json!({"sessionId":"a"})),
            model(),
            update("a", start.clone()),
            ask,
            update(
                "a",
                json!({"sessionUpdate":"tool_call_update","toolCallId":"t","status":if mode=="allow"{"completed"}else{"failed"}}),
            ),
            end(),
        ]);
        p.reject = mode == "deny";
        assert_eq!(run(&mut p, None, "hello", "test").is_ok(), mode == "allow");
        assert_eq!(p.approvals, usize::from(matches!(mode, "allow" | "deny")));
        if mode == "allow" || mode == "deny" {
            assert_eq!(
                p.tx[4]["result"]["outcome"],
                json!({"outcome":"selected","optionId":if mode=="allow"{"once"}else{"reject"}})
            );
        } else if mode == "spoof" {
            assert_eq!(p.tx[4]["result"]["outcome"], json!({"outcome":"cancelled"}));
        }
        if mode != "allow" {
            assert_eq!(
                p.tx.last().unwrap(),
                &json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"a"}})
            );
        }
    }
}

#[test]
fn route_drift_or_foreign_output_aborts_without_a_second_prompt() {
    for bad in [
        chunk("b", "foreign"),
        update(
            "a",
            json!({"sessionUpdate":"config_option_update","configOptions":[{"id":"model","currentValue":"other/test"}]}),
        ),
        reply(4, json!({"sessionId":"b","stopReason":"end_turn"})),
    ] {
        let mut p = peer([
            hello(),
            reply(2, json!({"sessionId":"a"})),
            model(),
            bad,
            end(),
        ]);
        assert!(run(&mut p, None, "hello", "test").is_err());
        assert!(p.text.is_empty());
        assert_eq!(p.tx.len(), 5);
        assert_eq!(p.tx[4]["method"], "session/cancel");
    }
}
