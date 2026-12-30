use super::super::tests::configured_desk;
use super::*;
use serde_json::json;

fn props() -> serde_json::Value {
    json!([
        {"id":"lang","header":"字幕","question":"采用什么语言？","isOther":false,"options":[
            {"label":"中文","description":"简体"},{"label":"英语","description":"English"}
        ]},
        {"id":"memo","header":"备注","question":"片尾要求","options":null}
    ])
}

#[test]
fn one_off_endpoints_with_the_same_model_do_not_share_turns() -> Result<()> {
    use super::super::{Adapter, Model, Profile, Protocol};

    let home = tempfile::tempdir()?;
    let (mut desk, _) = configured_desk(&home)?;
    // Route::Once has no saved service ID. Bind only in memory, without a
    // catalogue, executable, network request or personal configuration.
    let once = |port| Model::Local {
        id: "same-model".into(),
        endpoint: format!("http://127.0.0.1:{port}/v1"),
        service: None,
    };
    let mut profile: Profile = serde_json::from_value(json!({"program":"unused"}))?;
    profile.protocol = Protocol::Codex;
    desk.agent = Some(Adapter {
        name: "codex".into(),
        profile: Arc::new(profile),
        skills: vec![],
        continuity: Default::default(),
        picked: Some(once(1234)),
    });
    let mut other = desk.clone();
    other.agent.as_mut().unwrap().picked = Some(once(2345));
    assert_eq!(desk.active_model(), other.active_model());
    assert!(desk.active_service_id().is_none() && other.active_service_id().is_none());
    assert!(desk.active_endpoint() != other.active_endpoint());

    let turn = desk.start_turn()?;
    desk.turn.enable_input(&desk);
    let quota = Quota {
        used_percent: 17,
        minutes: Some(300),
        resets_at: None,
    };
    desk.turn.report(|report| report.primary = Some(quota));
    drop(turn);
    assert_eq!(desk.agent_turn_info().unwrap().primary, Some(quota));
    assert!(other.agent_turn_info().is_none());

    let _turn = desk.start_turn()?;
    desk.turn.enable_input(&desk);
    desk.turn.allow_steer();
    let id = desk.agent_turn_info().unwrap().id;
    assert!(other.steer_agent(id, "wrong destination").is_none());
    assert!(desk.turn.prompt_user(props())?);
    let prompt = desk.agent_questions().unwrap();
    assert!(other.agent_questions().is_none());
    assert!(!other.answer_questions(prompt.id, None));
    assert!(desk.answer_questions(prompt.id, None));
    assert!(!format!("{:?}", desk.turn).contains("127.0.0.1"));
    Ok(())
}

#[test]
fn one_visible_questionnaire_and_only_its_original_window_can_answer_it() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (desk, _) = configured_desk(&home)?;
    let turn = desk.start_turn()?;
    assert!(!desk.turn.prompt_user(props())?);
    desk.turn.enable_input(&desk);
    assert!(desk.turn.prompt_user(props())?);
    let shown = desk.agent_questions().unwrap();
    assert_eq!(shown.questions.len(), 2);
    assert_eq!(
        shown.questions[0].options.as_ref().unwrap()[1].description,
        "English"
    );
    assert!(desk.turn.ask("command", "echo").is_err());
    let a = vec!["中文".into(), "一帧\n黑场".into()];
    let mut stale = desk.clone();
    stale.scope = Id::new_v4();
    assert!(stale.agent_questions().is_none());
    assert!(!stale.answer_questions(shown.id, Some(a.clone())));
    assert!(!desk.answer_questions(shown.id + 1, None));
    assert!(!desk.answer_questions(shown.id, Some(vec!["中文".into()])));
    assert!(!desk.answer_questions(shown.id, Some(vec!["法语".into(), "无".into()])));
    assert!(!desk.answer_questions(shown.id, Some(vec!["中文".into(), " ".into()])));
    assert!(desk.answer_questions(shown.id, Some(a)));
    assert!(!desk.answer_questions(shown.id, None));
    assert!(desk.agent_questions().is_none());
    assert!(!format!("{:?}", desk.turn).contains("黑场"));
    assert_eq!(
        desk.turn.take_answers(),
        Some(Some(vec![
            ("lang".into(), "中文".into()),
            ("memo".into(), "一帧\n黑场".into())
        ]))
    );
    assert!(desk.turn.take_answers().is_none());
    assert!(desk.turn.prompt_user(props())?);
    assert!(!desk.answer_questions(shown.id, None));
    let second = desk.agent_questions().unwrap();
    assert!(desk.answer_questions(second.id, None));
    assert_eq!(desk.turn.take_answers(), Some(None));
    drop(turn);
    assert!(desk.agent_questions().is_none());
    Ok(())
}

#[test]
fn malformed_and_secret_prompts_are_never_presented() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (desk, _) = configured_desk(&home)?;
    let _turn = desk.start_turn()?;
    desk.turn.enable_input(&desk);
    for (path, value) in [
        ("/0/isOther", json!(42)),
        ("/0/question", json!("隐藏\u{202e}选项")),
        ("/0/options/1/label", json!("中文")),
        ("/0/options/1/description", json!("x".repeat(2049))),
        ("/1/id", json!("lang")),
        ("/1/header", json!(" ".repeat(1025))),
    ] {
        let mut q = props();
        *q.pointer_mut(path).unwrap() = value;
        assert!(desk.turn.prompt_user(q).is_err());
        assert!(desk.agent_questions().is_none());
    }
    let mut q = props();
    q[0]["isSecret"] = json!(true);
    assert!(desk.turn.prompt_user(q).is_err());
    assert!(desk.agent_questions().is_none());
    assert!(desk.turn.prompt_user(json!([])).is_err());
    assert!(desk.turn.prompt_user(props())?);
    let asked = desk.agent_questions().unwrap();
    assert!(desk.cancel_agent());
    assert!(!desk.answer_questions(asked.id, None));
    assert!(desk.agent_questions().is_none());
    Ok(())
}

#[test]
fn steer_is_one_shot_scoped_and_ambiguous_receipts_survive_the_turn() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (desk, _) = configured_desk(&home)?;
    let turn = desk.start_turn()?;
    desk.turn.enable_input(&desk);
    desk.turn.allow_steer();
    let info = desk.agent_turn_info().unwrap();
    assert!(info.can_steer);
    assert!(desk.steer_agent(info.id, " /confirm").is_none());
    assert!(desk.steer_agent(info.id, &"x".repeat(4097)).is_none());
    assert!(desk.steer_agent(info.id + 1, "一次").is_none());
    let first = desk.steer_agent(info.id, "首段改为三行").unwrap();
    assert!(!format!("{:?}", desk.turn).contains("三行"));
    assert!(desk.steer_agent(info.id, "二次").is_none());
    assert_eq!(desk.turn.take_steer(), Some((first, "首段改为三行".into())));
    assert_eq!(desk.turn.take_steer(), None);
    assert!(!desk.turn.resolve_steer(first + 1, true));
    assert!(desk.turn.resolve_steer(first, false));
    assert_eq!(
        desk.agent_turn_info().unwrap().supplement,
        Some((first, Supplement::Rejected))
    );
    let second = desk.steer_agent(info.id, "补充").unwrap();
    assert_ne!(first, second);
    assert!(desk.turn.take_steer().is_some());
    drop(turn);
    let last = desk.agent_turn_info().unwrap();
    assert!(!last.can_steer);
    assert_eq!(last.supplement, Some((second, Supplement::Unconfirmed)));
    assert!(!desk.turn.resolve_steer(second, true));
    let mut outside = desk.clone();
    outside.scope = Id::new_v4();
    assert!(outside.agent_turn_info().is_none());
    let turn = desk.start_turn()?;
    assert!(desk.agent_turn_info().is_none());
    desk.turn.enable_input(&desk);
    desk.turn.allow_steer();
    assert!(desk.steer_agent(info.id, "旧轮次").is_none());
    let new = desk.agent_turn_info().unwrap();
    let current = desk.steer_agent(new.id, "新轮次").unwrap();
    assert_eq!(desk.turn.take_steer().unwrap().0, current);
    assert!(!desk.turn.resolve_steer(second, true));
    assert!(desk.turn.resolve_steer(current, true));
    let id = desk.steer_agent(new.id, "排队的补充").unwrap();
    drop(turn);
    assert_eq!(
        desk.agent_turn_info().unwrap().supplement,
        Some((id, Supplement::NotSent))
    );
    Ok(())
}

#[test]
fn remote_completions_are_scoped_replaceable_and_never_part_of_the_transcript() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (desk, _) = configured_desk(&home)?;
    let snapshot = |d: &Desk| {
        let mut items = Vec::new();
        d.visit_agent_completions(|word, help, hint| {
            // A UI callback must not run under the delivery mutex.
            assert!(d.agent_turn_info().is_some());
            items.push((word.to_string(), help.to_string(), hint.map(str::to_owned)));
        });
        items
    };
    let first = (
        "/outline".to_string(),
        "主题大纲".into(),
        Some("主题".into()),
    );
    let items = vec![first.clone()];
    let turn = desk.start_turn()?;
    desk.turn.replace_completions(items.clone());
    assert!(snapshot(&desk).is_empty());
    desk.turn.enable_input(&desk);
    desk.turn.replace_completions(items.clone());
    assert_eq!(snapshot(&desk), items);
    desk.turn.replace_completions(Vec::new());
    assert!(snapshot(&desk).is_empty());
    let other = ("$film-edit".to_string(), "修订建议".into(), None);
    desk.turn.replace_completions(vec![other.clone()]);
    drop(turn);
    assert_eq!(snapshot(&desk), [other]);
    assert!(!format!("{:?}", desk.turn).contains("film-edit"));
    assert!(desk.messages.is_empty());
    let mut outside = desk.clone();
    outside.scope = Id::new_v4();
    assert!(snapshot(&outside).is_empty());
    let _next = desk.start_turn()?;
    desk.turn.enable_input(&desk);
    assert!(snapshot(&desk).is_empty());
    Ok(())
}

#[test]
fn completions_cannot_follow_a_reconfigured_client_or_survive_cancellation() -> Result<()> {
    use super::super::{Adapter, Profile, Protocol};

    let home = tempfile::tempdir()?;
    let (mut desk, _) = configured_desk(&home)?;
    let client = |protocol| -> Result<Adapter> {
        let mut profile: Profile = serde_json::from_value(json!({"program":"unused"}))?;
        profile.protocol = protocol;
        Ok(Adapter {
            name: "same-alias".into(),
            profile: Arc::new(profile),
            skills: vec![],
            continuity: Default::default(),
            picked: None,
        })
    };
    let visible = |d: &Desk| {
        let mut seen = false;
        d.visit_agent_completions(|_, _, _| seen = true);
        seen
    };
    for protocol in [Protocol::Codex, Protocol::OpenCode, Protocol::Acp] {
        desk.agent = Some(client(protocol)?);
        let turn = desk.start_turn()?;
        desk.turn.enable_input(&desk);
        let entries = vec![("/test".into(), "test".into(), None)];
        desk.turn.replace_completions(entries.clone());
        assert!(visible(&desk));
        for other in [Protocol::Codex, Protocol::OpenCode, Protocol::Acp] {
            let mut view = desk.clone();
            view.agent = Some(client(other)?);
            assert_eq!(visible(&view), protocol == other);
        }
        assert!(desk.cancel_agent());
        desk.turn.replace_completions(entries);
        assert!(!visible(&desk));
        drop(turn);
        assert!(!visible(&desk));
    }
    Ok(())
}
