//! Opt-in exercise of the public workbench API against a compatible installed
//! core. Only a fresh temporary home is passed to setup and its attached owner.
#![cfg(all(
    feature = "host",
    feature = "interactive",
    any(target_os = "linux", target_os = "macos", windows)
))]

use anyhow::{Context, Result, ensure};
use mcbtodo_client::{
    ClientError, Credentials,
    desk::{
        Desk, DeskAction, WriteStatus,
        workspace::{Kind, Migration, Target},
    },
    host::{self, WorkspacePaths},
    model::WorkItemStatus,
    preferences::Preference,
};

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at a core implementing the current workspace contract"]
fn original_desktop_owns_one_store_across_windows_and_restarts() -> Result<()> {
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    let root = paths.home_dir().join("桌面 工作区");
    let target = Target::discover(&paths, Some(&root))?;
    assert_eq!(target.kind, Kind::Empty);
    let date = Some("2026-12-19".parse()?);
    let zone = chrono_tz::UTC;
    let (ready, desk) = target.connect(&paths, Some(zone), date, "工作室");
    let mut desk = desk.context("initial setup")?;
    assert_eq!(ready.kind, Kind::Current);
    assert!(desk.is_owner() && desk.can_write_work());
    assert!(desk.view.rows.is_empty());
    let connect = |device| host::connect(device, Some(&root), Credentials::from_env()?);
    assert!(connect(&paths)?.capabilities().identity().is_owner());
    let other = tempfile::tempdir()?;
    let unrelated = WorkspacePaths::from_home(other.path().canonicalize()?);
    assert_eq!(connect(&unrelated).unwrap_err(), ClientError::Unavailable);
    let mut second = desk.independent_view();
    #[cfg(any(target_os = "macos", windows))]
    let mut attached = Desk::calendar(&paths, root.clone(), zone, date, None)?;
    let name = "核对发行说明";
    desk.execute(DeskAction::Add(name.into()))?;
    assert_eq!(desk.write_status(), WriteStatus::Ready);
    assert_eq!(desk.view.rows.len(), 1);
    let id = desk.view.rows[0].item.id;
    desk.execute(DeskAction::Focus(id))?;
    desk.execute(DeskAction::Schedule {
        start: "09:00".into(),
        end: "10:30".into(),
    })?;
    let scheduled = desk.view.rows[0].item.block.context("no time block")?;
    assert_eq!(scheduled.start.to_rfc3339(), "2026-12-19T09:00:00+00:00");
    assert_eq!((scheduled.end - scheduled.start).num_minutes(), 90);
    drop(desk);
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
    assert!(pref.save(&paths, None, "light").is_err());
    second.send("本机记录")?;
    ensure!(second.conversation_warning().is_none());
    drop(second);
    #[cfg(any(target_os = "macos", windows))]
    {
        assert!(attached.poll_workspace()?);
        assert_eq!(attached.view.cursor, cursor);
        drop(attached);
        assert_eq!(connect(&paths).unwrap_err(), ClientError::Unavailable);
    }

    let selected = Target::discover(&paths, None)?;
    assert_eq!(selected.root, root.canonicalize()?);
    let reopened = Desk::calendar(&paths, selected.root, zone, date, None)?;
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
#[ignore = "requires MCB_RUNTIME_DIR pointing to the paired core with SQLite backup and restore"]
fn restore_keeps_the_old_selection_until_acceptance_and_reopens_the_reviewed_generation()
-> Result<()> {
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    paths.prepare_state()?;
    let original = paths.data_dir().join("restored-workspace");
    let zone = chrono_tz::UTC;
    let target = Target::discover(&paths, Some(&original))?;
    let (_, result) = target.connect(&paths, Some(zone), None, "恢复演练");
    let mut desk = result?;
    desk.execute(DeskAction::Add("保留原始任务".into()))?;
    let before = desk.view.cursor.clone();
    let item = desk.view.rows[0].item.id;
    drop(desk);

    let archive = paths.home_dir().join("私有 工作区备份");
    let output = std::process::Command::new(host::installed()?.path())
        .env("HOME", paths.home_dir())
        .env("USERPROFILE", paths.home_dir())
        .arg("--vault")
        .arg(&original)
        .arg("backup")
        .arg(&archive)
        .output()?;
    ensure!(
        output.status.success(),
        "backup: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let target = Target::discover(&paths, Some(&archive))?;
    assert_eq!(target.kind, Kind::Backup);
    let plan = Migration::plan(&target, &paths)?;
    assert_eq!(
        plan.destination(),
        paths.data_dir().join("restored-workspace-2")
    );
    assert!(plan.backup().is_none());
    let prepared = plan.prepare(&paths, None)?;
    assert_eq!(prepared.review().source, before);
    assert_eq!(Target::discover(&paths, None)?.root, original);
    let head = prepared.review().head.clone();
    assert_eq!(head.root, before.root);
    assert_ne!(head.epoch, before.epoch);
    let desk = prepared.connect(&paths, zone, None)?;
    assert_eq!(desk.view.cursor, head);
    assert!(desk.is_owner() && desk.session_id().is_none());
    assert_eq!(desk.view.rows[0].item.id, item);
    let selected = Target::discover(&paths, None)?;
    assert_eq!(selected.root, plan.destination().canonicalize()?);
    drop((desk, prepared));
    let reopened = Desk::calendar(&paths, selected.root, zone, None, None)?;
    assert_eq!(reopened.view.cursor, head);
    assert_eq!(reopened.view.rows[0].item.id, item);
    Ok(())
}
