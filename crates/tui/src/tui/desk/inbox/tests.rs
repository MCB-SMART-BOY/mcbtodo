use super::*;
use crate::tui::desk::tests::{board, key, screen};
use crossterm::event::KeyCode::*;
use std::sync::Arc;

fn inbox_ui() -> Ui {
    let mut ui = board();
    ui.open(Page::Inbox);
    ui.inbox = Inbox {
        scope: Some(ui.desk.scope),
        cursor: Some(ui.desk.view.cursor.clone()),
        rows: vec![Entry {
            id: Id::new_v4(),
            home: ui.desk.scope,
            title: "找场地".into(),
        }],
        ..Default::default()
    };
    ui
}

fn request_id() -> RequestId {
    Id::new_v4().to_string().parse().unwrap()
}

fn submitted(ui: &mut Ui) -> Box<Request> {
    let Action::Send(Submission::Inbox(request)) = key(ui, Enter) else {
        panic!("inbox submission expected, got {:?}", ui.error)
    };
    request
}

fn reply(ui: &mut Ui, request: Box<Request>, error: Option<&str>) {
    ui.receive(Update {
        version: ui.version + 1,
        desk: ui.desk.clone(),
        feedback: None,
        reply: Some(Submission::Inbox(request)),
        error: error.map(|message| anyhow::anyhow!("{message}")),
    });
}

fn capture(ui: &mut Ui) -> Box<Request> {
    key(ui, Char('a'));
    ui.handle(Event::Paste("预订教室".into()));
    submitted(ui)
}

fn pending(ui: &mut Ui) -> RequestId {
    let id = request_id();
    let mut request = capture(ui);
    request.outcome = Some(Outcome::Pending(id));
    reply(ui, request, None);
    id
}

#[test]
fn uncertain_capture_survives_keys_paste_and_reconnect_until_its_own_receipt() {
    let mut ui = inbox_ui();
    let id = pending(&mut ui);
    assert!(ui.inbox_frozen());
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(key(&mut ui, Backspace), Action::Draw);
    ui.handle(Event::Paste("另一个想法".into()));
    assert_eq!(key(&mut ui, F(5)), Action::Send(Submission::Reconnect));
    ui.receive(Update {
        version: ui.version + 1,
        desk: ui.desk.clone(),
        feedback: None,
        reply: Some(Submission::Reconnect),
        error: None,
    });
    ui.accept_inbox_receipt(request_id());
    assert!(ui.inbox_frozen());
    assert_eq!(ui.composer.as_ref().unwrap().text, "预订教室");
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    ui.accept_inbox_receipt(id);
    assert!(!ui.inbox.frozen());
    assert!(ui.composer.is_none());
    assert!(ui.feedback.as_deref().unwrap().contains("已收进收件箱"));
    assert!(!ui.inbox.current(&ui.desk));
}

#[test]
fn closing_the_editor_keeps_the_pending_text_and_does_not_consume_a_chat_draft() {
    let mut ui = inbox_ui();
    let id = pending(&mut ui);
    key(&mut ui, Esc);
    assert!(ui.composer.is_none());
    assert!(ui.inbox.frozen());
    key(&mut ui, Char('a'));
    assert!(ui.composer.is_none());
    let rendered = screen(&ui, 80, 18);
    assert!(rendered.contains("预订教室"), "{rendered}");
    ui.open_chat();
    ui.handle(Event::Paste("明天有空吗".into()));
    ui.accept_inbox_receipt(id);
    assert_eq!(ui.composer.as_ref().unwrap().text, "明天有空吗");
    assert!(!ui.inbox.frozen());
}

#[test]
fn a_missing_receipt_does_not_mean_success_or_automatic_retry() {
    let mut ui = inbox_ui();
    pending(&mut ui);
    key(&mut ui, Esc);
    let Action::Send(Submission::Inbox(reload)) = key(&mut ui, Char('r')) else {
        panic!("expected an inventory read");
    };
    assert!(reload.edit.is_none());
    reply(&mut ui, reload, Some("无法读取收件箱"));
    assert!(ui.inbox.frozen());
    let Action::Send(Submission::Inbox(mut reload)) = key(&mut ui, Char('r')) else {
        panic!("expected an inventory read");
    };
    reload.loaded = Some(Inbox {
        scope: Some(ui.desk.scope),
        cursor: Some(ui.desk.view.cursor.clone()),
        ..Default::default()
    });
    reply(&mut ui, reload, None);
    assert!(!ui.inbox.frozen());
    assert!(ui.feedback.as_deref().unwrap().contains("结果未确认"));
    assert!(ui.composer.is_none());
}

#[test]
fn rejection_retains_text_but_acknowledged_write_with_failed_reread_closes_form() {
    let mut ui = inbox_ui();
    let request = capture(&mut ui);
    reply(&mut ui, request, Some("工作区已更新"));
    assert!(!ui.inbox.frozen());
    assert_eq!(ui.composer.as_ref().unwrap().text, "预订教室");
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    let mut request = submitted(&mut ui);
    request.outcome = Some(Outcome::Saved);
    ui.receive(Update {
        version: ui.version + 1,
        desk: ui.desk.clone(),
        feedback: None,
        reply: Some(Submission::Inbox(request)),
        error: Some(anyhow::Error::new(mcbtodo_client::ClientError::Timeout).context("PRIVATE")),
    });
    assert!(ui.composer.is_none());
    assert!(!ui.inbox.current(&ui.desk));
    assert_eq!(
        ui.error.as_deref(),
        Some("已保存，按 r 重读收件箱 · 等待响应超时")
    );
}

#[test]
fn file_and_schedule_bind_to_the_inbox_item_scope_cursor_and_day() {
    let mut ui = inbox_ui();
    let target = ui.inbox.selected().unwrap().id;
    key(&mut ui, Char('t'));
    ui.handle(Event::Paste("09:00 10:00".into()));
    let request = submitted(&mut ui);
    assert!(matches!(request.edit, Some(Edit::File(id, Some(_))) if id == target));
    let original = ui.desk.view.clone();
    Arc::make_mut(&mut ui.desk.view).date = original.date.succ_opt().unwrap();
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(ui.error.as_deref().unwrap().contains("日期已变化"));
    ui.desk.view = original;
    key(&mut ui, Esc);
    key(&mut ui, Char('f'));
    assert_eq!(submitted(&mut ui).edit, Some(Edit::File(target, None)));
    let scope = ui.desk.scope;
    ui.desk.scope = Id::new_v4();
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(!ui.inbox.current(&ui.desk));
    ui.desk.scope = scope;
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(ui.error.as_deref().unwrap().contains("收件已变化"));
}
