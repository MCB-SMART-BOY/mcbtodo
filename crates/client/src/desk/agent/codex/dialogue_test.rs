use super::{dialogue::*, *};
use crate::desk::{Quota, TokenUsage};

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
