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
        workspace::{Kind, Target},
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
