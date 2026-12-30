use super::*;
use std::collections::VecDeque;

const URL: &str = "http://127.0.0.1:1234/v1";
const MODEL: &str = "sample/test:1";

#[derive(Default)]
struct Memory {
    records: VecDeque<Value>,
    sent: Vec<(Value, bool)>,
    visible: String,
    confirmed: String,
    names: Vec<String>,
}

impl PiRpc for Memory {
    fn send(&mut self, cmd: &Value, prompt: bool) -> Result<()> {
        self.sent.push((cmd.clone(), prompt));
        Ok(())
    }
    fn recv(&mut self) -> Result<Value> {
        self.records.pop_front().context("EOF")
    }
    fn delta(&mut self, text: &str) -> Result<()> {
        self.visible.push_str(text);
        Ok(())
    }
    fn model(&mut self, id: &str) -> Result<()> {
        self.confirmed = id.to_owned();
        Ok(())
    }
    fn commands(&mut self, commands: &[PiCommand]) -> Result<()> {
        self.names = commands.iter().map(|c| c.name.clone()).collect();
        Ok(())
    }
}

fn sample() -> Memory {
    let mut io = Memory::default();
    for (i, name) in [
        "get_state",
        "get_commands",
        "set_auto_retry",
        "set_auto_compaction",
        "prompt",
    ]
    .iter()
    .enumerate()
    {
        io.records.push_back(
            json!({"id":format!("req_{}",i+1),"type":"response","command":name,"success":true}),
        );
    }
    io.records[0]["data"] = json!({"model":{"provider":"mcbtodo","api":"openai-completions","baseUrl":URL,"id":MODEL},
        "isStreaming":false,"isCompacting":false,"messageCount":0,"pendingMessageCount":0});
    io.records[1]["data"] = json!({"commands":[]});
    io.records[4]["data"] = json!({"disposition":"started"});
    let user = json!({"role":"user","content":"问题"});
    let answer = json!({"role":"assistant","model":MODEL,"provider":"mcbtodo","api":"openai-completions",
        "stopReason":"stop","content":[{"type":"thinking","thinking":"hidden"},{"type":"text","text":"回复"}],
        "usage":{"input":4,"output":2,"cacheRead":1,"cacheWrite":0,"totalTokens":7}});
    io.records.extend([
        json!({"type":"agent_start"}),json!({"type":"turn_start"}),
        json!({"type":"message_start","message":user}), json!({"type":"message_end","message":user}),
        json!({"type":"message_start","message":{"role":"assistant","content":[]}}),
        json!({"type":"message_update","assistantMessageEvent":{"type":"text_delta","contentIndex":1,"delta":"回"}}),
        json!({"type":"message_end","message":answer}),
        json!({"type":"turn_end","message":answer,"toolResults":[]}),
        json!({"type":"agent_end","messages":[user,answer],"willRetry":false}),
        json!({"type":"agent_settled","aborted":false}),
    ]);
    io
}

fn run(io: &mut Memory) -> Result<PiReply> {
    PiLaunch::new(URL, MODEL)?.run(io, "问题")
}

#[test]
fn isolated_launch() {
    for url in [
        "http://localhost:1/v1",
        "http://127.0.0.1:65536/v1",
        "http://127.0.0.1:80@other:1/v1",
        "http://127.0.0.1:0/v1",
    ] {
        assert!(PiLaunch::new(url, MODEL).is_err());
    }
    for model in ["--tools", "@file", "a b", ""] {
        assert!(PiLaunch::new(URL, model).is_err());
    }
    let launch = PiLaunch::new("http://[::1]:80/v1", MODEL).unwrap();
    assert_eq!(
        launch.models_json()["providers"]["mcbtodo"]["models"][0]["id"],
        MODEL
    );
    let args = launch.args();
    assert_eq!(&args[..2], ["--mode", "rpc"]);
    for flag in [
        "--no-tools",
        "--no-extensions",
        "--no-session",
        "--no-context-files",
        "--no-mcp",
        "--offline",
    ] {
        assert!(args.contains(&flag));
    }
    assert_eq!(abort(), json!({"type":"abort","id":"req_6"}));
}

#[test]
fn accepted_and_settled_in_either_order() {
    for late in [false, true] {
        let mut io = sample();
        if late {
            let ack = io.records.remove(4).unwrap();
            io.records.push_back(ack);
        }
        let result = run(&mut io).unwrap();
        assert!(io.records.is_empty());
        assert_eq!(io.sent.len(), 5);
        assert!(io.sent[..4].iter().all(|(_, prompt)| !*prompt));
        assert_eq!(
            io.sent[4],
            (json!({"type":"prompt","id":"req_5","message":"问题"}), true)
        );
        assert_eq!(io.sent[2].0["enabled"], false);
        assert_eq!(io.sent[3].0["enabled"], false);
        assert_eq!(io.confirmed, MODEL);
        assert_eq!(io.visible, "回");
        assert_eq!(result.text, "回复");
        assert_eq!(
            result.usage,
            PiUsage {
                input: 4,
                output: 2,
                cache_read: 1,
                cache_write: 0,
                total_tokens: 7
            }
        );
    }
}

#[test]
fn no_prompt_on_failed_preflight() {
    for prompt in [" /skill:run", "!cmd", "\n/reload", " "] {
        let mut io = sample();
        assert!(
            PiLaunch::new(URL, MODEL)
                .unwrap()
                .run(&mut io, prompt)
                .is_err()
        );
        assert!(io.sent.is_empty());
    }
    for field in ["id", "provider", "baseUrl", "api"] {
        let mut io = sample();
        io.records[0]["data"]["model"][field] = json!("wrong");
        assert!(run(&mut io).is_err());
        assert_eq!(io.sent.len(), 1);
    }
    let mut io = sample();
    io.records[1]["data"]["commands"] =
        json!([{"source":"extension","name":"x","sourceInfo":{"path":"private"}}]);
    assert!(run(&mut io).is_err());
    assert_eq!(io.names, ["x"]);
    assert_eq!(io.sent.len(), 2);
}

#[test]
fn no_partial_success_or_replay() {
    for n in 0..sample().records.len() {
        let mut io = sample();
        io.records.truncate(n);
        assert!(run(&mut io).is_err());
        assert!(io.sent.iter().filter(|(_, p)| *p).count() <= 1);
    }
    for (idx, path, value) in [
        (4, "/id", json!("other")),
        (4, "/command", json!("abort")),
        (4, "/data/disposition", json!("queued")),
        (4, "/data/disposition", json!("handled")),
        (10, "/assistantMessageEvent/type", json!("toolcall_start")),
        (11, "/message/stopReason", json!("length")),
        (11, "/message/stopReason", json!("aborted")),
        (11, "/message/content/0/type", json!("toolCall")),
        (12, "/toolResults", json!([{}])),
        (13, "/willRetry", json!(true)),
        (14, "/aborted", json!(true)),
    ] {
        let mut io = sample();
        *io.records[idx].pointer_mut(path).unwrap() = value;
        assert!(run(&mut io).is_err());
        assert_eq!(io.sent.len(), 5);
    }
}

#[test]
fn reject_interactions_and_redact_failures() {
    for event in [
        json!({"type":"extension_ui_request","message":"secret"}),
        json!({"type":"tool_execution_start","args":"secret"}),
        json!({"type":"response","id":"req_5","command":"prompt","success":false,"error":"secret"}),
    ] {
        let mut io = sample();
        io.records[4] = event;
        let err = run(&mut io).err().unwrap();
        assert!(!format!("{err:#}").contains("secret"));
        assert_eq!(io.sent.len(), 5);
    }
}

#[test]
fn failure_codes_use_only_rpc_state() {
    for (reason, code) in [
        ("aborted", "cancelled"),
        ("length", "incomplete"),
        ("error", "unknown"),
        ("toolUse", "protocol"),
    ] {
        let mut io = sample();
        io.records[11]["message"]["stopReason"] = json!(reason);
        io.records[11]["message"]["errorMessage"] = json!("secret 429 quota exceeded");
        let e = run(&mut io).err().unwrap().context("host");
        assert_eq!(failure_code(&e), Some(code));
        assert!(!format!("{e:?}").contains("secret"));
    }
    let mut io = sample();
    io.records[4]["success"] = json!(false);
    io.records[4]["error"] = json!("secret authentication failed");
    let e = run(&mut io).err().unwrap();
    assert_eq!(failure_code(&e), Some("unknown"));
    assert!(!format!("{e:?}").contains("secret"));
    let mut io = sample();
    io.records.clear();
    assert_eq!(failure_code(&run(&mut io).err().unwrap()), None);
}

#[test]
fn initial_system_message_may_not_declare_tools() {
    for allowed in [true, false] {
        let mut io = sample();
        let tools = if allowed {
            json!([])
        } else {
            json!([{"name":"bash"}])
        };
        let system = json!({"role":"system","toolsAdded":tools});
        io.records[13]["messages"]
            .as_array_mut()
            .unwrap()
            .insert(0, system.clone());
        io.records
            .insert(7, json!({"type":"message_start","message":system}));
        io.records
            .insert(8, json!({"type":"message_end","message":system}));
        assert_eq!(run(&mut io).is_ok(), allowed);
    }
}

fn stats_io() -> Memory {
    let mut io = sample();
    io.records.truncate(2);
    io.records.push_back(
        json!({"id":"req_3","type":"response","command":"get_session_stats","success":true,
        "data":{"sessionId":"private","apiKey":"secret","cwd":"/home/private",
        "totalMessages":0,"userMessages":0,"assistantMessages":0,"toolCalls":0,"toolResults":0,
        "tokens":{"input":0,"cacheRead":0,"cacheWrite":0,"output":0,"total":0},
        "cost":0,"contextUsage":{"contextWindow":65536,"tokens":0,"percent":0}}}),
    );
    io
}

#[test]
fn session_is_a_read_only_action_without_prompt() {
    let launch = PiLaunch::new(URL, MODEL).unwrap();
    let [command] = read_only_commands() else {
        panic!()
    };
    assert_eq!(command.name, "/session");
    assert!(command.argument_hint.is_none());
    let mut io = stats_io();
    let answer = launch.run(&mut io, "  /session\n").unwrap();
    assert_eq!(io.sent.len(), 3);
    assert_eq!(
        io.sent[0],
        (json!({"type":"get_state","id":"req_1"}), false)
    );
    assert_eq!(
        io.sent[1],
        (json!({"type":"get_commands","id":"req_2"}), false)
    );
    assert_eq!(
        io.sent[2],
        (json!({"type":"get_session_stats","id":"req_3"}), true)
    );
    assert_eq!(answer.usage.total_tokens, 0);
    assert!(answer.text.contains("不含此前对话"));
    assert!(answer.text.contains("0 / 65536"));
    assert!(!answer.text.contains("private") && !answer.text.contains("secret"));
    assert!(io.visible.is_empty());
    for other in [
        "/session extra",
        "/session\nsecond",
        "/sessions",
        "/model",
        "/help",
        "/stats",
        "/copy",
    ] {
        let mut io = stats_io();
        assert!(!is_read_only_command(other));
        assert!(launch.run(&mut io, other).is_err());
        assert!(io.sent.is_empty());
    }
}

#[test]
fn session_totals_are_not_new_usage() {
    let launch = PiLaunch::new(URL, MODEL).unwrap();
    let mut io = stats_io();
    let data = &mut io.records[2]["data"];
    data["tokens"] = json!({"input":7,"cacheRead":11,"cacheWrite":2,"output":5,"total":25});
    data["contextUsage"]["tokens"] = Value::Null;
    data["cost"] = json!(0.123);
    let reply = launch.run(&mut io, "/session").unwrap();
    for expected in ["输入 20", "输出 5", "共 25", "0.123", "用量未知"] {
        assert!(reply.text.contains(expected));
    }
    assert_eq!(reply.usage.total_tokens, 0);
    let mut io = stats_io();
    io.records[2]["data"]
        .as_object_mut()
        .unwrap()
        .remove("contextUsage");
    assert!(
        !launch
            .run(&mut io, "/session")
            .unwrap()
            .text
            .contains("上下文")
    );
}

#[test]
fn session_never_falls_back_or_prints_raw_data() {
    let launch = PiLaunch::new(URL, MODEL).unwrap();
    for (field, value) in [
        ("sessionFile", json!("/home/secret")),
        ("toolCalls", json!(1)),
        ("totalMessages", json!("secret")),
        (
            "tokens",
            json!({"input":u64::MAX,"cacheRead":1,"cacheWrite":0,"output":0,"total":0}),
        ),
    ] {
        let mut io = stats_io();
        io.records[2]["data"][field] = value;
        let e = launch.run(&mut io, "/session").err().unwrap();
        assert!(!format!("{e:?}").contains("secret"));
        assert_eq!(io.sent.len(), 3);
        assert!(io.sent.iter().all(|(v, _)| v["type"] != "prompt"));
    }
    let mut io = stats_io();
    io.records[2]["success"] = json!(false);
    io.records[2]["error"] = json!("secret");
    let e = launch.run(&mut io, "/session").err().unwrap();
    assert_eq!(failure_code(&e), Some("unknown"));
    assert!(!format!("{e:?}").contains("secret"));
    assert_eq!(io.sent.len(), 3);
}

mod live;
