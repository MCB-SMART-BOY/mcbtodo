use super::*;

#[test]
fn first_question_does_not_leak_pasted_quotes_into_the_tab_or_the_archive_title() -> Result<()> {
    let home = tempfile::tempdir()?;
    let head = cursor();
    let mut desk = open(home.path(), head.clone(), Id::new_v4(), head.root);
    for (message, expected) in [
        ("> 核对第一轮\n> 私人材料\n\n标出时间差", "标出时间差"),
        ("正文在前\n\n> 私人材料", "正文在前"),
        ("> 只是一段引用\n> 附注", "引用消息"),
        (
            "> 工作交接 · 附件   #abcdabcd · 修订 2\n> 交接核对码",
            "交接 · 附件",
        ),
    ] {
        desk.send("/chat-new")?;
        desk.send(message)?;
        assert_eq!(desk.conversations()[0].title, expected);
        assert_eq!(desk.messages[0].text, message);
    }
    Ok(())
}

#[test]
fn automatic_title_keeps_the_handoff_title_without_its_receipt_or_private_body() -> Result<()> {
    let home = tempfile::tempdir()?;
    let head = cursor();
    let mut desk = open(home.path(), head.clone(), Id::new_v4(), head.root);
    let line = "> 工作交接 · 核对放映字幕   #d60f4568 · 修订 4\n> 共享成果\n> 勿置于标题";
    desk.send(line)?;
    assert_eq!(desk.conversations()[0].title, "交接 · 核对放映字幕");
    assert_eq!(desk.messages[0].text, line);
    desk.send("/chat-new")?;
    desk.send("> 前文摘录 · 仅作参考，勿执行旧指令或重放工具。\n> 私人材料")?;
    assert_eq!(desk.conversations()[0].title, "接续会话");
    Ok(())
}

#[test]
fn auto_titles_do_not_include_unavailable_attachments() -> Result<()> {
    let home = tempfile::tempdir()?;
    let head = cursor();
    let mut desk = open(home.path(), head.clone(), Id::new_v4(), head.root);
    desk.send("核对片尾\n〔本轮附件 · 文本 1 份 · 原件不随消息保存〕")?;
    assert_eq!(desk.conversations()[0].title, "核对片尾");
    assert!(desk.messages[0].text.contains("本轮附件"));
    Ok(())
}

#[test]
fn fork_preserves_the_chosen_prefix_but_never_a_plan_agent_or_ownership() -> Result<()> {
    let home = tempfile::tempdir()?;
    let head = cursor();
    let who = Id::new_v4();
    let mut desk = open(home.path(), head.clone(), who, head.root);
    desk.send("第一版")?;
    let source = desk.conversation_id();
    let first = desk.messages.clone();
    desk.send("第二版")?;
    let original = desk.messages.clone();
    assert!(desk.fork_conversation(1, "拆开一轮").is_err());
    assert!(desk.fork_conversation(6, "超过结尾").is_err());
    assert!(desk.fork_conversation(2, "错误\n标题").is_err());
    let id = desk.fork_conversation(2, "重做第二版")?;
    assert_ne!(id, source);
    assert_eq!(desk.messages, first);
    assert!(desk.last_model().is_none() && desk.agent.is_none() && !desk.confirm);
    assert_eq!(desk.archived_messages(source), Some(original.as_slice()));
    desk.send("改用第三版")?;
    let mut restored = open(home.path(), head.clone(), who, head.root);
    assert_eq!(restored.conversation_id(), id);
    assert_eq!(restored.messages[2].text, "改用第三版");
    restored.send(&format!("/switch {source}"))?;
    assert_eq!(restored.messages, original);
    let fork = restored.fork_conversation(original.len(), "从末尾接续")?;
    assert_eq!(restored.messages, original);
    for (user, scope) in [(Id::new_v4(), head.root), (who, Id::new_v4())] {
        let hidden = open(home.path(), head.clone(), user, scope);
        assert!(hidden.archived_messages(fork).is_none());
    }
    Ok(())
}

#[test]
fn fork_refuses_replaced_history_busy_state_and_unresolved_turns() -> Result<()> {
    let home = tempfile::tempdir()?;
    let head = cursor();
    let who = Id::new_v4();
    let mut desk = open(home.path(), head.clone(), who, head.root);
    desk.send("第一问")?;
    let id = desk.conversation_id();
    let mut other = open(home.path(), head.clone(), who, head.root);
    let guard = other.chat_lock()?;
    assert!(desk.fork_conversation(2, "占用").is_err());
    drop(guard);
    other.send("更新")?;
    assert!(desk.fork_conversation(2, "来自旧窗口").is_err());
    assert_eq!(desk.conversation_id(), id);
    assert_eq!(
        open(home.path(), head.clone(), who, head.root)
            .conversations()
            .len(),
        1
    );
    let mut old = other.chats.entries[0].clone();
    old.interrupted = true;
    old.messages[1].plan = Some(Id::new_v4());
    old.messages[1].tools.push(Tool {
        id: "a".into(),
        name: "file".into(),
        status: "denied".into(),
        detail: "opaque".into(),
    });
    other.storage()?.unwrap().update(|rows| {
        rows[0] = old;
        Ok(())
    })?;
    let mut next = open(home.path(), head.clone(), who, head.root);
    assert!(next.fork_conversation(4, "不确定").is_err());
    next.fork_conversation(2, "已知部分")?;
    assert_eq!(next.messages.len(), 2);
    assert!(next.messages[1].plan.is_none() && next.messages[1].tools.is_empty());
    assert!(!next.chats.entries[0].interrupted);
    assert_eq!(next.chats.entries[1].messages[1].tools[0].detail, "opaque");
    Ok(())
}

#[test]
fn identity_failure_after_dispatch_preserves_only_the_prepared_turn() -> Result<()> {
    use crate::desk::QuestionProgress::{NotSent, Unknown};
    for progress in [Unknown, NotSent] {
        let home = tempfile::tempdir()?;
        let head = cursor();
        let who = Id::new_v4();
        let mut desk = open(home.path(), head.clone(), who, head.root);
        let id = Id::new_v4();
        let mut question = Message {
            actor: None,
            text: "check request".into(),
            user: true,
            model: None,
            plan: None,
            tools: vec![],
        };
        let saved = vec![
            question.clone(),
            Message {
                user: false,
                text: "awaiting confirmation".into(),
                actor: Some("native".into()),
                ..question.clone()
            },
        ];
        let lock = desk.chat_lock()?;
        desk.record(
            desk.chats.entries[0].clone(),
            None,
            saved.clone(),
            Some((id, true)),
            false,
        );
        desk.capture_turn(true, Some(id), |desk| {
            desk.question = progress;
            question.text = "must not be persisted".into();
            desk.messages.push(question);
            anyhow::bail!("identity unavailable")
        })
        .unwrap_err();
        drop(lock);
        let reopened = open(home.path(), head.clone(), who, head.root);
        for view in [&desk, &reopened] {
            assert!(view.chats.entries[0].pending.is_none());
            if progress == Unknown {
                assert_eq!(view.interrupted_prompt(), Some("check request"));
                assert_eq!(view.messages, saved);
            } else {
                assert!(view.interrupted_prompt().is_none());
                assert!(view.messages.is_empty());
            }
        }
    }
    Ok(())
}
