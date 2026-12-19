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
        service::{Command, Query, Reply},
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
    let mut cmd = Process::new(env!("CARGO_BIN_EXE_mcbtodo-daemon"));
    cmd.env_clear().env("HOME", paths.home_dir());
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
        Err(ProtocolError::Workspace(msg)) if msg.contains("different root")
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
    assert!(results.iter().any(|r| matches!(r, Err(ProtocolError::Workspace(msg)) if msg.contains("stale workspace cursor"))));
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
fn interrupted_default_root_never_enters_markdown_runtime() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    paths.initialize()?;
    fs::create_dir(paths.vault_root().join(".mcb-init"))?;
    let result = process(&paths).output()?;
    ensure!(!result.status.success());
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
