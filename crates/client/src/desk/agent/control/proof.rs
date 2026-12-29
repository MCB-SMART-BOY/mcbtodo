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
    let mut outside = desk.clone();
    outside.scope = Id::new_v4();
    assert!(outside.agent_turn_info().is_none());
    let turn = desk.start_turn()?;
    assert!(desk.agent_turn_info().is_none());
    desk.turn.enable_input(&desk);
    desk.turn.allow_steer();
    assert!(desk.steer_agent(info.id, "旧轮次").is_none());
    let new = desk.agent_turn_info().unwrap();
    let id = desk.steer_agent(new.id, "排队的补充").unwrap();
    drop(turn);
    assert_eq!(
        desk.agent_turn_info().unwrap().supplement,
        Some((id, Supplement::NotSent))
    );
    Ok(())
}
