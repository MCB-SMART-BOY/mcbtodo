use super::*;
use crate::tui::desk::tests::{board, key, screen};

fn ctrl(ui: &mut Ui, code: KeyCode) -> Action {
    ui.handle(Event::Key(KeyEvent::new(code, KeyModifiers::CONTROL)))
}

fn request(action: Action) -> Request {
    let Action::Send(Submission::Connections(body)) = action else {
        panic!("expected a connection request, got {action:?}")
    };
    *body
}

fn review(ui: &mut Ui) -> Request {
    assert!(screen(ui, 100, 30).contains("请核对"));
    request(key(ui, Char('y')))
}

fn program(name: &str, protocol: &str) -> AgentProgram {
    AgentProgram {
        name: name.into(),
        program: format!("/usr/bin/{name}").into(),
        protocol: protocol.into(),
    }
}

fn saved() -> ModelService {
    ModelService {
        id: Id::new_v4(),
        name: "测试服务".into(),
        endpoint: "http://127.0.0.1:1234/v1".into(),
        model: "test/model".into(),
        default: true,
    }
}

fn mock(ui: &mut Ui) {
    let mut p = Panel::new(&ui.desk);
    p.data.programs = vec![
        program("codex", "codex"),
        program("demo", "acp"),
        program("test-tui", "tui"),
    ];
    p.data.providers[1].stored.services = vec![saved()];
    ui.connections.0 = Some(p);
}

#[test]
fn settings_search_navigates_without_activation_or_private_content() {
    for (query, expected) in [
        ("外观", "偏好"),
        ("换行", "偏好"),
        ("时段", "日程"),
        ("权限", "权限"),
        ("恢复", "恢复"),
        ("键盘", "快捷键"),
        ("Codex", "模型与连接"),
    ] {
        let mut ui = board();
        ui.accounts.show = true;
        let _ = request(ctrl(&mut ui, Char('f')));
        ui.handle(Event::Paste(query.into()));
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        let view = screen(&ui, 110, 28);
        assert!(view.contains(expected), "{query}: {view}");
        assert_eq!(ui.desk.agent_name(), "local");
    }

    let mut ui = board();
    ui.open_chat();
    ui.handle(Event::Paste("私人文字".into()));
    ui.leave_chat(false);
    ui.accounts.show = true;
    let _ = request(ctrl(&mut ui, Char('f')));
    ui.connections.0.as_mut().unwrap().data.providers[1]
        .stored
        .services = vec![saved()];
    for secret in ["127.0.0.1", "私人文字"] {
        ui.handle(Event::Paste(secret.into()));
        assert!(screen(&ui, 100, 25).contains("没有匹配项"));
        ctrl(&mut ui, Char('u'));
    }
    ui.handle(Event::Paste("测试服务".into()));
    assert!(screen(&ui, 100, 25).contains("test/model"));
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    let p = ui.connections.0.as_ref().unwrap();
    assert_eq!(p.tab, 2);
    assert!(p.review.is_none());
    key(&mut ui, Esc);
    key(&mut ui, Char('Y'));
    key(&mut ui, Char('d'));
    let inventory = screen(&ui, 100, 25);
    assert!(inventory.contains("1 组") && !inventory.contains("私人文字"));
    key(&mut ui, Enter);
    assert!(ui.activity.is_some());
}

#[test]
fn menu_preserves_the_settings_panel_and_chat_draft() {
    let mut ui = board();
    ui.accounts.show = true;
    assert!(matches!(request(key(&mut ui, Char('0'))).op, Op::Discover));
    for (width, height) in [(1, 1), (38, 8), (85, 24), (130, 42)] {
        let view = screen(&ui, width, height);
        if width > 35 {
            assert!(view.contains("模型与连接"));
        }
    }
    key(&mut ui, Esc);
    assert!(ui.accounts.show);
    ui.accounts.show = false;
    ui.open_chat();
    ui.handle(Event::Paste("未发送的问题".into()));
    let _load = request(key(&mut ui, F(8)));
    mock(&mut ui);
    key(&mut ui, Char('/'));
    ui.handle(Event::Paste("DEMO".into()));
    key(&mut ui, Enter);
    assert!(!screen(&ui, 100, 20).contains("test-tui"));
    key(&mut ui, Enter);
    let queued = review(&mut ui);
    assert!(
        matches!(&queued.op, Op::Select(Some(p),AgentSelection::Select(name)) if p.protocol=="acp" && name=="demo")
    );
    ui.receive(Update {
        version: 1,
        desk: ui.desk.clone(),
        feedback: None,
        reply: Some(Submission::Connections(Box::new(queued))),
        error: None,
    });
    assert!(ui.chat && !ui.connections.open());
    assert_eq!(ui.composer.as_ref().unwrap().text, "未发送的问题");
    assert!(
        !ui.desk
            .messages
            .iter()
            .any(|line| line.text.contains("未发送的问题"))
    );
}

#[test]
fn testing_editing_saving_and_picking_are_distinct() {
    let mut ui = board();
    mock(&mut ui);
    key(&mut ui, Down);
    key(&mut ui, Enter);
    key(&mut ui, Char('t'));
    let mut probe = review(&mut ui);
    assert!(
        matches!(&probe.op,Op::Probe{existing:None,url:Some(url)} if url=="http://127.0.0.1:1234/v1")
    );
    probe.models = vec!["first".into(), "second".into()];
    receive(&mut ui, probe);
    key(&mut ui, Down);
    key(&mut ui, Down);
    key(&mut ui, Enter);
    ctrl(&mut ui, Char('g'));
    let change = review(&mut ui);
    assert!(
        matches!(&change.op,Op::Select(_,AgentSelection::Service{model,..}) if model=="second")
    );
    let old = ui.connections.0.as_ref().unwrap().data.providers[1]
        .stored
        .services[0]
        .clone();
    assert_eq!(old.model, "test/model");
    key(&mut ui, BackTab);
    ctrl(&mut ui, Char('u'));
    ui.handle(Event::Paste("http://127.0.0.1:3456/v1".into()));
    assert!(!screen(&ui, 100, 24).contains("first"));
    ctrl(&mut ui, Enter);
    let once = review(&mut ui);
    assert!(
        matches!(&once.op,Op::Select(_,AgentSelection::Once{url,..}) if url.ends_with(":3456/v1"))
    );
    ctrl(&mut ui, Char('s'));
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    assert!(screen(&ui, 100, 24).contains("原有连接失效"));
    let save = review(&mut ui);
    assert!(
        matches!(&save.op,Op::Save(Some(previous),fields) if previous==&old && fields.default && fields.model=="second")
    );
    key(&mut ui, Esc);
    key(&mut ui, Char('n'));
    assert!(ui.connections.0.as_ref().unwrap().editor.is_some());
    key(&mut ui, Esc);
    screen(&ui, 100, 24);
    assert_eq!(key(&mut ui, Char('y')), Action::Draw);
    assert!(ui.connections.0.as_ref().unwrap().editor.is_none());
}

#[test]
fn restricted_identity_and_changed_chat_cannot_launch_or_reuse_a_request() {
    let mut ui = board();
    mock(&mut ui);
    let panel = ui.connections.0.as_mut().unwrap();
    assert!(!panel.target.personal);
    panel.data.providers[0].existing.push("临时来源".into());
    panel.data.providers[0].stored.preferred = Some("失效来源".into());
    key(&mut ui, Char('2'));
    let view = screen(&ui, 100, 20);
    assert!(!view.contains("临时来源") && !view.contains("失效来源"));
    key(&mut ui, Char('1'));
    key(&mut ui, End);
    assert_eq!(key(&mut ui, Enter), Action::Draw);
    assert!(screen(&ui, 100, 20).contains("仅本机库主"));
    key(&mut ui, Char('3'));
    key(&mut ui, Char('x'));
    let mut queued = review(&mut ui);
    ui.desk.scope = Id::new_v4();
    assert!(
        queued
            .run(&mut ui.desk)
            .unwrap_err()
            .to_string()
            .contains("范围或会话已变化")
    );
    receive(&mut ui, queued);
    assert!(!ui.connections.open());
}

#[test]
fn personal_models_have_explicit_choices_and_remote_probe_has_no_url() -> Result<()> {
    let ui = board();
    let mut p = Panel::new(&ui.desk);
    p.target.personal = true;
    p.data.programs = vec![program("codex", "codex")];
    let label = "原程序模型 · https://example.invalid";
    let provider = &mut p.data.providers[1];
    provider.existing = vec![label.into()];
    provider.stored.preferred = Some("已移除".into());
    p.change_tab(2, &ui.desk);
    p.browse(Char('d'), &ui.desk)?;
    assert!(
        matches!(p.review.take().unwrap().op,Op::Preferred{label,clear:true} if label=="已移除")
    );
    p.row = 1;
    p.browse(Char('t'), &ui.desk)?;
    assert!(matches!(p.review.take().unwrap().op,Op::Probe{url:None,existing:Some(l)} if l==label));
    p.browse(Enter, &ui.desk)?;
    assert!(
        matches!(p.review.take().unwrap().op,Op::Select(_,AgentSelection::Existing{label:l,..}) if l==label)
    );
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn isolated_services_round_trip_cross_window_and_terminal_review() -> Result<()> {
    use mcbtodo_application::workspace::{Resident, Workspace};
    use mcbtodo_platform::WorkspacePaths;
    use mcbtodo_protocol::workspace::{read_authorized, secret, write_result};
    use std::{
        fs,
        io::ErrorKind,
        os::unix::{
            fs::{DirBuilderExt, PermissionsExt},
            net::UnixListener,
        },
        sync::mpsc,
        thread,
        time::Duration,
    };
    const ISOLATED: &str = "MCBTODO_TEST_CONNECTIONS_HOME";
    if std::env::var_os(ISOLATED).is_none() {
        let temp = tempfile::tempdir()?;
        std::os::unix::fs::symlink("/usr/bin/true", temp.path().join("codex"))?;
        let module = module_path!().split_once("::").unwrap().1;
        let name =
            format!("{module}::isolated_services_round_trip_cross_window_and_terminal_review");
        let result = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", &name])
            .stdin(std::process::Stdio::null())
            .env_clear()
            .env("HOME", temp.path())
            .env("PATH", temp.path())
            .env(ISOLATED, temp.path())
            .status()?;
        ensure!(result.success(), "connection child failed");
        return Ok(());
    }
    // The existing-login API sees an empty test HOME, never the user's home.
    ensure!(std::env::var_os("MCB_SESSION").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    paths.prepare_state()?;
    let path = paths.config_path().with_file_name("shell-agents.toml");
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().unwrap())?;
    fs::write(
        &path,
        "[agents.codex]\nprogram='/usr/bin/true'\n[agents.review-tui]\nprotocol='tui'\nprogram='/usr/bin/true'\n",
    )?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    let root = paths.vault_root();
    let mut owner = Resident::new(Workspace::create(&root, "模型测试")?, 8)?;
    let base = owner.status()?.head;
    let token = secret();
    paths.write_state_file(
        &paths.socket_path().with_extension("owner"),
        token.as_bytes(),
    )?;
    let listener = UnixListener::bind(paths.socket_path())?;
    listener.set_nonblocking(true)?;
    let (stop, end) = mpsc::channel::<()>();
    let handle = thread::spawn(move || -> Result<()> {
        while end.try_recv() == Err(mpsc::TryRecvError::Empty) {
            let mut socket = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            socket.set_read_timeout(Some(Duration::from_secs(3)))?;
            let (caller, command) =
                read_authorized(&mut socket, &root, (base.root, base.epoch), &token)?;
            write_result(&mut socket, Ok(owner.handle_as(caller, command)?))?;
        }
        Ok(())
    });

    let open_fixture = || {
        Desk::terminal(
            &paths,
            mcbtodo_client::workspace::Target::resolve(&paths, Some(&paths.vault_root()))?,
            chrono_tz::UTC,
            Some("2026-12-19".parse()?),
            None,
        )
    };
    let mut ui = Ui::new(open_fixture()?);
    // The same local owner can review a native project on Desktop. Neither
    // a valid executable nor the reviewed Desktop choice grants it to a TUI.
    let desktop = Desk::calendar(
        &paths,
        paths.vault_root(),
        chrono_tz::UTC,
        Some("2026-12-19".parse()?),
        None,
    )?;
    let project = tempfile::tempdir()?;
    let reviewed = desktop.review_agent_project("codex", project.path())?;
    assert_eq!(ui.desk.user_id(), desktop.user_id());
    assert!(ui.desk.is_owner() && ui.desk.session_id().is_none());
    assert!(!ui.desk.can_select_project_agent());
    assert!(
        ui.desk
            .review_agent_project("codex", project.path())
            .is_err()
    );
    assert!(ui.desk.select_project_agent(reviewed).is_err());
    assert!(ui.desk.agent_project().is_none());
    let dispatch = |ui: &mut Ui, mut op: Request| -> Result<()> {
        op.run(&mut ui.desk)?;
        receive(ui, op);
        Ok(())
    };
    let load = request(open(&mut ui));
    dispatch(&mut ui, load)?;
    assert!(ui.connections.0.as_ref().unwrap().target.personal);
    key(&mut ui, Char('/'));
    ui.handle(Event::Paste("review-tui".into()));
    key(&mut ui, Enter);
    key(&mut ui, Enter);
    assert!(screen(&ui, 100, 24).contains("/usr/bin/true"));
    assert!(matches!(key(&mut ui,Char('y')),Action::Terminal(p) if p.name=="review-tui"));
    key(&mut ui, Char('3'));
    key(&mut ui, Char('n'));
    for value in ["演示服务", "http://127.0.0.1:3456/v1", "demo-id"] {
        ui.handle(Event::Paste(value.into()));
        key(&mut ui, Tab);
    }
    ctrl(&mut ui, Char('d'));
    ctrl(&mut ui, Char('s'));
    let save = review(&mut ui);
    dispatch(&mut ui, save)?;
    let second = open_fixture()?;
    let original = second
        .services("codex")?
        .pop()
        .context("expected saved service")?;
    assert!(original.default && original.model == "demo-id");
    assert_eq!(ui.desk.agent_name(), "local");
    if ui.desk.native_program("codex").is_ok() {
        key(&mut ui, Enter);
        let use_service = review(&mut ui);
        dispatch(&mut ui, use_service)?;
        assert_eq!(ui.desk.active_service_id(), Some(original.id));
        let reload = request(open(&mut ui));
        dispatch(&mut ui, reload)?;
        key(&mut ui, Char('3'));
    }
    key(&mut ui, Char('d'));
    let update = review(&mut ui);
    dispatch(&mut ui, update)?;
    let current = second.services("codex")?.pop().unwrap();
    assert!(!current.default);
    key(&mut ui, Char('x'));
    let mut stale = review(&mut ui);
    let moved = second.save_service(
        "codex",
        Some(&current),
        "已变更",
        "http://127.0.0.1:4567/v1",
        "demo-id",
        false,
    )?;
    assert_ne!(moved.id, current.id);
    assert!(
        stale
            .run(&mut ui.desk)
            .unwrap_err()
            .to_string()
            .contains("别处更改")
    );
    if ui.desk.agent_name() == "codex" {
        assert!(ui.desk.validate_active_service().is_err());
    }
    let reload = request(key(&mut ui, Char('r')));
    dispatch(&mut ui, reload)?;
    key(&mut ui, Char('x'));
    let remove = review(&mut ui);
    dispatch(&mut ui, remove)?;
    assert!(second.services("codex")?.is_empty());
    assert!(second.services("opencode")?.is_empty());
    verify_member_limits(&second)?;
    drop(stop);
    handle.join().unwrap()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn verify_member_limits(owner: &Desk) -> Result<()> {
    use mcbtodo_client::{
        GrantOutcome,
        desk::{GrantEdit, ScopeRight},
    };
    let user = owner.add_workspace_member(&owner.scope_access()?, "连接测试成员")?;
    let edit = GrantEdit::Give {
        user,
        rights: [ScopeRight::Read].into(),
    };
    ensure!(matches!(
        owner.update_scope_access(&owner.scope_access()?, edit)?,
        GrantOutcome::Acknowledged(_)
    ));
    let mut member = Ui::new(owner.switch_member_in(&owner.scope_access()?, user)?);
    let Action::Send(Submission::Accounts(mut permissions)) = accounts::open(&mut member, 1) else {
        bail!("missing permission read")
    };
    permissions.run(&mut member.desk, &mut accounts::Origin::default())?;
    accounts::receive(&mut member, *permissions);
    key(&mut member, Char('i'));
    let view = screen(&member, 112, 44);
    assert!(
        view.contains("普通会话") && view.contains("直接授权"),
        "{view}"
    );
    key(&mut member, Esc);
    assert_eq!(key(&mut member, Char('x')), Action::Draw);
    assert!(!screen(&member, 112, 44).contains("核对后再提交"));
    key(&mut member, Char('6'));
    key(&mut member, Down);
    key(&mut member, Down);
    key(&mut member, Enter);
    assert!(screen(&member, 112, 32).contains("缺少此项范围权限"));
    let mut load = request(key(&mut member, Char('0')));
    load.run(&mut member.desk)?;
    assert!(!load.target.personal);
    receive(&mut member, load);
    key(&mut member, Char('/'));
    member.handle(Event::Paste("review-tui".into()));
    key(&mut member, Enter);
    key(&mut member, Enter);
    assert!(screen(&member, 112, 30).contains("仅本机库主"));
    Ok(())
}
