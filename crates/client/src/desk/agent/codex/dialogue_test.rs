use super::{dialogue::*, *};
use crate::desk::{Quota, TokenUsage};

#[test]
fn rerouting_invalidates_only_the_matching_turn_model_and_context() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (desk, _) = super::super::tests::configured_desk(&home)?;
    let _turn = desk.start_turn()?;
    desk.turn.enable_input(&desk);
    desk.turn.report(|s| {
        s.primary = quota(&json!({"windowDurationMins":300,"usedPercent":17}));
        s.tokens = tokens(&json!({
            "total":{"totalTokens":12},"modelContextWindow":1024,
            "last":{"inputTokens":9,"cachedInputTokens":0,"outputTokens":3,"totalTokens":12}
        }));
    });
    let before = desk.agent_turn_info().unwrap();
    assert!(before.primary.is_some() && before.tokens.is_some());
    let frame = json!({"method":"model/rerouted","params":{"threadId":"s","turnId":"t"}});
    assert!(!observe_metrics(&frame, "other", "t", &desk.turn));
    assert!(!observe_metrics(&frame, "s", "other", &desk.turn));
    let mut request = frame.clone();
    request["id"] = json!(3);
    assert!(!observe_metrics(&request, "s", "t", &desk.turn));
    assert_eq!(desk.agent_turn_info(), Some(before));
    assert!(observe_metrics(&frame, "s", "t", &desk.turn));
    let after = desk.agent_turn_info().unwrap();
    assert!(after.metrics.rerouted && after.tokens.is_none());
    assert_eq!(after.id, before.id);
    assert_eq!(after.primary, before.primary);
    Ok(())
}

#[test]
fn telemetry_stays_on_the_turn_and_counts_only_reported_durations() {
    use super::metrics::{event, finished_tool};
    let mut m = crate::desk::TurnMetrics::default();
    let retry = json!({"method":"error","params":{"threadId":"s","turnId":"t","willRetry":true,
        "error":{"message":"untrusted private upstream text"}}});
    assert!(event(&retry, "other", "t").is_none());
    assert!(event(&retry, "s", "other").is_none());
    let mut request = retry.clone();
    request["id"] = json!(3);
    assert!(event(&request, "s", "t").is_none());
    for _ in 0..2 {
        event(&retry, "s", "t").unwrap().apply(&mut m);
    }
    assert!(m.retrying && m.retries == 2);
    assert!(!format!("{m:?}").contains("untrusted"));
    let resume = json!({"method":"item/agentMessage/delta","params":{"threadId":"s","turnId":"t","delta":"好"}});
    event(&resume, "s", "t").unwrap().apply(&mut m);
    assert!(!m.retrying && m.retries == 2 && m.duration_ms.is_none());
    for duration in [
        json!(125),
        json!(0),
        json!(-7),
        json!("42"),
        Value::Null,
        json!(u64::MAX),
    ] {
        finished_tool(&mut m, &json!({"durationMs":duration}));
    }
    assert_eq!((m.tools, m.timed_tools, m.tool_ms), (6, 2, 125));
    let done = json!({"method":"turn/completed","params":{"threadId":"s","turn":{"id":"t","durationMs":501}}});
    assert!(event(&done, "s", "other").is_none());
    event(&done, "s", "t").unwrap().apply(&mut m);
    assert_eq!(m.duration_ms, Some(501));
}

#[test]
fn steer_acceptance_needs_its_exact_response_and_turn() {
    let request = steer("session", "active", 7, "改为两行", "message-2");
    assert_eq!(request["params"]["clientUserMessageId"], "message-2");
    assert_eq!(request["method"], "turn/steer");
    assert_eq!(request["params"]["expectedTurnId"], "active");
    assert_eq!(request["params"]["threadId"], "session");
    assert_eq!(
        request["params"]["input"],
        json!([{"type":"text","text":"改为两行"}])
    );
    let reply = json!({"id":request["id"],"result":{"turnId":"active"}});
    assert_eq!(accepted(&reply, "active", 7), Some(true));
    assert_eq!(accepted(&reply, "other", 7), None);
    assert_eq!(accepted(&reply, "active", 9), None);
    assert_eq!(
        accepted(
            &json!({"id":request["id"],"error":{"code":-32602}}),
            "active",
            7
        ),
        Some(false)
    );
    assert_eq!(
        accepted(
            &json!({"id":request["id"],"error":{},"result":{"turnId":"active"}}),
            "active",
            7
        ),
        None
    );
    assert_eq!(
        accepted(
            &json!({"id":request["id"],"method":"other","result":{"turnId":"active"}}),
            "active",
            7
        ),
        None
    );
}

#[test]
fn questionnaire_is_text_only_and_bound_to_an_exact_request() -> Result<()> {
    let frame = json!({"id":"r1","method":"item/tool/requestUserInput","params":{
        "threadId":"session","turnId":"active","itemId":"i"
    }});
    let mut claims = Approvals::default();
    assert!(claims.bind(&frame, "session", "prior").is_err());
    assert_eq!(claims.bind(&frame, "session", "active")?, "i");
    assert!(claims.bind(&frame, "session", "active").is_err());
    assert_eq!(
        response(&frame["id"], vec![("note".into(), "/cancel".into())]),
        json!({"id":"r1","result":{"answers":{"note":{"answers":["/cancel"]}}}})
    );
    assert_eq!(
        response(&frame["id"], vec![]),
        json!({"id":"r1","result":{"answers":{}}})
    );
    Ok(())
}

#[test]
fn usage_never_guesses_a_context_size_or_reports_credits() {
    let mut raw = json!({
        "total":{"totalTokens":8120},"last":{"inputTokens":723,"cachedInputTokens":20,"outputTokens":177,"totalTokens":900},
        "modelContextWindow":4096
    });
    assert_eq!(
        tokens(&raw),
        Some(TokenUsage {
            last_input: 723,
            last_cached: 20,
            last_output: 177,
            last_total: 900,
            total: 8120,
            window: Some(4096)
        })
    );
    raw["modelContextWindow"] = json!(0);
    assert_eq!(tokens(&raw).unwrap().window, None);
    raw["last"]["cachedInputTokens"] = json!(732);
    assert_eq!(tokens(&raw), None);
    assert_eq!(
        quota(&json!({"windowDurationMins":300,"usedPercent":17,"resetsAt":1731544800})),
        Some(Quota {
            minutes: Some(300),
            used_percent: 17,
            resets_at: Some(1731544800)
        })
    );
    assert_eq!(quota(&json!({"balance":"100"})), None);
    assert_eq!(quota(&json!({"usedPercent":101})), None);
    assert_eq!(quota(&json!({"usedPercent":-1})), None);
}

#[test]
fn two_live_codex_chats_replay_their_own_stream_and_never_cross_approvals() -> Result<()> {
    use crate::desk::DeskAction;
    let home = tempfile::tempdir()?;
    let (mut desk, _) = super::super::tests::configured_desk(&home)?;
    desk.send("first")?;
    let a = desk.conversation_id();
    let worker_a = desk.clone();
    let turn_a = worker_a.start_turn()?;
    worker_a.turn.allow_codex_switch();
    worker_a.turn.ask("A", "only A")?;
    let approval = desk.agent_approval().unwrap();
    desk.execute_recorded(DeskAction::NewChat("second".into()))?;
    let b = desk.conversation_id();
    assert!(desk.conversation_running(a) && !desk.agent_running());
    assert!(!desk.answer_agent(approval.id, true));
    let mut stale = desk.clone();
    stale.scope = mcbtodo_domain::Id::new_v4();
    assert!(!stale.conversation_running(a));
    assert!(stale.execute_recorded(DeskAction::Switch(a)).is_err());
    assert!(desk.independent_view().streaming().is_none());
    let worker_b = desk.clone();
    let turn_b = worker_b.start_turn()?;
    worker_b.turn.allow_codex_switch();
    assert!(desk.conversation_running(a) && desk.conversation_running(b));
    std::thread::scope(|s| {
        for (worker, text) in [(&worker_a, "A continued"), (&worker_b, "B continued")] {
            s.spawn(move || {
                let msg = preview(text);
                *worker.stream.lock().unwrap() = Some(msg);
            });
        }
    });
    fn preview(text: &str) -> crate::desk::Message {
        crate::desk::Message {
            user: false,
            actor: Some("codex".into()),
            model: None,
            text: text.into(),
            tools: vec![],
            plan: None,
        }
    }
    assert_eq!(desk.streaming().unwrap().text, "B continued");
    desk.execute_recorded(DeskAction::Switch(a))?;
    assert_eq!(desk.streaming().unwrap().text, "A continued");
    assert!(desk.answer_agent(approval.id, true));
    assert_eq!(worker_a.turn.decision(), Some(true));
    assert_eq!(worker_b.turn.decision(), None);
    assert!(desk.cancel_agent());
    assert!(worker_b.turn.check().is_ok());
    drop(turn_a);
    desk.execute_recorded(DeskAction::Switch(b))?;
    assert_eq!(desk.streaming().unwrap().text, "B continued");
    drop(turn_b);
    assert!(!desk.agent_running());
    Ok(())
}

#[test]
fn settled_background_history_replaces_the_live_preview_only_in_its_own_chat() -> Result<()> {
    use crate::desk::DeskAction;
    let home = tempfile::tempdir()?;
    let (mut desk, _) = super::super::tests::configured_desk(&home)?;
    desk.send("first")?;
    let original = desk.conversation_id();
    let mut worker = desk.clone();
    let turn = worker.start_turn()?;
    worker.turn.allow_codex_switch();
    desk.execute_recorded(DeskAction::NewChat("another".into()))?;
    let other = desk.conversation_id();
    drop(turn);
    worker.send("settled background record")?;
    assert!(!desk.conversation_running(original));
    assert_eq!(desk.conversation_id(), other);
    assert!(desk.messages.is_empty());
    desk.execute_recorded(DeskAction::Switch(original))?;
    assert_eq!(desk.messages, worker.messages);
    assert!(desk.streaming().is_none() && desk.agent_approval().is_none());
    Ok(())
}
