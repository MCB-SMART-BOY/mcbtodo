use super::*;
use crate::tui::{Overlay, State, View, calendar_tests::screen, keymap::Keymap, tests::fixture};
use crossterm::event::{KeyEvent, KeyModifiers};

fn inspect(state: &mut State, vault: &Workspace, paths: &WorkspacePaths, code: KeyCode) {
    assert_eq!(
        state.handle(KeyEvent::new(code, KeyModifiers::NONE), vault),
        Action::Continue
    );
    if let Overlay::Inspect(panel) = &mut state.overlay {
        panel.poll(vault, paths);
    }
}

#[test]
fn follow_direct_neighbors_and_return_to_the_original_cursor() -> Result<()> {
    let vault = fixture();
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let mut state = State::new("2026-11-25".parse()?);
    state.switch(View::Graph, &vault);
    state.row = 1;
    let press = |state: &mut State, code| inspect(state, &vault, &paths, code);
    let original = state.selected_document(&vault);
    press(&mut state, KeyCode::Enter);
    let wide = screen(&state, &vault, 108, 13);
    assert!(wide.contains("✓ 阅读 Sv39 规范"));
    assert!(wide.contains("实现 Sv39 页表映射"));
    assert!(wide.contains("实现地址转换"));
    assert!(wide.contains("No blockers"));
    assert!(wide.contains("In progress"));
    assert!(wide.contains("Enter follow"));
    press(&mut state, KeyCode::Char('l'));
    press(&mut state, KeyCode::Enter);
    let narrow = screen(&state, &vault, 38, 11);
    let tiny = screen(&state, &vault, 24, 5);
    for rendered in [narrow, tiny] {
        assert!(rendered.contains("1 blocker"));
        assert!(rendered.contains("! 实现 Sv39 页表映射"));
        assert!(!rendered.contains("阅读 Sv39 规范"));
        assert!(rendered.contains("Esc"));
    }
    press(&mut state, KeyCode::Esc);
    assert!(screen(&state, &vault, 108, 13).contains("› · 实现地址转换"));
    press(&mut state, KeyCode::Esc);
    assert!(matches!(state.overlay, Overlay::None));
    assert_eq!(state.selected_document(&vault), original);
    Ok(())
}

#[test]
fn why_uses_remapped_keys_and_discards_an_invalidated_reply() -> Result<()> {
    let vault = fixture();
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    std::fs::write(
        paths.keymap_path(),
        "[keys.normal]\n'L' = 'navigation.right'\n'R' = 'workspace.reload'\n\
            [keys.normal.workflow]\n'l' = 'navigation.right'\n",
    )?;
    let mut state = State::new("2026-11-25".parse()?);
    state.keymap = Keymap::load_config(&paths)?;
    state.switch(View::Outline, &vault);
    state.row = state
        .outline_rows(&vault)?
        .iter()
        .position(|row| row.title == "实现 Sv39 页表映射")
        .unwrap();
    let press = |state: &mut State, code| inspect(state, &vault, &paths, code);
    for c in ":why".chars() {
        press(&mut state, KeyCode::Char(c));
    }
    press(&mut state, KeyCode::Enter);
    press(&mut state, KeyCode::Char('L'));
    let frame = screen(&state, &vault, 108, 13);
    assert!(frame.contains("R refresh"));
    assert!(frame.contains("› · 实现地址转换"));
    let Overlay::Inspect(panel) = &mut state.overlay else {
        unreachable!()
    };
    let (tx, rx) = mpsc::channel();
    panel.page = Page::Loading(rx);
    assert!(!panel.poll(&vault, &paths));
    panel.invalidate();
    assert!(tx.send(Err(anyhow::anyhow!("stale reply"))).is_err());
    assert!(panel.poll(&vault, &paths));
    assert!(matches!(panel.page, Page::Ready(_)));
    Ok(())
}

#[test]
fn inspector_keeps_follow_and_schedule_keys_but_accepts_navigation_suffixes() -> Result<()> {
    use crate::tui::daily::{Kind, Step};
    let vault = fixture();
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let mut state = State::new("2026-11-25".parse()?);
    state.switch(View::Graph, &vault);
    state.row = 1;
    state.workspace_zone = Some(chrono_tz::UTC);
    state.keymap = Keymap::from_test_config(
        "[keys.normal.graph]\ns = 'navigation.down'\nEnter = 'navigation.up'\nHome = 'navigation.left'\nEnd = 'navigation.right'\n",
    );
    let press = |state: &mut State, code| inspect(state, &vault, &paths, code);
    for ch in ":why".chars() {
        press(&mut state, KeyCode::Char(ch));
    }
    press(&mut state, KeyCode::Enter);
    press(&mut state, KeyCode::Right);
    let frame = screen(&state, &vault, 108, 13);
    assert!(
        frame.contains("←→ side  ↓↑ select  Enter follow  s schedule row"),
        "{frame}"
    );
    assert_eq!(
        state.handle(KeyCode::Char('s').into(), &vault),
        Action::Daily(Step::Open(Kind::Schedule, String::new()))
    );
    for key in [KeyCode::Home, KeyCode::End] {
        press(&mut state, key);
        assert!(matches!(&state.overlay, Overlay::Inspect(panel) if panel.outgoing));
    }
    state.keymap = Keymap::from_test_config(
        "[keys.normal.graph]\n'z s' = 'navigation.left'\n'z Enter' = 'navigation.right'\n's R' = 'workspace.reload'\nEnter = 'navigation.down'\n",
    );
    assert!(!screen(&state, &vault, 108, 13).contains("s R refresh"));
    assert_eq!(
        state.handle(KeyCode::Char('s').into(), &vault),
        Action::Daily(Step::Open(Kind::Schedule, String::new()))
    );
    for (suffix, outgoing) in [(KeyCode::Char('s'), false), (KeyCode::Enter, true)] {
        press(&mut state, KeyCode::Char('z'));
        press(&mut state, suffix);
        assert!(
            matches!(&state.overlay, Overlay::Inspect(panel) if panel.outgoing == outgoing && panel.history.is_empty())
        );
    }
    press(&mut state, KeyCode::Enter);
    assert!(matches!(&state.overlay, Overlay::Inspect(panel) if panel.history.len() == 1));
    Ok(())
}

#[test]
fn high_fan_out_shows_the_selected_branch_even_on_a_short_screen() -> Result<()> {
    let vault = fixture();
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let mut state = State::new("2026-11-25".parse()?);
    state.switch(View::Graph, &vault);
    state.row = 1;
    inspect(&mut state, &vault, &paths, KeyCode::Enter);
    let Overlay::Inspect(panel) = &mut state.overlay else {
        unreachable!()
    };
    let Page::Ready(details) = &mut panel.page else {
        unreachable!()
    };
    let row = details.dependents[0].clone();
    details.dependents = (1..=120)
        .map(|index| WorkSummary {
            title: format!("Branch {index}"),
            id: Id::from_u128(index),
            ..row.clone()
        })
        .collect();
    let press = |state: &mut State, code| inspect(state, &vault, &paths, code);
    press(&mut state, KeyCode::Right);
    press(&mut state, KeyCode::End);
    let wide = screen(&state, &vault, 108, 13);
    assert!(wide.contains("120/120"));
    assert!(wide.contains("› · Branch 120"));
    press(&mut state, KeyCode::Char('k'));
    assert!(screen(&state, &vault, 24, 5).contains("→ · Branch 119"));
    press(&mut state, KeyCode::Home);
    assert!(screen(&state, &vault, 24, 5).contains("→ · Branch 1 "));
    Ok(())
}
