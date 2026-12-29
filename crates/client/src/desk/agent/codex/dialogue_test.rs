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
    let request = steer("session", "active", 7, "改为两行");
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
