use super::*;
use std::collections::VecDeque;

#[derive(Default)]
struct Replay {
    frames: VecDeque<Value>,
    sent: Vec<Value>,
}

impl Stdio for Replay {
    fn recv_interrupt(&mut self, _: std::time::Instant) -> Result<Value> {
        self.recv()
    }
    fn send(&mut self, frame: Value) -> Result<()> {
        self.sent.push(frame);
        Ok(())
    }
    fn recv(&mut self) -> Result<Value> {
        self.frames.pop_front().context("missing fixture")
    }
}

#[test]
fn handshake_orders_requests_and_replays_early_text_once() -> Result<()> {
    let mut io = Replay {
        frames: VecDeque::from([
            json!({"id":1,"result":{"userAgent":"sample"}}),
            json!({"method":"thread/started","params":{}}),
            json!({"id":2,"result":{"thread":{"id":"s","ephemeral":false},"cwd":"/work"}}),
            json!({"method":"item/agentMessage/delta","params":{"threadId":"s","turnId":"t","itemId":"a","delta":"你"}}),
            json!({"id":3,"result":{"turn":{"id":"t","status":"inProgress"}}}),
        ]),
        ..Replay::default()
    };
    let mut server = Session::default();
    let init = server.initialize(&mut io, "test")?;
    let response = server.open_thread(&mut io, json!({"cwd":"/work"}), None, false, None)?;
    let thread = matching_thread(&response, "/work", None, false)?;
    let input = json!({"type":"text","text":"hello"});
    let started = server.start_turn(&mut io, thread, vec![input.clone()], Some("message-1"))?;
    assert_eq!(
        io.sent,
        [
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"mcbtodo","version":"test"},"capabilities":{"experimentalApi":true}}}),
            json!({"method":"initialized"}),
            json!({"id":2,"method":"thread/start","params":{"cwd":"/work","ephemeral":false}}),
            json!({"id":3,"method":"turn/start","params":{"threadId":"s","input":[input],"clientUserMessageId":"message-1"}})
        ]
    );
    assert_eq!(
        skills_request(&init, true, "/work").unwrap()["method"],
        "skills/list"
    );
    let mut turn = Turn::new(thread, &started.id);
    assert_eq!(started.pending.len(), 1);
    assert!(matches!(
        turn.observe(&started.pending[0])?,
        Notification::Text("你")
    ));
    let done = json!({"method":"turn/completed","params":{"threadId":"s","turn":{"id":"t","status":"completed"}}});
    assert!(turn.observe(&done).is_err());
    let item = json!({"method":"item/completed","params":{"threadId":"s","turnId":"t","item":{"id":"a","type":"agentMessage","text":"你好"}}});
    assert!(matches!(turn.observe(&item)?, Notification::Text("好")));
    assert!(matches!(turn.observe(&done)?, Notification::Completed));
    Ok(())
}

#[test]
fn resource_question_starts_a_fresh_ephemeral_thread_and_cannot_resume() -> Result<()> {
    let start = thread_request(2, json!({}), None, true, None)?;
    assert_eq!(start["method"], "thread/start");
    assert_eq!(start["params"], json!({"ephemeral":true}));
    assert!(thread_request(2, json!({}), Some("saved"), true, None).is_err());
    Ok(())
}

#[test]
fn durable_threads_keep_start_and_resume_parameters() -> Result<()> {
    let tool = Some(json!({"name":"example"}));
    let start = thread_request(2, json!({}), None, false, tool.clone())?;
    assert_eq!(
        start["params"],
        json!({"ephemeral":false,"dynamicTools":[{"name":"example"}]})
    );
    let resume = thread_request(2, json!({"cwd":"/project"}), Some("saved"), false, tool)?;
    assert_eq!(
        resume,
        json!({"id":2,"method":"thread/resume","params":{"cwd":"/project","threadId":"saved","excludeTurns":true}})
    );
    Ok(())
}

#[test]
fn agent_failure_rpc_requires_matching_id_and_unambiguous_response() {
    for (frame, expected) in [
        (
            json!({"id":1,"error":{"code":-32001,"message":"secret"}}),
            Some(Failure::Service),
        ),
        (
            json!({"id":1,"error":{"code":-32001},"result":{}}),
            Some(Failure::Protocol),
        ),
        (json!({"id":2,"result":{}}), None),
        (json!({"id":"1","result":{}}), None),
        (json!({"id":1,"method":"item/tool/call","result":{}}), None),
    ] {
        let mut io = Replay {
            frames: VecDeque::from([frame]),
            ..Replay::default()
        };
        let err = Session::default().initialize(&mut io, "test").unwrap_err();
        assert_eq!(err.downcast_ref::<Failure>().copied(), expected);
        assert!(!format!("{err:?}").contains("secret"));
        assert_eq!(io.sent.len(), 1);
    }
}

#[test]
fn agent_failure_only_trusts_known_wire_variants() {
    use Failure::*;
    for (info, expected) in [
        (json!("unauthorized"), Auth),
        (json!("contextWindowExceeded"), Context),
        (json!("usageLimitExceeded"), Quota),
        (json!("rateLimitExceeded"), RateLimit),
        (json!("modelNotFound"), Model),
        (json!("serverOverloaded"), Service),
        (json!({"httpConnectionFailed":{"httpStatusCode":401}}), Auth),
        (
            json!({"responseTooManyFailedAttempts":{"httpStatusCode":429}}),
            RateLimit,
        ),
        (
            json!({"responseStreamConnectionFailed":{"httpStatusCode":504}}),
            Timeout,
        ),
        (
            json!({"responseStreamDisconnected":{"httpStatusCode":null}}),
            Incomplete,
        ),
        (json!({"unknown":{"httpStatusCode":401}}), Unknown),
        (
            json!({"httpConnectionFailed":{"httpStatusCode":401},"extra":{}}),
            Unknown,
        ),
        (json!("secret"), Unknown),
    ] {
        let turn = json!({"status":"failed","error":{"message":"secret unauthorized","additionalDetails":"secret","codexErrorInfo":info}});
        let error = terminal_error(&turn, Unknown);
        assert_eq!(error, expected);
        assert!(!format!("{error:?}").contains("secret"));
    }
}

#[test]
fn agent_failure_retry_is_not_a_terminal_cause() -> Result<()> {
    let mut turn = Turn::new("s", "t");
    let mut frame = json!({"method":"error","params":{"threadId":"s","turnId":"t","willRetry":true,"error":{"codexErrorInfo":"unauthorized"}}});
    assert_eq!(failure_notice(&frame, "s", "t"), Some(Failure::Unknown));
    frame["params"]["willRetry"] = json!(false);
    assert_eq!(failure_notice(&frame, "other", "t"), None);
    assert_eq!(failure_notice(&frame, "s", "other"), None);
    assert!(matches!(turn.observe(&frame)?, Notification::Ignore));
    frame["id"] = json!(1);
    assert_eq!(failure_notice(&frame, "s", "t"), None);
    let mut end = json!({"method":"turn/completed","params":{"threadId":"s","turn":{"id":"other","status":"failed","error":null}}});
    assert!(matches!(turn.observe(&end)?, Notification::Ignore));
    end["params"]["turn"]["id"] = json!("t");
    assert_eq!(
        turn.observe(&end).err().unwrap().downcast_ref(),
        Some(&Failure::Auth)
    );
    let failed = &mut end["params"]["turn"];
    failed["error"] = json!({"codexErrorInfo":"modelNotFound"});
    assert_eq!(terminal_error(failed, Failure::Auth), Failure::Model);
    failed["status"] = json!("interrupted");
    assert_eq!(terminal_error(failed, Failure::Auth), Failure::Cancelled);
    Ok(())
}

#[test]
fn no_dispatch_retry_for_early_server_requests_or_excess_notifications() {
    for frames in [
        VecDeque::from([json!({"id":3,"method":"item/tool/requestUserInput","params":{}})]),
        VecDeque::from(vec![json!({"method":"turn/started"}); 129]),
        VecDeque::from([
            json!({"id":3,"result":{"turn":{"id":"t","status":"inProgress","error":{"message":"secret"}}}}),
        ]),
    ] {
        let mut io = Replay {
            frames,
            ..Replay::default()
        };
        assert!(
            Session::default()
                .start_turn(
                    &mut io,
                    "s",
                    vec![json!({"type":"text","text":"sample"})],
                    None
                )
                .is_err()
        );
        assert_eq!(io.sent.len(), 1);
    }
}

#[test]
fn server_request_ids_cannot_be_confused_with_responses() {
    let mut claims = Approvals::default();
    let mut frame = json!({"id":SKILLS_ID,"method":"item/tool/call","params":{"threadId":"s","turnId":"t","callId":"a"},"result":{}});
    assert!(!skills_reply(&frame));
    assert!(claims.bind(&frame, "s", "t").is_err());
    frame.as_object_mut().unwrap().remove("result");
    assert_eq!(claims.bind(&frame, "s", "t").unwrap(), "a");
    assert!(claims.bind(&frame, "s", "t").is_err());
    assert_eq!(
        approval_response(&json!(3), false),
        json!({"id":3,"result":{"decision":"decline"}})
    );
    assert_eq!(
        tool_response(&frame["id"], false, "denied"),
        json!({"id":SKILLS_ID,"result":{"success":false,"contentItems":[{"type":"inputText","text":"denied"}]}})
    );
}

#[test]
fn one_handshake_two_loaded_threads_and_a_late_probe() -> Result<()> {
    let thread = |id, thread: &str| json!({"id":id,"result":{"thread":{"id":thread,"ephemeral":false,"turns":["sensitive"]},"cwd":"/work","model":"m"}});
    let turn =
        |id, turn: &str| json!({"id":id,"result":{"turn":{"id":turn,"status":"inProgress"}}});
    let mut io = Replay {
        frames: VecDeque::from([
            json!({"id":1,"result":{"userAgent":"sample"}}),
            thread(2, "a"),
            turn(3, "one"),
            json!({"id":"mcb-skills-list-4","result":{"data":[]}}),
            thread(5, "b"),
            turn(6, "two"),
            turn(7, "three"),
            thread(8, "a"),
        ]),
        ..Replay::default()
    };
    let mut server = Session::default();
    for (index, expected, session) in [(0, "a", None), (1, "b", Some("b")), (2, "a", Some("a"))] {
        server.initialize(&mut io, "test")?;
        let result = server.open_thread(&mut io, json!({"cwd":"/work"}), session, false, None)?;
        assert_eq!(matching_thread(&result, "/work", session, false)?, expected);
        if index == 2 {
            assert!(result["thread"].get("turns").is_none());
        }
        let message = format!("message-{index}");
        let started = server.start_turn(
            &mut io,
            expected,
            vec![json!({"type":"text","text":"hello"})],
            Some(&message),
        )?;
        assert_eq!(
            io.sent.last().unwrap()["params"]["clientUserMessageId"],
            message
        );
        let mut active = Turn::new(expected, &started.id);
        assert!(matches!(active.observe(&json!({"method":"turn/completed","params":{"threadId":"unrelated","turn":{"id":started.id,"status":"completed"}}}))?,Notification::Ignore));
        assert!(matches!(active.observe(&json!({"method":"turn/completed","params":{"threadId":expected,"turn":{"id":started.id,"status":"completed"}}}))?,Notification::Completed));
        server.release_thread(expected);
        if index == 0 {
            let probe = format!("mcb-skills-list-{}", server.next_id());
            server.track_probe(expected, probe);
        }
    }
    assert!(server.reusable());
    server.observe_notification(&json!({"method":"thread/closed","params":{"threadId":"a"}}))?;
    server.open_thread(&mut io, json!({"cwd":"/work"}), Some("a"), false, None)?;
    assert_eq!(
        io.sent
            .iter()
            .map(|f| f["method"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "initialize",
            "initialized",
            "thread/start",
            "turn/start",
            "thread/resume",
            "turn/start",
            "turn/start",
            "thread/resume"
        ]
    );
    assert!(io.frames.is_empty());
    Ok(())
}

#[test]
fn interrupt_requires_matching_ack_and_interrupted_terminal_in_either_order() {
    let ack = json!({"id":1,"result":{}});
    let done = |thread: &str, turn: &str, status: &str| json!({"method":"turn/completed","params":{"threadId":thread,"turn":{"id":turn,"status":status}}});
    let stop = done("s", "t", "interrupted");
    for (frames, success) in [
        (vec![ack.clone(), stop.clone()], true),
        (vec![stop.clone(), ack.clone()], true),
        (vec![ack.clone()], false),
        (vec![stop.clone()], false),
        (vec![ack.clone(), done("other", "t", "interrupted")], false),
        (vec![ack.clone(), done("s", "other", "interrupted")], false),
        (vec![ack.clone(), done("s", "t", "completed")], false),
        (vec![ack.clone(), done("s", "t", "failed")], false),
        (vec![json!({"id":2,"result":{}}), stop.clone()], false),
        (
            vec![json!({"id":1,"error":{"code":-32602}}), stop.clone()],
            false,
        ),
        (
            vec![json!({"id":1,"method":"item/tool/call"}), stop.clone()],
            false,
        ),
        (vec![ack.clone(), ack, stop], false),
    ] {
        let mut io = Replay {
            frames: frames.into(),
            ..Replay::default()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        assert_eq!(
            Session::default()
                .interrupt(&mut io, "s", "t", deadline)
                .is_ok(),
            success
        );
        assert_eq!(
            io.sent,
            [json!({"method":"turn/interrupt","id":1,"params":{"threadId":"s","turnId":"t"}})]
        );
    }
}

#[test]
fn late_receipts_cannot_authorize_anything_in_the_next_turn() {
    let mut s = Session::default();
    s.track_probe("s", "mcb-skills-list-5".into());
    assert!(!s.discard_late_probe(&json!({"id":"mcb-skills-list-5","method":"item/tool/call"})));
    assert!(!s.discard_late_probe(&json!({"id":"mcb-skills-list-6","result":{}})));
    let stale = json!({"id":"mcb-skills-list-5","result":{}});
    assert!(s.discard_late_probe(&stale));
    assert!(!s.discard_late_probe(&stale));
    let first = steer("s", "active", s.next_id(), "a", "first");
    let second = steer("s", "active", s.next_id(), "b", "second");
    assert_ne!(first["id"], second["id"]);
    assert_ne!(
        first["params"]["clientUserMessageId"],
        second["params"]["clientUserMessageId"]
    );
}

#[test]
fn cancellation_during_start_waits_for_the_exact_turn_without_resending() -> Result<()> {
    struct Stopped(Replay);
    impl Stdio for Stopped {
        fn send(&mut self, v: Value) -> Result<()> {
            self.0.send(v)
        }
        fn cancelled(&self) -> bool {
            true
        }
        fn recv(&mut self) -> Result<Value> {
            anyhow::bail!("stopped")
        }
        fn recv_interrupt(&mut self, _: std::time::Instant) -> Result<Value> {
            self.0.recv()
        }
    }
    for (id, confirmed) in [(1, true), (9, false)] {
        let mut io = Stopped(Replay {
            frames: VecDeque::from([
                json!({"method":"turn/started","params":{"threadId":"other","turn":{"id":"x"}}}),
                json!({"id":id,"result":{"turn":{"id":"t","status":"inProgress"}}}),
                json!({"id":2,"result":{}}),
                json!({"method":"turn/completed","params":{"threadId":"s","turn":{"id":"t","status":"interrupted"}}}),
            ]),
            ..Replay::default()
        });
        let error = Session::default()
            .start_turn(&mut io, "s", vec![], Some("message"))
            .err()
            .unwrap();
        assert_eq!(error.to_string().contains("已确认中断"), confirmed);
        assert_eq!(
            error.downcast_ref::<InterruptReceipt>(),
            Some(&if confirmed {
                InterruptReceipt::Confirmed
            } else {
                InterruptReceipt::Unconfirmed
            })
        );
        assert_eq!(io.0.sent.len(), if confirmed { 2 } else { 1 });
        if confirmed {
            assert_eq!(io.0.sent[1]["params"], json!({"threadId":"s","turnId":"t"}));
        }
    }
    Ok(())
}

#[test]
fn cancellation_does_not_confuse_pending_steer_or_skills_with_interrupt() -> Result<()> {
    let mut connection = Session::default();
    connection.track_probe("s", "mcb-skills-list-1".into());
    connection.track_steer("s", Some(2));
    let mut io = Replay {
        frames: VecDeque::from([
            json!({"id":"mcb-input-2","result":{"turnId":"t"}}),
            json!({"id":"mcb-skills-list-1","result":{}}),
            json!({"id":1,"result":{}}),
            json!({"method":"turn/completed","params":{"threadId":"s","turn":{"id":"t","status":"interrupted"}}}),
        ]),
        ..Replay::default()
    };
    connection.interrupt(
        &mut io,
        "s",
        "t",
        std::time::Instant::now() + std::time::Duration::from_secs(1),
    )?;
    assert!(io.frames.is_empty());
    Ok(())
}

fn snapshot_frame(id: u64, status: &str) -> Value {
    json!({"id":id,"result":{"thread":{"id":"s","cwd":"/work","ephemeral":false,"turns":[
        {"id":"old","status":"completed","items":[{"type":"agentMessage","id":"a","text":"ignored private history"}]},
        {"id":"t","itemsView":"full","status":status,"error":null,"items":[
            {"type":"userMessage","id":"u","clientId":"client-a","content":[{"type":"text","text":"private prompt"}]},
            {"type":"reasoning","summary":["private reasoning"]},
            {"type":"agentMessage","id":"a","text":"你好世界","moderation":null}
        ]}
    ]}}})
}

#[test]
fn reconnect_after_partial_output_only_reads_and_never_starts_a_second_turn() -> Result<()> {
    let mut first = Session::default();
    let mut original = Replay {
        frames: VecDeque::from([
            json!({"id":1,"result":{"turn":{"id":"t","status":"inProgress"}}}),
        ]),
        ..Replay::default()
    };
    first.start_turn(
        &mut original,
        "s",
        vec![json!({"type":"text","text":"private prompt"})],
        Some("client-a"),
    )?;
    for fragment in ["你", "好"] {
        first.cache_text(&json!({"method":"item/agentMessage/delta","params":{"threadId":"s","turnId":"t","itemId":"a","delta":fragment}}),fragment)?;
    }
    let replay = first.release_thread("s").unwrap();
    assert!(first.release_thread("s").is_none());
    let mut io = Replay {
        frames: VecDeque::from([
            json!({"id":1,"result":{"userAgent":"fixture"}}),
            json!({"id":2,"result":{"thread":{"id":"s","ephemeral":false},"cwd":"/work"}}),
            json!({"method":"turn/completed","params":{"threadId":"s","turn":{"id":"t","status":"completed"}}}),
            snapshot_frame(3, "inProgress"),
            snapshot_frame(4, "completed"),
        ]),
        ..Replay::default()
    };
    let mut connection = Session::default();
    connection.initialize(&mut io, "sample")?;
    let resumed = connection.open_thread(
        &mut io,
        json!({"cwd":"/work"}),
        Some(replay.thread()),
        false,
        None,
    )?;
    matching_thread(&resumed, "/work", Some("s"), false)?;
    assert_eq!(
        replay.recover(&mut connection, &mut io, "/work")?,
        "你好世界"
    );
    assert_eq!(
        io.sent
            .iter()
            .map(|f| f["method"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "initialize",
            "initialized",
            "thread/resume",
            "thread/read",
            "thread/read"
        ]
    );
    assert_eq!(
        io.sent[3]["params"],
        json!({"threadId":"s","includeTurns":true})
    );
    assert!(!format!("{:?}", io.sent).contains("private"));
    Ok(())
}

#[test]
fn lost_start_receipt_needs_an_unambiguous_client_id_and_no_replayable_actions() {
    let mut first = Session::default();
    assert!(
        first
            .start_turn(&mut Replay::default(), "s", vec![], Some("client-a"))
            .is_err()
    );
    let replay = first.release_thread("s").unwrap();
    let recover = |frame| {
        let mut io = Replay {
            frames: VecDeque::from([frame]),
            ..Replay::default()
        };
        let result = replay.recover(&mut Session::default(), &mut io, "/work");
        assert_eq!(io.sent.len(), 1);
        assert_eq!(io.sent[0]["method"], "thread/read");
        result
    };
    assert_eq!(recover(snapshot_frame(1, "completed")).unwrap(), "你好世界");
    for path in [
        "/result/thread/id",
        "/result/thread/cwd",
        "/result/thread/ephemeral",
        "/result/thread/turns/1/itemsView",
        "/result/thread/turns/1/status",
        "/result/thread/turns/1/items/0/clientId",
        "/result/thread/turns/1/items/2/moderation",
    ] {
        let mut frame = snapshot_frame(1, "completed");
        *frame.pointer_mut(path).unwrap_or_else(|| panic!("{path}")) = json!("bad");
        assert!(recover(frame).is_err(), "{path}");
    }
    let mut frame = snapshot_frame(1, "completed");
    frame["result"]["thread"]["turns"][0] = frame["result"]["thread"]["turns"][1].clone();
    assert!(recover(frame).is_err());
    for kind in [
        "commandExecution",
        "fileChange",
        "mcpToolCall",
        "dynamicToolCall",
        "plan",
    ] {
        let mut frame = snapshot_frame(1, "completed");
        frame["result"]["thread"]["turns"][1]["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":kind,"command":"do not run"}));
        assert!(recover(frame).is_err());
    }
}

#[test]
fn recovery_rejects_changed_delta_and_misrouted_events() -> Result<()> {
    let mut s = Session::default();
    let mut io = Replay {
        frames: VecDeque::from([
            json!({"id":1,"result":{"turn":{"id":"t","status":"inProgress"}}}),
        ]),
        ..Replay::default()
    };
    s.start_turn(&mut io, "s", vec![], Some("client-a"))?;
    let mut frame = json!({"method":"item/agentMessage/delta","params":{"threadId":"other","turnId":"t","itemId":"a"}});
    assert!(s.cache_text(&frame, "changed").is_err());
    frame["params"]["threadId"] = json!("s");
    s.cache_text(&frame, "changed")?;
    let replay = s.release_thread("s").unwrap();
    io.frames.push_back(snapshot_frame(1, "completed"));
    assert!(
        replay
            .recover(&mut Session::default(), &mut io, "/work")
            .is_err()
    );
    Ok(())
}

#[test]
fn two_active_threads_route_deltas_callbacks_and_completion_during_another_rpc() -> Result<()> {
    let delta = |thread: &str, turn: &str| json!({"method":"item/agentMessage/delta","params":{"threadId":thread,"turnId":turn,"itemId":"same","delta":thread}});
    let a = delta("A", "one");
    let b = delta("B", "two");
    let question = json!({"id":2,"method":"item/tool/requestUserInput","params":{"threadId":"A","turnId":"one","itemId":"q"}});
    let done = json!({"method":"turn/completed","params":{"threadId":"A","turn":{"id":"one","status":"completed"}}});
    let mut io = Replay {
        frames: VecDeque::from([
            json!({"id":1,"result":{"turn":{"id":"one","status":"inProgress"}}}),
            a.clone(),
            question.clone(),
            b.clone(),
            json!({"id":2,"result":{"turn":{"id":"two","status":"inProgress"}}}),
            done.clone(),
            json!({"id":3,"result":{}}),
            json!({"method":"turn/completed","params":{"threadId":"B","turn":{"id":"two","status":"interrupted"}}}),
        ]),
        ..Replay::default()
    };
    let mut s = Session::default();
    s.start_turn(&mut io, "A", vec![], Some("ma"))?;
    let second = s.start_turn(&mut io, "B", vec![], Some("mb"))?;
    assert_eq!(second.pending, std::slice::from_ref(&b));
    let probe = json!({"id":"mcb-skills-list-9","result":{"data":[]}});
    s.track_probe("A", "mcb-skills-list-9".into());
    assert!(s.route_other("B", &probe)?);
    assert!(
        s.start_turn(&mut io, "A", vec![], Some("duplicate"))
            .is_err()
    );
    assert_eq!(s.next_event("A"), Some(a.clone()));
    s.cache_text(&a, "A")?;
    s.cache_text(&b, "B")?;
    assert!(s.next_event("B").is_none());
    s.interrupt(
        &mut io,
        "B",
        "two",
        std::time::Instant::now() + std::time::Duration::from_secs(1),
    )?;
    assert_eq!(s.next_event("A"), Some(probe.clone()));
    assert!(s.discard_late_probe(&probe));
    // A request still pending when the turn settled must not be actionable.
    assert_ne!(s.next_event("B"), Some(question));
    assert_eq!(s.next_event("A"), Some(done));
    assert!(s.next_event("A").is_none());
    assert_eq!(s.release_thread("B").unwrap().thread(), "B");
    assert_eq!(s.release_thread("A").unwrap().thread(), "A");
    assert_eq!(io.sent.len(), 3);
    Ok(())
}

#[test]
fn inactive_requests_expire_by_exact_id_and_backlog_is_bounded() -> Result<()> {
    let mut io = Replay {
        frames: VecDeque::from([
            json!({"id":1,"result":{"turn":{"id":"one","status":"inProgress"}}}),
        ]),
        ..Replay::default()
    };
    let mut s = Session::default();
    s.start_turn(&mut io, "a", vec![], Some("m"))?;
    let request = json!({"id":9,"method":"item/tool/requestUserInput","params":{"threadId":"a","turnId":"one","itemId":"q"}});
    let resolved =
        json!({"method":"serverRequest/resolved","params":{"threadId":"a","requestId":9}});
    assert!(s.route_other("b", &request)?);
    assert!(s.route_other("b", &resolved)?);
    assert_eq!(s.next_event("a"), Some(resolved));
    assert!(s.next_event("a").is_none());
    let mut stale = request;
    stale["params"]["turnId"] = json!("old");
    assert!(s.route_other("b", &stale).is_err());
    let delta = json!({"method":"item/agentMessage/delta","params":{"threadId":"a","turnId":"one","itemId":"msg","delta":"a"}});
    for _ in 0..1024 {
        assert!(s.route_other("b", &delta)?);
    }
    assert!(s.route_other("b", &delta).is_err());
    assert!(s.next_event("b").is_none());
    s.release_thread("a");
    assert!(s.next_event("a").is_none());
    Ok(())
}
