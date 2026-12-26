use super::*;
use crate::tui::desk::tests::{board, key, screen};
use crossterm::event::{KeyCode::*, KeyEvent};
use std::sync::Arc;

fn find(ui: &mut Ui, text: &str) {
    let Action::Send(Submission::Search(request)) =
        ui.handle(Event::Key(KeyEvent::new(Char('k'), KeyModifiers::CONTROL)))
    else {
        panic!("lookup expected")
    };
    receive(ui, Some(*request));
    assert_eq!(ui.handle(Event::Paste(text.into())), Action::Draw);
}

#[test]
fn document_cache_enforces_revision_budget_and_window_scope() {
    let mut ui = board();
    let (first, second, third, rev) = (Id::new_v4(), Id::new_v4(), Id::new_v4(), Id::new_v4());
    ui.documents.seen = Some(Snapshot::at(&ui.desk));
    ui.documents.cache(first, rev, "first");
    ui.documents.cache(second, rev, "second");
    assert_eq!(ui.documents.body(first, rev), Some("first"));
    assert_eq!(ui.documents.body(first, Id::new_v4()), None);
    ui.documents.cache(third, rev, &"x".repeat(BODY_LIMIT + 1));
    assert!(ui.documents.body(third, rev).is_none());
    ui.documents.cache(third, rev, &"x".repeat(BODY_LIMIT - 6));
    assert_eq!(ui.documents.body(first, rev), None);
    assert_eq!(ui.documents.body(second, rev), Some("second"));
    ui.desk.scope = Id::new_v4();
    remember(&mut ui);
    assert!(ui.documents.entries.is_empty());
}

#[test]
fn a_failed_scope_refresh_drops_the_prior_results() {
    let mut ui = board();
    let Action::Send(Submission::Search(request)) = open(&mut ui) else {
        panic!()
    };
    ui.handle(Event::Paste("提交报告".into()));
    assert!(!ui.search.as_ref().unwrap().hits.is_empty());
    ui.error = Some("读取失败".into());
    receive(&mut ui, Some(*request));
    assert!(ui.search.as_ref().unwrap().hits.is_empty());
    assert_eq!(key(&mut ui, Enter), Action::Draw);
}

#[test]
fn lookup_ignores_private_drafts_chat_and_executable_command_syntax() {
    let mut ui = board();
    let focus = ui.focus();
    ui.open_chat();
    ui.handle(Event::Paste("私人草稿".into()));
    key(&mut ui, Esc);
    for query in ["/ask --focus", "/done", "私人草稿", "检查计划"] {
        find(&mut ui, query);
        assert!(ui.search.as_ref().unwrap().hits.is_empty(), "{query}");
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        assert!(ui.search.is_some());
        for (w, h) in [(1, 1), (24, 5), (80, 20)] {
            screen(&ui, w, h);
        }
        key(&mut ui, Esc);
        assert_eq!(ui.focus(), focus);
    }
    ui.open_chat();
    assert_eq!(ui.composer.as_ref().unwrap().text, "私人草稿");
}

#[test]
fn same_names_and_same_short_numbers_remain_distinct_after_expansion() {
    let mut ui = board();
    ui.desk.plans.clear();
    let rows = &mut Arc::make_mut(&mut ui.desk.view).rows;
    let example = rows[0].clone();
    *rows = (0..11)
        .map(|n| {
            let mut row = example.clone();
            row.item.id = Id::from_u128((n << 96) | 0xcdef);
            row.item.title = "３次校对".into();
            row
        })
        .collect();
    let expected = rows[8].item.id;
    find(&mut ui, "＃Ｃｄｅｆ");
    let view = screen(&ui, 104, 25);
    assert!(view.contains("Tab 更多结果"), "{view}");
    assert_eq!(ui.search.as_ref().unwrap().hits.len(), 8);
    key(&mut ui, Tab);
    let view = screen(&ui, 104, 25);
    assert!(view.contains(&expected.to_string()), "{view}");
    key(&mut ui, Enter);
    assert!(ui.inspect && ui.page == Page::Items);
    assert_eq!(ui.focus(), Some(expected));
    key(&mut ui, Esc);
    for query in ["3次校对", "#00000008", &expected.to_string()] {
        find(&mut ui, query);
        let lookup = ui.search.as_ref().unwrap();
        if query.starts_with('3') {
            assert_eq!(lookup.hits.len(), 8);
        } else {
            assert_eq!(lookup.hits.len(), 1);
            assert_eq!(lookup.hits[0].target, Target::Work(expected));
        }
        key(&mut ui, Esc);
    }
}

#[test]
fn plan_selection_uses_the_loaded_summary_and_a_changed_board_requires_a_new_lookup() {
    let mut ui = board();
    let plan = ui.desk.plans[0].id;
    find(&mut ui, &plan.to_string());
    assert_eq!(key(&mut ui, Enter), Action::control(DeskAction::Plan(plan)));
    find(&mut ui, "提交报告");
    Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    receive(&mut ui, None);
    assert!(ui.search.as_ref().unwrap().hits.is_empty());
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert_eq!(ui.page, Page::Today);
    let output = screen(&ui, 70, 15);
    assert!(
        output.contains("重新查找") && !output.contains("› 工作"),
        "{output}"
    );
    ui.desk.scope = Id::new_v4();
    receive(&mut ui, None);
    assert!(ui.search.is_none());
}

#[test]
fn page_specific_slash_search_and_palette_commands_remain_reachable() {
    let mut ui = board();
    key(&mut ui, F(8));
    let palette = |ui: &mut Ui, verb: &str| {
        key(ui, Char(':'));
        assert!(ui.palette.is_some());
        ui.handle(Event::Paste(verb.into()));
        key(ui, Enter)
    };
    assert!(matches!(
        palette(&mut ui, "inbox"),
        Action::Send(Submission::Inbox(_))
    ));
    assert_eq!(ui.page, Page::Inbox);
    key(&mut ui, Char('/'));
    assert!(ui.palette.is_some());
    ui.handle(Event::Paste("提交报告".into()));
    key(&mut ui, Enter);
    assert_eq!((ui.page, ui.query.as_str()), (Page::Items, "提交报告"));
    assert_eq!(ui.row().unwrap().item.title, "提交报告");
    key(&mut ui, Esc);
    key(&mut ui, Char('/'));
    assert!(ui.palette.is_some());
    key(&mut ui, Esc);
    palette(&mut ui, "center");
    assert_eq!(ui.page, Page::Center);
    key(&mut ui, Char('/'));
    assert!(items::tasks::editing(&ui) && ui.palette.is_none());
    ui.handle(Event::Paste(":inbox /done".into()));
    key(&mut ui, Esc);
    assert_eq!(ui.page, Page::Center);
    assert_eq!(palette(&mut ui, "activity"), Action::Draw);
    assert!(ui.activity.is_some());
    key(&mut ui, Esc);
    ui.handle(Event::Key(KeyEvent::new(
        Char('P'),
        KeyModifiers::CONTROL | KeyModifiers::SHIFT,
    )));
    assert!(ui.palette.is_some());
    ui.handle(Event::Paste("items".into()));
    key(&mut ui, Enter);
    assert_eq!(ui.page, Page::Items);
}
