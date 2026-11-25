use std::{fs, thread, time::Instant};

use anyhow::ensure;

use super::*;

#[test]
fn vault_watcher_only_replaces_the_published_snapshot_after_valid_changes() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let project_dir = paths.vault_root().join("projects/demo");
    fs::create_dir_all(&project_dir)?;
    let project_path = project_dir.join("project.md");
    let project = |title: &str| {
        format!(
            "---\nschema: mcbtodo.project/v1\nid: 10000000-0000-4000-8000-000000000001\n---\n\n# {title}\n"
        )
    };
    let reminder_dir = paths.vault_root().join("reminders");
    let reminder_path = reminder_dir.join("review.md");
    let reminder = |title: &str| {
        format!(
            "---\nschema: mcbtodo.reminder/v1\nid: 20000000-0000-4000-8000-000000000001\nschedule:\n  kind: once\n  at:\n    value: '2099-11-21T09:00:00Z'\n    timezone: UTC\n---\n\n# {title}\n"
        )
    };

    fs::write(&project_path, project("Initial"))?;
    let mut workspace = WorkspaceService::open(paths);
    let initial_watch = workspace.watch_status();
    assert!(initial_watch.watching);
    workspace.tick();
    assert_eq!(workspace.watch_status(), initial_watch);
    assert_project_title(&workspace, "Initial");
    assert_eq!(workspace.reminder_snapshot(), (0, [].as_slice()));

    fs::write(&project_path, project("Updated"))?;
    await_invalidation(&mut workspace)?;
    assert_project_title(&workspace, "Updated");

    fs::create_dir_all(&reminder_dir)?;
    fs::write(&reminder_path, reminder("Initial reminder"))?;
    await_invalidation(&mut workspace)?;
    assert_eq!(workspace.reminder_snapshot().1[0].title, "Initial reminder");
    fs::write(&reminder_path, reminder("Updated reminder"))?;
    await_invalidation(&mut workspace)?;
    let valid_generation = workspace.reminder_snapshot().0;
    assert_eq!(workspace.reminder_snapshot().1[0].title, "Updated reminder");

    fs::write(&project_path, "invalid Markdown")?;
    await_invalidation(&mut workspace)?;
    assert_eq!(workspace.reminder_snapshot().0, valid_generation);
    assert_project_title(&workspace, "Updated");
    assert_eq!(workspace.reminder_snapshot().1[0].title, "Updated reminder");
    assert!(workspace.last_error.is_some());

    fs::write(&project_path, project("Repaired"))?;
    await_invalidation(&mut workspace)?;
    assert_eq!(workspace.reminder_snapshot().0, valid_generation + 1);
    assert_project_title(&workspace, "Repaired");
    assert_eq!(workspace.reminder_snapshot().1[0].title, "Updated reminder");
    assert!(workspace.last_error.is_none());
    Ok(())
}

fn assert_project_title(workspace: &WorkspaceService, title: &str) {
    let snapshot = workspace.snapshot.as_ref().expect("validated snapshot");
    assert_eq!(snapshot._vault.outline()[0].title, title);
}

fn await_invalidation(workspace: &mut WorkspaceService) -> Result<()> {
    let version = workspace.watch_status().version;
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        workspace.tick();
        let status = workspace.watch_status();
        ensure!(status.watching, "Vault watcher stopped");
        if status.version != version {
            return Ok(());
        }
        ensure!(Instant::now() < deadline, "Vault change was not published");
        thread::sleep(Duration::from_millis(10));
    }
}
