#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::symlink,
    thread,
    time::{Duration, Instant},
};

use anyhow::Result;
use chrono_tz::UTC;
use mcbtodo_vault::{
    GRAPH_STAGE_PREFIX, Vault, VaultWatcher, WatchChange, projection::VAULT_METADATA_FILE,
};
use tempfile::tempdir;

fn wait_for_change(watcher: &mut VaultWatcher) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !watcher.changed()? {
        assert!(
            Instant::now() < deadline,
            "no notification for Vault change"
        );
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

#[test]
fn interrupted_plan_and_recovery_wake_readers_without_markdown_writes() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let mut watcher = VaultWatcher::new(root)?;
    let journal = root.join(".mcbtodo-plan.pending");
    fs::write(&journal, "unfinished")?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    assert!(Vault::load(root, UTC).is_err());
    fs::remove_file(journal)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    Vault::load(root, UTC)?;
    Ok(())
}

#[test]
fn migration_state_transitions_wake_readers_without_live_markdown() -> Result<()> {
    let temp = tempdir()?;
    let ledger = temp
        .path()
        .join(".mcbtodo-work-item-migrations/00000000-0000-0000-0000-000000000001");
    fs::create_dir_all(&ledger)?;
    let state = ledger.join("state.json");
    let mut watcher = VaultWatcher::new(temp.path())?;
    fs::write(&state, "interrupted")?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    assert!(Vault::load(temp.path(), UTC).is_err());
    fs::write(&state, r#""committed""#)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    Vault::load(temp.path(), UTC)?;
    Ok(())
}

#[test]
fn metadata_and_work_item_edits_wake_the_validator_and_allow_repair() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path();
    let metadata = root.join(VAULT_METADATA_FILE);
    let items = root.join("work-items");
    fs::create_dir(&items)?;
    let mut watcher = VaultWatcher::new(root)?;
    fs::write(
        &metadata,
        r#"{"schema":"mcbtodo.vault/v2","vault_id":"11111111-1111-4111-8111-111111111111"}"#,
    )?;
    wait_for_change(&mut watcher)?;
    assert!(Vault::load(root, UTC).is_err());
    fs::remove_file(&metadata)?;
    wait_for_change(&mut watcher)?;
    Vault::load(root, UTC)?;

    let item = items.join(".draft.md");
    fs::write(&item, "# Draft\n")?;
    wait_for_change(&mut watcher)?;
    assert!(Vault::load(root, UTC).is_err());
    fs::remove_file(item)?;
    wait_for_change(&mut watcher)?;
    Vault::load(root, UTC)?;
    Ok(())
}

#[test]
fn moved_directory_is_watched_for_misplaced_records_and_detached_on_removal() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("vault");
    let outside = temp.path().join("incoming");
    fs::create_dir(&root)?;
    fs::create_dir_all(outside.join("notes"))?;
    fs::write(outside.join("notes/readme.md"), "# Notes\n")?;
    let mut watcher = VaultWatcher::new(&root)?;

    let archive = root.join("archive");
    fs::rename(&outside, &archive)?;
    wait_for_change(&mut watcher)?;
    Vault::load(&root, UTC)?;
    fs::write(
        archive.join("notes/readme.md"),
        "---\nschema: mcbtodo.inbox-entry/v1\n---\n# Misplaced\n",
    )?;
    wait_for_change(&mut watcher)?;
    assert!(Vault::load(&root, UTC).is_err());
    fs::rename(&archive, &outside)?;
    wait_for_change(&mut watcher)?;
    Vault::load(&root, UTC)?;
    fs::remove_file(outside.join("notes/readme.md"))?;
    assert_quiet(&mut watcher)
}

fn assert_quiet(watcher: &mut VaultWatcher) -> Result<()> {
    assert!(!watcher.changed()?);
    thread::sleep(Duration::from_millis(250));
    assert!(!watcher.changed()?);
    Ok(())
}

#[test]
fn inner_links_do_not_extend_watches_and_private_writes_do_not_request_reload() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("vault");
    let stage = root.join(format!("projects/demo/{GRAPH_STAGE_PREFIX}test"));
    let outside = temp.path().join("outside");
    let alias = temp.path().join("alias");
    fs::create_dir_all(&stage)?;
    fs::create_dir(&outside)?;
    symlink(&root, &alias)?;
    symlink(&outside, root.join("external"))?;
    let mut watcher = VaultWatcher::new(&alias)?;
    fs::write(outside.join("entry.md"), "# Outside\n")?;
    fs::write(stage.join("unit.md"), "# Unpublished\n")?;
    for i in 0..256 {
        fs::write(temp.path().join(format!("outside-{i}.md")), [])?;
        let file = root.join(format!("image-{i}.jpg"));
        fs::write(&file, b"image")?;
        fs::write(&file, b"new image")?;
        fs::remove_file(&file)?;
    }
    for name in [
        ".mcbtodo-vault.lock",
        ".mcbtodo-events.sqlite3",
        ".mcbtodo-events.sqlite3-journal",
        ".mcbtodo-events.sqlite3-wal",
        ".mcbtodo-events.sqlite3-shm",
    ] {
        fs::write(root.join(name), [])?;
        fs::remove_file(root.join(name))?;
    }
    assert_quiet(&mut watcher)?;
    fs::remove_file(root.join("external"))?;
    wait_for_change(&mut watcher)?;
    symlink(&outside, root.join("external"))?;
    wait_for_change(&mut watcher)
}

#[test]
fn checking_an_inflight_barrier_retains_paths_and_rescans() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().canonicalize()?;
    let mut watcher = VaultWatcher::new(&root)?;
    if watcher.has_pending()? {
        // A filesystem with no coverage guarantee always reports a barrier.
        assert!(watcher.has_pending()?);
        return Ok(());
    }
    let a = root.join("first.md");
    let b = root.join("second.md");
    fs::write(&a, "a")?;
    assert!(watcher.has_pending()?);
    fs::write(&b, "b")?;
    assert!(watcher.has_pending()?);
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([a.clone(), b].into()))
    );
    assert!(!watcher.has_pending()?);
    fs::write(a, "edited")?;
    assert!(watcher.has_pending()?);
    fs::create_dir(root.join("inbox"))?;
    assert!(watcher.has_pending()?);
    assert!(watcher.has_pending()?);
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    assert!(!watcher.has_pending()?);
    Ok(())
}

#[test]
fn same_length_and_mtime_edits_are_visible_before_the_writer_closes() -> Result<()> {
    use std::io::Write;
    let temp = tempdir()?;
    let root = temp.path().canonicalize()?;
    let note = root.join(".draft.MD");
    fs::write(&note, "original")?;
    let earlier = fs::metadata(&note)?.modified()?;
    let mut watcher = VaultWatcher::new(&root)?;
    let mut file = fs::File::options().write(true).open(&note)?;
    file.write_all(b"modified")?;
    file.set_modified(earlier)?;
    assert_eq!(fs::metadata(&note)?.modified()?, earlier);
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([note.clone()].into()))
    );
    drop(file);
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([note].into()))
    );
    assert_eq!(watcher.drain_changes()?, None);
    Ok(())
}

#[test]
fn canonical_paths_include_both_rename_ends_and_deletions() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().canonicalize()?.join("vault");
    let alias = temp.path().join("alias");
    fs::create_dir_all(root.join("inbox"))?;
    fs::create_dir_all(root.join("notes"))?;
    symlink(&root, &alias)?;
    let from = root.join("inbox/entry.md");
    let dest = root.join("notes/.misplaced.md");
    fs::write(&from, "capture")?;
    let mut watcher = VaultWatcher::new(&alias)?;
    fs::rename(&from, &dest)?;
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([from, dest.clone()].into()))
    );
    fs::remove_file(&dest)?;
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([dest].into()))
    );
    Ok(())
}

#[test]
fn atomic_save_coalesces_with_pending_paths_and_immediate_drain_consumes_them() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().canonicalize()?;
    let note = root.join("note.md");
    let other = root.join("second.md");
    fs::write(&note, "one")?;
    let mut watcher = VaultWatcher::new(&root)?;
    let stage = root.join("save.tmp");
    fs::write(&stage, "two")?;
    fs::rename(&stage, &note)?;
    assert_eq!(watcher.changes()?, None);
    fs::write(&other, "edited")?;
    fs::write(&other, "edited again")?;
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([note, other.clone()].into()))
    );
    assert_eq!(watcher.drain_changes()?, None);
    fs::write(&other, "last")?;
    assert_eq!(watcher.changes()?, None);
    thread::sleep(Duration::from_millis(150));
    assert_eq!(watcher.changes()?, Some(WatchChange::Paths([other].into())));
    assert_eq!(watcher.drain_changes()?, None);
    Ok(())
}

#[test]
fn replacing_the_root_or_retargeting_an_alias_rebinds_watches() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().canonicalize()?.join("root");
    let old = temp.path().canonicalize()?.join("old");
    let alias = temp.path().join("link");
    fs::create_dir(&root)?;
    symlink(&root, &alias)?;
    let mut watcher = VaultWatcher::new(&alias)?;
    fs::rename(&root, &old)?;
    fs::create_dir(&root)?;
    fs::write(root.join("note.md"), "new")?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    fs::write(old.join("old.md"), "disconnected")?;
    assert_eq!(watcher.drain_changes()?, None);
    let active = root.join("note.md");
    fs::write(&active, "changed")?;
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([active].into()))
    );
    fs::remove_file(&alias)?;
    symlink(&old, &alias)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    let rebound = old.join("old.md");
    fs::write(&rebound, "updated")?;
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([rebound].into()))
    );
    Ok(())
}

#[test]
fn identity_topology_and_irregular_files_invalidate_the_whole_batch() -> Result<()> {
    use std::os::unix::net::UnixListener;
    let temp = tempdir()?;
    let root = temp.path().canonicalize()?;
    let mut watcher = VaultWatcher::new(&root)?;
    fs::write(root.join("entry.md"), "pending")?;
    assert_eq!(watcher.changes()?, None);
    fs::write(root.join(VAULT_METADATA_FILE), "new identity")?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    fs::create_dir(root.join("notes"))?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    let link = root.join("notes/note.md");
    symlink(root.join("entry.md"), &link)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    fs::remove_file(link)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    let socket = root.join("service");
    let _listener = UnixListener::bind(&socket)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    fs::remove_file(socket)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    assert_eq!(watcher.drain_changes()?, None);
    Ok(())
}

#[test]
fn hard_linked_files_cannot_produce_a_partial_batch() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("vault");
    fs::create_dir(&root)?;
    let external = temp.path().join("outside");
    fs::write(&external, "one")?;
    let mut watcher = VaultWatcher::new(&root)?;
    let link = root.join("linked.md");
    fs::hard_link(&external, &link)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    let mut existing = VaultWatcher::new(&root)?;
    fs::write(&external, "two")?;
    assert_eq!(existing.drain_changes()?, Some(WatchChange::Rescan));
    fs::remove_file(link)?;
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    assert_eq!(watcher.drain_changes()?, None);
    Ok(())
}

#[test]
fn a_burst_never_returns_a_truncated_prefix_and_watches_recover() -> Result<()> {
    use std::io::Write;
    let temp = tempdir()?;
    let root = temp.path().canonicalize()?;
    let first = root.join("a.md");
    let second = root.join("b.md");
    let mut a = fs::File::create(&first)?;
    let mut b = fs::File::create(&second)?;
    let mut watcher = VaultWatcher::new(&root)?;
    // Alternate names so inotify cannot coalesce successive MODIFY events.
    for _ in 0..2500 {
        a.write_all(b"x")?;
        b.write_all(b"x")?;
    }
    assert_eq!(watcher.drain_changes()?, Some(WatchChange::Rescan));
    a.write_all(b"y")?;
    assert_eq!(
        watcher.drain_changes()?,
        Some(WatchChange::Paths([first].into()))
    );
    Ok(())
}
