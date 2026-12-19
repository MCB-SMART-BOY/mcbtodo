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

fn board() -> Ui {
    let root = Id::new_v4();
    let date = "2026-12-19".parse().unwrap();
    let rows = ["整理资料", "提交报告"].map(|title| Row {
        item: WorkItem {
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
        user: false,
        text: "检查计划".into(),
    });
    Ui::new(desk)
}

fn key(ui: &mut Ui, code: KeyCode) -> Action {
    ui.handle(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)))
}

fn screen(ui: &Ui, w: u16, h: u16) -> String {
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
        version: 1,
        desk,
        reply: None,
        error: None,
    });
    assert_eq!(ui.focus(), Some(target));
    assert_eq!(ui.lane, 1);
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(screen(&ui, 96, 26).contains("请核对目标"));
    assert_eq!(key(&mut ui, Enter), Action::send("/edit 整理报告"));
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
    key(&mut ui, Char('x'));
    assert!(screen(&ui, 88, 22).contains(&ui.focus().unwrap().to_string()));
    let mut desk = ui.desk.clone();
    let view = std::sync::Arc::make_mut(&mut desk.view);
    view.cursor.seq += 1;
    view.rows.remove(0);
    ui.receive(Update {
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
fn old_ui_generation_cannot_confirm_an_intervening_preview() {
    let desk = board().desk;
    let (send, input) = mpsc::channel();
    let (output, receive) = mpsc::channel();
    let worker = std::thread::spawn(move || serve(desk, input, output));
    for body in ["/review", "/confirm"] {
        send.send(Request {
            version: 0,
            focus: None,
            body: body.into(),
        })
        .unwrap();
    }
    drop(send);
    worker.join().unwrap();
    let preview = receive.recv().unwrap();
    let stale = receive.recv().unwrap();
    assert!(preview.error.is_none() && preview.desk.confirm);
    assert!(stale.error.unwrap().contains("工作区已更新"));
    assert_eq!(stale.desk.plan, preview.desk.plan);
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
    assert_eq!(key(&mut ui, Char(' ')), Action::send("/toggle 2"));
    key(&mut ui, Char('e'));
    ui.handle(Event::Paste("2026-12-21".into()));
    assert_eq!(key(&mut ui, Enter), Action::send("/set 2 2026-12-21"));
    key(&mut ui, Esc);
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    assert_eq!(key(&mut ui, Enter), Action::send("/review"));
    let mut desk = ui.desk.clone();
    desk.confirm = true;
    ui.receive(Update {
        version: 1,
        desk,
        reply: Some("/review".into()),
        error: None,
    });
    let preview = screen(&ui, 90, 19);
    assert!(preview.contains("提交 1 项") && preview.contains("整理资料"));
    assert!(!preview.contains("提交报告"));
    assert_eq!(key(&mut ui, Esc), Action::send("/cancel"));
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(key(&mut ui, Char('y')), Action::send("/confirm"));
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
        Action::send("晚些递交，还要处理几份文件。下一步")
    );
    ui.receive(Update {
        version: 1,
        desk: ui.desk.clone(),
        reply: Some("输入".into()),
        error: Some("断开".into()),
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
    assert_eq!(key(&mut ui, Enter), Action::send("尚未发送"));
    let mut desk = ui.desk.clone();
    desk.send("尚未发送").unwrap();
    ui.receive(Update {
        version: 1,
        desk,
        reply: Some("尚未发送".into()),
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
    assert_eq!(key(&mut ui, Enter), Action::send("/review"));
    key(&mut ui, Char('c'));
    ui.handle(Event::Paste("/review".into()));
    assert_eq!(key(&mut ui, Enter), Action::send("/review"));
    let mut desk = ui.desk.clone();
    desk.send("/review").unwrap();
    ui.receive(Update {
        version: 2,
        desk,
        reply: Some("/review".into()),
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
            project: false,
        },
        Scope {
            id: child,
            home: Some(root),
            name: "会议".into(),
            rev: 1,
            project: false,
        },
    ];
    key(&mut ui, Char('c'));
    ui.handle(Event::Paste("根范围保留的输入".into()));
    ui.handle(Event::Key(KeyEvent::new(Char('s'), KeyModifiers::CONTROL)));
    key(&mut ui, Down);
    let picker = screen(&ui, 93, 16);
    assert!(picker.contains("选择范围") && picker.contains("会议") && picker.contains("未发送"));
    assert!(!picker.contains(&child.to_string()));
    let cmd = format!("/scope {child}");
    assert_eq!(key(&mut ui, Enter), Action::send(&cmd));
    let mut child_view = ui.desk.clone();
    child_view.scope = child;
    child_view.messages.clear();
    child_view.plan = None;
    let mut root_view = ui.desk.clone();
    std::sync::Arc::make_mut(&mut child_view.view).rows.clear();
    ui.receive(Update {
        version: 1,
        desk: child_view,
        reply: Some(cmd),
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
    assert_eq!(key(&mut ui, Enter), Action::send(&format!("/scope {root}")));
    root_view.scope = root;
    ui.receive(Update {
        version: 2,
        desk: root_view,
        reply: Some(format!("/scope {root}")),
        error: None,
    });
    let restored = screen(&ui, 93, 16);
    assert!(
        restored.contains("根范围保留的输入")
            && restored.contains("检查计划")
            && !restored.contains("会议的草稿")
    );
}
