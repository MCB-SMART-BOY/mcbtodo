#![cfg(target_os = "linux")]

use std::{
    fs,
    io::ErrorKind,
    path::Path,
    process::{Child, Command},
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use chrono::{TimeDelta, Utc};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{ErrorCode, Request, Response, request};
use uuid::Uuid;

#[path = "../../mcbtodo-daemon/tests/support/fixture.rs"]
mod fixture;

struct TempDaemon(Child);

impl Drop for TempDaemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn daemon_reloads_moved_vault_documents_and_delivers_reminders_after_repair() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let project_id = Uuid::from_u128(1);
    let reminder_id = Uuid::from_u128(2);
    let project_dir = paths.vault_root().join("projects/demo");
    let original = project_dir.join("project.md");
    let project = |title: &str| {
        format!("---\nschema: mcbtodo.project/v1\nid: {project_id}\n---\n\n# {title}\n")
    };
    fs::create_dir_all(&project_dir)?;
    fs::write(&original, project("Initial project"))?;
    let reminders = paths.vault_root().join("reminders");
    fs::create_dir_all(&reminders)?;

    let helpers = home.path().join("helpers");
    fs::create_dir(&helpers)?;
    let deliveries = home.path().join("deliveries");
    static IMAGE: OnceLock<Vec<u8>> = OnceLock::new();
    fixture::install(
        &helpers.join("notify-send"),
        include_str!("../../mcbtodo-daemon/tests/support/notify.rs"),
        &IMAGE,
    )?;
    let _daemon = TempDaemon(
        Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
            .arg("serve")
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", &helpers)
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/unused-test-bus")
            .spawn()?,
    );
    let socket = paths.socket_path();
    wait_for("daemon readiness", || {
        Ok(matches!(
            request(&socket, Request::Status),
            Ok(Response::Status(_))
        ))
    })?;
    let initial_version = watch_version(&socket)?;
    let outline = || {
        request(
            &socket,
            Request::Outline {
                timezone: "UTC".into(),
            },
        )
    };
    let inbox = || request(&socket, Request::ListReminderNotifications { before: None });

    fs::write(&original, "invalid Markdown")?;
    wait_for("invalid edit to invalidate IPC projections", || {
        Ok(watch_version(&socket)? != initial_version)
    })?;
    assert!(matches!(
        outline()?,
        Response::Error {
            code: ErrorCode::Internal,
            ..
        }
    ));
    let invalid_version = watch_version(&socket)?;
    let at = (Utc::now() - TimeDelta::minutes(1)).to_rfc3339();
    fs::write(
        reminders.join("due.md"),
        format!(
            "---\nschema: mcbtodo.reminder/v1\nid: {reminder_id}\nschedule:\n  kind: once\n  at:\n    value: '{at}'\n    timezone: UTC\n---\n\n# Repaired reminder\n"
        ),
    )?;
    wait_for("reminder edit while the Vault remains invalid", || {
        Ok(watch_version(&socket)? != invalid_version)
    })?;
    let Response::ReminderNotifications(page) = inbox()? else {
        bail!("expected reminder notifications");
    };
    assert!(page.notifications.is_empty());
    assert!(!deliveries.exists());

    let before_repair = watch_version(&socket)?;
    let moved_dir = project_dir.with_file_name("moved");
    let moved = moved_dir.join("project.md");
    fs::rename(project_dir, moved_dir)?;
    fs::write(&moved, project("Repaired project"))?;
    wait_for(
        "repaired snapshot to reach the notification sink",
        || match fs::read_to_string(&deliveries) {
            Ok(contents) => Ok(contents.ends_with('\n')),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        },
    )?;
    assert_ne!(watch_version(&socket)?, before_repair);
    assert_eq!(
        fs::read_to_string(deliveries)?,
        "Reminder|Repaired reminder\n"
    );
    let Response::ReminderNotifications(page) = inbox()? else {
        bail!("expected reminder notifications");
    };
    assert_eq!(page.notifications.len(), 1);
    assert_eq!(page.notifications[0].reminder_id, reminder_id);
    assert_eq!(
        request(&socket, Request::DocumentSource { id: project_id })?,
        Response::DocumentSource {
            unix_path: moved.as_os_str().as_encoded_bytes().to_vec(),
        }
    );

    let repaired_version = watch_version(&socket)?;
    fs::write(moved, project("Edited after move"))?;
    wait_for("watcher to observe edits in the moved directory", || {
        Ok(watch_version(&socket)? != repaired_version)
    })?;
    let Response::Outline { items, .. } = outline()? else {
        bail!("expected recovered outline");
    };
    assert_eq!(items[0].title, "Edited after move");
    Ok(())
}

fn watch_version(socket: &Path) -> Result<Uuid> {
    let Response::VaultWatch(status) = request(socket, Request::VaultWatch)? else {
        bail!("expected VaultWatch response");
    };
    ensure!(status.watching, "Vault watcher is unavailable");
    Ok(status.version)
}

fn wait_for(label: &str, mut condition: impl FnMut() -> Result<bool>) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition()? {
        ensure!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}
