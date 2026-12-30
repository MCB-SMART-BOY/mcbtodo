use super::*;
use std::collections::VecDeque;

#[derive(Default)]
struct Pipe {
    incoming: VecDeque<Value>,
    sent: Vec<(Value, bool)>,
    text: String,
}
impl OmpIo for Pipe {
    fn send(&mut self, f: Value, prompt: bool) -> Result<()> {
        self.sent.push((f, prompt));
        Ok(())
    }
    fn recv(&mut self) -> Result<Value> {
        self.incoming
            .pop_front()
            .ok_or_else(|| anyhow::anyhow!("EOF"))
    }
    fn delta(&mut self, s: &str) -> Result<()> {
        self.text.push_str(s);
        Ok(())
    }
}
fn ok(cmd: &str, data: Value) -> Value {
    json!({"type":"response","command":cmd,"id":cmd,"success":true,"data":data})
}
fn pipe() -> Pipe {
    Pipe{incoming:[
 json!({"type":"ready","protocolVersion":1,"supportedProtocolVersions":[1,2],"maxFrameBytes":1048576,"maxReassembledFrameBytes":67108864}),
 ok("negotiate_protocol",json!({"protocolVersion":2})),
 ok("get_state",json!({"model":{"provider":"mcbtodo","id":"local","api":"openai-completions"},"advisorEnabled":false,"messageCount":0,"isSettled":true})),
 ok("get_available_commands",json!({"commands":[{"name":"context","description":"Show context usage","source":"builtin"},{"name":"tools","source":"builtin"},{"name":"stats","source":"builtin"}]}))
 ].into(),..Pipe::default()}
}
#[test]
fn result_before_ack_waits_for_both_and_settlement() {
    let mut io = pipe();
    let m = json!({"role":"assistant","provider":"mcbtodo","model":"local","content":[{"type":"thinking","thinking":"private"},{"type":"text","text":"你好"}],"stopReason":"stop","usage":{"input":2,"output":3,"totalTokens":5,"extra":"private"}});
    io.incoming.extend([
 json!({"type":"message_update","messageId":"a","message":m,"assistantMessageEvent":{"type":"text_delta","delta":"你"}}),
 json!({"type":"message_end","messageId":"a","message":m}),
 json!({"type":"agent_end"}),
 json!({"type":"prompt_result","id":"prompt","status":"completed","agentInvoked":true,"sessionSettled":false}),
 ok("prompt",Value::Null),
 json!({"type":"session_settled"})]);
    let answer = run(&mut io, "local", "你好").unwrap();
    assert_eq!(answer.text, "你好");
    assert_eq!(io.text, answer.text);
    assert!(io.incoming.is_empty());
    assert_eq!(answer.commands, ["context", "tools"]);
    assert_eq!(
        answer.usage,
        Some(json!({"input":2,"output":3,"totalTokens":5}))
    );
    assert_eq!(
        io.sent
            .iter()
            .map(|(f, p)| (f["type"].as_str().unwrap(), *p))
            .collect::<Vec<_>>(),
        [
            ("negotiate_protocol", false),
            ("get_state", false),
            ("get_available_commands", false),
            ("prompt", true)
        ]
    );
    assert_eq!(io.sent[3].0["message"], "你好");
    assert_eq!(abort_request()["type"], "abort");
}
#[test]
fn no_replay_or_error_text() {
    for (frame, code) in [
        (
            json!({"type":"prompt_result","id":"prompt","status":"error","error":{"httpStatus":429,"message":"private"}}),
            "rate_limit",
        ),
        (
            json!({"type":"prompt_result","id":"prompt","status":"aborted"}),
            "cancelled",
        ),
        (
            json!({"type":"extension_ui_request","method":"confirm"}),
            "protocol",
        ),
        (json!({"type":"tool_execution_start"}), "protocol"),
        (
            json!({"type":"response","command":"prompt","id":"prompt","success":false,"error":"private"}),
            "unknown",
        ),
        (
            json!({"type":"prompt_result","id":"other","status":"completed"}),
            "protocol",
        ),
    ] {
        let mut io = pipe();
        io.incoming.extend([ok("prompt", Value::Null), frame]);
        let err = run(&mut io, "local", "hello").unwrap_err();
        assert_eq!(failure_code(&err), Some(code));
        assert!(!format!("{err:?}").contains("private"));
        assert_eq!(io.sent.len(), 4);
    }
}
#[test]
fn handshake_rejects_mismatch() {
    for i in 0..4 {
        let mut io = pipe();
        io.incoming[i]["id"] = json!("other");
        if i == 0 {
            io.incoming[i]["protocolVersion"] = json!(2);
        }
        assert!(run(&mut io, "local", "hello").is_err());
        assert!(io.sent.iter().all(|(_, p)| !*p));
    }
    let mut io = pipe();
    assert_eq!(
        failure_code(&run(&mut io, "wrong", "hello").unwrap_err()),
        Some("model")
    );
    assert_eq!(io.sent.len(), 2);
}
#[test]
fn no_command_dispatch() {
    for s in [
        "  /help",
        "/stats",
        "/tools arg",
        "/context:arg",
        "!echo x",
        "\n/session delete",
        "",
    ] {
        let mut io = pipe();
        assert!(run(&mut io, "local", s).is_err());
        assert!(io.sent.is_empty());
    }
}
#[test]
fn config_is_keyless_and_local() {
    for url in [
        "http://localhost:80",
        "http://127.0.0.1:82@host",
        "http://127.0.0.1:82/v1?q=x",
        "http://10.0.0.2:82",
        "http://127.0.0.1:0",
    ] {
        assert!(models(url, "local").is_err());
    }
    let m = models("http://127.0.0.1:8123/v1/", "org/a:4").unwrap();
    let p = &m["providers"]["mcbtodo"];
    assert_eq!(p["auth"], "none");
    assert_eq!(p["baseUrl"], "http://127.0.0.1:8123/v1");
    assert!(p.get("apiKey").is_none());
    assert_eq!(p["models"][0]["supportsTools"], false);
}

#[test]
fn chunked_frame_is_atomic() {
    // "{} " followed by ASCII space padding. 4 * 256 KiB crosses the line limit.
    let mut chunks = VecDeque::new();
    for i in 0..4 {
        let mut data = if i == 0 {
            "e30g".to_owned()
        } else {
            "ICAg".to_owned()
        };
        data.push_str(&"ICAg".repeat((1 << 18) / 3 - 1));
        data.push_str("IA==");
        chunks.push_back(json!({"type":"rpc_chunk","chunkId":"a","byteLength":1048576,"count":4,"index":i,"data":data}));
    }
    let mut io = Pipe {
        incoming: chunks.clone(),
        ..Pipe::default()
    };
    assert_eq!(frame::read(&mut io).unwrap(), json!({}));
    chunks[1] = json!({"type":"agent_end"});
    io.incoming = chunks;
    assert!(frame::read(&mut io).is_err());
}

#[test]
fn local_builtin_finishes_on_non_agent_ack() {
    for name in ["context", "tools"] {
        let mut io = pipe();
        io.incoming.extend([
            json!({"type":"command_output","text":"report"}),
            ok("prompt", json!({"agentInvoked":false})),
        ]);
        let answer = run(&mut io, "local", &format!("/{name}")).unwrap();
        assert!(answer.usage.is_none());
        assert_eq!(answer.text, "report");
        assert_eq!(io.text, "report");
        assert_eq!(io.sent.len(), 4);
    }
}

#[test]
fn never_dispatch_unlisted_or_custom_commands_or_accept_agent_turn() {
    let mut io = pipe();
    io.incoming[3]["data"]["commands"][0]["source"] = json!("custom");
    assert!(run(&mut io, "local", "/context").is_err());
    assert_eq!(io.sent.len(), 3);
    for f in [
        ok("prompt", json!({"agentInvoked":true})),
        json!({"type":"extension_ui_request"}),
        json!({"type":"tool_execution_start"}),
        json!({"type":"agent_start"}),
    ] {
        let mut io = pipe();
        io.incoming
            .extend([json!({"type":"command_output","text":"private"}), f]);
        assert!(run(&mut io, "local", "/tools").is_err());
        assert!(io.text.is_empty());
    }
}

#[test]
fn static_model_has_no_provider_fingerprint_or_implicit_discovery() {
    let doc = models("http://127.0.0.1:8123/v1", "local").unwrap();
    let provider = &doc["providers"]["mcbtodo"];
    for key in ["api", "type", "discovery"] {
        assert!(provider.get(key).is_none());
    }
    assert_eq!(provider["models"][0]["api"], "openai-completions");
    assert_eq!(provider["models"][0]["id"], "local");
    assert_eq!(provider["baseUrl"], "http://127.0.0.1:8123/v1");
    assert_eq!(
        settings()["disabledProviders"],
        json!(["ollama", "llama.cpp", "lm-studio"])
    );
    assert_eq!(settings()["usage"]["refreshInterval"], "off");
}

#[test]
fn abort_ack_is_distinct_from_prompt_ack() {
    for input in ["hello", "/context", "/tools"] {
        let mut io = pipe();
        io.incoming.push_back(
            json!({"type":"response","id":abort_request()["id"],"command":"abort","success":true}),
        );
        let err = run(&mut io, "local", input).unwrap_err();
        assert_eq!(failure_code(&err), Some("cancelled"));
        assert_eq!(io.sent.len(), 4);
        assert!(io.text.is_empty());
    }
}

#[test]
fn agent_end_is_not_success_without_prompt_result() {
    let mut io = pipe();
    io.incoming.extend([
        ok("prompt", Value::Null),
        json!({"type":"agent_end"}),
        json!({"type":"prompt_result","id":"prompt","status":"error","error":{"httpStatus":503}}),
    ]);
    assert_eq!(
        failure_code(&run(&mut io, "local", "hello").unwrap_err()),
        Some("service")
    );
}

fn live_state(n: u64, count: u64, after: bool) -> Value {
    let name = if after { "after" } else { "get_state" };
    json!({"type":"response","command":"get_state","id":format!("{name}-{n}"),"success":true,"data":{
    "sessionId":"same","messageCount":count,"model":{"id":"local","provider":"mcbtodo","api":"openai-completions","baseUrl":"http://127.0.0.1:8800/v1"},
    "isSettled":true,"isStreaming":false,"isCompacting":false,"hasPendingAsyncWork":false,"autoCompactionEnabled":false,
    "queuedMessageCount":0,"queuedMessages":{"steering":[],"followUp":[],"liveSteered":0},
    "dumpTools":[],"planModeEnabled":false,"computerActive":false,"advisorEnabled":false,"goal":null,"loop":null
    }})
}

fn live_turn(n: u64, count: u64, input: &str) -> VecDeque<Value> {
    let mut frames = VecDeque::new();
    let mut startup = pipe().incoming;
    if n == 1 {
        startup[1]["id"] = json!("negotiate_protocol-1");
        frames.extend(startup.drain(..2));
    }
    frames.push_back(live_state(n, count, false));
    let mut catalog = startup.pop_back().unwrap();
    catalog["id"] = json!(format!("get_available_commands-{n}"));
    frames.push_back(catalog);
    let id = format!("prompt-{n}");
    let mut ack = ok("prompt", Value::Null);
    ack["id"] = json!(id);
    if input.starts_with('/') {
        ack["data"] = json!({"agentInvoked":false});
        frames.extend([
            json!({"type":"command_output","text":"report"}),
            ack,
            live_state(n, count, true),
        ]);
        return frames;
    }
    let user = json!({"role":"user","content":[{"type":"text","text":input}]});
    let m = json!({"role":"assistant","provider":"mcbtodo","model":"local","stopReason":"stop","content":[{"type":"text","text":"answer"}]});
    let uid = format!("msg-{}", count + 1);
    let aid = format!("msg-{}", count + 2);
    frames.extend([ack,json!({"type":"agent_start"}),json!({"type":"turn_start"}),
 json!({"type":"message_start","messageId":uid,"message":user}),
 json!({"type":"message_end","messageId":uid,"message":user}),
 json!({"type":"message_start","messageId":aid,"message":m}),
 json!({"type":"message_update","messageId":aid,"message":m,"assistantMessageEvent":{"type":"text_delta","delta":"answer"}}),
 json!({"type":"message_end","messageId":aid,"message":m}),
 json!({"type":"turn_end","message":m,"toolResults":[]}),
 json!({"type":"agent_end","isTerminal":true,"yielded":true,"messages":[user,m]}),
 json!({"type":"prompt_result","id":id,"agentInvoked":true,"status":"completed","sessionSettled":n==1}),
 json!({"type":"session_settled"}),live_state(n,count+2,true)]);
    frames
}

#[test]
fn live_session_moves_with_child_and_sends_only_new_inputs() {
    fn movable<T: Send + 'static>() {}
    movable::<OmpSession>();
    let mut session = OmpSession::new("local");
    let mut io = Pipe::default();
    let inputs = ["one", "/context", "/tools", "/context", "two"];
    for (index, input) in inputs.iter().enumerate() {
        io.incoming.extend(live_turn(
            index as u64 + 1,
            if index == 0 { 0 } else { 2 },
            input,
        ));
        let answer = session.run(&mut io, input).unwrap();
        assert_eq!(
            answer.text,
            if input.starts_with('/') {
                "report"
            } else {
                "answer"
            }
        );
        assert!(io.incoming.is_empty());
    }
    let mut ids = std::collections::HashSet::new();
    let mut sent = vec![];
    for (frame, prompt) in &io.sent {
        assert!(ids.insert(frame["id"].as_str().unwrap()));
        if *prompt {
            sent.push(frame["message"].as_str().unwrap());
            assert_eq!(frame.as_object().unwrap().len(), 3);
        }
    }
    assert_eq!(sent, inputs);
    assert_eq!(
        io.sent
            .iter()
            .filter(|(f, _)| f["type"] == "negotiate_protocol")
            .count(),
        1
    );
}

#[test]
fn live_session_rejects_foreign_busy_or_modified_state_before_prompt() {
    for (path, value) in [
        ("/sessionId", json!("other")),
        ("/sessionFile", json!("/external")),
        ("/model/id", json!("other")),
        ("/model/baseUrl", json!("http://127.0.0.1:9999/v1")),
        ("/messageCount", json!(4)),
        ("/isSettled", json!(false)),
        ("/queuedMessages/steering", json!(["other"])),
        ("/queuedMessageCount", json!(1)),
        ("/dumpTools", json!([{"name":"read"}])),
        ("/hasPendingAsyncWork", json!(true)),
        ("/goal", json!({})),
        ("/loop", json!({})),
        ("/isCompacting", json!(true)),
    ] {
        let mut session = OmpSession::new("local");
        let mut io = Pipe {
            incoming: live_turn(1, 0, "one"),
            ..Pipe::default()
        };
        session.run(&mut io, "one").unwrap();
        let mut before = live_state(2, 2, false);
        if path == "/sessionFile" {
            before["data"]["sessionFile"] = value;
        } else {
            *before["data"].pointer_mut(path).unwrap() = value;
        }
        io.incoming.push_back(before);
        assert!(session.run(&mut io, "two").is_err(), "{path}");
        assert_eq!(io.sent.iter().filter(|(_, p)| *p).count(), 1);
    }
}

#[test]
fn live_session_poisoned_on_stale_events_cancel_and_postcheck_failure() {
    for (i, key, value) in [
        (2, "messageCount", json!(2)),
        (4, "id", json!("wrong")),
        (7, "messageId", json!("msg-0")),
        (10, "messageId", json!("msg-1")),
        (12, "toolResults", json!([{}])),
        (13, "isTerminal", json!(false)),
        (14, "id", json!("old")),
        (16, "sessionId", json!("external")),
    ] {
        let mut session = OmpSession::new("local");
        let mut io = Pipe {
            incoming: live_turn(1, 0, "one"),
            ..Pipe::default()
        };
        if i == 2 || i == 16 {
            io.incoming[i]["data"][key] = value;
        } else {
            io.incoming[i][key] = value;
        }
        assert!(session.run(&mut io, "one").is_err(), "{key}");
        let sent = io.sent.len();
        assert_eq!(
            failure_code(&session.run(&mut io, "retry").unwrap_err()),
            Some("session")
        );
        assert_eq!(io.sent.len(), sent);
    }
    for frame in [
        json!({"type":"queue_update","steering":[],"followUp":["x"],"liveSteered":0}),
        json!({"type":"session_info_update","sessionId":"another"}),
        json!({"type":"response","command":"abort","id":"cancel","success":true}),
        json!({"type":"tool_execution_start"}),
    ] {
        let mut session = OmpSession::new("local");
        let mut io = Pipe {
            incoming: live_turn(1, 0, "one"),
            ..Pipe::default()
        };
        io.incoming.insert(5, frame);
        assert!(session.run(&mut io, "one").is_err());
        assert!(session.run(&mut io, "two").is_err());
        assert_eq!(io.sent.len(), 4);
    }
}

#[test]
fn idle_snapshot_does_not_require_a_notification_and_late_notices_are_harmless() {
    let mut session = OmpSession::new("local");
    let mut io = Pipe {
        incoming: live_turn(1, 0, "one"),
        ..Pipe::default()
    };
    let notice = io.incoming.remove(15).unwrap();
    assert_eq!(notice["type"], "session_settled");
    session.run(&mut io, "one").unwrap();
    io.incoming.push_back(notice);
    io.incoming.extend(live_turn(2, 2, "/context"));
    session.run(&mut io, "/context").unwrap();
    io.incoming.extend(live_turn(3, 2, "two"));
    session.run(&mut io, "two").unwrap();
    assert!(io.incoming.is_empty());
}

#[test]
fn message_ids_are_independent_of_transcript_length() {
    let mut session = OmpSession::new("local");
    let mut io = Pipe::default();
    for (n, input, first, second) in [(1, "one", 4, 7), (2, "two", 9, 14), (3, "three", 4, 7)] {
        io.incoming = live_turn(n, (n - 1) * 2, input);
        for f in &mut io.incoming {
            if f.get("messageId").is_some() {
                let number = if f["message"]["role"] == "user" {
                    first
                } else {
                    second
                };
                f["messageId"] = json!(format!("msg-{number}"));
            }
        }
        let result = session.run(&mut io, input);
        if n == 3 {
            assert_eq!(failure_code(&result.unwrap_err()), Some("protocol"));
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn notification_cannot_replace_a_matching_result_or_a_verified_idle_state() {
    for field in ["isSettled", "messageCount"] {
        let mut session = OmpSession::new("local");
        let mut io = Pipe {
            incoming: live_turn(1, 0, "one"),
            ..Pipe::default()
        };
        io.incoming.back_mut().unwrap()["data"][field] = if field == "isSettled" {
            json!(false)
        } else {
            json!(3)
        };
        assert_eq!(
            failure_code(&session.run(&mut io, "one").unwrap_err()),
            Some("session")
        );
    }
    let mut session = OmpSession::new("local");
    let mut io = Pipe {
        incoming: live_turn(1, 0, "one"),
        ..Pipe::default()
    };
    io.incoming.remove(14);
    assert!(session.run(&mut io, "one").is_err());
}

#[test]
fn second_turn_is_a_delta_even_when_the_prompt_mentions_magic_keywords() {
    assert_eq!(settings()["magicKeywords"]["enabled"], false);
    let mut session = OmpSession::new("local");
    let mut io = Pipe::default();
    let input = "Explain ultrathink and chillax";
    for n in 1..=3 {
        // An identical question is a new user turn. The transcript grows by
        // two, while agent_end contains only the current loop's messages.
        let mut frames = live_turn(n, (n - 1) * 2, input);
        for f in &mut frames {
            if f["type"] == "agent_end" {
                assert_eq!(f["messages"].as_array().unwrap().len(), 2);
                f["messages"][0]["attribution"] = json!("user");
            } else if f["message"]["role"] == "user" {
                f["message"]["attribution"] = json!("user");
            }
        }
        io.incoming.extend(frames);
        assert_eq!(session.run(&mut io, input).unwrap().text, "answer");
        assert!(io.incoming.is_empty());
    }
}

#[test]
fn second_turn_rejects_unowned_messages_at_each_boundary() {
    for place in ["message_start", "message_end", "agent_end", "snapshot"] {
        let mut session = OmpSession::new("local");
        let mut io = Pipe {
            incoming: live_turn(1, 0, "first"),
            ..Pipe::default()
        };
        session.run(&mut io, "first").unwrap();
        io.incoming = live_turn(2, 2, "next");
        let extra =
            json!({"role":"developer","synthetic":true,"attribution":"agent","content":"private"});
        match place {
            "snapshot" => io.incoming.back_mut().unwrap()["data"]["messageCount"] = json!(5),
            "agent_end" => io
                .incoming
                .iter_mut()
                .find(|f| f["type"] == "agent_end")
                .unwrap()["messages"]
                .as_array_mut()
                .unwrap()
                .insert(1, extra),
            _ => {
                let index = io
                    .incoming
                    .iter()
                    .position(|f| {
                        f["type"] == "message_start" && f["message"]["role"] == "assistant"
                    })
                    .unwrap();
                io.incoming.insert(
                    index,
                    json!({"type":place,"messageId":"msg-4","message":extra}),
                );
            }
        }
        assert!(session.run(&mut io, "next").is_err(), "{place}");
        let sent = io.sent.len();
        assert!(session.run(&mut io, "again").is_err());
        assert_eq!(io.sent.len(), sent);
    }
}

#[test]
fn ordinary_at_signs_and_email_are_unchanged_on_the_wire() {
    for input in [
        "@",
        "A @ B",
        "me+tag@example.org",
        "邮箱：姓名@例子.测试",
        "a@b.test @ c@d.test",
        "a@@b",
        "路径中 foo@bar.txt",
        "已经转义 \\@path",
        "(@)",
        "符号 '@' 表示什么",
        r#"What does "@" mean?"#,
        "user.name+tag@example.co.uk",
        "`@`",
    ] {
        let mut io = pipe();
        io.incoming
            .push_back(json!({"type":"prompt_result","id":"prompt","status":"aborted"}));
        assert_eq!(
            failure_code(&run(&mut io, "local", input).unwrap_err()),
            Some("cancelled")
        );
        assert_eq!(io.sent.last().unwrap().0["message"], input);
    }
}

#[test]
fn literalize_file_tokens_before_the_first_and_subsequent_rpc_prompts() {
    let mut session = OmpSession::new("local");
    let mut io = Pipe::default();
    for (i, (input, wire)) in [
        ("@README", r"\@README"),
        ("@`@README", r"\@`\@README"),
        ("@foo @bar", r"\@foo \@bar"),
        (
            "问 @alice 和 alice@example.org",
            r"问 \@alice 和 alice@example.org",
        ),
        (
            "看 (@./foo) [@../bar] <@/dir> {@~/example}",
            r"看 (\@./foo) [\@../bar] <\@/dir> {\@~/example}",
        ),
        (
            r#"@"a b" @'a b' @'@nested'"#,
            r#"\@"a b" \@'a b' \@'\@nested'"#,
        ),
        (
            "@foo\n@bar\t@baz\u{feff}@abc\u{3000}@def",
            "\\@foo\n\\@bar\t\\@baz\u{feff}\\@abc\u{3000}\\@def",
        ),
        ("@x @\u{85}x @ @z", "\\@x \\@\u{85}x @ \\@z"),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(literal_prompt(input), wire);
        assert_eq!(literal_prompt(wire), wire);
        io.incoming
            .extend(live_turn(i as u64 + 1, i as u64 * 2, wire));
        session.run(&mut io, input).unwrap();
        let request = io.sent.iter().rev().find(|(_, p)| *p).unwrap();
        assert_eq!(request.0["message"], wire);
    }
}
