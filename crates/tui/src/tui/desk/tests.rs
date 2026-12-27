use super::*;
use chrono_tz::Asia::Shanghai;
use crossterm::event::KeyCode::*;
use mcbtodo_client::desk::Message;
use mcbtodo_domain::{
    WorkItemStatus,
    planning::{DayPlan, PlanRow},
    workspace::{
        Cursor, WorkItem,
        service::{Row, View},
    },
};
use ratatui::{Terminal, backend::TestBackend};

pub(super) fn board() -> Ui {
    let root = Id::new_v4();
    let date = "2026-12-19".parse().unwrap();
    let rows = ["整理资料", "提交报告"].map(|title| Row {
        item: WorkItem {
            extra_blocks: vec![],
            execution: Default::default(),
            id: Id::new_v4(),
            home: root,
            rev: 1,
            title: title.into(),
            status: WorkItemStatus::Todo,
            inbox: false,
            due: None,
            block: None,
        },
        requires: vec![],
        dependents: vec![],
        blocked_by: vec![],
        outside_blockers: None,
        ready: true,
        today: false,
        overdue: false,
        yesterday: false,
        unscheduled: true,
    });
    let changes = rows
        .iter()
        .enumerate()
        .map(|(n, r)| PlanRow {
            id: r.item.id,
            title: r.item.title.clone(),
            selected: n == 0,
            edit: Edit::Due {
                target: r.item.id.to_string(),
                revision: None,
                date: Some(date),
            },
            before: "未设置".into(),
            after: date.to_string(),
        })
        .collect();
    let mut desk = Desk::from_view(
        Default::default(),
        Default::default(),
        Shanghai,
        None,
        View {
            cursor: Cursor {
                root,
                epoch: Id::new_v4(),
                seq: 3,
                digest: String::new(),
            },
            timezone: Shanghai.to_string(),
            date,
            rows: rows.into(),
        },
    );
    let plan = DayPlan {
        basis: None,
        id: Id::new_v4(),
        source: "agent".into(),
        proof: "first".into(),
        status: PlanStatus::Draft,
        rows: changes,
        issues: vec![],
        conflicts: vec![],
    };
    desk.plans.push(plan.summary());
    desk.plan = Some(plan);
    desk.messages.push(Message {
        model: None,
        plan: None,
        actor: None,
        tools: vec![],
        user: false,
        text: "检查计划".into(),
    });
    let mut ui = Ui::new(desk);
    ui.mouse = Default::default();
    ui
}

pub(super) fn key(ui: &mut Ui, code: KeyCode) -> Action {
    ui.handle(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

pub(super) fn screen(ui: &Ui, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    let buf = term
        .draw(|frame| render::draw(frame, ui, Theme::for_session(TuiTheme::Default, true)))
        .unwrap()
        .buffer;
    let mut out = String::new();
    for y in 0..h {
        let mut x = 0;
        while x < w {
            let s = buf[(x, y)].symbol();
            out.push_str(s);
            x += ratatui::text::Span::raw(s).width().max(1) as u16;
        }
        out.push('\n');
    }
    out
}

#[test]
fn board_edits_only_submit_the_selected_field_and_do_not_invoke_chat() {
    let mut ui = board();
    key(&mut ui, Char('a'));
    ui.handle(Event::Paste("/done".into()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Add("/done".into()))
    );
    key(&mut ui, Esc);
    key(&mut ui, Char('e'));
    assert!(ui.composer.as_ref().unwrap().replace);
    key(&mut ui, End);
    ui.handle(Event::Paste("初稿".into()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Rename("整理资料初稿".into()))
    );
    key(&mut ui, Esc);
    key(&mut ui, Char('d'));
    key(&mut ui, Char('-'));
    assert_eq!(key(&mut ui, Enter), Action::control(DeskAction::Due(None)));
    key(&mut ui, Esc);
    let mut x = KeyEvent::new(Char('x'), KeyModifiers::CONTROL);
    assert_eq!(ui.handle(Event::Key(x)), Action::Draw);
    x.kind = KeyEventKind::Repeat;
    x.modifiers = KeyModifiers::NONE;
    assert_eq!(ui.handle(Event::Key(x)), Action::Draw);
    assert_eq!(key(&mut ui, Char('x')), Action::control(DeskAction::Done));
    assert_eq!(key(&mut ui, Char('u')), Action::Draw);
    assert_eq!(
        key(&mut ui, PageUp),
        Action::control(DeskAction::Day(Some("2026-12-18".parse().unwrap())))
    );
    assert_eq!(
        key(&mut ui, PageDown),
        Action::control(DeskAction::Day(Some("2026-12-20".parse().unwrap())))
    );
    assert_eq!(key(&mut ui, Char('g')), Action::Draw);
    assert_eq!(
        key(&mut ui, Char('g')),
        Action::control(DeskAction::Day(None))
    );
}

#[test]
fn moving_prefills_only_times_that_round_trip_on_the_visible_day() {
    let mut ui = board();
    let row = &mut std::sync::Arc::make_mut(&mut ui.desk.view).rows[0];
    row.item.block = Some(mcbtodo_domain::workspace::TimeBlock {
        start: "2026-12-19T01:00:00Z".parse().unwrap(),
        end: "2026-12-19T02:00:00Z".parse().unwrap(),
    });
    row.unscheduled = false;
    ui.groups = ui.desk.group_indices();
    key(&mut ui, Char('3'));
    assert!(screen(&ui, 86, 18).contains("09:00–10:00"));
    key(&mut ui, Char('m'));
    assert_eq!(ui.composer.as_ref().unwrap().text, "09:00 10:00");
    ui.handle(Event::Paste("11:00 12:00".into()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Schedule {
            start: "11:00".into(),
            end: "12:00".into()
        })
    );
    key(&mut ui, Esc);
    std::sync::Arc::make_mut(&mut ui.desk.view).rows[0]
        .item
        .block
        .as_mut()
        .unwrap()
        .end = "2026-12-19T02:00:01Z".parse().unwrap();
    key(&mut ui, Char('m'));
    assert!(ui.composer.as_ref().unwrap().text.is_empty());
    assert_eq!(key(&mut ui, Enter), Action::Draw);
}

#[test]
fn compact_workbench_shows_carryover_and_rejects_a_day_change_during_scheduling() {
    let mut ui = board();
    let row = &mut std::sync::Arc::make_mut(&mut ui.desk.view).rows[0];
    row.item.block = Some(mcbtodo_domain::workspace::TimeBlock {
        start: "2026-12-18T01:00:00Z".parse().unwrap(),
        end: "2026-12-18T02:00:00Z".parse().unwrap(),
    });
    row.yesterday = true;
    row.unscheduled = false;
    let narrow = screen(&ui, 38, 12);
    assert!(
        narrow.contains("昨日未完") && narrow.contains("12-18 09:00–10:00"),
        "{narrow}"
    );
    key(&mut ui, F(4));
    assert!(screen(&ui, 36, 13).contains("n 取消安排"));
    key(&mut ui, Esc);
    assert_eq!(
        key(&mut ui, Char('n')),
        Action::control(DeskAction::Unschedule)
    );
    key(&mut ui, Char('m'));
    assert!(ui.composer.as_ref().unwrap().text.is_empty());
    ui.handle(Event::Paste("10:00".into()));
    key(&mut ui, Tab);
    ui.handle(Event::Paste("11:00".into()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Schedule {
            start: "10:00".into(),
            end: "11:00".into()
        })
    );
    let mut desk = ui.desk.clone();
    std::sync::Arc::make_mut(&mut desk.view).date = "2026-12-20".parse().unwrap();
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk,
        reply: None,
        error: None,
    });
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(screen(&ui, 40, 10).contains("日期已变化"));
}

#[test]
fn offline_board_preserves_unsubmitted_input_and_never_replays_it() {
    let mut ui = board();
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk: ui.desk.clone(),
        reply: None,
        error: Some(anyhow::anyhow!("断开")),
    });
    assert_eq!(key(&mut ui, Char('x')), Action::Draw);
    key(&mut ui, Char('a'));
    ui.handle(Event::Paste("周报".into()));
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(screen(&ui, 40, 10).contains("F5 重连"));
    assert_eq!(key(&mut ui, F(5)), Action::Send(Submission::Reconnect));
    ui.receive(Update {
        feedback: None,
        version: 2,
        desk: ui.desk.clone(),
        reply: Some(Submission::Reconnect),
        error: None,
    });
    assert!(screen(&ui, 34, 9).contains("周报"));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Add("周报".into()))
    );
}

#[test]
fn refresh_keeps_work_identity_and_does_not_send_a_stale_edit() {
    let mut ui = board();
    key(&mut ui, Down);
    let target = ui.focus().unwrap();
    key(&mut ui, Char('e'));
    ui.handle(Event::Paste("整理报告".into()));
    let mut desk = ui.desk.clone();
    let view = std::sync::Arc::make_mut(&mut desk.view);
    view.rows.reverse();
    view.date = view.date.succ_opt().unwrap();
    view.rows[0].unscheduled = false;
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk,
        reply: None,
        error: None,
    });
    assert_eq!(ui.focus(), Some(target));
    assert_eq!(ui.lane, 1);
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(screen(&ui, 96, 26).contains("请核对目标"));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Rename("整理报告".into()))
    );
}

#[test]
fn sharing_shows_what_leaves_the_desk_and_refuses_a_retargeted_prompt() {
    let mut ui = board();
    key(&mut ui, Char('c'));
    ui.handle(Event::Paste("/ask --focus 安排明天的工作".into()));
    let visible = screen(&ui, 90, 24);
    assert!(visible.contains("分享所选工作和日期") && visible.contains("整理资料"));
    let mut desk = ui.desk.clone();
    let view = std::sync::Arc::make_mut(&mut desk.view);
    view.cursor.seq += 1;
    view.rows[0].item.title = "已改为其他内容".into();
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk,
        reply: None,
        error: None,
    });
    for _ in 0..2 {
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(screen(&ui, 90, 24).contains("清空后重新输入"));
    }
}

#[test]
fn external_changes_never_retarget_a_work_or_plan_edit() {
    let mut ui = board();
    key(&mut ui, Char('t'));
    ui.handle(Event::Paste("10:00 11:00".into()));
    assert!(screen(&ui, 88, 22).contains("安排时间 · 2026-12-19 · 整理资料"));
    let mut desk = ui.desk.clone();
    let view = std::sync::Arc::make_mut(&mut desk.view);
    view.cursor.seq += 1;
    view.rows.remove(0);
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk,
        reply: None,
        error: None,
    });
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(screen(&ui, 88, 22).contains("重新选择"));

    key(&mut ui, Esc);
    key(&mut ui, Char('p'));
    key(&mut ui, Char('e'));
    ui.handle(Event::Paste("2026-12-23".into()));
    let mut desk = ui.desk.clone();
    desk.plan.as_mut().unwrap().proof = "next".into();
    ui.receive(Update {
        feedback: None,
        version: 2,
        desk,
        reply: None,
        error: None,
    });
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(screen(&ui, 88, 22).contains("/set 1 2026-12-23"));
}

#[test]
fn draft_form_treats_slash_titles_as_data_and_keeps_the_schedule_day() {
    let mut ui = board();
    key(&mut ui, Char('p'));
    let item = ui.desk.view.rows[0].item.id.to_string();
    ui.desk.plan.as_mut().unwrap().rows[0].edit = Edit::Rename {
        target: item.clone(),
        revision: None,
        title: "旧标题".into(),
    };
    key(&mut ui, Char('e'));
    ui.handle(Event::Paste("/confirm".into()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Set {
            row: 0,
            value: "/confirm".into()
        })
    );
    key(&mut ui, Esc);
    ui.desk.plan.as_mut().unwrap().rows[0].edit = Edit::Schedule {
        target: item,
        revision: None,
        start: "2026-12-21T09:00".into(),
        end: "10:00".into(),
        replace: None,
        preview: false,
    };
    key(&mut ui, Char('e'));
    ui.handle(Event::Paste("14:00 15:00".into()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::SetSchedule {
            row: 0,
            start: "2026-12-21T14:00".into(),
            end: "15:00".into(),
        })
    );
}

#[test]
fn old_ui_generation_cannot_confirm_an_intervening_preview() {
    let desk = board().desk;
    let (send, input) = mpsc::channel();
    let (output, receive) = mpsc::channel();
    let worker = std::thread::spawn(move || serve(desk, input, output));
    for body in [DeskAction::Review, DeskAction::Confirm] {
        send.send(Request {
            version: 0,
            transcript: true,
            focus: None,
            body: Submission::Control(body),
        })
        .unwrap();
    }
    drop(send);
    worker.join().unwrap();
    let preview = receive.recv().unwrap();
    let stale = receive.recv().unwrap();
    assert!(preview.error.is_none() && preview.desk.confirm);
    assert!(stale.error.unwrap().to_string().contains("工作区已更新"));
    assert_eq!(stale.desk.plan, preview.desk.plan);
}

#[test]
fn review_shows_selected_local_dependency_fork_and_join() {
    let mut ui = board();
    let plan = ui.desk.plan.as_mut().unwrap();
    let template = plan.rows[0].clone();
    plan.rows = [
        ("test", vec!["@map", "@translate"]),
        ("map", vec!["@read"]),
        ("translate", vec!["@read"]),
        ("read", vec![]),
    ]
    .into_iter()
    .map(|(key, requires)| PlanRow {
        id: Id::new_v4(),
        title: key.into(),
        selected: true,
        edit: Edit::Create {
            key: key.into(),
            title: key.into(),
            requires: requires.into_iter().map(str::to_owned).collect(),
        },
        ..template.clone()
    })
    .collect();
    ui.detail = true;
    let preview = screen(&ui, 100, 32);
    for edge in [
        "@read → @map、@translate",
        "@map → @test",
        "@translate → @test",
    ] {
        assert!(preview.contains(edge), "{edge} missing from {preview}");
    }
    ui.desk
        .plan
        .as_mut()
        .unwrap()
        .issues
        .push(mcbtodo_domain::planning::PlanIssueReason::Cycle.into());
    assert!(!screen(&ui, 100, 32).contains("@map → @test"));
}

#[test]
fn keyboard_review_only_confirms_after_preparing_the_selected_rows() {
    let mut ui = board();
    for text in [
        "待处理",
        "可执行",
        "时间轴",
        "草稿",
        "c 会话",
        "整理资料",
        "提交报告",
    ] {
        assert!(screen(&ui, 110, 30).contains(text), "{text}");
    }
    key(&mut ui, Char('p'));
    key(&mut ui, Down);
    assert_eq!(
        key(&mut ui, Char(' ')),
        Action::control(DeskAction::Toggle(1))
    );
    key(&mut ui, Char('e'));
    ui.handle(Event::Paste("2026-12-21".into()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::SetDue {
            row: 1,
            date: Some("2026-12-21".parse().unwrap())
        })
    );
    key(&mut ui, Esc);
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    assert_eq!(key(&mut ui, Enter), Action::control(DeskAction::Review));
    let mut desk = ui.desk.clone();
    desk.execute(DeskAction::Review).unwrap();
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk,
        reply: Some(Submission::Control(DeskAction::Review)),
        error: None,
    });
    let preview = screen(&ui, 90, 19);
    assert!(preview.contains("提交 1 项") && preview.contains("整理资料"));
    assert!(!preview.contains("提交报告"));
    assert_eq!(key(&mut ui, Esc), Action::control(DeskAction::Cancel));
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(
        key(&mut ui, Char('y')),
        Action::control(DeskAction::Confirm)
    );
    ui.desk.plan.as_mut().unwrap().status = PlanStatus::Applied;
    let undo = screen(&ui, 90, 19);
    assert!(
        undo.contains("撤回 1 项") && undo.contains("− 2026-12-19") && undo.contains("+ 未设置")
    );
    assert!(screen(&ui, 28, 6).contains("撤回"));
    key(&mut ui, End);
    assert!(screen(&ui, 28, 6).contains("未设置"));
}

#[test]
fn resize_keeps_a_unicode_composer_and_paste_cannot_trigger_commands() {
    let mut ui = board();
    assert!(screen(&ui, 24, 5).contains("整理资料"));
    key(&mut ui, Char('i'));
    ui.handle(Event::Paste("晚些提交".into()));
    key(&mut ui, Left);
    key(&mut ui, Backspace);
    key(&mut ui, Char('递'));
    ui.handle(Event::Paste("\n/confirm\u{1b}".into()));
    assert!(screen(&ui, 28, 6).contains("晚些递交"));
    key(&mut ui, End);
    ui.handle(Event::Paste("，还要处理几份文件。下一步".into()));
    assert!(screen(&ui, 24, 5).contains("下一步"));
    key(&mut ui, Home);
    assert!(screen(&ui, 24, 5).contains("晚些递交"));
    assert_eq!(
        key(&mut ui, Enter),
        Action::text("晚些递交，还要处理几份文件。下一步")
    );
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk: ui.desk.clone(),
        reply: Some(Submission::Text("输入".into())),
        error: Some(anyhow::anyhow!("断开")),
    });
    let display = screen(&ui, 112, 30);
    assert!(display.contains("断开") && display.contains("晚些递交"));
}

#[test]
fn conversation_is_a_separate_page_with_a_retained_draft_and_plan_navigation() {
    let mut ui = board();
    let control =
        |ui: &mut Ui, c| ui.handle(Event::Key(KeyEvent::new(Char(c), KeyModifiers::CONTROL)));
    key(&mut ui, Down);
    let target = ui.focus();
    let before = screen(&ui, 90, 24);
    assert!(!before.contains("检查计划") && !before.contains("输入消息"));
    key(&mut ui, Char('c'));
    let chat = screen(&ui, 90, 24);
    assert!(chat.contains("未连接模型") && chat.contains("检查计划") && chat.contains("提交报告"));
    assert!(!chat.contains(&target.unwrap().to_string()));
    assert!(chat.contains("草稿 · 已选 1/2"));
    assert!(!chat.contains("时间轴") && !chat.contains("待处理"));
    ui.handle(Event::Paste("尚未发送".into()));
    control(&mut ui, 'b');
    assert_eq!(ui.focus(), target);
    assert!(!screen(&ui, 90, 24).contains("尚未发送"));
    control(&mut ui, 'l');
    assert!(screen(&ui, 90, 24).contains("尚未发送"));
    assert_eq!(key(&mut ui, Enter), Action::text("尚未发送"));
    let mut desk = ui.desk.clone();
    desk.send("尚未发送").unwrap();
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk,
        reply: Some(Submission::Text("尚未发送".into())),
        error: None,
    });
    assert!(ui.chat && ui.composer.as_ref().unwrap().text.is_empty());
    let tail = screen(&ui, 60, 11);
    key(&mut ui, PageUp);
    assert_ne!(screen(&ui, 60, 11), tail);
    key(&mut ui, PageDown);
    assert_eq!(screen(&ui, 60, 11), tail);
    control(&mut ui, 'p');
    assert!(!ui.chat && ui.lane == PLAN);
    assert_eq!(key(&mut ui, Enter), Action::control(DeskAction::Review));
    key(&mut ui, Char('c'));
    ui.handle(Event::Paste("/review".into()));
    assert_eq!(key(&mut ui, Enter), Action::text("/review"));
    let mut desk = ui.desk.clone();
    desk.send("/review").unwrap();
    ui.receive(Update {
        feedback: None,
        version: 2,
        desk,
        reply: Some(Submission::Text("/review".into())),
        error: None,
    });
    assert!(!ui.chat && ui.desk.confirm);
    assert!(screen(&ui, 90, 24).contains("y 确认提交"));
}

#[test]
fn switching_scope_in_the_picker_preserves_separate_unsent_drafts() {
    use mcbtodo_domain::workspace::Scope;
    let mut ui = board();
    let root = ui.desk.scope;
    let child = Id::new_v4();
    ui.desk.scopes = vec![
        Scope {
            id: root,
            home: None,
            name: "日常".into(),
            rev: 1,
            project: None,
        },
        Scope {
            id: child,
            home: Some(root),
            name: "会议".into(),
            rev: 1,
            project: None,
        },
    ];
    key(&mut ui, Char('c'));
    ui.handle(Event::Paste("根范围保留的输入".into()));
    ui.handle(Event::Key(KeyEvent::new(Char('s'), KeyModifiers::CONTROL)));
    key(&mut ui, Down);
    let picker = screen(&ui, 93, 16);
    assert!(picker.contains("选择范围") && picker.contains("会议") && picker.contains("未发送"));
    assert!(!picker.contains(&child.to_string()));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Scope(child))
    );
    let mut child_view = ui.desk.clone();
    child_view.scope = child;
    child_view.messages.clear();
    child_view.plan = None;
    let mut root_view = ui.desk.clone();
    std::sync::Arc::make_mut(&mut child_view.view).rows.clear();
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk: child_view,
        reply: Some(Submission::Control(DeskAction::Scope(child))),
        error: None,
    });
    let separate = screen(&ui, 93, 16);
    assert!(
        ui.chat
            && ui.focus().is_none()
            && separate.contains("会议")
            && !separate.contains("根范围保留")
            && !separate.contains("检查计划")
    );
    ui.handle(Event::Paste("会议的草稿".into()));
    key(&mut ui, Esc);
    key(&mut ui, Char('s'));
    key(&mut ui, Home);
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Scope(root))
    );
    root_view.scope = root;
    ui.receive(Update {
        feedback: None,
        version: 2,
        desk: root_view,
        reply: Some(Submission::Control(DeskAction::Scope(root))),
        error: None,
    });
    let restored = screen(&ui, 93, 16);
    assert!(
        restored.contains("根范围保留的输入")
            && restored.contains("检查计划")
            && !restored.contains("会议的草稿")
    );
}

#[test]
fn selecting_an_input_never_sends_the_question_or_hides_a_changed_target() {
    let mut ui = board();
    ui.open_chat();
    let question = "/ask --focus 何时安排？";
    ui.compose(question);
    key(&mut ui, F(2));
    assert!(screen(&ui, 28, 6).contains("仅本地输入"));
    ui.handle(Event::Paste("误粘贴".into()));
    key(&mut ui, Esc);
    assert_eq!(ui.composer.as_ref().unwrap().text, question);
    key(&mut ui, F(2));
    assert_eq!(
        key(&mut ui, Enter),
        Action::control(DeskAction::Agent(AgentSelection::Select("local".into())))
    );
    let mut desk = ui.desk.clone();
    ui.receive(Update {
        feedback: None,
        version: 1,
        desk: desk.clone(),
        reply: Some(Submission::Control(DeskAction::Agent(
            AgentSelection::Select("local".into()),
        ))),
        error: None,
    });
    assert_eq!(key(&mut ui, Enter), Action::text(question));
    key(&mut ui, F(2));
    let view = std::sync::Arc::make_mut(&mut desk.view);
    view.cursor.seq += 1;
    view.rows[0].item.title = "变更过".into();
    ui.receive(Update {
        feedback: None,
        version: 2,
        desk,
        reply: Some(Submission::Control(DeskAction::Agent(
            AgentSelection::Select("local".into()),
        ))),
        error: None,
    });
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(screen(&ui, 90, 24).contains("清空后重新输入"));
}

#[test]
fn tool_approval_requires_a_fully_displayed_current_request_and_a_fresh_key() {
    let mut ui = board();
    ui.open_chat();
    ui.compose("/ask --focus 计算结果");
    ui.busy = true;
    assert!(screen(&ui, 90, 20).contains("Esc 停止"));
    let mut request = AgentApproval {
        id: 41,
        name: "shell".into(),
        detail: format!("命令  printf {} END\n工作目录  /work", "会话".repeat(23)),
    };
    ui.show_approval(Some(request.clone()));
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    let full = screen(&ui, 60, 18);
    assert!(full.contains("shell") && full.contains("END") && full.contains("/work"));
    assert!(full.contains("y 允许一次") && full.contains("n 拒绝"));
    for (w, h) in [(28, 6), (24, 5), (75, 7)] {
        let small = screen(&ui, w, h);
        assert!(small.contains("请放大终端") && !small.contains("允许一次"));
        assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    }
    assert_eq!(
        key(&mut ui, Char('n')),
        Action::Answer {
            id: 41,
            allow: false
        }
    );
    request.id = 42;
    ui.show_approval(Some(request.clone()));
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    screen(&ui, 90, 20);
    for kind in [KeyEventKind::Release, KeyEventKind::Repeat] {
        let mut event = KeyEvent::new(Char('y'), KeyModifiers::NONE);
        event.kind = kind;
        assert_eq!(ui.handle(Event::Key(event)), Action::Draw);
    }
    assert_eq!(ui.handle(Event::Paste("y".into())), Action::Draw);
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(
        key(&mut ui, Char('y')),
        Action::Answer {
            id: 42,
            allow: true
        }
    );
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    request.id = 43;
    ui.show_approval(Some(request));
    screen(&ui, 90, 20);
    assert_eq!(key(&mut ui, Esc), Action::Stop);
    assert!(ui.chat && ui.busy);
    assert_eq!(ui.composer.unwrap().text, "/ask --focus 计算结果");
}

#[test]
fn recovering_an_interrupted_prompt_requires_explicit_send_and_preserves_new_input() {
    let mut ui = board();
    ui.open_chat();
    ui.desk.messages.extend([
        Message {
            plan: None,
            model: None,
            user: true,
            actor: None,
            tools: vec![],
            text: "/ask 核对计划".into(),
        },
        Message {
            plan: None,
            model: None,
            user: false,
            actor: Some("opencode".into()),
            tools: vec![],
            text: "本轮未完成 · 已停止".into(),
        },
    ]);
    let recall = Event::Key(KeyEvent::new(Char('r'), KeyModifiers::CONTROL));
    // A translated marker in a transcript is not evidence of an interrupted turn.
    assert_eq!(ui.handle(recall.clone()), Action::Draw);
    assert!(ui.composer.as_ref().unwrap().text.is_empty());
    ui.recovery = attachments::Recovery::from_input(&ui.desk, "/ask --focus 核对计划");
    ui.error = None;
    assert!(screen(&ui, 60, 15).contains("Ctrl+R 核对提问"));
    assert_eq!(ui.handle(recall.clone()), Action::Draw);
    assert_eq!(key(&mut ui, Enter), Action::text("/ask 核对计划"));
    ui.compose("另一个问题");
    assert_eq!(ui.handle(recall), Action::Draw);
    assert_eq!(key(&mut ui, Enter), Action::text("另一个问题"));
}

#[test]
fn streamed_tools_repaint_before_a_durable_reply() {
    let mut ui = board();
    ui.open_chat();
    let mut progress = Message {
        model: None,
        plan: None,
        user: false,
        actor: Some("reader".into()),
        text: "reader · 正在核对".into(),
        tools: vec![mcbtodo_client::desk::Tool {
            id: "item".into(),
            name: "compare_due".into(),
            status: "running".into(),
            detail: "工作台日期".into(),
        }],
    };
    assert!(ui.show_progress(Some(progress.clone())));
    let pending = screen(&ui, 90, 24);
    assert!(
        pending.contains("运行中")
            && pending.contains("compare_due")
            && pending.contains("正在核对")
    );
    assert!(!ui.show_progress(Some(progress.clone())));
    for (state, label) in [
        ("pending", "待批准"),
        ("denied", "已拒绝"),
        ("cancelled", "已取消"),
    ] {
        progress.tools[0].status = state.into();
        assert!(ui.show_progress(Some(progress.clone())));
        assert!(screen(&ui, 90, 24).contains(label));
    }
    progress.tools[0].status = "completed".into();
    progress.tools[0].detail = "今天截止".into();
    assert!(ui.show_progress(Some(progress)));
    let done = screen(&ui, 90, 24);
    assert!(done.contains("已完成") && done.contains("今天截止") && !done.contains("运行中"));
    assert!(ui.show_progress(None));
    assert!(!screen(&ui, 90, 24).contains("compare_due"));
}

#[test]
fn new_conversation_does_not_move_an_unsent_draft() {
    let mut ui = board();
    ui.open_chat();
    ui.handle(Event::Paste("第一条输入".into()));
    let first = ui.desk.conversation_id();
    assert_eq!(
        ui.handle(Event::Key(KeyEvent::new(Char('n'), KeyModifiers::CONTROL))),
        Action::control(DeskAction::NewChat(String::new()))
    );
    let mut desk = ui.desk.clone();
    for (i, body) in ["/chat-new".to_owned(), format!("/switch {first}")]
        .into_iter()
        .enumerate()
    {
        desk.send(&body).unwrap();
        ui.receive(Update {
            feedback: None,
            version: i as u64 + 1,
            desk: desk.clone(),
            reply: Some(Submission::Text(body)),
            error: None,
        });
        assert!(ui.chat);
        assert_eq!(screen(&ui, 90, 24).contains("第一条输入"), i == 1);
    }
}

#[test]
fn desktop_pages_and_search_follow_the_selected_work_across_refresh() {
    let mut ui = board();
    key(&mut ui, F(8));
    assert!(screen(&ui, 128, 32).contains("工作项"));
    key(&mut ui, Char('/'));
    ui.handle(Event::Paste("提交报".into()));
    key(&mut ui, Enter);
    let id = ui.desk.view.rows[1].item.id;
    assert_eq!(ui.focus(), Some(id));
    let mut desk = ui.desk.clone();
    let view = std::sync::Arc::make_mut(&mut desk.view);
    view.cursor.seq += 1;
    view.rows.reverse();
    ui.receive(Update {
        version: 1,
        desk,
        feedback: None,
        error: None,
        reply: None,
    });
    assert_eq!(ui.focus(), Some(id));
    key(&mut ui, F(9));
    assert!(screen(&ui, 110, 24).contains("关系图"));
    assert_eq!(ui.focus(), Some(id));
    key(&mut ui, F(6));
    assert!(screen(&ui, 140, 36).contains("周"));
    key(&mut ui, F(7));
    assert!(screen(&ui, 140, 36).contains("月"));
    assert_eq!(ui.focus(), Some(id));
}
