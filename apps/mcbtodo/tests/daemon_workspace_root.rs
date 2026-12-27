#![cfg(all(target_os = "linux", feature = "meros-graph"))]

use std::{
    fs,
    os::unix::{fs::symlink, net::UnixStream},
    path::Path,
    process::{Child, Command as Process},
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use mcbtodo_application::workspace::Workspace;
use mcbtodo_domain::{
    Id,
    workspace::{
        Action, Request, TimeBlock,
        service::{Command, FailureCode, FailureReason, Query, Reply},
    },
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{request, request_if_running, write_command},
};

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn process(paths: &WorkspacePaths) -> Process {
    let mut cmd = Process::new(env!("CARGO_BIN_EXE_mcbtodo"));
    cmd.arg("serve").env_clear().env("HOME", paths.home_dir());
    cmd
}

fn start(paths: &WorkspacePaths, root: &Path, explicit: bool) -> Result<Daemon> {
    let mut cmd = process(paths);
    if explicit {
        cmd.arg("--vault").arg(root);
    }
    let mut daemon = Daemon(cmd.spawn()?);
    let deadline = Instant::now() + Duration::from_secs(10);
    while request_if_running(&paths.socket_path(), root, &Command::Head)?.is_none() {
        ensure!(
            daemon.0.try_wait()?.is_none(),
            "daemon exited during startup"
        );
        ensure!(Instant::now() < deadline, "timeout starting daemon");
        thread::sleep(Duration::from_millis(10));
    }
    Ok(daemon)
}

#[test]
fn single_owner_serializes_writers_and_never_opens_another_root() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = home.path().join("explicit");
    let socket = paths.socket_path();
    let base = Workspace::create(&root, "explicit")?.head().clone();
    let alias = home.path().join("alias");
    symlink(&root, &alias)?;
    let other = home.path().join("separate");
    let other_head = Workspace::create(&other, "separate")?.head().clone();
    let daemon = start(&paths, &root, true)?;
    ensure!(!paths.vault_root().exists());
    ensure!(!paths.workflow_database_path().exists());
    ensure!(Workspace::open(&root).is_err());
    assert_eq!(
        request(&socket, &alias, Command::Head)?,
        Reply::Head(base.clone())
    );
    assert!(matches!(
        request(&socket, &other, Command::Head),
        Err(ProtocolError::WorkspaceFailure(failure)) if failure.code == FailureCode::RootChanged
    ));
    // A client without even the frame header must not stop its siblings.
    let _slow = UnixStream::connect(&socket)?;
    let barrier = Barrier::new(2);
    let write = |id| {
        barrier.wait();
        request(
            &socket,
            &root,
            Command::Apply(Request {
                request_id: Id::new_v4(),
                base: base.clone(),
                actions: vec![Action::Add {
                    id,
                    home: base.root,
                    title: "one winner".into(),
                    requires: vec![],
                }],
            }),
        )
    };
    let results = thread::scope(|s| {
        let first = s.spawn(|| write(Id::new_v4()));
        [write(Id::new_v4()), first.join().unwrap()]
    });
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, Ok(Reply::Receipt(_))))
            .count(),
        1
    );
    assert!(results.iter().any(|r| matches!(r, Err(ProtocolError::WorkspaceFailure(failure)) if failure.code==FailureCode::Conflict && failure.reason==Some(FailureReason::StaleVersion))));
    drop(daemon);
    assert_eq!(Workspace::open(&root)?.snapshot()?.items.len(), 1);
    assert_eq!(Workspace::open(&other)?.head(), &other_head);
    Ok(())
}

#[test]
fn disconnected_completion_survives_restart_and_durable_consumer_catch_up() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let socket = paths.socket_path();
    let root = paths.vault_root();
    let base = Workspace::create(&root, "default")?.head().clone();
    let daemon = start(&paths, &root, false)?;
    let send = |command| request(&socket, &root, command);
    let [a, b, c, doc] = [1, 2, 3, 4].map(Id::from_u128);
    let text = "# Shared\n\n\\\"多帧 UTF-8\n".repeat(6000);
    let Reply::Receipt(setup) = send(Command::Apply(Request {
        request_id: Id::new_v4(),
        base: base.clone(),
        actions: vec![
            Action::Add {
                id: a,
                home: base.root,
                title: "draft".into(),
                requires: vec![],
            },
            Action::Add {
                id: b,
                home: base.root,
                title: "review".into(),
                requires: vec![a],
            },
            Action::Add {
                id: c,
                home: base.root,
                title: "publish".into(),
                requires: vec![b],
            },
            Action::Put {
                id: doc,
                home: base.root,
                media: "text/markdown".into(),
                text: text.clone(),
            },
        ],
    }))?
    else {
        bail!("expected creation receipt")
    };
    assert_eq!(
        send(Command::Read {
            id: doc,
            revision: None
        })?,
        Reply::Read(text)
    );
    let next = || {
        send(Command::Query {
            query: Query::Next,
            timezone: "UTC".into(),
            date: None,
            limit: None,
        })
    };
    let Reply::View(initial) = next()? else {
        bail!("expected next")
    };
    assert_eq!(
        initial.rows.iter().map(|r| r.item.id).collect::<Vec<_>>(),
        [a]
    );
    let request_id = Id::new_v4();
    let finish = Command::Apply(Request {
        request_id,
        base: setup.cursor.clone(),
        actions: vec![Action::Done { items: vec![b, a] }],
    });
    let mut lost = UnixStream::connect(&socket)?;
    write_command(&mut lost, &socket, &root, &finish)?;
    drop(lost);
    let deadline = Instant::now() + Duration::from_secs(10);
    let receipt = loop {
        if let Ok(Reply::Receipt(receipt)) = send(Command::Receipt { request_id }) {
            break receipt;
        }
        ensure!(Instant::now() < deadline, "no receipt after disconnect");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(receipt.completed, [a, b]);
    assert_eq!(receipt.unlocked, [c]);
    let changes = Command::Changes {
        base: setup.cursor,
        limit: 1,
    };
    let hot = send(changes.clone())?;
    let Reply::Status(before) = send(Command::Status)? else {
        bail!("expected status")
    };
    assert_eq!(
        (before.published, before.memory_pages, before.journal_pages),
        (2, 1, 0)
    );
    drop(daemon);
    let _daemon = start(&paths, &root, false)?;
    assert_eq!(send(finish.clone())?, Reply::Receipt(receipt.clone()));
    let Reply::View(current) = next()? else {
        bail!("expected next")
    };
    assert_eq!(
        current.rows.iter().map(|r| r.item.id).collect::<Vec<_>>(),
        [c]
    );
    let cold = send(changes)?;
    assert_eq!(cold, hot);
    let Reply::Changes(page) = cold else {
        bail!("expected change page")
    };
    assert_eq!(page.batches.len(), 1);
    assert_eq!(page.batches[0].cursor, receipt.cursor);
    let Reply::Status(after) = send(Command::Status)? else {
        bail!("expected status")
    };
    assert_eq!(
        (after.published, after.memory_pages, after.journal_pages),
        (0, 0, 1)
    );
    let Reply::Receipt(undo) = send(Command::Apply(Request {
        request_id: Id::new_v4(),
        base: receipt.cursor.clone(),
        actions: vec![Action::Undo {
            commit: receipt.commit.unwrap(),
        }],
    }))?
    else {
        bail!("expected undo")
    };
    assert_eq!(undo.reopened, [b, a]);
    assert_eq!(send(finish)?, Reply::Receipt(receipt));
    let Reply::Show(image) = send(Command::Show)? else {
        bail!("expected image")
    };
    assert_eq!(image.cursor.seq, 3);
    assert_eq!(image.events.len(), 4);
    Ok(())
}

#[test]
fn civil_day_rollover_and_lagging_calendar_recover_on_the_same_daemon() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    let base = Workspace::create(&root, "rollover")?.head().clone();
    let _daemon = start(&paths, &root, false)?;
    let send = |command| request(&paths.socket_path(), &root, command);
    let status = || -> Result<_> {
        let Reply::Status(state) = send(Command::Status)? else {
            bail!("expected status")
        };
        Ok(state)
    };
    let query = |query, date: &str| -> Result<_> {
        let Reply::View(view) = send(Command::Query {
            query,
            timezone: "Asia/Shanghai".into(),
            date: Some(date.parse()?),
            limit: None,
        })?
        else {
            bail!("expected view")
        };
        Ok(view)
    };
    let id = Id::new_v4();
    let Reply::Receipt(initial) = send(Command::Apply(Request {
        request_id: Id::new_v4(),
        base: base.clone(),
        actions: vec![
            Action::Add {
                id,
                home: base.root,
                title: "late evening".into(),
                requires: vec![],
            },
            Action::Due {
                id,
                due: Some("2026-12-19".parse()?),
            },
            Action::Schedule {
                id,
                block: Some(TimeBlock {
                    start: "2026-12-19T15:30:00Z".parse()?,
                    end: "2026-12-19T16:00:00Z".parse()?,
                }),
            },
        ],
    }))?
    else {
        bail!("expected receipt")
    };
    let today = query(Query::Today, "2026-12-19")?;
    assert_eq!(today.rows.len(), 1);
    let checkpoint = status()?;
    let tomorrow = query(Query::Today, "2026-12-20")?;
    assert!(tomorrow.rows.is_empty());
    let review = query(Query::Review, "2026-12-20")?;
    let [row] = review.rows.as_slice() else {
        bail!("expected unfinished work")
    };
    assert!(row.overdue && row.yesterday && row.unscheduled);
    assert_eq!(status()?, checkpoint);

    // Let the calendar fall beyond the in-memory window while another
    // consumer keeps up. One dirty ID survives eviction of the raw batches.
    let mut head = initial.cursor.clone();
    for n in 0..65 {
        let due = match n {
            64 => "2026-12-19",
            n if n % 2 == 0 => "2026-12-18",
            _ => "2026-12-17",
        };
        let Reply::Receipt(edited) = send(Command::Apply(Request {
            request_id: Id::new_v4(),
            base: head,
            actions: vec![
                Action::Edit {
                    id,
                    title: format!("edition {n}"),
                },
                Action::Due {
                    id,
                    due: Some(due.parse()?),
                },
            ],
        }))?
        else {
            bail!("expected receipt")
        };
        head = edited.cursor;
        let next = query(Query::Next, "2026-12-20")?;
        assert_eq!(next.cursor, head);
    }
    let current = query(Query::Review, "2026-12-20")?;
    assert_eq!(current.rows[0].item.title, "edition 64");
    assert_eq!(current.rows[0].item.due, Some("2026-12-19".parse()?));
    assert_eq!(current.cursor, head);
    let Reply::Changes(page) = send(Command::Changes {
        base: initial.cursor,
        limit: 128,
    })?
    else {
        bail!("expected page")
    };
    assert_eq!(page.batches.len(), 65);
    assert_eq!(page.batches.last().unwrap().cursor, head);
    let final_state = status()?;
    assert_eq!(final_state.journal_pages, 1);
    assert_eq!(final_state.readiness.unwrap().rebuilds, 1);
    let calendar = final_state.calendar.unwrap();
    assert_eq!(calendar.rebuilds, 1);
    assert_eq!(calendar.refreshed_items, 2);
    assert_eq!(calendar.batches, 65);
    Ok(())
}

#[test]
fn login_before_setup_and_attached_exit_leave_no_listener() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let output = process(&paths).output()?;
    assert!(output.status.success());
    assert!(!paths.data_dir().exists());
    let root = paths.vault_root();
    let head = Workspace::create(&root, "test")?.head().clone();
    let mut child = Daemon(
        process(&paths)
            .arg("--vault")
            .arg(&root)
            .arg("--attached")
            .stdin(std::process::Stdio::piped())
            .spawn()?,
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while request_if_running(&paths.socket_path(), &root, &Command::Head)?.is_none() {
        ensure!(child.0.try_wait()?.is_none() && Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    drop(child.0.stdin.take());
    loop {
        if let Some(status) = child.0.try_wait()? {
            ensure!(status.success(), "attached owner failed on EOF");
            break;
        }
        ensure!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    ensure!(!paths.socket_path().exists());
    assert_eq!(Workspace::open(&root)?.head(), &head);
    Ok(())
}

#[test]
fn interrupted_default_root_never_enters_markdown_runtime() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    paths.initialize()?;
    fs::create_dir(paths.vault_root().join(".mcb-init"))?;
    let result = process(&paths).output()?;
    assert_eq!(result.status.code(), Some(78));
    assert!(String::from_utf8(result.stderr)?.contains("unfinished workspace initialization"));
    ensure!(!paths.workflow_database_path().exists() && !paths.socket_path().exists());
    Ok(())
}

// A downstream consumer owns its transaction. Abandon the process after its
// event inserts, before the checkpoint. Replaying from a stale cursor must
// deliver the same batch even if the owner restarted and undo advanced head.
#[test]
fn external_reader_crash_before_checkpoint_replays_without_duplicate_events() -> Result<()> {
    use mcbtodo_domain::workspace::{Change, Cursor};
    use rusqlite::Connection;
    const CHILD: &str = "MCB_TEST_WORKSPACE_EVENT_READER";
    let read = |home: &Path, crash: bool| -> Result<Cursor> {
        let paths = WorkspacePaths::from_home(home.into());
        let mut consumer = Connection::open(home.join("reader.sqlite"))?;
        let saved: String = consumer.query_row("SELECT cursor FROM progress", [], |r| r.get(0))?;
        let cursor: Cursor = serde_json::from_str(&saved)?;
        let cmd = Command::Changes {
            base: cursor.clone(),
            limit: 1,
        };
        let Reply::Changes(page) = request(&paths.socket_path(), &paths.vault_root(), cmd)? else {
            bail!("expected a change page")
        };
        assert_eq!(page.base, cursor);
        let [batch] = page.batches.as_slice() else {
            bail!("expected one commit")
        };
        assert_eq!(batch.cursor.seq, cursor.seq + 1);
        let tx = consumer.transaction()?;
        let mut seen = 0;
        for change in &batch.changes {
            if let Change::Event(event) = change {
                tx.execute("INSERT INTO events VALUES (?1)", [event.id.to_string()])?;
                seen += 1;
            }
        }
        assert_eq!(seen, 2);
        if crash {
            std::process::exit(73);
        }
        tx.execute(
            "UPDATE progress SET cursor = ?1",
            [serde_json::to_string(&batch.cursor)?],
        )?;
        tx.commit()?;
        Ok(batch.cursor.clone())
    };
    if let Some(home) = std::env::var_os(CHILD) {
        read(Path::new(&home), true)?;
        bail!("reader survived the crash point")
    }
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    let mut ws = Workspace::create(&root, "reader")?;
    let base = ws.head().clone();
    let ids = [Id::from_u128(21), Id::from_u128(22)];
    let setup = ws.submit(&Request {
        request_id: Id::new_v4(),
        base: base.clone(),
        actions: ids
            .iter()
            .map(|&id| Action::Add {
                id,
                home: base.root,
                title: id.to_string(),
                requires: vec![],
            })
            .collect(),
    })?;
    drop(ws);
    let consumer = Connection::open(home.path().join("reader.sqlite"))?;
    consumer.execute_batch(
        "CREATE TABLE events(id TEXT PRIMARY KEY); CREATE TABLE progress(cursor TEXT NOT NULL);",
    )?;
    let saved = serde_json::to_string(&setup.cursor)?;
    consumer.execute("INSERT INTO progress VALUES (?1)", [&saved])?;
    let daemon = start(&paths, &root, false)?;
    let apply = |base, action| -> Result<_> {
        let cmd = Command::Apply(Request {
            request_id: Id::new_v4(),
            base,
            actions: vec![action],
        });
        let Reply::Receipt(receipt) = request(&paths.socket_path(), &root, cmd)? else {
            bail!("expected receipt")
        };
        Ok(receipt)
    };
    let done = apply(
        setup.cursor,
        Action::Done {
            items: ids.to_vec(),
        },
    )?;
    let status = Process::new(std::env::current_exe()?)
        .args([
            "--exact",
            "external_reader_crash_before_checkpoint_replays_without_duplicate_events",
        ])
        .env(CHILD, home.path())
        .status()?;
    assert_eq!(status.code(), Some(73));
    let snapshot = || {
        consumer.query_row(
            "SELECT cursor,(SELECT count(*) FROM events) FROM progress",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
    };
    assert_eq!(snapshot()?, (saved, 0));
    drop(daemon);
    let _daemon = start(&paths, &root, false)?;
    let undo = apply(
        done.cursor.clone(),
        Action::Undo {
            commit: done.commit.unwrap(),
        },
    )?;
    assert_eq!(read(home.path(), false)?, done.cursor);
    assert_eq!(snapshot()?, (serde_json::to_string(&done.cursor)?, 2));
    assert_eq!(read(home.path(), false)?, undo.cursor);
    assert_eq!(snapshot()?, (serde_json::to_string(&undo.cursor)?, 4));
    Ok(())
}

#[test]
fn single_edits_and_parallel_schedules_leave_shared_drafts_untouched() -> Result<()> {
    use mcbtodo_client::desk::Desk;
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    Workspace::create(&root, "days")?;
    let _daemon = start(&paths, &root, false)?;
    let open = || {
        Desk::open(
            &paths,
            root.clone(),
            chrono_tz::Asia::Shanghai,
            Some("2026-12-19".parse()?),
        )
    };
    let mut left = open()?;
    left.send("/add 写稿")?;
    let draft = left.focus.unwrap();
    left.send("/edit 修改稿")?;
    left.send("/time 09:00 10:00")?;
    left.send("/due 2026-12-19")?;
    assert_eq!(left.view.cursor.seq, 4);
    assert!(left.plans.is_empty());
    let mut right = open()?;
    assert!(!right.can_undo());
    assert!(right.send("/undo").is_err());
    right.send("/add 发布")?;
    let publish = right.focus.unwrap();
    left.refresh()?;
    left.send("/undo")?;
    assert!(
        left.view
            .rows
            .iter()
            .find(|r| r.item.id == draft)
            .unwrap()
            .item
            .due
            .is_none()
    );
    assert!(left.view.rows.iter().any(|r| r.item.id == publish));
    assert!(left.can_undo() && left.can_redo());
    right.refresh()?;
    right.send("/new")?;
    right.send("/edit 待定标题")?;
    let existing = right.plan.as_ref().unwrap().id;
    right.send_line("/quick time 09:30 10:30")?;
    assert!(!right.confirm);
    assert_eq!(right.plans.len(), 1);
    assert_eq!(right.plans[0].id, existing);
    left.refresh()?;
    left.focus = Some(draft);
    left.send("/time 09:15 10:15")?;
    assert!(!left.confirm);
    right.refresh()?;
    let row = right
        .view
        .rows
        .iter()
        .find(|r| r.item.id == publish)
        .unwrap();
    assert_eq!(row.item.title, "发布");
    assert_eq!(
        row.item.block.unwrap().start.to_rfc3339(),
        "2026-12-19T01:30:00+00:00"
    );
    left.refresh()?;
    left.send("/unschedule")?;
    left.send("/undo")?;
    assert!(!left.confirm);
    assert_eq!(
        left.view
            .rows
            .iter()
            .find(|r| r.item.id == draft)
            .unwrap()
            .item
            .block
            .unwrap()
            .start
            .to_rfc3339(),
        "2026-12-19T01:15:00+00:00"
    );
    left.send("/time 2026-12-20T09:00 10:00")?;
    right.refresh()?;
    right.focus = Some(draft);
    right.send_line("/quick edit 已同步")?;
    left.refresh()?;
    assert!(
        left.view
            .rows
            .iter()
            .any(|row| row.item.id == draft && row.item.title == "已同步")
    );
    assert!(
        left.send("/undo").is_err(),
        "another desk edited the same work"
    );
    Ok(())
}

#[test]
fn desk_history_is_local_to_scope_and_silent_navigation_preserves_it() -> Result<()> {
    use mcbtodo_client::desk::Desk;
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    let base = Workspace::create(&root, "scopes")?.head().clone();
    let _daemon = start(&paths, &root, false)?;
    let child = Id::new_v4();
    let parent = base.root;
    request(
        &paths.socket_path(),
        &root,
        Command::Apply(Request {
            base,
            request_id: Id::new_v4(),
            actions: vec![Action::Scope {
                id: child,
                home: parent,
                name: "写作".into(),
                project: None,
            }],
        }),
    )?;
    let mut desk = Desk::calendar(&paths, root, chrono_tz::Asia::Shanghai, None, None)?;
    desk.send("/add 根任务")?;
    let at_root = desk.history();
    desk.enter_scope(child)?;
    assert!(desk.history().is_empty());
    desk.send("/add 初稿")?;
    let a = desk.focus.unwrap();
    desk.send("/add 校稿")?;
    let b = desk.focus.unwrap();
    desk.propose_slots(&[a, b], "09:00 10:00")?;
    desk.send("/review")?;
    desk.send("/confirm")?;
    desk.propose_shift(&[a, b], 1)?;
    desk.send("/review")?;
    desk.send("/confirm")?;
    let plan = desk.plan.as_ref().unwrap().id;
    let count = desk.messages.len();
    let tomorrow = Some(desk.view.date.succ_opt().unwrap());
    desk.set_day(tomorrow)?;
    desk.select_plan(plan)?;
    assert!(desk.select_plan(Id::new_v4()).is_err());
    assert_eq!(desk.plan.as_ref().unwrap().id, plan);
    assert_eq!(desk.messages.len(), count);
    desk.send("/undo")?;
    desk.send("/confirm")?;
    assert!(desk.can_redo());
    desk.enter_scope(parent)?;
    assert_eq!(desk.history(), at_root);
    assert!(!desk.can_redo());
    assert!(desk.pinned_date().is_none());
    desk.enter_scope(child)?;
    assert_eq!(desk.pinned_date(), tomorrow);
    desk.send("/undo")?;
    assert_eq!(desk.pending_redo(), Some(false));
    let inverse = desk.plan.as_ref().unwrap();
    assert_eq!(inverse.status, mcbtodo_domain::planning::PlanStatus::Draft);
    assert_eq!(inverse.rows.len(), 2);
    assert!(desk.view.rows.iter().all(|r| r.item.block.is_some()));
    desk.send("/confirm")?;
    assert!(desk.view.rows.iter().all(|r| r.item.block.is_none()));
    desk.send("/redo")?;
    assert_eq!(desk.pending_redo(), Some(true));
    desk.send("/confirm")?;
    desk.send("/redo")?;
    assert_eq!(desk.pending_redo(), Some(true));
    desk.send("/confirm")?;
    assert!(
        desk.view
            .rows
            .iter()
            .filter(|r| [a, b].contains(&r.item.id))
            .all(|r| Some(
                r.item
                    .block
                    .unwrap()
                    .start
                    .with_timezone(&desk.zone)
                    .date_naive()
            ) == tomorrow)
    );
    Ok(())
}

#[test]
fn desk_replays_fields_and_completion_only_across_its_own_writes() -> Result<()> {
    use mcbtodo_client::desk::Desk;
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    Workspace::create(&root, "history")?;
    let _daemon = start(&paths, &root, false)?;
    let open = || {
        Desk::open(
            &paths,
            root.clone(),
            chrono_tz::Asia::Shanghai,
            Some("2026-12-19".parse()?),
        )
    };
    let mut desk = open()?;
    desk.send("/add 初稿")?;
    let old = desk.focus.unwrap();
    desk.send("/undo")?;
    assert!(desk.view.rows.is_empty());
    desk.send("/redo")?;
    assert_ne!(desk.focus.unwrap(), old);
    for cmd in [
        "/edit 二稿",
        "/due 2026-12-19",
        "/time 09:00 10:00",
        "/done",
    ] {
        desk.send(cmd)?;
    }
    for _ in 0..4 {
        assert!(desk.can_undo());
        desk.send("/undo")?;
    }
    let item = &desk.view.rows[0].item;
    assert_eq!(item.title, "初稿");
    assert!(item.due.is_none() && item.block.is_none());
    assert_eq!(desk.history().iter().filter(|h| h.undone).count(), 4);
    for _ in 0..4 {
        assert!(desk.can_redo());
        desk.send("/redo")?;
    }
    desk.send("/undo")?;
    let item = &desk.view.rows[0].item;
    assert_eq!(item.title, "二稿");
    assert!(item.due.is_some() && item.block.is_some());
    desk.send("/edit 三稿")?;
    assert!(!desk.can_redo());
    desk.send("/undo")?;
    let mut other = open()?;
    other.send("/edit 外部修改")?;
    desk.refresh()?;
    assert!(!desk.can_redo());
    assert!(desk.send("/redo").is_err());
    assert_eq!(desk.view.rows[0].item.title, "外部修改");
    Ok(())
}

#[test]
fn cli_plan_approval_and_undo_follow_the_current_team_member() -> Result<()> {
    use serde_json::{Value, json};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    Workspace::create(&root, "Review")?;
    let _daemon = start(&paths, &root, false)?;
    let invoke = |ticket: Option<&str>, args: &[&str]| {
        let mut command = Process::new(env!("CARGO_BIN_EXE_mcbtodo"));
        command
            .env_clear()
            .env("HOME", home.path())
            .env("TZ", "UTC")
            .current_dir(home.path());
        if let Some(ticket) = ticket {
            command.env("MCB_SESSION", ticket);
        }
        command.args(args).output()
    };
    let cli = |ticket: Option<&str>, args: &[&str]| -> Result<Value> {
        let out = invoke(ticket, args)?;
        assert!(out.status.success(), "{args:?}: {out:?}");
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let project = cli(None, &["workspace", "scope", "Release", "--project"])?;
    let scope = project["created"][0].as_str().unwrap();
    let role = cli(None, &["workspace", "scope", "Reviewers"])?;
    let team = role["created"][0].as_str().unwrap();
    // Keep read access on both tickets so an outgoing reviewer can still
    // inspect the same proposal. Each ticket file is named for its user.
    let reviewer = |name: &str| -> Result<Value> {
        let user = cli(None, &["user", "add", name])?;
        let id = user["id"].as_str().unwrap();
        cli(None, &["--scope", scope, "grant", id, "--rights", "read"])?;
        cli(
            None,
            &["--scope", scope, "session", "open", id, "--out", id],
        )
    };
    let alice = reviewer("Alice")?;
    let bob = reviewer("Bob")?;
    cli(
        None,
        &["team", "add", team, alice["user"].as_str().unwrap()],
    )?;
    let grant = cli(
        None,
        &[
            "--scope",
            scope,
            "team",
            "grant",
            team,
            "--rights",
            "read,decide",
        ],
    )?;
    cli(None, &["--scope", scope, "workspace", "add", "Report"])?;
    let draft = cli(
        None,
        &[
            "--scope",
            scope,
            "plan",
            "draft",
            "--due",
            "Report",
            "2030-01-02",
            "--json",
        ],
    )?;
    let id = draft["id"].as_str().unwrap();
    let show = ["plan", "show", id, "--json"];

    for (outgoing, incoming, action, status, due) in [
        (&alice, &bob, "apply", "applied", json!("2030-01-02")),
        (&bob, &alice, "undo", "undone", Value::Null),
    ] {
        let from = outgoing["user"].as_str().unwrap();
        let to = incoming["user"].as_str().unwrap();
        let review = cli(Some(from), &show)?;
        let proof = review["proof"].as_str().unwrap();
        let change = cli(None, &["team", "replace", team, from, to])?;
        assert_eq!(cli(Some(from), &show)?, review);
        assert_eq!(cli(Some(to), &show)?, review);
        let decide = ["plan", action, id, "--proof", proof, "--json"];
        let denied = || -> Result<()> {
            let out = invoke(Some(from), &decide)?;
            assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
            assert!(
                String::from_utf8_lossy(&out.stderr).starts_with("mcbtodo: permission_denied:"),
                "{out:?}"
            );
            Ok(())
        };
        denied()?;
        let decision = cli(Some(to), &decide)?;
        assert_eq!(decision["status"], status);
        // A retry is still subject to admission, even when the decision
        // already exists. It must never generate a second audit entry.
        denied()?;
        assert_eq!(cli(Some(to), &decide)?, decision);
        let after = change["cursor"]["seq"].as_u64().unwrap();
        let log = cli(None, &["audit", "--after", &after.to_string()])?;
        assert_eq!(log.as_array().unwrap().len(), 1);
        assert_eq!(log[0]["cursor"]["seq"], after + 1);
        assert_eq!(log[0]["effect"]["plan"], json!({"id":id, "status":status}));
        assert_eq!(
            log[0]["actor"],
            json!({
                "user":to, "session":incoming["id"], "scope":scope,
                "grant":grant["id"], "input":"cli"
            })
        );
        let state = cli(None, &["workspace", "show"])?;
        assert_eq!(state["items"][0]["due"], due);
    }
    Ok(())
}

#[test]
fn desk_replays_only_accepted_plan_rows_with_a_fresh_decision() -> Result<()> {
    use mcbtodo_client::desk::Desk;
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    Workspace::create(&root, "plans")?;
    let _daemon = start(&paths, &root, false)?;
    let mut desk = Desk::open(
        &paths,
        root.clone(),
        chrono_tz::Asia::Shanghai,
        Some("2026-12-19".parse()?),
    )?;
    for cmd in [
        "/add 初稿",
        "/new",
        "/time 09:00 10:00",
        "/due 2026-12-19",
        "/edit 二稿",
        "/toggle 2",
        "/review",
        "/confirm",
    ] {
        desk.send(cmd)?;
    }
    let id = desk.plan.as_ref().unwrap().id;
    assert_eq!(desk.history()[0].plan, Some(id));
    desk.send("/undo")?;
    assert!(desk.confirm && desk.view.rows[0].item.block.is_some());
    assert_eq!(desk.pending_redo(), Some(false));
    desk.send("/cancel")?;
    assert_eq!(desk.pending_redo(), None);
    assert!(!desk.can_redo());
    desk.send("/undo")?;
    desk.send("/confirm")?;
    assert!(desk.can_redo() && desk.view.rows[0].item.block.is_none());
    assert_eq!(desk.view.rows[0].item.title, "初稿");
    desk.send("/redo")?;
    let plan = desk.plan.as_ref().unwrap();
    assert!(desk.confirm && desk.view.rows[0].item.block.is_none());
    assert_ne!(plan.id, id);
    assert_eq!(plan.rows.len(), 2);
    desk.send("/confirm")?;
    assert_eq!(desk.history().len(), 2);
    assert!(!desk.can_redo());
    let item = &desk.view.rows[0].item;
    assert!(item.block.is_some() && item.due.is_none());
    assert_eq!(item.title, "二稿");
    let mut remote = Desk::calendar(&paths, root, chrono_tz::UTC, Some(desk.view.date), None)?;
    remote.send("/review")?;
    remote.send("/confirm")?;
    remote.send("/redo")?;
    assert_eq!(remote.pending_redo(), Some(true));
    remote.send("/confirm")?;
    assert_eq!(remote.view.rows[0].item.block, item.block);
    remote.send("/undo")?;
    remote.send("/confirm")?;
    desk.refresh()?;
    desk.send("/edit 其他窗口")?;
    desk.send("/undo")?;
    remote.refresh()?;
    assert!(remote.send("/redo").is_err());
    assert!(remote.view.rows[0].item.block.is_none());
    Ok(())
}

fn apply_and_undo_shared_edits(
    paths: &WorkspacePaths,
    desk: &mut mcbtodo_client::desk::Desk,
    edits: Vec<mcbtodo_domain::Edit>,
) -> Result<()> {
    use mcbtodo_domain::planning::{PlanRequest, PlanResponse};
    let draft = Command::Plan {
        timezone: "UTC".into(),
        request: PlanRequest::Draft {
            source: "test".into(),
            edits,
        },
    };
    let Reply::Plan(PlanResponse::Plan(p)) =
        request(&paths.socket_path(), &paths.vault_root(), draft)?
    else {
        bail!("expected a draft")
    };
    desk.select_plan(p.id)?;
    for cmd in ["/review", "/confirm", "/undo", "/confirm"] {
        desk.send(cmd)?;
    }
    Ok(())
}

#[test]
fn desk_undo_does_not_adopt_a_foreign_edit_through_a_dependency() -> Result<()> {
    use mcbtodo_client::desk::Desk;
    use mcbtodo_domain::Edit;
    for rename in [false, true] {
        let home = tempfile::tempdir()?;
        let paths = WorkspacePaths::from_home(home.path().into());
        let root = paths.vault_root();
        Workspace::create(&root, "dependencies")?;
        let _daemon = start(&paths, &root, false)?;
        let open = || Desk::open(&paths, root.clone(), chrono_tz::UTC, None);
        let mut desk = open()?;
        desk.send("/add A")?;
        desk.send("/add B")?;
        desk.send("/edit local")?;
        let prerequisite = desk.focus.unwrap();
        let mut other = open()?;
        other.focus = Some(prerequisite);
        other.send("/edit external")?;
        // Opening a fresh plan does not refresh the rest of this window's board.
        assert_eq!(desk.focus_title(), Some("local"));
        let mut edits = vec![Edit::Dependency {
            target: "A".into(),
            revision: None,
            prerequisite: prerequisite.to_string(),
            add: true,
        }];
        if rename {
            edits.push(Edit::Rename {
                target: prerequisite.to_string(),
                title: "approved".into(),
                revision: None,
            });
        }
        apply_and_undo_shared_edits(&paths, &mut desk, edits)?;
        assert!(desk.send("/undo").is_err(), "rename={rename}");
        assert_eq!(desk.focus_title(), Some("external"));
    }
    Ok(())
}

#[test]
fn desk_redo_rechecks_external_prerequisites_before_drafting() -> Result<()> {
    use mcbtodo_client::desk::Desk;
    use mcbtodo_domain::Edit;
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    Workspace::create(&root, "dependencies")?;
    let _daemon = start(&paths, &root, false)?;
    let open = || Desk::open(&paths, root.clone(), chrono_tz::UTC, None);
    let mut desk = open()?;
    desk.send("/add A")?;
    desk.send("/add B")?;
    let prerequisite = desk.focus.unwrap();
    // The compact board normally omits completed prerequisites.
    desk.send("/done")?;
    assert!(desk.view.rows.iter().all(|row| row.item.id != prerequisite));
    for edit in [
        Edit::Dependency {
            target: "A".into(),
            revision: None,
            prerequisite: prerequisite.to_string(),
            add: true,
        },
        Edit::Create {
            key: "new".into(),
            title: "C".into(),
            requires: vec![prerequisite.to_string()],
        },
    ] {
        apply_and_undo_shared_edits(&paths, &mut desk, vec![edit])?;
        desk.send("/redo")?;
        desk.send("/cancel")?;
        let mut other = Desk::calendar(&paths, root.clone(), chrono_tz::UTC, None, None)?;
        other.focus = Some(prerequisite);
        other.send("/edit changed")?;
        other.send("/undo")?;
        desk.refresh()?;
        let before = desk.view.cursor.clone();
        assert!(desk.send("/redo").is_err());
        assert_eq!(
            request(&paths.socket_path(), &root, Command::Head)?,
            Reply::Head(before)
        );
    }
    Ok(())
}

#[test]
fn two_live_boards_review_concurrently_then_reconnect_without_reapplying() -> Result<()> {
    use mcbtodo_client::desk::Desk;
    use mcbtodo_domain::planning::{PlanRequest, PlanStatus};
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    let base = Workspace::create(&root, "days")?.head().clone();
    let daemon = start(&paths, &root, false)?;
    let open = || {
        Desk::open(
            &paths,
            root.clone(),
            chrono_tz::Asia::Shanghai,
            Some("2026-12-19".parse()?),
        )
    };
    let mut left = open()?;
    let mut right = open()?;
    left.send("完成这件事")?;
    assert!(!right.refresh()?);
    left.send("/add 检查")?;
    let item = left.focus.unwrap();
    left.send("/new")?;
    left.send("/time 2026-12-19T09:00 10:00")?;
    left.send("/due 2026-12-19")?;
    assert!(right.refresh()?);
    assert_eq!(right.view.cursor.seq, base.seq + 3);
    assert!(right.view.rows[0].item.block.is_none());
    right.send("/review")?;
    left.send("/toggle 2")?;
    assert!(right.send("/confirm").is_err());
    right.refresh()?;
    right.send("/set 1 2026-12-19T10:00 11:00")?;
    right.send("/review")?;
    left.refresh()?;
    left.send("/add 独立工作")?;
    right.refresh()?;
    assert!(right.confirm);
    let p = right.plan.clone().unwrap();
    let retry = Command::Plan {
        timezone: "Asia/Shanghai".into(),
        request: PlanRequest::Apply {
            id: p.id,
            proof: p.proof,
        },
    };
    let socket = paths.socket_path();
    // Drop the reply to a reviewed decision. Only one sequence can be visible.
    let mut stream = UnixStream::connect(&socket)?;
    write_command(&mut stream, &socket, &root, &retry)?;
    drop(stream);
    let before = left.view.cursor.seq;
    let start_poll = Instant::now();
    while !left.refresh()? {
        ensure!(start_poll.elapsed() < Duration::from_secs(5), "no commit");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(left.view.cursor.seq, before + 1);
    assert_eq!(left.plan.as_ref().unwrap().status, PlanStatus::Applied);
    drop(daemon);
    ensure!(right.refresh().is_err());
    let _daemon = start(&paths, &root, false)?;
    request(&socket, &root, retry)?;
    assert!(right.refresh()?);
    assert!(!right.confirm);
    assert_eq!(left.view, right.view);
    let current = right.view.rows.iter().find(|r| r.item.id == item).unwrap();
    assert!(current.item.due.is_none());
    assert_eq!(
        current.item.block.unwrap().start,
        "2026-12-19T02:00:00Z".parse::<chrono::DateTime<chrono::Utc>>()?
    );
    right.send("/review")?;
    right.send("/day 2026-12-20")?;
    assert!(!right.confirm);
    assert!(right.view.rows.iter().any(|r| r.yesterday));
    right.send("/review")?;
    right.send("/confirm")?;
    assert!(left.refresh()?);
    assert!(left.view.rows.iter().all(|r| r.item.block.is_none()));
    assert_eq!(left.plan.as_ref().unwrap().status, PlanStatus::Undone);
    assert_eq!(left.view.cursor.seq, before + 2);
    assert_eq!(open()?.view, left.view);
    Ok(())
}

#[path = "daemon_workspace_root/environment.rs"]
mod environment;

#[test]
fn parallel_execution_does_not_move_focus_or_send_conversation_messages() -> Result<()> {
    use mcbtodo_client::desk::{Assignment, Desk, Performer, RunStatus, RunUpdate, WriteStatus};
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    Workspace::create(&root, "execution")?;
    let _daemon = start(&paths, &root, false)?;
    let open = || {
        Desk::open(
            &paths,
            root.clone(),
            chrono_tz::UTC,
            Some("2026-12-19".parse()?),
        )
    };
    let mut desk = open()?;
    let mut items = vec![];
    for name in ["Codex", "OpenCode"] {
        desk.send(&format!("/add {name}"))?;
        let item = desk.focus.unwrap();
        let executor = Performer::Agent(name.into());
        desk.assign_work(
            item,
            Assignment {
                executor: Some(executor.clone()),
                reviewer: Some(Performer::Me),
                observers: vec![Performer::Person("Pat".into())],
            },
        )?;
        assert_eq!(desk.write_status(), WriteStatus::Ready);
        items.push((item, Id::new_v4(), executor));
    }
    let mut other = open()?;
    let before = (desk.conversation_id(), desk.focus, desk.messages.clone());
    let seq = desk.view.cursor.seq;
    let at = chrono::Utc::now();
    let starts: Vec<_> = items
        .iter()
        .map(|(item, run, executor)| RunUpdate::Start {
            item: *item,
            run: *run,
            executor: executor.clone(),
            at,
        })
        .collect();
    desk.update_runs(starts.clone())?;
    assert_eq!(desk.write_status(), WriteStatus::Ready);
    assert_eq!(desk.view.cursor.seq, seq + 1);
    assert!(other.update_runs(starts).is_err());
    other.refresh()?;
    assert!(
        other
            .view
            .rows
            .iter()
            .all(|r| r.item.execution.runs[0].status == RunStatus::Running)
    );
    let at = chrono::Utc::now();
    desk.update_runs(
        items
            .iter()
            .map(|(item, run, _)| RunUpdate::Finish {
                item: *item,
                run: *run,
                at,
                success: true,
                result: "ready for review".into(),
            })
            .collect(),
    )?;
    assert_eq!(desk.view.cursor.seq, seq + 2);
    assert_eq!(desk.write_status(), WriteStatus::Ready);
    assert_eq!(
        (desk.conversation_id(), desk.focus, desk.messages.clone()),
        before
    );
    assert!(
        desk.view
            .rows
            .iter()
            .all(|r| r.item.execution.runs[0].status == RunStatus::PendingReview)
    );
    Ok(())
}

#[test]
fn member_directory_and_native_recording_follow_live_home_scope_access() -> Result<()> {
    use mcbtodo_application::workspace::Resident;
    use mcbtodo_client::{
        Client, Credentials, Endpoint,
        desk::{Assignment, Desk, Performer, RunStatus, RunUpdate},
    };
    use mcbtodo_domain::workspace::access::{Admin, Right};
    use mcbtodo_protocol::workspace::{Access, request_as};
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    paths.prepare_state()?;
    let root = paths.vault_root();
    let mut ws = Resident::new(Workspace::create(&root, "members")?, 8)?;
    let head = ws.status()?.head;
    let session = Id::new_v4();
    let (ticket, verifier) = Access::issue(&head, session, head.root);
    let private = paths.state_dir().join("member.ticket");
    paths.write_state_file(&private, &ticket)?;
    let Reply::User(worker) = ws.handle(Command::Admin(Admin::AddUser {
        name: "Alice".into(),
    }))?
    else {
        unreachable!()
    };
    ws.handle(Command::Admin(Admin::AddUser {
        name: "not a reader".into(),
    }))?;
    let Reply::Grant(grant) = ws.handle(Command::Admin(Admin::Grant {
        subject: mcbtodo_domain::workspace::access::Subject::User(worker.id),
        rights: [Right::Read, Right::Write].into(),
        via: None,
    }))?
    else {
        unreachable!()
    };
    ws.handle(Command::Admin(Admin::Open {
        id: session,
        user: worker.id,
        verifier,
    }))?;
    drop(ws);
    let _daemon = start(&paths, &root, false)?;
    let mut owner = Desk::open(&paths, root.clone(), chrono_tz::UTC, None)?;
    let client = Client::connect(
        Endpoint::new(paths.socket_path(), &root),
        Credentials::from_file(&private)?,
    )?;
    let alice = client.session(None)?;
    let members = owner.scope_members()?;
    assert_eq!(members.len(), 2);
    assert_eq!(alice.scope_members()?, members);
    assert!(
        members
            .iter()
            .any(|m| m.id == worker.id && m.name == "Alice" && m.can_execute && m.can_review)
    );
    assert!(alice.scope_access()?.users().is_empty());
    owner.send("/add release")?;
    let item = owner.focus.unwrap();
    let executor = Performer::Member(worker.id);
    owner.assign_work(
        item,
        Assignment {
            executor: Some(executor.clone()),
            reviewer: Some(Performer::Me),
            observers: vec![],
        },
    )?;
    let run = Id::new_v4();
    let at = chrono::Utc::now();
    let begin = RunUpdate::Start {
        item,
        run,
        executor,
        at,
    };
    assert!(owner.update_runs(vec![begin.clone()]).is_err());
    let access = Access::from_file(&private, "sdk")?;
    let record = |base: &mcbtodo_domain::workspace::Cursor, update| {
        request_as(
            &paths.socket_path(),
            &root,
            Some(base),
            &access,
            Command::Work(Request {
                actions: vec![Action::Run { update }],
                request_id: Id::new_v4(),
                base: base.clone(),
            }),
        )
    };
    let Reply::Receipt(begun) = record(&owner.view.cursor, begin)? else {
        unreachable!()
    };
    let Reply::Receipt(result) = record(
        &begun.cursor,
        RunUpdate::Finish {
            item,
            run,
            success: true,
            at,
            result: "ready".into(),
        },
    )?
    else {
        unreachable!()
    };
    let approve = RunUpdate::Review {
        item,
        run,
        approve: true,
        feedback: String::new(),
    };
    assert!(record(&result.cursor, approve.clone()).is_err());
    owner.refresh()?;
    owner.update_runs(vec![approve])?;
    let attempt = &owner.view.rows[0].item.execution.runs[0];
    assert_eq!(attempt.status, RunStatus::Approved);
    assert_eq!(attempt.started_by, worker.id);
    assert_eq!(attempt.ended_by, Some(worker.id));
    assert_eq!(attempt.reviewed_by, Some(owner.user_id()));
    request(
        &paths.socket_path(),
        &root,
        Command::Admin(Admin::Revoke { id: grant.id }),
    )?;
    assert!(alice.scope_members().is_err());
    assert_eq!(owner.scope_members()?.len(), 1);
    Ok(())
}
