//! Build for the Android target, then run on a dedicated device under a
//! writable test directory. All files, including selections, live in tempdirs.
#![cfg(target_os = "android")]

use anyhow::{Context, Result};
use chrono_tz::UTC;
use mcbtodo_android_owner::open_or_create as open;
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_client::{
    Assignment, ClientError, Credentials, Performer, RunStatus, RunUpdate, Utc,
    desk::{Desk, DeskAction, ScopeRight, WriteStatus},
    host::{self, WorkspacePaths},
    model::WorkItemStatus,
    preferences::Preference,
};
use mcbtodo_domain::{
    Id,
    workspace::{
        Action,
        service::{Command, FailureCode, FailureReason, Reply},
    },
};
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{Access, Attached, ExchangeError, Failure, request_id, request_typed},
};
use std::{fs, sync::mpsc, time::Duration};

fn device() -> Result<(tempfile::TempDir, WorkspacePaths)> {
    let tmp = tempfile::tempdir_in(std::env::current_dir()?)?;
    let paths = WorkspacePaths::from_home(tmp.path().canonicalize()?);
    Ok((tmp, paths))
}

#[test]
fn backup_uses_the_live_owner_and_restores_only_the_captured_work() -> Result<()> {
    use mcbtodo_android_owner::handoff;
    use serde_json::{Value, json};

    let (_first, paths) = device()?;
    let mut desk = open(&paths, paths.vault_root(), UTC)?;
    let home = paths.home_dir();
    let backup = || serde_json::from_str::<Value>(&handoff(home, r#"{"op":"backup"}"#));
    desk.execute(DeskAction::Add("已入快照".into()))?;
    let captured = desk.view.cursor.clone();
    let journal = paths.state_dir().join("desktop-daily-other-window");
    paths.write_state_file(&journal, b"unresolved\n")?;
    assert_eq!(
        backup()?,
        json!({"ok":false, "stage":"ledger", "code":"pending"})
    );
    assert!(!home.join("workspace.out.tar").exists());
    paths.write_state_file(&journal, b"")?;
    let result = backup()?;
    assert_eq!(result["ok"], true);
    assert_eq!(result["count"], 1);
    desk.execute(DeskAction::Add("之后的新工作".into()))?;
    assert_eq!(desk.view.rows.len(), 2);

    let (_second, target) = device()?;
    let files = target.home_dir();
    fs::copy(
        home.join("workspace.out.tar"),
        files.join("workspace.in.tar"),
    )?;
    let review: Value = serde_json::from_str(&handoff(files, r#"{"op":"import","pending":null}"#))?;
    assert_eq!(review["status"], "review");
    assert_eq!(review["sha256"], result["sha256"]);
    assert!(!target.vault_root().exists());
    let confirm = json!({"op":"confirm", "pending":null, "token":review["token"]});
    let ready: Value = serde_json::from_str(&handoff(files, &confirm.to_string()))?;
    assert_eq!(ready["status"], "ready");
    let restored = open(&target, target.vault_root(), UTC)?;
    assert_eq!(restored.view.cursor.root, captured.root);
    assert_ne!(restored.view.cursor.epoch, captured.epoch);
    assert_eq!(restored.view.rows.len(), 1);
    assert_eq!(restored.view.rows[0].item.title, "已入快照");
    drop(desk);
    fs::remove_file(home.join("workspace.out.tar"))?;
    assert_eq!(
        backup()?,
        json!({"ok":false, "stage":"owner", "code":"owner_unavailable"})
    );
    assert!(!home.join("workspace.out.tar").exists());
    Ok(())
}

// Submit execution records over the same SDK as a worker. The Agent is a
// fixture label only. This exercises neither a model nor a child process.
fn record_delivery(desk: &mut Desk, title: &str) -> Result<Id> {
    desk.execute(DeskAction::Add(title.into()))?;
    let item = desk
        .view
        .rows
        .iter()
        .find(|r| r.item.title == title)
        .context("work missing from the selected scope")?
        .item
        .id;
    let executor = Performer::Agent("fixture".into());
    desk.assign_work(
        item,
        Assignment {
            executor: Some(executor.clone()),
            ..Default::default()
        },
    )?;
    let run = Id::new_v4();
    desk.update_runs(vec![RunUpdate::Start {
        item,
        run,
        executor,
        at: Utc::now(),
    }])?;
    desk.update_runs(vec![RunUpdate::Finish {
        item,
        run,
        at: Utc::now(),
        success: true,
        result: format!("交付 · {title}"),
    }])?;
    desk.update_runs(vec![RunUpdate::Review {
        item,
        run,
        approve: true,
        feedback: "已核对".into(),
    }])?;
    Ok(item)
}

fn enter_child(desk: &mut Desk) -> Result<Id> {
    let id = Id::new_v4();
    desk.manage(vec![Action::Scope {
        id,
        home: desk.scope,
        name: "独立范围".into(),
        project: None,
    }])?;
    desk.enter_scope(id)?;
    Ok(id)
}

#[test]
fn owner_history_spans_scopes_after_reassignment_and_reopen() -> Result<()> {
    let (_home, paths) = device()?;
    let root = paths.vault_root();
    let mut desk = open(&paths, root.clone(), UTC)?;
    let first = record_delivery(&mut desk, "根范围工作")?;
    desk.assign_work(
        first,
        Assignment {
            executor: Some(Performer::Me),
            ..Default::default()
        },
    )?;
    desk.execute(DeskAction::Focus(first))?;
    desk.execute(DeskAction::Done)?;
    let child = enter_child(&mut desk)?;
    desk.execute(DeskAction::Add("仅指派，尚未执行".into()))?;
    let unstarted = desk.view.rows[0].item.id;
    desk.assign_work(
        unstarted,
        Assignment {
            executor: Some(Performer::Agent("fixture".into())),
            ..Default::default()
        },
    )?;
    let second = record_delivery(&mut desk, "独立工作")?;
    assert!(!desk.view.rows.iter().any(|r| r.item.id == first));
    let history = desk.background_rows()?;
    assert_eq!(history.len(), 2);
    let completed = &history
        .iter()
        .find(|r| r.item.id == first)
        .context("missing root work")?
        .item;
    assert_eq!(completed.status, WorkItemStatus::Completed);
    assert_eq!(completed.execution.assignment.executor, Some(Performer::Me));
    assert_eq!(completed.execution.runs[0].status, RunStatus::Approved);
    assert!(
        history
            .iter()
            .any(|r| r.item.id == second && r.item.home == child)
    );
    drop(desk);
    let reopened = open(&paths, root, UTC)?;
    let history = reopened.background_rows()?;
    assert_eq!(history.len(), 2);
    let saved = history
        .iter()
        .find(|r| r.item.id == second)
        .context("missing child work")?;
    assert_eq!(saved.item.execution.runs[0].result, "交付 · 独立工作");
    Ok(())
}

#[test]
fn unscoped_history_request_obeys_member_ticket_and_revocation() -> Result<()> {
    let (_home, paths) = device()?;
    let root = paths.vault_root();
    let mut desk = open(&paths, root.clone(), UTC)?;
    let visible = record_delivery(&mut desk, "允许查看")?;
    let child = enter_child(&mut desk)?;
    record_delivery(&mut desk, "其他范围")?;
    let client = host::connect(&paths, Some(&root), Credentials::from_env()?)?;
    let mut owner = client.session(None)?.workspace();
    let user = owner.add_user("只读成员".into())?;
    owner.grant(user.id, [ScopeRight::Read].into(), None)?;
    let path = paths.state_dir().join("reader");
    let ticket = owner.open_session(user.id, &path)?;
    let access = Access::from_file(&path, "sdk")?;
    // Send the same unscoped Board as background_rows uses for the owner.
    // At the protocol boundary the member must still see only their own scope.
    let board = || Command::Board {
        calendar: true,
        timezone: UTC.name().into(),
        date: Some(desk.view.date),
        since: None,
    };
    let request = |command| {
        request_typed(
            &paths.socket_path(),
            &root,
            Some(&desk.view.cursor),
            &access,
            &command,
            Duration::from_secs(5),
        )
    };
    let Reply::Board(update) = request(board())? else {
        anyhow::bail!("expected board")
    };
    assert_eq!(update.view.rows.len(), 1);
    assert_eq!(update.view.rows[0].item.id, visible);
    assert!(matches!(
        request(Command::Scoped { scope: child, operation: Box::new(board()) }),
        Err(ExchangeError::Rejected(e)) if e.code == FailureCode::PermissionDenied
    ));
    owner.close_session(ticket.id)?;
    assert!(matches!(
        request(board()),
        Err(ExchangeError::Rejected(e)) if e.code == FailureCode::Authentication
    ));
    assert_eq!(desk.background_rows()?.len(), 2);
    Ok(())
}

#[test]
fn restart_checks_only_the_original_receipt_even_when_it_is_missing() -> Result<()> {
    #[derive(Debug, PartialEq)]
    enum Trace {
        Write(Id),
        Lookup(Id),
    }
    for committed in [true, false] {
        let (_home, paths) = device()?;
        let root = paths.vault_root();
        let initial = open(&paths, root.clone(), UTC)?.view.cursor.clone();
        let (tx, rx) = mpsc::channel();
        // Keep the real SDK ledger, protocol, admission and SQLite store. Only
        // the first write gets an uncertain outcome, either side of admission.
        // Trace the requests as well as the rows: replaying the same request
        // ID could otherwise go unnoticed because writes are idempotent.
        let observed_open = |inject: bool| -> Result<Desk> {
            let tx = tx.clone();
            let _owner = Attached::start_in_process(&paths.socket_path(), &root, move |dir| {
                let error = |_: anyhow::Error| {
                    ProtocolError::WorkspaceFailure(Failure::rejected(
                        FailureCode::Unavailable,
                        None,
                    ))
                };
                let store = Workspace::open(dir).map_err(error)?;
                let identity = (store.head().root, store.head().epoch);
                let mut resident = Resident::new(store, 64).map_err(error)?;
                let mut fail_next = inject;
                Ok((identity, move |caller, command| {
                    let op = match &command {
                        Command::Scoped { operation, .. } => operation.as_ref(),
                        other => other,
                    };
                    if let Some(id) = request_id(&command) {
                        if matches!(op, Command::Receipt { .. }) {
                            tx.send(Trace::Lookup(id)).unwrap();
                        } else {
                            tx.send(Trace::Write(id)).unwrap();
                            if std::mem::take(&mut fail_next) {
                                if committed {
                                    assert!(matches!(
                                        resident.handle_as(caller, command),
                                        Ok(Reply::Receipt(_))
                                    ));
                                }
                                return Some(Err((None, None)));
                            }
                        }
                    }
                    let result = resident.handle_as(caller, command);
                    (!resident.uncertain()).then(|| {
                        result.map_err(|e| {
                            (
                                e.downcast_ref::<FailureCode>().copied(),
                                e.downcast_ref::<FailureReason>().copied(),
                            )
                        })
                    })
                }))
            })?;
            open(&paths, root.clone(), UTC)
        };
        let mut first = observed_open(true)?;
        first.execute(DeskAction::Add("核对原请求".into()))?;
        let pending = first.pending_write().context("missing pending write")?;
        let id = Id::parse_str(&pending.id().to_string())?;
        drop(first);
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), [Trace::Write(id)]);

        let mut reopened = observed_open(false)?;
        assert_eq!(reopened.write_status(), WriteStatus::Pending(pending));
        reopened.poll_workspace()?;
        reopened.poll_workspace()?;
        let trace = rx.try_iter().collect::<Vec<_>>();
        if committed {
            assert_eq!(trace, [Trace::Lookup(id)]);
            assert_eq!(reopened.last_acknowledged_write(), Some(pending.id()));
            assert_eq!(reopened.write_status(), WriteStatus::Ready);
            assert_eq!(reopened.view.rows.len(), 1);
            assert_eq!(reopened.view.rows[0].item.title, "核对原请求");
        } else {
            assert_eq!(trace, [Trace::Lookup(id), Trace::Lookup(id)]);
            assert_eq!(reopened.last_acknowledged_write(), None);
            assert_eq!(reopened.pending_write(), Some(pending));
            assert_eq!(reopened.view.cursor, initial);
            assert!(reopened.view.rows.is_empty());
        }
        drop(reopened);
        let final_open = open(&paths, root.clone(), UTC)?;
        assert_eq!(final_open.pending_write(), (!committed).then_some(pending));
        assert_eq!(final_open.view.rows.len(), usize::from(committed));
    }
    Ok(())
}

#[test]
fn real_desk_schedule_two_windows_and_reopen() -> Result<()> {
    let (_home, paths) = device()?;
    let root = paths.vault_root();
    let mut first = open(&paths, root.clone(), UTC)?;
    assert!(first.is_owner() && first.can_write_work());
    assert!(first.view.rows.is_empty());
    assert!(Workspace::open(&root).is_err(), "a second writer must fail");
    let connect = |device| host::connect(device, Some(&root), Credentials::from_env()?);
    assert!(connect(&paths)?.capabilities().identity().is_owner());
    let (_other, unrelated) = device()?;
    assert_eq!(connect(&unrelated).unwrap_err(), ClientError::Unavailable);
    let mut second = first.independent_view();
    let mut third = Desk::calendar(&paths, root.clone(), UTC, None, None)?;
    let name = "安卓工作台 · 核对行程";
    first.execute(DeskAction::Add(name.into()))?;
    assert_eq!(first.write_status(), WriteStatus::Ready);
    assert_eq!(first.view.rows.len(), 1);
    let id = first.view.rows[0].item.id;
    first.execute(DeskAction::Focus(id))?;
    first.execute(DeskAction::Schedule {
        start: "09:00".into(),
        end: "10:30".into(),
    })?;
    let scheduled = first.view.rows[0].item.block.context("no time block")?;
    assert_eq!((scheduled.end - scheduled.start).num_minutes(), 90);
    drop(first);
    assert!(second.poll_workspace()?);
    assert_eq!(second.view.rows[0].item.block, Some(scheduled));
    second.execute(DeskAction::Focus(id))?;
    second.execute(DeskAction::Done)?;
    assert_eq!(second.view.rows[0].item.status, WorkItemStatus::Completed);
    second.execute(DeskAction::Undo)?;
    assert_eq!(second.view.rows[0].item.status, WorkItemStatus::Todo);
    let cursor = second.view.cursor.clone();
    let pref = Preference::Device("desktop-test");
    pref.save(&paths, None, "dark")?;
    second.send("本机记录")?;
    assert!(second.conversation_warning().is_none());
    drop(second);
    assert!(third.poll_workspace()?);
    assert_eq!(third.view.cursor, cursor);
    drop(third);
    assert_eq!(connect(&paths).unwrap_err(), ClientError::Unavailable);
    let disk = Workspace::open(&root)?;
    assert_eq!(disk.head(), &cursor);
    drop(disk);
    let reopened = open(&paths, root, UTC)?;
    assert_eq!(reopened.view.cursor, cursor);
    assert_eq!(reopened.view.rows.len(), 1);
    let item = &reopened.view.rows[0].item;
    assert_eq!(
        (item.id, item.status, item.block),
        (id, WorkItemStatus::Todo, Some(scheduled))
    );
    assert_eq!(item.title, name);
    assert!(
        reopened
            .messages
            .iter()
            .any(|msg| msg.user && msg.text == "本机记录")
    );
    assert_eq!(pref.read(&paths)?.as_deref(), Some("dark"));
    Ok(())
}

#[test]
fn missing_or_damaged_selection_never_creates_a_replacement() -> Result<()> {
    let (_home, paths) = device()?;
    let root = paths.vault_root();
    let original = open(&paths, root.clone(), UTC)?.view.cursor.clone();
    let saved = paths.data_dir().join("saved");
    fs::rename(&root, &saved)?;
    assert!(open(&paths, root.clone(), UTC).is_err());
    assert!(!root.exists());
    fs::rename(saved, &root)?;
    let manifest = root.join(".mcb/manifest.toml");
    let valid = fs::read(&manifest)?;
    fs::write(&manifest, "unrecognized")?;
    assert!(open(&paths, root.clone(), UTC).is_err());
    assert_eq!(fs::read(&manifest)?, b"unrecognized");
    fs::write(&manifest, valid)?;
    assert_eq!(open(&paths, root, UTC)?.view.cursor, original);
    Ok(())
}

#[test]
fn interrupted_first_open_and_unrelated_roots_are_preserved() -> Result<()> {
    let (_home, paths) = device()?;
    let (_unrelated, other) = device()?;
    let outside = other.home_dir().join("outside");
    assert!(open(&paths, outside.clone(), UTC).is_err());
    assert!(!outside.exists());
    let root = paths.vault_root();
    fs::create_dir(&root)?;
    fs::create_dir(root.join(".mcb-init"))?;
    assert!(open(&paths, root.clone(), UTC).is_err());
    assert!(root.join(".mcb-init").is_dir());
    assert!(!root.join(".mcb").exists());
    Ok(())
}

#[test]
fn only_approved_install_or_explicit_creation_enters_the_workbench() -> Result<()> {
    use mcbtodo_android_owner::{handoff, open as existing};
    use serde_json::{Value, json};
    let (_home, paths) = device()?;
    let root = paths.vault_root();
    assert!(existing(&paths, root.clone(), UTC).is_err());
    assert!(!root.exists());
    let old = paths.home_dir().join("workspace");
    let legacy = Workspace::create(&old, "升级前")?;
    let before = legacy.head().clone();
    drop(legacy);
    assert!(open(&paths, root.clone(), UTC).is_err());
    let call = |request: Value| -> Result<Value> {
        Ok(serde_json::from_str(&handoff(
            paths.home_dir(),
            &request.to_string(),
        ))?)
    };
    let prepare = json!({"op":"prepare","pending":null});
    let review = call(prepare.clone())?;
    assert_eq!(review["status"], "review");
    assert_eq!(call(prepare.clone())?["token"], review["token"]);
    assert!(!root.exists());
    let confirm = json!({"op":"confirm","pending":null,"token":review["token"]});
    assert_eq!(call(confirm)?["status"], "ready");
    let mut desk = existing(&paths, root.clone(), UTC)?;
    assert_eq!(desk.view.cursor.root, before.root);
    assert_ne!(desk.view.cursor.epoch, before.epoch);
    desk.execute(DeskAction::Add("转入后的离线工作".into()))?;
    let id = desk.view.rows[0].item.id;
    drop(desk);
    for _ in 0..2 {
        assert_eq!(call(prepare.clone())?["status"], "ready");
        let reopened = existing(&paths, root.clone(), UTC)?;
        assert_eq!(reopened.view.rows.len(), 1);
        assert_eq!(reopened.view.rows[0].item.id, id);
    }
    assert_eq!(Workspace::open(&old)?.head(), &before);
    Ok(())
}

#[test]
fn new_workspace_choice_expires_when_a_device_journal_appears() -> Result<()> {
    let (_home, paths) = device()?;
    let fresh: serde_json::Value = serde_json::from_str(&mcbtodo_android_owner::handoff(
        paths.home_dir(),
        r#"{"op":"prepare","pending":null}"#,
    ))?;
    assert_eq!(fresh["status"], "fresh");
    let journal = paths.state_dir().join("desktop-daily-previous");
    paths.write_state_file(&journal, b"pending\n")?;
    let root = paths.vault_root();
    assert!(open(&paths, root.clone(), UTC).is_err());
    assert!(!root.exists());
    assert_eq!(fs::read(journal)?, b"pending\n");
    Ok(())
}
