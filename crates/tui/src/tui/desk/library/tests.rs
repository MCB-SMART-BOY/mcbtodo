use super::super::tests::{board, key as press, screen};
use super::*;
use mcbtodo_domain::workspace::{Member, Resource, Scope};
use ratatui::{Terminal, backend::TestBackend};

fn journal() -> Ui {
    let mut ui = board();
    ui.page = Page::Journal;
    let scope = ui.desk.scope;
    let date = ui.desk.view.date;
    let inventory = Environment {
        cursor: ui.desk.view.cursor.clone(),
        date,
        scopes: vec![Scope {
            id: scope,
            home: None,
            name: "根".into(),
            rev: 1,
            project: None,
        }],
        resources: vec![],
        items: vec![],
        relations: vec![],
        members: vec![],
        labels: Default::default(),
        today: Default::default(),
        editable: true,
    };
    ui.library.snapshot = Some(Snapshot {
        identity: (ui.desk.user_id(), ui.desk.session_id()),
        scope,
        inventory,
        target: Target::Journal(Period::new(Scale::Day, date).unwrap(), Sheet::Note),
        reading: Default::default(),
        body: String::new(),
    });
    ui
}

fn render(ui: &Ui, width: u16, height: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
    let frame = term
        .draw(|frame| draw(frame, frame.area(), ui, Theme::default()))
        .unwrap();
    let mut text = String::new();
    for y in 0..height {
        let mut x = 0;
        while x < width {
            let cell = frame.buffer[(x, y)].symbol();
            text.push_str(cell);
            x += Span::raw(cell).width().max(1) as u16;
        }
        text.push('\n');
    }
    text
}

fn save_event() -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL))
}

fn park_event() -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL))
}

#[test]
fn journal_binds_multiline_edits_to_a_scope_period_and_original_cursor() {
    let mut ui = journal();
    press(&mut ui, KeyCode::Char('e'));
    assert!(ui.library.editing());
    ui.handle(Event::Paste("# 标题\r\n中英 ABC".into()));
    press(&mut ui, KeyCode::Left);
    press(&mut ui, KeyCode::Backspace);
    press(&mut ui, KeyCode::Up);
    press(&mut ui, KeyCode::End);
    press(&mut ui, KeyCode::Char('！'));
    ui.handle(Event::Key(KeyEvent::new(
        KeyCode::Char('z'),
        KeyModifiers::CONTROL,
    )));
    let Action::Send(Submission::Library(write)) = ui.handle(save_event()) else {
        panic!()
    };
    assert_eq!(write.cursor, ui.desk.view.cursor);
    let day = Period::new(Scale::Day, ui.desk.view.date).unwrap();
    let manage::Purpose::Entry(entry) = ui.library.purpose else {
        panic!()
    };
    assert_eq!(entry.period, day);
    assert_ne!(entry.id, day.id(ui.desk.scope, Sheet::Note));
    assert_eq!(
        write.edit,
        Some(ResourceEdit::Revise {
            expected_revision: None,
            home: ui.desk.scope,
            id: entry.id,
            media: "text/markdown".into(),
            text: "# 标题！\n中英 AC".into(),
        })
    );
    assert!(render(&ui, 90, 18).contains("标题！"));
    for (width, height) in [(1, 1), (24, 5), (28, 6), (80, 20)] {
        assert!(!render(&ui, width, height).is_empty());
    }
    std::sync::Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    receive(&mut ui, None);
    assert_eq!(ui.handle(save_event()), Action::Draw);
    assert!(ui.error.as_deref().unwrap().contains("变化"));
    assert_eq!(
        ui.library.editor.as_ref().unwrap().text,
        "# 标题！\n中英 AC"
    );
    press(&mut ui, KeyCode::Esc);
    assert!(ui.library.editing() && hint(&ui).contains("再按 Esc"));
    press(&mut ui, KeyCode::Esc);
    assert!(!ui.library.editing());
}

#[test]
fn contract_acknowledged_journal_save_then_failed_read_closes_the_editor() {
    let mut ui = journal();
    press(&mut ui, KeyCode::Char('e'));
    ui.handle(Event::Paste("新日记".into()));
    let Action::Send(Submission::Library(mut write)) = ui.handle(save_event()) else {
        panic!()
    };
    write.saved = true;
    ui.receive(crate::tui::desk::Update {
        version: ui.version + 1,
        desk: ui.desk.clone(),
        feedback: None,
        reply: Some(Submission::Library(write)),
        error: Some(anyhow::Error::new(mcbtodo_client::ClientError::Timeout).context("PRIVATE")),
    });
    assert!(!ui.library.editing());
    assert!(ui.library.snapshot.is_none());
    let frame = screen(&ui, 120, 25);
    assert!(
        frame.contains("已保存，按 r 重新读取") && !frame.contains("PRIVATE"),
        "{frame}"
    );
    assert!(
        !matches!(ui.handle(save_event()), Action::Send(Submission::Library(r)) if r.edit.is_some())
    );
}

#[test]
fn membership_preserves_identity_and_never_uses_home_or_sibling_links() {
    let mut ui = journal();
    let snapshot = ui.library.snapshot.as_mut().unwrap();
    snapshot.target = Target::Directory;
    let root = snapshot.scope;
    let (other, resource, private) = (Id::new_v4(), Id::new_v4(), Id::new_v4());
    let env = &mut snapshot.inventory;
    env.members = vec![
        Member {
            scope: root,
            item: other,
        },
        Member {
            scope: other,
            item: resource,
        },
        Member {
            scope: other,
            item: root,
        },
    ];
    for id in [private, resource] {
        env.resources.push(Resource {
            id,
            home: root,
            rev: 1,
            revision: Id::new_v4(),
            media: "text/markdown".into(),
            hash: String::new(),
            len: 42,
        });
        env.labels.insert(id, "同名".into());
    }
    let list = &mut ui.library.directory;
    list.refresh(snapshot);
    list.key(snapshot, KeyCode::Down);
    snapshot.inventory.resources.reverse();
    list.refresh(snapshot);
    assert_eq!(list.key(snapshot, KeyCode::Enter), Some(resource));
    list.key(snapshot, KeyCode::Char('3'));
    assert_eq!(list.key(snapshot, KeyCode::Enter), Some(other));
    list.key(snapshot, KeyCode::Char('4'));
    assert!(render(&ui, 110, 12).contains("递归可达 3"));
    assert!(render(&ui, 24, 5).contains("递归可达 3"));
}

#[test]
fn comparison_uses_direct_sets_and_trials_never_change_the_day() {
    let mut ui = journal();
    ui.page = Page::Library;
    let s = ui.library.snapshot.as_mut().unwrap();
    s.target = Target::Directory;
    let extra = Id::new_v4();
    let env = &mut s.inventory;
    env.scopes.push(Scope {
        id: extra,
        home: Some(s.scope),
        name: "来宾".into(),
        rev: 1,
        project: None,
    });
    env.items = ui.desk.view.rows.iter().map(|r| r.item.clone()).collect();
    let (one, two) = (env.items[0].id, env.items[1].id);
    env.today.insert(two);
    env.members = vec![
        Member {
            scope: s.scope,
            item: one,
        },
        Member {
            scope: s.scope,
            item: two,
        },
        Member {
            scope: extra,
            item: two,
        },
    ];
    let original = env.clone();
    ui.library.directory.refresh(s);
    ui.library.directory.selected = Some(one);
    press(&mut ui, KeyCode::Char('6'));
    assert!(render(&ui, 105, 18).contains("命中 1 / 2"));
    press(&mut ui, KeyCode::Char('='));
    assert!(render(&ui, 105, 18).contains("命中 0 / 2"));
    press(&mut ui, KeyCode::Char('!'));
    let preview = render(&ui, 105, 18);
    assert!(
        preview.contains("命中 1 / 2") && preview.contains("试排至 B"),
        "{preview}"
    );
    press(&mut ui, KeyCode::Char('!'));
    for expected in [2, 1, 0] {
        press(&mut ui, KeyCode::Char('.'));
        assert!(render(&ui, 105, 18).contains(&format!("命中 {expected} / 2")));
    }
    assert_eq!(ui.library.snapshot.as_ref().unwrap().inventory, original);
}

#[test]
fn graph_comparison_only_counts_rendered_work_and_drops_stale_trials() {
    let mut ui = journal();
    ui.open(Page::Graph);
    let focus = ui.row().unwrap().item.id;
    let Action::Send(Submission::Library(mut req)) = press(&mut ui, KeyCode::Char('G')) else {
        panic!()
    };
    let mut s = ui.library.snapshot.take().unwrap();
    s.target = Target::Directory;
    let extra = Id::new_v4();
    let env = &mut s.inventory;
    env.items = ui.desk.view.rows.iter().map(|r| r.item.clone()).collect();
    let hidden = env.items.iter().find(|w| w.id != focus).unwrap().id;
    env.today.insert(hidden);
    env.members = vec![
        Member {
            scope: s.scope,
            item: extra,
        },
        Member {
            scope: extra,
            item: focus,
        },
        Member {
            scope: s.scope,
            item: hidden,
        },
    ];
    let original = env.clone();
    req.snapshot = Some(s);
    receive(&mut ui, Some(*req));
    assert!(ui.library.editing());
    assert!(render(&ui, 100, 15).contains("命中 0 / 1"));
    press(&mut ui, KeyCode::Char('r'));
    press(&mut ui, KeyCode::Char(' '));
    let trial = render(&ui, 100, 15);
    assert!(screen(&ui, 128, 26).contains("未写入日程"));
    assert!(
        trial.contains("命中 1 / 1") && trial.contains("●AB 试排"),
        "{trial}"
    );
    press(&mut ui, KeyCode::Char(' '));
    assert!(render(&ui, 100, 15).contains("命中 0 / 1"));
    assert_eq!(ui.library.snapshot.as_ref().unwrap().inventory, original);
    for (width, height) in [(1, 1), (24, 5), (80, 18)] {
        let _ = render(&ui, width, height);
    }
    std::sync::Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    receive(&mut ui, None);
    assert!(!ui.library.editing());
    assert_eq!(badge(&ui, focus), "");
}

#[test]
fn stale_draft_cannot_replace_another_revision_but_can_become_a_new_markdown() {
    let mut ui = journal();
    let s = ui.library.snapshot.as_mut().unwrap();
    let id = s.id().unwrap();
    s.body = "旧记录".into();
    s.inventory.resources.push(Resource {
        id,
        home: s.scope,
        rev: 1,
        revision: Id::new_v4(),
        media: "text/markdown".into(),
        hash: String::new(),
        len: 9,
    });
    press(&mut ui, KeyCode::Char('e'));
    ui.handle(Event::Paste(" 草稿".into()));
    assert_eq!(ui.handle(park_event()), Action::Draw);
    assert!(ui.library.unsaved() && !ui.library.editing());
    assert_eq!(press(&mut ui, KeyCode::Char('q')), Action::Draw);
    assert_eq!(
        ui.handle(Event::Key(KeyEvent::new(
            KeyCode::Char('c'),
            KeyModifiers::CONTROL
        ))),
        Action::Draw
    );
    press(&mut ui, KeyCode::Char('D'));
    let Action::Send(Submission::Library(mut req)) = press(&mut ui, KeyCode::Enter) else {
        panic!()
    };
    let mut next = ui.library.snapshot.take().unwrap();
    next.inventory.resources[0].revision = Id::new_v4();
    next.body = "新记录".into();
    let mut directory = next.inventory.clone();
    req.snapshot = Some(next);
    receive(&mut ui, Some(*req));
    assert!(ui.library.tray.active() && ui.error.as_deref().unwrap().contains("版本已变化"));
    assert_eq!(ui.handle(save_event()), Action::Draw);
    let Action::Send(Submission::Library(mut req)) = press(&mut ui, KeyCode::Char('A')) else {
        panic!()
    };
    assert_eq!(req.target, Target::Directory);
    directory.cursor = ui.desk.view.cursor.clone();
    req.snapshot = Some(Snapshot {
        identity: req.identity,
        scope: req.scope,
        target: Target::Directory,
        inventory: directory,
        reading: Default::default(),
        body: String::new(),
    });
    receive(&mut ui, Some(*req));
    let Action::Send(Submission::Library(save)) = ui.handle(save_event()) else {
        panic!()
    };
    let Some(ResourceEdit::Revise { id: new, text, .. }) = save.edit else {
        panic!()
    };
    assert_ne!(new, id);
    assert_eq!(text, "旧记录 草稿");
}

#[test]
fn inventory_confirmation_is_bound_to_a_rendered_preview_and_cursor() {
    let mut ui = journal();
    ui.page = Page::Library;
    let s = ui.library.snapshot.as_mut().unwrap();
    s.target = Target::Directory;
    let (scope, other, doc) = (s.scope, Id::new_v4(), Id::new_v4());
    s.inventory.scopes.push(Scope {
        id: other,
        home: Some(scope),
        name: "协作组".into(),
        rev: 1,
        project: None,
    });
    s.inventory.resources.push(Resource {
        id: doc,
        home: scope,
        rev: 1,
        revision: Id::new_v4(),
        media: "text/markdown".into(),
        hash: String::new(),
        len: 0,
    });
    ui.library.directory.refresh(s);

    press(&mut ui, KeyCode::Char('+'));
    assert!(ui.library.editing());
    ui.handle(Event::Paste("协作组".into()));
    press(&mut ui, KeyCode::Enter);
    assert_eq!(press(&mut ui, KeyCode::Char('y')), Action::Draw);
    assert!(render(&ui, 30, 4).contains("确认收录"));
    assert_eq!(press(&mut ui, KeyCode::Char('y')), Action::Draw);
    press(&mut ui, KeyCode::End);
    assert_eq!(press(&mut ui, KeyCode::Char('y')), Action::Draw);
    render(&ui, 30, 4);
    let Action::Send(Submission::Library(change)) = press(&mut ui, KeyCode::Char('y')) else {
        panic!()
    };
    assert_eq!(
        change.edit,
        Some(ResourceEdit::Collect { scope, item: other })
    );
    press(&mut ui, KeyCode::Esc);

    press(&mut ui, KeyCode::Char('M'));
    press(&mut ui, KeyCode::Enter);
    let preview = render(&ui, 100, 22);
    assert!(
        preview.contains("确认移动")
            && preview.contains(&other.to_string())
            && preview.contains(&doc.to_string())
    );
    std::sync::Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    receive(&mut ui, None);
    assert_eq!(press(&mut ui, KeyCode::Char('y')), Action::Draw);
    assert!(ui.error.as_deref().unwrap().contains("变化"));
    press(&mut ui, KeyCode::Esc);
    assert!(!ui.library.editing() && ui.library.snapshot.is_none());
}

#[test]
fn restricted_or_out_of_scope_documents_never_offer_writes() {
    let mut ui = journal();
    ui.library.snapshot.as_mut().unwrap().inventory.editable = false;
    press(&mut ui, KeyCode::Char('e'));
    assert!(!ui.library.editing());
    assert!(hint(&ui).contains("只读"));
    let snapshot = ui.library.snapshot.as_mut().unwrap();
    snapshot.inventory.editable = true;
    let id = Id::new_v4();
    snapshot.target = Target::Object(id);
    snapshot.inventory.resources.push(Resource {
        id,
        home: Id::new_v4(),
        rev: 1,
        revision: Id::new_v4(),
        media: "text/plain".into(),
        hash: String::new(),
        len: 0,
    });
    assert!(snapshot.revision("跨域修改".into()).is_err());
}

#[test]
fn async_turning_pages_does_not_display_a_stale_reply() {
    let mut ui = journal();
    let Action::Send(Submission::Library(mut request)) = press(&mut ui, KeyCode::Tab) else {
        panic!()
    };
    assert!(matches!(request.target, Target::Journal(_, Sheet::Plan)));
    let mut old = ui.library.snapshot.take().unwrap();
    old.body = "旧计划".to_owned();
    request.snapshot = Some(old);
    std::sync::Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    receive(&mut ui, Some(*request));
    assert!(ui.library.snapshot.is_none());
    assert!(!render(&ui, 80, 10).contains("旧计划"));
}

#[test]
fn refresh_can_preserve_a_draft_only_at_its_exact_document_revision() {
    let mut ui = journal();
    press(&mut ui, KeyCode::Char('e'));
    ui.handle(Event::Paste("继续书写".to_owned()));
    for changed in [false, true] {
        std::sync::Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
        receive(&mut ui, None);
        assert_eq!(ui.handle(save_event()), Action::Draw);
        let event = Event::Key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        let Action::Send(Submission::Library(mut read)) = ui.handle(event) else {
            panic!()
        };
        assert!(read.edit.is_none());
        let original = ui.library.snapshot.as_ref().unwrap();
        let mut inventory = original.inventory.clone();
        inventory.cursor = ui.desk.view.cursor.clone();
        if changed {
            inventory.resources.push(Resource {
                id: original.target.id(original.scope).unwrap(),
                home: original.scope,
                rev: 1,
                revision: Id::new_v4(),
                media: "text/markdown".into(),
                hash: String::new(),
                len: 0,
            });
        }
        read.snapshot = Some(Snapshot {
            identity: original.identity,
            scope: original.scope,
            inventory,
            target: original.target,
            reading: Default::default(),
            body: String::new(),
        });
        receive(&mut ui, Some(*read));
        assert_eq!(ui.handle(save_event()) == Action::Draw, changed);
        assert_eq!(ui.library.editor.as_ref().unwrap().text, "继续书写");
    }
}

#[test]
fn shell_retains_the_page_identity_and_selected_text_at_terminal_sizes() {
    let mut ui = journal();
    ui.library.snapshot.as_mut().unwrap().body = "# 记录\n本周安排".to_owned();
    for (width, height) in [(24, 5), (28, 6), (80, 18), (128, 32)] {
        let output = screen(&ui, width, height);
        assert!(
            output.contains("手账") && output.contains("记录"),
            "{output}"
        );
        if width >= 80 {
            assert!(
                output.contains("文档检查器") && output.contains("大纲"),
                "{output}"
            );
        }
        press(&mut ui, KeyCode::F(4));
        assert_eq!(
            screen(&ui, width, height).contains("文档检查器"),
            width < 80
        );
        press(&mut ui, KeyCode::F(4));
        assert!(!ui.inspect && !ui.hide_details);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn journal_and_directory_share_markdown_and_reconcile_lost_save_replies() -> Result<()> {
    use crate::tui::desk::{Request as Dispatch, serve};
    use mcbtodo_application::workspace::{Resident, Workspace};
    use mcbtodo_domain::workspace::service::Reply;
    use mcbtodo_platform::WorkspacePaths;
    use mcbtodo_protocol::workspace::{read_authorized, secret, write_result};
    use std::{io::ErrorKind, os::unix::net::UnixListener, sync::mpsc, thread, time::Duration};

    // The SDK normally loads the operator's session from the environment.
    // Supply a fresh process and HOME so this test never sees the login file.
    if std::env::var_os("MCBTODO_TEST_JOURNAL_HOME").is_none() {
        let home = tempfile::tempdir()?;
        let test = format!(
            "{}::journal_and_directory_share_markdown_and_reconcile_lost_save_replies",
            module_path!().split_once("::").unwrap().1
        );
        let status = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", &test])
            .env_clear()
            .env("HOME", home.path())
            .env("MCBTODO_TEST_JOURNAL_HOME", home.path())
            .status()?;
        ensure!(status.success(), "journal integration test failed");
        return Ok(());
    }
    ensure!(std::env::var_os("MCB_SESSION").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    paths.prepare_state()?;
    let root = paths.vault_root();
    let mut owner = Resident::new(Workspace::create(&root, "临时测试")?, 8)?;
    let base = owner.status()?.head;
    let key = secret();
    paths.write_state_file(&paths.socket_path().with_extension("owner"), key.as_bytes())?;
    let listener = UnixListener::bind(paths.socket_path())?;
    listener.set_nonblocking(true)?;
    let (done, end) = mpsc::channel::<()>();
    let server = thread::spawn(move || -> Result<()> {
        let mut receipts = 0;
        while end.try_recv() == Err(mpsc::TryRecvError::Empty) {
            let mut stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(1));
                    continue;
                }
                Err(e) => return Err(e.into()),
            };
            stream.set_read_timeout(Some(Duration::from_secs(3)))?;
            let (caller, command) =
                read_authorized(&mut stream, &root, (base.root, base.epoch), &key)?;
            let reply = owner.handle_as(caller, command)?;
            if matches!(reply, Reply::Receipt(_)) {
                receipts += 1;
                if receipts == 2 {
                    // The new revision is durable; lose only its reply.
                    continue;
                }
            }
            write_result(&mut stream, Ok(reply))?;
        }
        Ok(())
    });
    let date = "2026-12-19".parse()?;
    let desk = Desk::open(&paths, paths.vault_root(), chrono_tz::UTC, Some(date))?;
    let mut ui = Ui::new(desk.clone());
    let (commands, input) = mpsc::channel();
    let (output, updates) = mpsc::channel();
    let worker = thread::spawn(move || serve(desk, input, output));
    let drive = |ui: &mut Ui, event: Event| -> Result<()> {
        let Action::Send(body) = ui.handle(event) else {
            anyhow::bail!("expected desk request");
        };
        assert!(!body.uses_transcript());
        commands
            .send(Dispatch {
                version: ui.version,
                transcript: false,
                focus: ui.focus(),
                body,
            })
            .unwrap();
        ui.busy = true;
        ui.receive(updates.recv_timeout(Duration::from_secs(10))?);
        assert!(ui.error.is_none(), "{:?}", ui.error);
        Ok(())
    };
    let key = |code| Event::Key(KeyEvent::new(code, KeyModifiers::NONE));
    drive(&mut ui, key(KeyCode::Char('J')))?;
    press(&mut ui, KeyCode::Char('e'));
    let markdown = "# 独立手账\n- [ ] 写报告  \n";
    ui.handle(Event::Paste(markdown.to_owned()));
    drive(&mut ui, save_event())?;
    assert!(!ui.library.editing());
    assert_eq!(ui.library.snapshot.as_ref().unwrap().body, markdown);
    press(&mut ui, KeyCode::Char('K'));
    assert!(render(&ui, 100, 10).contains("勾选正文清单"));
    press(&mut ui, KeyCode::Enter);
    assert_eq!(
        ui.library.editor.as_ref().unwrap().text,
        markdown.replace("[ ]", "[x]")
    );
    ui.handle(park_event());
    press(&mut ui, KeyCode::Char('D'));
    press(&mut ui, KeyCode::Char('X'));
    assert!(render(&ui, 90, 8).contains("确认放弃"));
    press(&mut ui, KeyCode::Char('y'));
    assert!(!ui.library.unsaved() && !ui.library.editing());
    let document = ui.library.snapshot.as_ref().unwrap().id().unwrap();
    assert_ne!(
        document,
        Period::new(Scale::Day, date)?.id(base.root, Sheet::Note)
    );
    drive(&mut ui, key(KeyCode::Char('L')))?;
    drive(&mut ui, key(KeyCode::Enter))?;
    assert_eq!(ui.library.snapshot.as_ref().unwrap().body, markdown);
    press(&mut ui, KeyCode::Char('e'));
    ui.handle(Event::Paste("第二版".into()));
    drive(&mut ui, save_event())?;
    assert!(ui.library.pending.is_some());
    assert_eq!(ui.handle(save_event()), Action::Draw);
    ui.receive(updates.recv_timeout(Duration::from_secs(10))?);
    assert!(ui.library.pending.is_none());
    assert!(!ui.library.editing());
    assert!(ui.error.is_none());
    drive(&mut ui, key(KeyCode::Char('J')))?;
    let revised = format!("{markdown}第二版");
    assert_eq!(ui.library.snapshot.as_ref().unwrap().body, revised);
    let snapshot = |ui: &Ui| ui.library.snapshot.as_ref().unwrap().id().unwrap();
    let approve = |ui: &mut Ui, expected: &str| -> Result<()> {
        let text = render(ui, 110, 30);
        assert!(text.contains(expected), "{text}");
        drive(ui, key(KeyCode::Char('y')))
    };
    press(&mut ui, KeyCode::Char('i'));
    ui.handle(Event::Paste("# 第二篇".into()));
    drive(&mut ui, save_event())?;
    let second = snapshot(&ui);
    assert_ne!(second, document);
    assert_eq!(
        Entry::visible(&ui.library.snapshot.as_ref().unwrap().inventory, base.root).len(),
        2
    );
    drive(&mut ui, key(KeyCode::Char(',')))?;
    assert_eq!(snapshot(&ui), document);
    assert_eq!(ui.library.snapshot.as_ref().unwrap().body, revised);
    drive(&mut ui, key(KeyCode::Char('.')))?;
    assert_eq!(snapshot(&ui), second);
    press(&mut ui, KeyCode::Char('x'));
    ui.handle(Event::Paste("提取的工作".into()));
    press(&mut ui, KeyCode::Enter);
    approve(&mut ui, "确认创建工作")?;
    let s = ui.library.snapshot.as_ref().unwrap();
    assert_eq!(s.body, "# 第二篇");
    let work = s
        .inventory
        .items
        .iter()
        .find(|w| w.title == "提取的工作")
        .unwrap()
        .id;
    assert!(
        s.inventory
            .relations
            .iter()
            .any(|r| r.source == work && r.target == second)
    );
    press(&mut ui, KeyCode::Char('w'));
    assert!(render(&ui, 110, 16).contains("提取的工作"));
    press(&mut ui, KeyCode::Enter);
    assert_eq!(ui.page, Page::Items);
    assert_eq!(ui.focus(), Some(work));
    assert!(ui.inspect);
    drive(&mut ui, key(KeyCode::Char('z')))?;
    let sources = render(&ui, 110, 16);
    assert!(
        sources.contains("工作原文") && sources.contains(&second.to_string()),
        "{sources}"
    );
    drive(&mut ui, key(KeyCode::Enter))?;
    assert_eq!(snapshot(&ui), second);
    press(&mut ui, KeyCode::Char('X'));
    assert_eq!(
        ui.library.snapshot.as_ref().unwrap().target,
        Target::Directory
    );
    drive(&mut ui, key(KeyCode::Char('J')))?;
    let day = Period::new(Scale::Day, date)?;
    press(&mut ui, KeyCode::Char('u'));
    let overview = render(&ui, 100, 24);
    assert!(
        overview.contains("仅关联本期记录") && overview.contains("提取的工作"),
        "{overview}"
    );
    press(&mut ui, KeyCode::Esc);
    for (sheet, text, shortcut) in [
        (Sheet::Plan, "当日计划", 'p'),
        (Sheet::Review, "当日复盘", 'r'),
    ] {
        drive(&mut ui, key(KeyCode::Char(shortcut)))?;
        assert!(ui.library.editing());
        ui.handle(Event::Paste(text.into()));
        drive(
            &mut ui,
            Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)),
        )?;
        assert_eq!(snapshot(&ui), day.id(base.root, sheet));
        assert_eq!(ui.library.snapshot.as_ref().unwrap().body, text);
    }
    drive(&mut ui, key(KeyCode::Tab))?;
    drive(&mut ui, key(KeyCode::Char('2')))?;
    drive(&mut ui, key(KeyCode::Char('h')))?;
    drive(&mut ui, key(KeyCode::Tab))?;
    let monday = "2026-12-07".parse()?;
    assert_eq!(ui.desk.view.date, date);
    assert_eq!(ui.desk.pinned_date(), Some(date));
    let plan = ui.library.snapshot.as_ref().unwrap();
    assert_eq!(
        plan.target,
        Target::Journal(Period::new(Scale::Week, monday)?, Sheet::Plan)
    );
    assert!(plan.body.is_empty());
    // Changing scale follows the journal anchor, never the board date.
    drive(&mut ui, key(KeyCode::Char('1')))?;
    assert_eq!(
        ui.library.snapshot.as_ref().unwrap().target,
        Target::Journal(Period::new(Scale::Day, monday)?, Sheet::Plan)
    );
    press(&mut ui, KeyCode::Char('i'));
    let manage::Purpose::Entry(entry) = ui.library.purpose else {
        panic!("expected a daily record")
    };
    assert_eq!(entry.period.start, monday);
    press(&mut ui, KeyCode::Esc);
    drive(&mut ui, key(KeyCode::Char('2')))?;
    drive(&mut ui, key(KeyCode::Char('t')))?;
    assert_eq!(ui.desk.pinned_date(), None);
    assert_eq!(ui.library.anchor, None);
    assert_eq!(
        ui.library.snapshot.as_ref().unwrap().target,
        Target::Journal(Period::new(Scale::Week, ui.desk.view.date)?, Sheet::Plan)
    );
    drive(&mut ui, key(KeyCode::Char('L')))?;
    press(&mut ui, KeyCode::Char('n'));
    ui.handle(Event::Paste("协作组".into()));
    drive(&mut ui, key(KeyCode::Enter))?;
    let child = ui
        .library
        .snapshot
        .as_ref()
        .unwrap()
        .inventory
        .scopes
        .iter()
        .find(|s| s.name == "协作组")
        .unwrap()
        .id;
    press(&mut ui, KeyCode::Char('+'));
    ui.handle(Event::Paste("提取的工作".into()));
    press(&mut ui, KeyCode::Enter);
    approve(&mut ui, "确认收录")?;
    let member = Member {
        scope: base.root,
        item: work,
    };
    assert!(
        ui.library
            .snapshot
            .as_ref()
            .unwrap()
            .inventory
            .members
            .contains(&member)
    );
    press(&mut ui, KeyCode::Char('-'));
    approve(&mut ui, "确认移出")?;
    assert!(
        !ui.library
            .snapshot
            .as_ref()
            .unwrap()
            .inventory
            .members
            .contains(&member)
    );

    press(&mut ui, KeyCode::Char('a'));
    let archived = "# 归档\n[[独立手账]]\n~~~\n[[代码示例]]\n~~~";
    ui.handle(Event::Paste(archived.into()));
    drive(&mut ui, save_event())?;
    let archive = snapshot(&ui);
    press(&mut ui, KeyCode::Char('g'));
    let links = render(&ui, 100, 15);
    assert!(
        links.contains("→ 引用")
            && links.contains(&document.to_string())
            && !links.contains("代码示例"),
        "{links}"
    );
    drive(&mut ui, key(KeyCode::Enter))?;
    assert_eq!(snapshot(&ui), document);
    let travel = |key| Event::Key(KeyEvent::new(key, KeyModifiers::ALT));
    drive(&mut ui, travel(KeyCode::Left))?;
    assert_eq!(snapshot(&ui), archive);
    assert!(render(&ui, 100, 15).contains("→ 引用"));
    drive(&mut ui, travel(KeyCode::Right))?;
    assert_eq!(snapshot(&ui), document);
    assert!(!ui.library.editing());
    press(&mut ui, KeyCode::Char('g'));
    assert!(render(&ui, 100, 15).contains("← 提及"));
    drive(&mut ui, key(KeyCode::Enter))?;
    assert_eq!(snapshot(&ui), archive);
    for (switch, id, text) in [('[', document, "第一份草稿"), (']', archive, "第二份草稿")]
    {
        drive(&mut ui, key(KeyCode::Char(switch)))?;
        assert_eq!(snapshot(&ui), id);
        press(&mut ui, KeyCode::Char('e'));
        ui.handle(Event::Paste(text.into()));
        ui.handle(park_event());
    }
    assert_eq!(ui.library.tray.count(), 2);
    assert_eq!(press(&mut ui, KeyCode::Char('q')), Action::Draw);
    press(&mut ui, KeyCode::Char('D'));
    press(&mut ui, KeyCode::Up);
    drive(&mut ui, key(KeyCode::Enter))?;
    assert_eq!(snapshot(&ui), document);
    assert_eq!(
        ui.library.editor.as_ref().unwrap().text,
        format!("{revised}第一份草稿")
    );
    press(&mut ui, KeyCode::Esc);
    press(&mut ui, KeyCode::Esc);
    assert_eq!(ui.library.tray.count(), 1);
    press(&mut ui, KeyCode::Char('D'));
    drive(&mut ui, key(KeyCode::Enter))?;
    assert_eq!(snapshot(&ui), archive);
    assert_eq!(
        ui.library.editor.as_ref().unwrap().text,
        format!("{archived}第二份草稿")
    );
    press(&mut ui, KeyCode::Esc);
    press(&mut ui, KeyCode::Esc);
    assert!(!ui.library.unsaved());
    for (text, linked) in [("确认关联说明", true), ("确认解除说明", false)] {
        press(&mut ui, KeyCode::Char('v'));
        approve(&mut ui, text)?;
        assert_eq!(
            ui.library
                .snapshot
                .as_ref()
                .unwrap()
                .inventory
                .relations
                .iter()
                .any(|r| r.source == base.root && r.target == archive),
            linked
        );
    }
    press(&mut ui, KeyCode::Char('M'));
    press(&mut ui, KeyCode::Enter);
    approve(&mut ui, "确认移动")?;
    assert_eq!(
        directory::home(&ui.library.snapshot.as_ref().unwrap().inventory, archive),
        Some(child)
    );
    assert!(ui.desk.messages.is_empty());
    drop(commands);
    worker.join().unwrap();
    drop(done);
    server.join().unwrap()?;

    let saved = Workspace::open(&paths.vault_root())?;
    assert_eq!(saved.read(document, None)?, revised.as_bytes());
    assert_eq!(saved.read(second, None)?, "# 第二篇".as_bytes());
    assert_eq!(saved.read(archive, None)?, archived.as_bytes());
    assert_eq!(saved.head().seq, base.seq + 13);
    Ok(())
}

fn document_ui(text: &str) -> (Ui, Id) {
    let mut ui = journal();
    ui.page = Page::Library;
    let s = ui.library.snapshot.as_mut().unwrap();
    let id = Id::new_v4();
    s.inventory.resources.push(Resource {
        id,
        home: s.scope,
        rev: 1,
        revision: Id::new_v4(),
        media: "text/markdown".to_string(),
        hash: String::new(),
        len: text.len() as u64,
    });
    s.inventory.labels.insert(id, "原稿".to_owned());
    s.target = Target::Object(id);
    s.body = text.into();
    ui.library.tabs.refresh(s);
    ui.library.shelves.restore(&ui.desk);
    ui.library.references.observe(s);
    (ui, id)
}

#[test]
fn read_only_excerpts_preserve_whitespace_and_cannot_start_a_write() {
    use KeyCode::*;
    let (mut ui, _) = document_ui("原稿  \n\n第二行");
    ui.library.snapshot.as_mut().unwrap().inventory.editable = false;
    for code in [Char('y'), Char(' '), Down, Down, Right] {
        assert_eq!(press(&mut ui, code), Action::Draw);
    }
    let Some(manage::Dialog::Excerpt(picker)) = &ui.library.dialog else {
        panic!("expected selection")
    };
    assert_eq!(picker.selected(), "原稿  \n\n第");
    let copy = Event::Key(KeyEvent::new(Char('y'), KeyModifiers::CONTROL));
    assert_eq!(ui.handle(copy.clone()), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("复制"));
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    assert!(ui.library.editor.is_none());
    assert!(ui.error.as_ref().unwrap().contains("仅支持复制"));
    std::sync::Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    assert_eq!(ui.handle(copy), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("工作区已变化"));
}

#[test]
fn day_journal_opens_its_week_only_on_explicit_request() {
    let mut ui = journal();
    let date = ui.desk.view.date;
    let previous = date.pred_opt().unwrap();
    ui.library.snapshot.as_mut().unwrap().target =
        Target::Journal(Period::new(Scale::Day, previous).unwrap(), Sheet::Review);
    let action = press(&mut ui, KeyCode::Char('G'));
    assert_eq!(
        action,
        Action::control(super::super::DeskAction::Day(Some(previous)))
    );
    assert_eq!(ui.desk.view.date, date);
    let mut ui = journal();
    ui.library.snapshot.as_mut().unwrap().target = Target::Journal(
        Period::new(Scale::Month, date).unwrap().step(-1).unwrap(),
        Sheet::Review,
    );
    assert_eq!(press(&mut ui, KeyCode::Char('G')), Action::Draw);
    assert_eq!(ui.page, Page::Week);
    assert_eq!(ui.desk.view.date, date);
}

#[test]
fn copies_saved_text_and_ids_but_only_the_owners_draft_survives_a_revision_change() {
    use KeyCode::*;
    let body = "# 原文\n空行  \n\n";
    let (mut ui, id) = document_ui(body);
    let rev = ui.library.snapshot.as_ref().unwrap().inventory.resources[0].revision;
    assert_eq!(copy_value(&ui, true).unwrap(), format!("{id}\n{rev}"));
    assert_eq!(copy_value(&ui, false).unwrap(), body);
    for modifier in [KeyModifiers::CONTROL, KeyModifiers::ALT] {
        assert_eq!(
            ui.handle(Event::Key(KeyEvent::new(Char('y'), modifier))),
            Action::Draw
        );
        assert!(ui.error.as_ref().unwrap().contains("复制"));
    }
    press(&mut ui, Char('e'));
    ui.handle(Event::Paste("新内容".into()));
    std::sync::Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    receive(&mut ui, None);
    assert_eq!(copy_value(&ui, false).unwrap(), format!("{body}新内容"));
    assert!(copy_value(&ui, true).is_err());
    assert_eq!(
        ui.handle(Event::Key(KeyEvent::new(Char('y'), KeyModifiers::CONTROL))),
        Action::Draw
    );
    assert!(ui.error.as_ref().unwrap().contains("复制"));
    assert_eq!(copy_value(&ui, false).unwrap(), format!("{body}新内容"));
    ui.library.snapshot.as_mut().unwrap().identity.0 = Id::new_v4();
    assert!(copy_value(&ui, false).is_err());
}

#[test]
fn headings_skip_code_and_the_excerpt_keeps_character_boundaries_and_source_revision() {
    use KeyCode::*;
    let text = "# 首章\r\n前言\r\n~~~md\r\n## 代码行\r\n~~~\r\n正文\r\n## 末章\r\n作品🌱示例\r\n更多\r\n尾\r\n尾\r\n尾\r\n尾\r\n尾\r\n尾";
    let (mut ui, id) = document_ui(text);
    let rev = ui.library.snapshot.as_ref().unwrap().inventory.resources[0].revision;
    render(&ui, 50, 7);
    press(&mut ui, Char('#'));
    let outline = render(&ui, 60, 10);
    assert!(
        outline.contains("首章") && outline.contains("末章") && !outline.contains("代码行"),
        "{outline}"
    );
    press(&mut ui, Down);
    press(&mut ui, Enter);
    let body = render(&ui, 50, 7);
    assert!(body.contains("末章") && !body.contains("首章"), "{body}");
    press(&mut ui, Char('y'));
    for k in [Down, Home, Right, Char(' '), Right, Right] {
        assert_eq!(press(&mut ui, k), Action::Draw);
    }
    assert!(render(&ui, 72, 10).contains("品🌱"));
    press(&mut ui, Enter);
    assert_eq!(ui.library.editor.as_ref().unwrap().text, "品🌱");
    assert!(
        matches!(ui.library.purpose,manage::Purpose::Extract{id:doc,revision} if doc==id && revision==rev)
    );
    assert_eq!(press(&mut ui, Enter), Action::Draw);
    let preview = render(&ui, 120, 16);
    assert!(
        preview.contains("确认创建工作并关联原文") && preview.contains(&rev.to_string()),
        "{preview}"
    );
    std::sync::Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
    assert_eq!(press(&mut ui, Char('y')), Action::Draw);
    assert!(ui.error.as_ref().unwrap().contains("工作区已变化"));
    assert_eq!(ui.library.snapshot.as_ref().unwrap().body, text);
}

#[test]
fn preview_replacement_and_scope_switch_retain_only_authorized_revision_positions() {
    let (mut ui, id) = document_ui(&"正文\n".repeat(55));
    let s = ui.library.snapshot.as_mut().unwrap();
    let mut first = s.inventory.resources[0].clone();
    first.id = Id::new_v4();
    let mut second = first.clone();
    second.id = Id::new_v4();
    s.inventory
        .resources
        .extend([first.clone(), second.clone()]);
    for doc in [&first, &second] {
        s.target = Target::Object(doc.id);
        ui.library.tabs.preview(doc.id);
        ui.library.tabs.refresh(s);
    }
    assert!(ui.library.tabs.viewport(Target::Object(first.id)).is_none());
    assert!(
        ui.library
            .tabs
            .viewport(Target::Object(second.id))
            .is_some()
    );
    press(&mut ui, KeyCode::Char('*'));
    let s = ui.library.snapshot.as_mut().unwrap();
    s.target = Target::Object(first.id);
    ui.library.tabs.preview(first.id);
    ui.library.tabs.refresh(s);
    assert!(
        ui.library
            .tabs
            .viewport(Target::Object(second.id))
            .is_some()
    );
    s.target = Target::Object(id);
    let mut original = ui.library.snapshot.take().unwrap();
    let initial = ui.desk.scope;
    let mut other = ui.desk.clone();
    other.scope = Id::new_v4();
    ui.library.reset(&other);
    assert!(ui.library.tabs.step(None, true).is_none());
    ui.library.reset(&ui.desk);
    assert!(ui.library.tabs.viewport(Target::Object(id)).is_some());
    ui.library.snapshot = Some(original);
    render(&ui, 50, 9);
    press(&mut ui, KeyCode::PageDown);
    render(&ui, 50, 9);
    assert!(
        ui.library
            .tabs
            .viewport(Target::Object(id))
            .unwrap()
            .first_visible_line()
            > 0
    );
    original = ui.library.snapshot.take().unwrap();
    original.inventory.resources[0].revision = Id::new_v4();
    ui.library.tabs.refresh(&original);
    assert_eq!(
        ui.library
            .tabs
            .viewport(Target::Object(id))
            .unwrap()
            .first_visible_line(),
        0
    );
    ui.library.reset(&other);
    std::sync::Arc::make_mut(&mut other.view).cursor.epoch = Id::new_v4();
    other.scope = initial;
    ui.library.reset(&other);
    assert!(ui.library.tabs.step(None, true).is_none());
}

#[test]
fn document_reference_map_excludes_unresolved_self_code_and_unauthorized_documents() {
    use KeyCode::*;
    let (mut ui, source) =
        document_ui("[[原稿]] [[同名]] [[看不见]] [[缺失]] [[引用目标]] `[[代码]]`");
    let s = ui.library.snapshot.as_mut().unwrap();
    let mut target = source;
    for title in [
        "同名",
        "同名",
        "看不见",
        "引用目标",
        "其他1",
        "其他2",
        "其他3",
        "其他4",
        "其他5",
        "其他6",
    ] {
        let mut doc = s.inventory.resources[0].clone();
        doc.id = Id::new_v4();
        if title == "看不见" {
            doc.home = Id::new_v4();
        }
        if title == "引用目标" {
            target = doc.id;
        }
        s.inventory.labels.insert(doc.id, title.into());
        s.inventory.resources.push(doc);
    }
    ui.library.references.observe(s);
    press(&mut ui, Char('g'));
    let graph = render(&ui, 122, 18);
    assert!(
        graph.contains("→ 引用")
            && graph.contains("引用 1/1")
            && graph.contains(&target.to_string())
            && !graph.contains("看不见"),
        "{graph}"
    );
    for (w, h) in [(3, 1), (24, 5), (45, 9)] {
        render(&ui, w, h);
    }
    press(&mut ui, PageDown);
    assert!(render(&ui, 110, 15).contains("图 2/2"));
    press(&mut ui, PageUp);
    press(&mut ui, Char('i'));
    assert!(render(&ui, 110, 18).contains("资料引用列表"));
    press(&mut ui, Home);
    press(&mut ui, Char('r'));
    let refs = render(&ui, 110, 20);
    assert!(
        refs.contains("? 同名") && refs.contains("未匹配，起草  缺失") && !refs.contains("代码"),
        "{refs}"
    );
    press(&mut ui, Esc);
    let s = ui.library.snapshot.as_mut().unwrap();
    s.inventory.resources[0].revision = Id::new_v4();
    s.body.clear();
    ui.library.references.observe(s);
    press(&mut ui, Char('g'));
    let revised = render(&ui, 120, 18);
    assert!(
        revised.contains("引用 0/0") && !revised.contains("→ 引用"),
        "{revised}"
    );
}

#[test]
fn citations_do_not_resolve_external_ids_in_the_current_inventory() {
    use mcbtodo_domain::workspace::{Binding, Relation, RelationKind, TargetKind};
    let mut ui = journal();
    let snapshot = ui.library.snapshot.as_mut().unwrap();
    let env = &mut snapshot.inventory;
    let source = snapshot.scope;
    let id = Id::new_v4();
    let target = Id::new_v4();
    let vault = Id::new_v4();
    env.labels.insert(target, "本地同号文档".into());
    env.relations.push(Relation {
        id,
        home: source,
        rev: 1,
        kind: RelationKind::Cites,
        source,
        target,
        binding: Some(Binding {
            vault,
            epoch: Id::new_v4(),
            kind: TargetKind::Resource,
            pin: None,
        }),
    });
    let text = directory::details(env, id);
    assert!(text.contains("跨库引用") && text.contains(&vault.to_string()));
    assert!(!text.contains("本地同号文档"));
    assert!(directory::related(env, target).is_empty());
    assert!(directory::related(env, source)[0].contains("另需授权"));
}

#[test]
fn existing_document_edits_carry_the_exact_revision_seen() {
    let mut ui = journal();
    let s = ui.library.snapshot.as_mut().unwrap();
    let id = Id::new_v4();
    let revision = Id::new_v4();
    s.target = Target::Object(id);
    s.inventory.resources.push(Resource {
        id,
        home: s.scope,
        rev: 1,
        revision,
        media: "text/plain".into(),
        hash: String::new(),
        len: 0,
    });
    let ResourceEdit::Revise {
        expected_revision, ..
    } = s.revision("已核对".into()).unwrap()
    else {
        panic!()
    };
    assert_eq!(expected_revision, Some(revision));
}
