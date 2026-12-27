// Drive the actual worker and a disposable JSON adapter. The program records
// one mark per delivered line, never the prompt or the attachment.
use super::*;
use crate::tui::desk::{
    self,
    tests::{key, screen},
};

pub(in crate::tui::desk) fn exercise_delivery(
    mut desk: Desk,
    paths: &mcbtodo_platform::WorkspacePaths,
    reject: impl Fn(),
) -> Result<()> {
    use mcbtodo_client::desk::QuestionProgress;
    use std::{fs, os::unix::fs::DirBuilderExt};
    let config = paths.config_path().with_file_name("shell-agents.toml");
    fs::DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(config.parent().unwrap())?;
    let calls = config.with_file_name("calls");
    let mut fixture = serde_json::json!({
        "agents": { "reader": {
            "program": "/usr/bin/awk",
            "args": ["-v", format!("calls={}", calls.display()), r#"{ print 1 >> calls }
              /disconnect/ { print "{\"delta\":\"partial\"}" }
              /propose/ { print "{\"message\":\"received\",\"edits\":[{\"action\":\"edit\",\"title\":\"draft\"}]}" }"#]
        }}
    });
    fixture["agents"]["other"] = fixture["agents"]["reader"].clone();
    fs::write(&config, toml::to_string(&fixture)?)?;
    desk.send("/agent reader")?;
    let mut ui = Ui::new(desk.clone());
    ui.open_chat();
    let (send, input) = mpsc::channel();
    let (output, receive) = mpsc::channel();
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    let worker = std::thread::spawn(move || desk::serve_window(desk, input, output, &cancel));
    let dispatch = |ui: &mut Ui, body: Submission, version| -> Result<()> {
        ui.start_turn(&body);
        ui.busy = true;
        send.send(desk::Request {
            version,
            focus: ui.focus(),
            transcript: true,
            body,
        })
        .unwrap();
        let update = receive.recv_timeout(Duration::from_secs(8))?;
        ensure!(update.reply.is_some());
        ui.receive(update);
        Ok(())
    };
    let count = || fs::read_to_string(&calls).unwrap().lines().count();
    let recall = Event::Key(KeyEvent::new(Char('r'), KeyModifiers::CONTROL));
    let mut observed = vec![];
    for (prompt, expected) in [
        ("disconnect", QuestionProgress::Unknown),
        ("propose", QuestionProgress::Received),
    ] {
        ui.compose(prompt);
        ui.attachments = Default::default();
        key(&mut ui, F(12));
        ui.attachments
            .selection
            .docs
            .push(catalog(&ui.desk)?.remove(0));
        ensure!(
            ui.attachments.selection.focus.is_some(),
            "missing focus: {:?}",
            ui.error
        );
        let Action::Send(body) = key(&mut ui, Enter) else {
            bail!("expected send")
        };
        if expected == QuestionProgress::Received {
            reject();
        }
        let v = ui.version;
        dispatch(&mut ui, body, v)?;
        ensure!(
            ui.error.is_some() && ui.desk.question_progress() == expected,
            "progress {:?} {:?}",
            ui.desk.question_progress(),
            ui.error
        );
        assert!(ui.composer.as_ref().unwrap().text.is_empty() && ui.attachments.selection.empty());
        let notice = ui.error.as_deref().unwrap();
        if expected == QuestionProgress::Unknown {
            assert!(notice.contains("结果未知") && !notice.contains("已拒绝"));
        } else {
            assert!(
                notice.contains("已收到回复") && notice.contains("已拒绝"),
                "{notice}"
            );
            assert!(ui.desk.question_reply().unwrap().text.contains("received"));
        }
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        observed.push((expected, count()));
        if expected == QuestionProgress::Unknown {
            ensure!(
                ui.desk
                    .messages
                    .iter()
                    .any(|m| m.user && m.text.contains("【工作"))
            );
            // Same window and recipient. Recover only the original words,
            // with neither the expanded material nor authority to share focus.
            ui.handle(recall.clone());
            assert_eq!(ui.composer.as_ref().unwrap().text, prompt);
            assert!(ui.attachments.selection.empty());
            assert!(matches!(
                key(&mut ui, Enter),
                Action::Send(Submission::Attach(_))
            ));
            let mut reopened = Ui::new(Desk::terminal(
                paths,
                mcbtodo_client::workspace::Target::resolve(paths, Some(&paths.vault_root()))?,
                chrono_tz::UTC,
                None,
                None,
            )?);
            reopened.open_chat();
            assert!(reopened.desk.interrupted_prompt().is_some());
            reopened.handle(recall.clone());
            assert!(reopened.composer.as_ref().unwrap().text.is_empty());
            assert!(screen(&reopened, 110, 22).contains("只读核对"));
            assert_eq!(key(&mut reopened, Enter), Action::Draw);
            // Recall first, then change the recipient through F2. Even the
            // Ctrl+D fallback for terminals without Ctrl+Enter must refuse.
            key(&mut ui, F(7));
            key(&mut ui, Right);
            key(&mut ui, Esc);
            assert!(ui.preferences.ctrl_enter());
            key(&mut ui, F(2));
            let (choices, pos) = ui.agents.as_mut().unwrap();
            *pos = choices.iter().position(|p| p.name == "other").unwrap();
            let Action::Send(change) = key(&mut ui, Enter) else {
                bail!("expected agent selection")
            };
            let v = ui.version;
            dispatch(&mut ui, change, v)?;
            assert_eq!(ui.desk.agent_name(), "other");
            // Inspecting a recovered question must show the same decision
            // as dispatch and must never itself authorize or send anything.
            assert_eq!(key(&mut ui, F(1)), Action::Draw);
            let check = screen(&ui, 100, 24);
            assert!(check.contains("接收方已变化") && check.contains("Ctrl+U"));
            assert!(check.contains("当前程序 other") && !check.contains("【工作"));
            assert!(check.contains("普通提问不计时") && check.contains("不带会话输入"));
            assert_eq!(key(&mut ui, Enter), Action::Draw);
            key(&mut ui, Esc);
            assert_eq!(ui.composer.as_ref().unwrap().text, prompt);
            assert_eq!(count(), 1);
            let ctrl = |c| Event::Key(KeyEvent::new(c, KeyModifiers::CONTROL));
            if let Action::Send(unexpected) = ui.handle(ctrl(Char('d'))) {
                let v = ui.version;
                dispatch(&mut ui, unexpected, v)?;
            }
            assert_eq!(
                count(),
                1,
                "Ctrl+D sent the recovered text to the new agent"
            );
            assert!(ui.error.as_deref().unwrap().contains("接收方"));
            // Editing or leaving and reopening the chat must not silently
            // authorize the draft for this recipient.
            ui.handle(Event::Paste(" edit".into()));
            key(&mut ui, Esc);
            ui.open_chat();
            assert_eq!(ui.composer.as_ref().unwrap().text, "disconnect edit");
            for shortcut in [Enter, Char('d'), Char('t'), Char('g')] {
                assert_eq!(ui.handle(ctrl(shortcut)), Action::Draw);
                assert!(ui.chat && ui.error.as_deref().unwrap().contains("接收方"));
            }
            key(&mut ui, F(7));
            key(&mut ui, Left);
            key(&mut ui, Esc);
            assert!(!ui.preferences.ctrl_enter());
            assert_eq!(key(&mut ui, Enter), Action::Draw);
            assert!(ui.error.as_deref().unwrap().contains("接收方"));
            ui.handle(ctrl(Char('u')));
            assert!(ui.composer.as_ref().unwrap().recalled_for.is_none());
            ui.handle(recall.clone());
            assert!(ui.composer.as_ref().unwrap().text.is_empty());
            assert!(screen(&ui, 100, 20).contains("只读核对"));
            assert_eq!(key(&mut ui, Enter), Action::Draw);
            key(&mut ui, Esc);
            assert_eq!(count(), 1);
        }
    }
    // Reject before the SDK call, once after a Received turn. This must
    // not inherit its delivery evidence or lose the new input and reference.
    for reason in ["stale", "cancelled", "changed"] {
        ui.attachments = Default::default();
        ui.compose(reason);
        key(&mut ui, F(12));
        if reason == "changed" {
            ui.attachments.selection.focus.as_mut().unwrap().1 += 1;
        }
        let Action::Send(body) = key(&mut ui, Enter) else {
            bail!("expected an attempt")
        };
        let v = ui.version - u64::from(reason == "stale");
        stop.store(reason == "cancelled", Ordering::Release);
        dispatch(&mut ui, body, v)?;
        assert!(ui.error.is_some());
        assert_eq!(ui.desk.question_progress(), QuestionProgress::NotSent);
        assert!(ui.desk.question_reply().is_none());
        assert_eq!(ui.composer.as_ref().unwrap().text, reason);
        assert!(ui.attachments.selection.focus.is_some());
        assert_eq!(count(), 2);
    }
    drop(send);
    worker.join().unwrap();
    assert_eq!(
        observed,
        [
            (QuestionProgress::Unknown, 1),
            (QuestionProgress::Received, 2)
        ]
    );
    Ok(())
}
