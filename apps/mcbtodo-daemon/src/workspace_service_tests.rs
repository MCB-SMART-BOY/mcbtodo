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

#[test]
fn query_cache_open_rejects_aba_seed_from_different_target_and_binds_startup_seed() -> Result<()> {
    use std::os::unix::fs::symlink;

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.initialize()?;
    let id = Uuid::from_u128(0x301);
    let write_item = |vault_dir: &Path, title: &str| -> Result<()> {
        let items = vault_dir.join("work-items");
        fs::create_dir_all(&items)?;
        fs::write(
            items.join(format!("{id}.md")),
            format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\n---\n\n# {title}\n"),
        )?;
        Ok(())
    };

    let vault_a = home.path().join("vault-a");
    let vault_b = home.path().join("vault-b");
    write_item(&vault_a, "Target A")?;
    write_item(&vault_b, "Target B")?;

    let default_vault = paths.vault_root();
    fs::rename(&default_vault, home.path().join("unused-vault"))?;
    symlink(&vault_a, &default_vault)?;

    // Simulate A→B→A startup race: watcher and final logical path both resolve
    // to A, while the candidate seed was loaded from B.
    let id_a = resolve_vault_identity(&vault_a)?;
    let id_b = resolve_vault_identity(&vault_b)?;
    let watcher_a = VaultWatcher::new(&id_a.canonical)?;
    let vault_b_loaded = Arc::new(Vault::load(&id_b.canonical, chrono_tz::UTC)?);
    let cache = QueryCache::open(
        paths.clone(),
        Some(watcher_a),
        Some(id_a.clone()),
        Some((id_b, vault_b_loaded)),
    );
    let loaded = cache.snapshot(chrono_tz::UTC)?;
    assert_eq!(loaded.work_item(id).unwrap().title, "Target A");
    assert_eq!(cache.load_count(), 1);
    // Subsequent clean read hits the cache installed for A.
    let cached = cache.snapshot(chrono_tz::UTC)?;
    assert_eq!(cached.work_item(id).unwrap().title, "Target A");
    assert_eq!(cache.load_count(), 1);

    // Also verify WorkspaceService::open seeds directly from the watched target
    // and rejects seeding if that target changes before QueryCache::open.
    let service = WorkspaceService::open(paths.clone());
    let seeded = service.query_cache().snapshot(chrono_tz::UTC)?;
    assert_eq!(seeded.work_item(id).unwrap().title, "Target A");
    assert_eq!(service.query_cache().load_count(), 0);

    let watcher_a2 = VaultWatcher::new(&id_a.canonical)?;
    let stale_a = Arc::new(Vault::load(&id_a.canonical, chrono_tz::UTC)?);
    write_item(&vault_a, "Target A mutated during open")?;
    let mutated_cache = QueryCache::open(
        paths,
        Some(watcher_a2),
        Some(id_a.clone()),
        Some((id_a, stale_a)),
    );
    let fresh = mutated_cache.snapshot(chrono_tz::UTC)?;
    assert_eq!(
        fresh.work_item(id).unwrap().title,
        "Target A mutated during open"
    );
    assert_eq!(mutated_cache.load_count(), 1);
    Ok(())
}
