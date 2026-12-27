use super::*;
use crate::tui::desk::tests::{board, key as press, screen};
use crossterm::event::KeyCode::*;
use std::sync::Arc;

fn attempt(ui: &mut Ui, status: RunStatus, actor: Performer) -> Id {
    let id = Id::new_v4();
    let user = ui.desk.user_id();
    let execution = &mut Arc::make_mut(&mut ui.desk.view).rows[0].item.execution;
    execution.assigned_by = Some(user);
    execution.assignment.executor = Some(actor.clone());
    execution.runs.push(Run {
        id,
        executor: actor,
        assigned_by: user,
        assignment: execution.assignment.clone(),
        planned: None,
        started: Utc::now(),
        started_by: user,
        ended: Some(Utc::now()),
        ended_by: Some(user),
        status,
        result: "资料已齐".into(),
        feedback: String::new(),
        reviewed_by: None,
        reviewed_with: None,
        agent_delivery: None,
        review_assigned_by: None,
    });
    id
}

#[test]
fn timed_questions_attach_only_explicitly_reviewed_skills_for_this_turn() {
    let mut ui = board();
    let item = ui.desk.view.rows[0].item.id;
    let chat = ui.desk.conversation_id();
    // Exercise the UI up to the typed submission, without a provider or
    // filesystem skills. Nothing from this fixture is dispatched.
    let fixture = |name: &str| -> VaultSkill {
        serde_json::from_value(serde_json::json!({
            "name": name, "description":"测试", "content":format!("{name}的全文\n核对末行"),
            "vault":Id::nil(),"epoch":Id::nil(),"user":Id::nil(),
            "scope":Id::nil(),"rules":Id::nil(),"device":0,"inode":0
        }))
        .unwrap()
    };
    let launch = |chat| {
        Edit::Launch(form::Launch::timed(
            item,
            chat,
            vec![fixture("甲"), fixture("乙")],
        ))
    };
    for toggles in [1, 0, 2] {
        Form::show(&mut ui, launch(chat));
        ui.handle(Event::Paste("列出计划".into()));
        press(&mut ui, Tab);
        screen(&ui, 24, 5);
        press(&mut ui, F(3));
        assert!(ui.error.as_ref().unwrap().contains("阅读完整附件"));
        for _ in 0..toggles {
            let text = screen(&ui, 120, 32);
            assert!(text.contains("甲的全文") && text.contains("核对末行"));
            press(&mut ui, F(3));
        }
        press(&mut ui, Tab);
        assert!(screen(&ui, 120, 32).contains("乙的全文"));
        press(&mut ui, Enter);
        let review = screen(&ui, 120, 32);
        assert!(!review.contains("乙的全文") && review.contains("列出计划"));
        assert_eq!(review.contains("甲的全文"), toggles == 1);
        let Action::Send(Submission::Tasks(req)) = press(&mut ui, Char('y')) else {
            panic!("expected timed request")
        };
        assert!(req.foreground());
        let Operation::Foreground(id, thread, prompt, skills) = req.op else {
            panic!()
        };
        assert_eq!((id, thread, prompt.as_str()), (item, chat, "列出计划"));
        assert_eq!(skills.len(), usize::from(toggles == 1));
        if toggles == 1 {
            assert_eq!(skills[0], fixture("甲"));
        }
    }
    Form::show(&mut ui, launch(Id::new_v4()));
    ui.handle(Event::Paste("另一条问题".into()));
    press(&mut ui, Enter);
    assert!(ui.error.as_ref().unwrap().contains("会话已变化"));
}

#[test]
fn chat_confirmation_clears_only_the_successfully_sent_draft() {
    let mut ui = board();
    let id = ui.focus().unwrap();
    let text = "这是草稿";
    for (message, success, kept) in [
        (text, false, true),
        ("改写过的提问", true, true),
        (text, true, false),
    ] {
        ui.open_chat();
        ui.composer.as_mut().unwrap().text = text.into();
        ui.leave_chat(false);
        assert_eq!(
            Form::from_chat(&mut ui, id, message.into(), vec![]),
            Action::Draw
        );
        assert_eq!(press(&mut ui, Char('y')), Action::Draw);
        let frame = screen(&ui, 134, 32);
        assert!(frame.contains("确认") && frame.contains(message));
        let Action::Send(Submission::Tasks(mut req)) = press(&mut ui, Char('y')) else {
            panic!()
        };
        if success {
            req.reply = Some(Reply::Saved("已收到回复"));
        }
        receive(&mut ui, Some(*req));
        assert_eq!(!ui.drafts.is_empty(), kept);
        ui.tasks = State::default();
    }
}

#[test]
fn ordered_markers_stay_with_their_identifiers() {
    let mut ui = board();
    press(&mut ui, F(8));
    ui.batch.ids = ui
        .desk
        .view
        .rows
        .iter()
        .rev()
        .map(|row| row.item.id)
        .collect();
    let view = screen(&ui, 112, 25);
    assert!(
        view.contains("已选 2 项") && view.contains("2·整理资料") && view.contains("1·提交报告"),
        "{view}"
    );
}

#[test]
fn review_is_bound_to_the_visible_attempt_its_reviewer_and_complete_confirmation() {
    let mut ui = board();
    let run = attempt(&mut ui, RunStatus::PendingReview, Performer::Me);
    press(&mut ui, Char('T'));
    press(&mut ui, Char('R'));
    assert!(editing(&ui));
    press(&mut ui, Tab);
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("退回"));
    ui.handle(Event::Paste("补齐附件".into()));
    press(&mut ui, Enter);
    let tiny = screen(&ui, 24, 5);
    assert!(tiny.contains("确认"), "{tiny}");
    assert_eq!(press(&mut ui, Char('y')), Action::Draw);
    let large = screen(&ui, 105, 27);
    assert!(
        large.contains("补齐附件") && large.contains("资料已齐"),
        "{large}"
    );
    assert_eq!(ui.handle(Event::Paste("y".into())), Action::Draw);
    let mut repeated = KeyEvent::new(Char('y'), KeyModifiers::NONE);
    repeated.kind = KeyEventKind::Repeat;
    assert_eq!(ui.handle(Event::Key(repeated)), Action::Draw);
    let Action::Send(Submission::Tasks(mut request)) = press(&mut ui, Char('y')) else {
        panic!("{:?}", ui.error)
    };
    assert!(
        matches!(&request.op, Operation::Update(RunUpdate::Review{run:id,approve:false,feedback,..}) if *id==run && feedback=="补齐附件")
    );
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    assert!(request.run(&mut ui.desk).is_err());
    assert_eq!(press(&mut ui, Char('y')), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("变化"));
    for _ in 0..3 {
        press(&mut ui, Esc);
    }
    assert!(!editing(&ui));
    Arc::make_mut(&mut ui.desk.view).rows[0]
        .item
        .execution
        .assignment
        .reviewer = Some(Performer::Member(Id::new_v4()));
    assert_eq!(press(&mut ui, Char('R')), Action::Draw);
    assert!(!editing(&ui));
}

#[test]
fn role_edits_preserve_the_previous_author_and_never_resolve_a_label_as_a_member() {
    let mut ui = board();
    let issuer = Id::new_v4();
    let row = &mut Arc::make_mut(&mut ui.desk.view).rows[0];
    row.item.execution.assigned_by = Some(issuer);
    row.item.execution.assignment.executor = Some(Performer::Me);
    let member = ScopeMember {
        id: issuer,
        name: "小何".into(),
        owner: false,
        can_execute: true,
        can_review: false,
    };
    let mut roles = roles::Roles::new(&ui.desk, &ui.desk.view.rows[0], vec![member], vec![]);
    let mut label = String::new();
    roles.choose(Tab, &mut label).unwrap();
    label = "小何".into();
    roles.choose(Char(' '), &mut label).unwrap();
    let Operation::Assign(_, a) = roles.save(&ui.desk).unwrap() else {
        panic!()
    };
    assert_eq!(a.executor, Some(Performer::Member(issuer)));
    assert_eq!(a.reviewer, Some(Performer::Person("小何".into())));
    assert_eq!(
        responsible(a.reviewer.as_ref(), Some(ui.desk.user_id())),
        Some(ui.desk.user_id())
    );
}

#[cfg(target_os = "linux")]
#[test]
fn polling_pauses_for_editors_and_preserves_the_exact_historical_agent_across_reorders() {
    let mut ui = board();
    let who = || Performer::Agent("当前测试".into());
    let chosen = attempt(&mut ui, RunStatus::Returned, who());
    let item = ui.desk.view.rows[0].item.id;
    attempt(&mut ui, RunStatus::Approved, who());
    press(&mut ui, Char('T'));
    assert!(poll(&ui).is_none());
    let reload = |ui: &mut Ui, action: Action| {
        let Action::Send(Submission::Tasks(mut request)) = action else {
            panic!("expected load")
        };
        assert!(matches!(request.op, Operation::Load));
        request.reply = Some(Reply::Rows(ui.desk.view.rows.clone(), Default::default()));
        ui.receive(crate::tui::desk::Update {
            version: ui.version + 1,
            desk: ui.desk.clone(),
            feedback: None,
            reply: Some(Submission::Tasks(request)),
            error: None,
        });
    };
    let action = press(&mut ui, Tab);
    reload(&mut ui, action);
    press(&mut ui, Char('/'));
    assert!(poll(&ui).is_none());
    press(&mut ui, Esc);
    ui.help = true;
    assert!(poll(&ui).is_none());
    ui.help = false;
    ui.busy = true;
    assert!(poll(&ui).is_none());
    ui.busy = false;
    ui.desk.confirm = true;
    assert!(poll(&ui).is_none());
    ui.desk.confirm = false;
    press(&mut ui, Enter);
    press(&mut ui, Right);
    ui.run_scroll = 7;
    attempt(&mut ui, RunStatus::Approved, who());
    Arc::make_mut(&mut ui.desk.view).rows.swap(0, 1);
    attempt(&mut ui, RunStatus::Running, who());
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    receive(&mut ui, None);
    let action = poll(&ui).unwrap();
    reload(&mut ui, action);
    let board = ui.tasks.background.as_ref().unwrap();
    let (row, _, run) = board.selection().unwrap();
    assert!(ui.inspect && row.item.id == item && run.id == chosen);
    assert_eq!((board.index, board.attempt, ui.run_scroll), (1, 2, 7));
    let mut next = ui.desk.clone();
    let view = Arc::make_mut(&mut next.view);
    view.rows.pop();
    view.cursor.seq += 1;
    ui.receive(crate::tui::desk::Update {
        version: ui.version + 1,
        desk: next,
        feedback: None,
        reply: None,
        error: None,
    });
    let action = poll(&ui).unwrap();
    reload(&mut ui, action);
    assert!(!ui.inspect && ui.run_scroll == 0);
    press(&mut ui, F(8));
    assert!(poll(&ui).is_none());
}

#[cfg(target_os = "linux")]
#[test]
fn filters_keep_local_checks_distinct_from_scope_reviews_and_follow_work_ids() {
    let mut ui = board();
    let run = attempt(
        &mut ui,
        RunStatus::PendingReview,
        Performer::Person("小河".into()),
    );
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    rows.swap(0, 1);
    let selected = rows[1].item.id;
    let agent = attempt(&mut ui, RunStatus::Running, Performer::Agent("模拟".into()));
    let other = ui.desk.view.rows[0].item.id;
    press(&mut ui, Char('T'));
    assert_eq!(ui.items.len(), 2);
    for _ in 0..3 {
        press(&mut ui, Char('f'));
    }
    assert_eq!(ui.focus(), Some(selected));
    let text = screen(&ui, 115, 20);
    assert!(
        text.contains("本人复核 1") && text.contains("当前可提交 1"),
        "{text}"
    );
    for query in ["小河", &run.to_string()] {
        press(&mut ui, Char('/'));
        ui.handle(Event::Key(KeyEvent::new(Char('u'), KeyModifiers::CONTROL)));
        ui.handle(Event::Paste(query.into()));
        press(&mut ui, Enter);
        assert!(!editing(&ui));
        assert_eq!(ui.focus(), Some(selected));
    }
    let Action::Send(Submission::Tasks(mut request)) = press(&mut ui, Tab) else {
        panic!()
    };
    let devices = [(
        (other, agent),
        queue::Device {
            label: "结果暂存",
            pending: true,
        },
    )]
    .into();
    request.reply = Some(Reply::Rows(ui.desk.view.rows.clone(), devices));
    receive(&mut ui, Some(*request));
    for _ in 0..6 {
        press(&mut ui, Char('f'));
    }
    let text = screen(&ui, 115, 20);
    assert!(
        text.contains("本机待核对") && text.contains("结果暂存"),
        "{text}"
    );
    ui.desk.focus = None;
    press(&mut ui, Tab);
    assert_eq!(ui.focus(), Some(selected));
    Arc::make_mut(&mut ui.desk.view).rows[1].item.home = Id::new_v4();
    ui.rebuild(Some(selected));
    assert!(ui.items.is_empty());
}

#[test]
fn untracked_agent_or_another_starter_never_offers_manual_success() {
    for actor in [Performer::Agent("外部程序".into()), Performer::Me] {
        let mut ui = board();
        attempt(&mut ui, RunStatus::Running, actor.clone());
        let row = &mut Arc::make_mut(&mut ui.desk.view).rows[0];
        let id = row.item.id;
        if actor == Performer::Me {
            row.item.execution.runs[0].started_by = Id::new_v4();
        }
        assert!(Decision::Success.operation(&ui.desk, id, "代记").is_err());
        assert!(matches!(
            Decision::Failure.next(false, &ui.desk, id),
            Decision::Stop
        ));
        assert!(matches!(
            Decision::Stop.next(true, &ui.desk, id),
            Decision::Failure
        ));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn agent_tab_preserves_agent_identity_after_reassignment_and_hides_stale_rows() {
    let mut ui = board();
    let id = attempt(
        &mut ui,
        RunStatus::Returned,
        Performer::Agent("旧程序".into()),
    );
    attempt(&mut ui, RunStatus::Approved, Performer::Me);
    press(&mut ui, Char('T'));
    let Action::Send(Submission::Tasks(mut request)) = press(&mut ui, Tab) else {
        panic!()
    };
    request.reply = Some(Reply::Rows(ui.desk.view.rows.clone(), Default::default()));
    receive(&mut ui, Some(*request));
    assert!(ui.focus().is_none());
    let list = screen(&ui, 130, 25);
    assert!(list.contains("旧程序") && list.contains("已退回"), "{list}");
    press(&mut ui, Enter);
    let detail = screen(&ui, 115, 23);
    assert!(
        detail.contains(&id.to_string()) && !detail.contains("已通过"),
        "{detail}"
    );
    assert_eq!(press(&mut ui, Char('R')), Action::Draw);
    assert!(!editing(&ui));
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    receive(&mut ui, None);
    assert!(!screen(&ui, 115, 23).contains("旧程序"));
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fault {
    Reject,
    LostReply,
    Refresh,
}

#[cfg(target_os = "linux")]
#[test]
fn scoped_execution_runs_and_reviews_against_a_temporary_resident() -> Result<()> {
    use mcbtodo_application::workspace::{Resident, Workspace};
    use mcbtodo_client::{desk::DeskAction, workspace::Target};
    use mcbtodo_platform::WorkspacePaths;
    use mcbtodo_protocol::workspace::{
        Failure, FailureCode, FailureReason, read_authorized, request_id, secret, write_result,
    };
    use std::{io::ErrorKind, os::unix::net::UnixListener, sync::mpsc, thread, time::Duration};
    // Never inherit an operator's access ticket, installed skills or agent profiles.
    if std::env::var_os("MCBTODO_TEST_EXECUTION").is_none() {
        let home = tempfile::tempdir()?;
        let test = format!(
            "{}::scoped_execution_runs_and_reviews_against_a_temporary_resident",
            module_path!().split_once("::").unwrap().1
        );
        ensure!(
            std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", &test])
                .env_clear()
                .env("HOME", home.path())
                .env("MCBTODO_TEST_EXECUTION", "1")
                .status()?
                .success(),
            "execution test failed"
        );
        return Ok(());
    }
    ensure!(std::env::var_os("MCB_SESSION").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    paths.prepare_state()?;
    let root = paths.vault_root();
    let mut owner = Resident::new(Workspace::create(&root, "分工演练")?, 8)?;
    let head = owner.status()?.head;
    let key = secret();
    paths.write_state_file(&paths.socket_path().with_extension("owner"), key.as_bytes())?;
    let listener = UnixListener::bind(paths.socket_path())?;
    listener.set_nonblocking(true)?;
    let (stop, done) = mpsc::channel::<()>();
    use std::sync::atomic::{AtomicUsize, Ordering};
    let writes = Arc::new(AtomicUsize::new(0));
    let observed = writes.clone();
    let (inject, fault) = mpsc::channel();
    let server = thread::spawn(move || -> Result<()> {
        let mut fail_refresh = false;
        while done.try_recv() == Err(mpsc::TryRecvError::Empty) {
            let mut stream = match listener.accept() {
                Ok((s, _)) => s,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            stream.set_read_timeout(Some(Duration::from_secs(3)))?;
            let (caller, command) =
                read_authorized(&mut stream, &root, (head.root, head.epoch), &key)?;
            let id = request_id(&command);
            let next = if command.policy().effect.is_write() {
                observed.fetch_add(1, Ordering::SeqCst);
                fault.try_recv().ok().flatten()
            } else {
                None
            };
            if std::mem::take(&mut fail_refresh) {
                assert!(!command.policy().effect.is_write());
                write_result(
                    &mut stream,
                    Err(Failure::rejected(FailureCode::Unavailable, id)),
                )?;
                continue;
            }
            if next == Some(Fault::Reject) {
                write_result(
                    &mut stream,
                    Err(Failure::rejected(FailureCode::PermissionDenied, id)),
                )?;
                continue;
            }
            let reply = match owner.handle_as(caller, command) {
                Err(e) if e.downcast_ref::<FailureCode>() == Some(&FailureCode::Conflict) => {
                    Err(Failure::from_owner(
                        id,
                        Some(FailureCode::Conflict),
                        e.downcast_ref::<FailureReason>().copied(),
                    ))
                }
                result => Ok(result?),
            };
            fail_refresh = next == Some(Fault::Refresh);
            if next == Some(Fault::LostReply) {
                assert!(reply.is_ok());
                write_result(
                    &mut stream,
                    Err(Failure::unknown(FailureCode::ReplyTooLarge, id)),
                )?;
            } else {
                write_result(&mut stream, reply)?;
            }
        }
        Ok(())
    });
    let mut desk = Desk::terminal(
        &paths,
        Target::resolve(&paths, Some(&paths.vault_root()))?,
        chrono_tz::UTC,
        None,
        None,
    )?;
    desk.execute(DeskAction::Add("校对".into()))?;
    let item = desk.focus.context("未定位校对")?;
    crate::tui::desk::attachments::exercise_delivery(desk.independent_view(), &paths, || {
        inject.send(Some(Fault::Reject)).unwrap();
    })?;
    let mut ui = Ui::new(desk);
    let submit = |ui: &mut Ui, key: KeyCode| -> Result<()> {
        let Action::Send(Submission::Tasks(mut request)) = press(ui, key) else {
            bail!("expected submission for {key:?}, {:?}", ui.error)
        };
        ensure!(!request.foreground());
        let mut desk = ui.desk.clone();
        desk.focus = ui.focus();
        request.run(&mut desk)?;
        ui.receive(crate::tui::desk::Update {
            version: ui.version + 1,
            desk,
            feedback: None,
            reply: Some(Submission::Tasks(request)),
            error: None,
        });
        Ok(())
    };
    let confirm = |ui: &mut Ui| -> Result<()> {
        press(ui, Enter);
        let frame = screen(ui, 136, 32);
        ensure!(frame.contains("确认"), "{frame}");
        submit(ui, Char('y'))
    };
    submit(&mut ui, Char('A'))?;
    confirm(&mut ui)?;
    press(&mut ui, Char('R'));
    confirm(&mut ui)?;
    press(&mut ui, Char('R'));
    ui.handle(Event::Paste("人工整理".into()));
    confirm(&mut ui)?;
    press(&mut ui, Char('T'));
    press(&mut ui, Char('R'));
    press(&mut ui, Tab);
    ui.handle(Event::Paste("请核实依赖".into()));
    confirm(&mut ui)?;
    submit(&mut ui, Char('A'))?;
    press(&mut ui, Left);
    press(&mut ui, Char(' '));
    confirm(&mut ui)?;
    press(&mut ui, Char('b'));
    confirm(&mut ui)?;
    press(&mut ui, Char('R'));
    confirm(&mut ui)?;
    submit(&mut ui, Tab)?;
    let (_, _, run) = ui.tasks.background.as_ref().unwrap().selection().unwrap();
    assert_eq!(run.status, RunStatus::Approved);
    assert!(run.result.contains("未完成后续工作"));
    submit(&mut ui, Char('o'))?;
    assert!(ui.inspect && !agents(&ui));
    press(&mut ui, Right);
    let history = screen(&ui, 118, 29);
    assert!(
        history.contains("人工整理") && history.contains("请核实依赖"),
        "{history}"
    );
    assert!(ui.row().unwrap().item.status.is_active());
    // Opening a lookup uses a read-only request. The execution hit must
    // identify this specific attempt, not today's executor or latest run.
    let lookup = |ui: &mut Ui, text: &str| -> Result<Action> {
        let Action::Send(mut body) =
            ui.handle(Event::Key(KeyEvent::new(Char('k'), KeyModifiers::CONTROL)))
        else {
            bail!("expected lookup")
        };
        ensure!(matches!(body, Submission::Search(_)) && !body.uses_transcript());
        let mut desk = ui.desk.clone();
        body.dispatch(&mut desk, false)?;
        ui.receive(crate::tui::desk::Update {
            version: ui.version + 1,
            desk,
            feedback: None,
            reply: Some(body),
            error: None,
        });
        ui.handle(Event::Paste(text.into()));
        Ok(press(ui, Enter))
    };
    press(&mut ui, Esc);
    assert_eq!(lookup(&mut ui, "请核实依赖")?, Action::Draw);
    assert!(ui.inspect && ui.run_index == 1);
    ui.desk
        .capture_inbox(ui.desk.scope, &ui.desk.view.cursor.clone(), "拿到收件")?;
    assert_eq!(lookup(&mut ui, "拿到收件")?, Action::Draw);
    assert_eq!(ui.page, Page::Inbox);
    assert!(screen(&ui, 82, 20).contains("拿到收件"));

    let mail = |ui: &mut Ui, key: KeyEvent| -> Result<()> {
        let Action::Send(mut body) = ui.handle(Event::Key(key)) else {
            bail!(
                "expected mailbox read or write for {key:?}: {}",
                screen(ui, 120, 32)
            )
        };
        ensure!(matches!(body, Submission::Inbox(_)) && !body.uses_transcript());
        let mut desk = ui.desk.clone();
        body.dispatch(&mut desk, false)?;
        ui.receive(crate::tui::desk::Update {
            version: ui.version + 1,
            desk,
            feedback: None,
            reply: Some(body),
            error: None,
        });
        Ok(())
    };
    let plain = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let before = ui.desk.view.cursor.seq;
    for n in 1..=2 {
        press(&mut ui, Char('u'));
        for (i, text) in ["拿到收件", "另一个发件人", "第一封原文"]
            .into_iter()
            .enumerate()
        {
            if i > 0 {
                press(&mut ui, Tab);
            }
            ui.handle(Event::Paste(text.into()));
        }
        press(&mut ui, Enter);
        screen(&ui, 24, 5);
        assert_eq!(press(&mut ui, Char('y')), Action::Draw);
        let view = screen(&ui, 120, 28);
        ensure!(view.contains("第一封原文"), "{view}");
        mail(&mut ui, plain(Char('y')))?;
        assert_eq!(ui.desk.view.cursor.seq, before + 1, "attempt {n}");
        assert_eq!(ui.inbox.titles().count(), 2);
    }
    mail(&mut ui, plain(Enter))?;
    press(&mut ui, Char('+'));
    press(&mut ui, F(2));
    press(&mut ui, F(3));
    ui.handle(Event::Paste("附加作者".into()));
    press(&mut ui, Tab);
    ui.handle(Event::Paste("补充依据示例".into()));
    press(&mut ui, Enter);
    screen(&ui, 120, 28);
    mail(&mut ui, plain(Char('y')))?;
    press(&mut ui, Char('R'));
    press(&mut ui, Tab);
    press(&mut ui, Tab);
    ui.handle(Event::Paste("未投递的本机回复".into()));
    mail(&mut ui, KeyEvent::new(Char('s'), KeyModifiers::CONTROL))?;
    press(&mut ui, Char('R'));
    let saved = screen(&ui, 120, 24);
    ensure!(
        saved.contains("未投递的本机回复") && saved.contains("另一个发件人"),
        "{saved}"
    );
    press(&mut ui, Esc);
    press(&mut ui, Esc);
    let refs = crate::tui::desk::inbox::materials(&ui.desk)?;
    assert_eq!(refs.len(), 2);
    assert!(refs.iter().all(|(_, _, text)| !text.contains("未投递")));
    assert_eq!(
        refs.iter()
            .filter(|(_, _, text)| text.contains("第一封原文")
                && text.contains("补充依据示例")
                && text.contains("转述"))
            .count(),
        1
    );
    assert!(ui.desk.view.cursor.seq == before + 1);
    press(&mut ui, Char('F'));
    press(&mut ui, Char('F'));
    let filtered = screen(&ui, 124, 26);
    ensure!(filtered.contains("GitHub"), "{filtered}");
    assert_eq!(lookup(&mut ui, "未投递的本机回复")?, Action::Draw);
    assert!(ui.search.is_some());
    press(&mut ui, Esc);
    press(&mut ui, Char('f'));
    mail(&mut ui, plain(Enter))?;
    press(&mut ui, Char('o'));
    assert_eq!(ui.page, Page::Items);
    mail(&mut ui, plain(Char('M')))?;
    press(&mut ui, Char('R'));
    assert!(screen(&ui, 120, 24).contains("未投递的本机回复"));
    press(&mut ui, Esc);
    press(&mut ui, Esc);

    // Only a body explicitly opened in this window participates in lookup.
    ui.desk.edit_resource(
        ui.desk.view.cursor.clone(),
        mcbtodo_client::desk::environment::ResourceEdit::Create {
            home: ui.desk.scope,
            markdown: true,
            text: format!("# 调研报告\n\n{}正文杭城", "段落".repeat(300)),
        },
    )?;
    let load = |ui: &mut Ui, action: Action| -> Result<()> {
        let Action::Send(mut body) = action else {
            bail!("expected a directory or resource read, {:?}", ui.error)
        };
        ensure!(matches!(body, Submission::Library(_)) && !body.uses_transcript());
        let mut desk = ui.desk.clone();
        body.dispatch(&mut desk, false)?;
        ui.receive(crate::tui::desk::Update {
            version: ui.version + 1,
            desk,
            feedback: None,
            reply: Some(body),
            error: None,
        });
        Ok(())
    };
    let directory = press(&mut ui, Char('L'));
    load(&mut ui, directory)?;
    assert_eq!(lookup(&mut ui, "正文杭城")?, Action::Draw);
    assert!(ui.search.is_some());
    press(&mut ui, Esc);
    for query in ["调研报告", "正文杭城"] {
        let document = lookup(&mut ui, query)?;
        load(&mut ui, document)?;
        assert_eq!(ui.page, Page::Library);
        assert!(
            crate::tui::desk::library::searchable(&ui)
                .and_then(|(_, opened)| opened)
                .is_some_and(|(_, text)| text.contains("正文杭城"))
        );
    }
    submit::exercise_conflict(&mut ui.desk, item, &writes)?;
    for fault in [Fault::Reject, Fault::LostReply, Fault::Refresh] {
        let before = writes.load(Ordering::SeqCst);
        let seq = ui.desk.view.cursor.seq;
        let mut window = Ui::new(ui.desk.clone());
        let mut body = Submission::Control(DeskAction::Add("核对写入".into()));
        inject.send(Some(fault))?;
        let error = body.dispatch(&mut ui.desk, false).err();
        window.receive(crate::tui::desk::Update {
            version: 1,
            desk: ui.desk.clone(),
            feedback: None,
            reply: Some(body),
            error,
        });
        let view = screen(&window, 124, 24);
        match fault {
            Fault::Reject => {
                assert_eq!(window.desk.write_status(), WriteStatus::Ready);
                assert!(
                    view.contains("已拒绝") && !view.contains("结果未知"),
                    "{view}"
                );
            }
            Fault::LostReply => {
                let token = window.desk.pending_write().unwrap();
                assert_eq!(
                    window.desk.pending_reason(),
                    Some(mcbtodo_client::ClientError::ReplyTooLarge)
                );
                press(&mut window, Char('Y'));
                let activity = screen(&window, 124, 24);
                assert!(
                    activity.contains("响应超出大小限制")
                        && activity.contains(&token.id().to_string()),
                    "{activity}"
                );
            }
            Fault::Refresh => {
                assert_eq!(
                    window.desk.write_status(),
                    WriteStatus::SavedAwaitingRefresh
                );
                assert!(
                    view.contains("已保存") && !view.contains("结果未知"),
                    "{view}"
                );
            }
        }
        if fault != Fault::Reject {
            assert!(ui.desk.execute(DeskAction::Add("不应送出".into())).is_err());
        }
        ui.desk.poll_workspace()?;
        assert_eq!(ui.desk.write_status(), WriteStatus::Ready);
        assert_eq!(ui.desk.pending_reason(), None);
        assert_eq!(writes.load(Ordering::SeqCst) - before, 1);
        assert_eq!(
            ui.desk.view.cursor.seq - seq,
            u64::from(fault != Fault::Reject)
        );
    }
    let mut timed = ui.desk.independent_view();
    exercise_plan_replay(ui.desk)?;
    timed.refresh()?;
    timed.send("/agent reader")?;
    let calls = paths.config_path().with_file_name("calls");
    let deliveries = || std::fs::read_to_string(&calls).unwrap().lines().count();
    for (prompt, received) in [("propose", true), ("disconnect", false)] {
        timed.execute(DeskAction::Add("计时核对".into()))?;
        let item = timed.focus.unwrap();
        timed.assign_work(
            item,
            Assignment {
                executor: Some(Performer::Agent("reader".into())),
                ..Default::default()
            },
        )?;
        let mut window = Ui::new(timed.clone());
        window.open(Page::Items);
        window.reveal_item(Some(item));
        window.rebuild(Some(item));
        assert_eq!(window.focus(), Some(item));
        timed.focus = window.focus();
        window.open_chat();
        window.compose(prompt);
        press(&mut window, F(12));
        window.handle(Event::Key(KeyEvent::new(Char('t'), KeyModifiers::CONTROL)));
        let review = screen(&window, 134, 32);
        let Action::Send(mut body) = press(&mut window, Char('y')) else {
            bail!("timed preview: {review}");
        };
        let before = writes.load(Ordering::SeqCst);
        let submitted = deliveries();
        if received {
            inject.send(None)?; // allow the start, reject only draft publication
            inject.send(Some(Fault::Reject))?;
        }
        let error = body.dispatch(&mut timed, true).unwrap_err();
        window.receive(crate::tui::desk::Update {
            version: 1,
            desk: timed.clone(),
            feedback: None,
            reply: Some(body),
            error: Some(error),
        });
        assert_eq!(deliveries() - submitted, 1);
        assert_eq!(
            writes.load(Ordering::SeqCst) - before,
            1 + usize::from(received)
        );
        assert!(!editing(&window) && window.drafts.is_empty());
        let alert = window.error.as_deref().unwrap();
        assert_eq!(alert.contains("已收到回复"), received, "{alert}");
        assert_eq!(alert.contains("结果未知"), !received, "{alert}");
        assert_eq!(
            submit::work(&timed, item)?
                .item
                .execution
                .runs
                .last()
                .unwrap()
                .status,
            RunStatus::Running
        );
        window.open_chat();
        assert_eq!(press(&mut window, Enter), Action::Draw);
    }
    drop(stop);
    server.join().unwrap()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn exercise_plan_replay(mut desk: Desk) -> Result<()> {
    use crate::tui::desk::{DeskAction, PLAN, Update};
    desk.execute(DeskAction::Add("跨日剪辑".into()))?;
    let selected = desk.focus.context("未定位新工作")?;
    desk.execute(DeskAction::Add("本轮跳过".into()))?;
    let skipped = desk.focus.context("未定位新工作")?;
    let day = desk.view.date;
    let next = day.succ_opt().unwrap();
    desk.propose_slots(&[selected, skipped], &format!("{day}T23:30 {next}T00:15"))?;
    let mut ui = Ui::new(desk);
    let drive = |ui: &mut Ui, key, mods| -> Result<()> {
        let Action::Send(mut body) = ui.handle(Event::Key(KeyEvent::new(key, mods))) else {
            bail!("expected plan action {key:?} · {:?}", ui.error)
        };
        let mut desk = ui.desk.clone();
        body.dispatch(&mut desk, false)?;
        ui.receive(Update {
            version: ui.version + 1,
            desk,
            feedback: None,
            reply: Some(body),
            error: None,
        });
        Ok(())
    };
    let slot = |ui: &Ui, id| {
        ui.desk
            .view
            .rows
            .iter()
            .find(|r| r.item.id == id)
            .unwrap()
            .item
            .block
    };
    let ctrl = KeyModifiers::CONTROL;
    press(&mut ui, Char('p'));
    assert_eq!(ui.lane, PLAN);
    drive(&mut ui, Char('2'), KeyModifiers::NONE)?;
    assert_eq!(ui.desk.plan.as_ref().unwrap().summary().selected, 1);
    drive(&mut ui, Enter, KeyModifiers::NONE)?;
    let preview = screen(&ui, 142, 27);
    ensure!(
        preview.contains("跨日剪辑") && !preview.contains("本轮跳过"),
        "{preview}"
    );
    drive(&mut ui, Enter, ctrl)?;
    let when = slot(&ui, selected).context("应已安排跨日时段")?;
    assert!(slot(&ui, skipped).is_none());
    assert_eq!(
        (when.start.date_naive(), when.end.date_naive()),
        (day, next)
    );
    press(&mut ui, F(8));
    drive(&mut ui, Char('z'), ctrl)?;
    assert_eq!(ui.desk.pending_redo(), Some(false));
    assert!(screen(&ui, 142, 27).contains("撤回 1 项"));
    drive(&mut ui, Enter, ctrl)?;
    assert!(slot(&ui, selected).is_none() && slot(&ui, skipped).is_none());
    press(&mut ui, F(8));
    drive(&mut ui, Char('y'), ctrl)?;
    assert_eq!(ui.desk.pending_redo(), Some(true));
    let preview = screen(&ui, 142, 27);
    ensure!(
        preview.contains("重做 1 项") && !preview.contains("本轮跳过"),
        "{preview}"
    );
    drive(&mut ui, Enter, ctrl)?;
    assert_eq!(slot(&ui, selected), Some(when));
    assert!(slot(&ui, skipped).is_none());
    Ok(())
}

#[test]
fn scope_query_matches_authorized_names_and_exact_pasted_pairs() {
    let mut ui = board();
    let member = Id::new_v4();
    let run = attempt(&mut ui, RunStatus::PendingReview, Performer::Member(member));
    let id = ui.desk.view.rows[0].item.id;
    press(&mut ui, Char('T'));
    let query = |ui: &mut Ui, text: String| {
        press(ui, Char('/'));
        ui.handle(Event::Key(KeyEvent::new(Char('u'), KeyModifiers::CONTROL)));
        ui.handle(Event::Paste(text));
        press(ui, Enter)
    };
    let Action::Send(Submission::Tasks(mut request)) = query(&mut ui, "林老师".into()) else {
        panic!()
    };
    assert!(matches!(request.op, Operation::Members));
    request.reply = Some(Reply::Members([(member, "林老师".into())].into()));
    receive(&mut ui, Some(*request));
    assert_eq!(ui.focus(), Some(id));
    press(&mut ui, Enter);
    assert!(screen(&ui, 115, 23).contains("林老师"));
    assert_eq!(press(&mut ui, Char('K')), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("复制"));
    press(&mut ui, Esc);
    query(&mut ui, format!("工作 {id}\r\n执行 {run}"));
    assert_eq!(ui.focus(), Some(id));
    query(&mut ui, format!("工作 {id}执行 {id}"));
    assert!(ui.items.is_empty());
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    assert!(ui.tasks.scope.label(&ui.desk, member).is_none());
}

#[test]
fn foreground_receipt_requires_fresh_manual_text_to_share() {
    let mut ui = board();
    let run = attempt(
        &mut ui,
        RunStatus::PendingReview,
        Performer::Agent("本机演练".into()),
    );
    let attempt = &mut Arc::make_mut(&mut ui.desk.view).rows[0].item.execution.runs[0];
    attempt.agent_delivery = Some(mcbtodo_client::AgentDelivery::ReceiptOnly);
    attempt.result = "仅登记收件".into();
    press(&mut ui, Char('T'));
    press(&mut ui, Char('R'));
    assert!(screen(&ui, 119, 26).contains("共享已核对的 Agent 成果"));
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("核对后的成果"));
    ui.handle(Event::Paste("公开摘要".into()));
    press(&mut ui, Tab);
    assert!(ui.error.as_ref().unwrap().contains("清空输入"));
    press(&mut ui, Enter);
    assert_eq!(press(&mut ui, Char('y')), Action::Draw);
    let text = screen(&ui, 119, 26);
    assert!(
        text.contains("公开摘要") && text.contains("私密对话"),
        "{text}"
    );
    let Action::Send(Submission::Tasks(request)) = press(&mut ui, Char('y')) else {
        panic!("{:?}", ui.error);
    };
    assert!(
        matches!(request.op, Operation::Update(RunUpdate::Deliver{run: id, result, ..}) if id == run && result == "公开摘要")
    );
}
