use super::*;
#[cfg(unix)]
use std::os::unix::fs::symlink;

#[cfg(unix)]
#[test]
fn destination_never_reuses_a_directory_or_dangling_link() -> Result<()> {
    let home = tempfile::tempdir()?;
    let root = home.path().join("upgraded-workspace");
    assert_eq!(destination(root.clone())?, root);
    fs::create_dir(&root)?;
    symlink(
        home.path().join("missing"),
        home.path().join("upgraded-workspace-2"),
    )?;
    assert_eq!(destination(root)?, home.path().join("upgraded-workspace-3"));
    Ok(())
}

// APFS rejects these bytes during setup, before the migration sees a path.
#[cfg(all(unix, not(target_vendor = "apple")))]
#[test]
fn invalid_selection_paths_fail_before_open_but_unix_draft_names_are_preserved() -> Result<()> {
    use mcbtodo_platform::workspace::manifest::{PERSONAL_SOURCE, manifest_for};
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().canonicalize()?);
    let name = OsStr::from_bytes(b"draft-\xff");
    let root = paths.home_dir().join(name);
    super::super::tests::create_control(&root)?;
    let id = Id::new_v4();
    fs::write(
        root.join(".mcb/manifest.toml"),
        manifest_for(id, PERSONAL_SOURCE),
    )?;
    let target = Target::discover(&paths, Some(&root))?;
    assert!(Migration::plan(&target, &paths).is_err());
    assert!(open_selected::<()>(&paths, &root, id, None, || panic!("unexpected open")).is_err());
    assert!(!paths.data_dir().exists());
    let drafts = paths.home_dir().join("source");
    fs::create_dir(&drafts)?;
    fs::write(drafts.join(name), b"local")?;
    let output = paths.home_dir().join("copy");
    copy::workspace(&drafts, &output)?;
    assert_eq!(fs::read(output.join(name))?, b"local");
    Ok(())
}

#[test]
fn copy_rejects_aliases_and_keeps_unpublished_drafts_private() -> Result<()> {
    let home = tempfile::tempdir()?;
    let source = home.path().join("source");
    fs::create_dir(&source)?;
    let draft = source.join("草稿");
    fs::write(&draft, "unpublished")?;
    let copy = home.path().join("copy");
    copy::workspace(&source, &copy)?;
    assert_eq!(fs::read(copy.join("草稿"))?, b"unpublished");
    #[cfg(windows)]
    read_private_file(&copy.join("草稿"))?;
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(copy.join("草稿"))?.permissions().mode() & 0o777,
        0o600
    );
    fs::hard_link(&draft, source.join("hard-link"))?;
    assert!(copy::workspace(&source, &home.path().join("reject-hard-link")).is_err());
    fs::remove_file(source.join("hard-link"))?;
    #[cfg(unix)]
    {
        symlink(home.path(), source.join("link"))?;
        assert!(copy::workspace(&source, &home.path().join("reject-link")).is_err());
    }
    Ok(())
}

#[test]
fn plan_is_read_only_and_refuses_nested_output() -> Result<()> {
    use mcbtodo_platform::workspace::manifest::{PERSONAL_SOURCE, manifest_for};
    let temp = tempfile::tempdir()?;
    let home = temp.path().canonicalize()?;
    let paths = WorkspacePaths::from_home(home.clone());
    let root = home.join("legacy");
    super::super::tests::create_control(&root)?;
    fs::write(
        root.join(".mcb/manifest.toml"),
        manifest_for(Id::new_v4(), PERSONAL_SOURCE),
    )?;
    let target = Target::discover(&paths, Some(&root))?;
    let plan = Migration::plan(&target, &paths)?;
    assert_eq!(
        plan.destination(),
        paths.data_dir().join("upgraded-workspace")
    );
    assert_eq!(
        plan.backup().unwrap(),
        paths.data_dir().join("pre-upgrade-workspace")
    );
    assert!(!paths.data_dir().exists());
    assert!(Migration::plan(&target, &WorkspacePaths::from_home(root)).is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
fn cold_copy_has_its_own_existing_lock_and_never_repairs_the_source() -> Result<()> {
    use mcbtodo_platform::private_file::file_id;
    let home = tempfile::tempdir()?;
    let source = home.path().join("source");
    super::super::tests::create_control(&source)?;
    let control = source.join(".mcb");
    let lock = control.join("owner.lock");
    assert!(OwnerLock::acquire_existing(&control).is_err());
    assert!(!lock.exists());
    let owner = OwnerLock::acquire(&control)?;
    let original = file_id(&lock)?;
    let backup = home.path().join("copy");
    copy::workspace(&source, &backup)?;
    let other = backup.join(".mcb");
    let independent = OwnerLock::acquire_existing(&other)?;
    assert_ne!(file_id(&other.join("owner.lock"))?, original);
    assert_eq!(file_id(&lock)?, original);
    owner.check(&control)?;
    independent.check(&other)?;
    Ok(())
}

#[test]
fn selected_upgrade_uses_fresh_reviewed_names_and_never_retargets_after_consent() -> Result<()> {
    use mcbtodo_platform::workspace::manifest::{CURRENT_CONTRACT, PERSONAL_SOURCE, manifest_for};
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().canonicalize()?);
    paths.prepare_state()?;
    let root = paths.data_dir().join("upgraded-workspace");
    let prior = paths.data_dir().join("pre-upgrade-workspace");
    fs::create_dir(&prior)?;
    let id = Id::new_v4();
    super::super::tests::create_control(&root)?;
    let manifest = root.join(".mcb/manifest.toml");
    fs::write(&manifest, manifest_for(id, CURRENT_CONTRACT))?;
    location::select(&paths, &root, id)?;
    fs::write(&manifest, manifest_for(id, PERSONAL_SOURCE))?;
    let original = selection(&paths)?;
    let target = Target::discover(&paths, None)?;
    assert_eq!(target.kind, Kind::Upgrade);
    assert_eq!(target.root, root);
    let plan = Migration::plan(&target, &paths)?;
    let second = paths.data_dir().join("upgraded-workspace-2");
    assert_eq!(plan.destination(), second);
    assert_eq!(
        plan.backup().unwrap(),
        paths.data_dir().join("pre-upgrade-workspace-2")
    );
    assert!(!second.exists() && !plan.backup().unwrap().exists());
    assert!(
        target
            .clone()
            .connect(&paths, Some(Tz::UTC), None, "unused")
            .1
            .is_err()
    );
    fs::create_dir(&second)?;
    let error = plan
        .prepare(&paths, None)
        .err()
        .context("occupied destination accepted")?;
    assert_eq!(
        SetupIssue::classify(&error),
        Some(SetupIssue::DestinationExists)
    );
    let third = paths.data_dir().join("upgraded-workspace-3");
    assert!(!third.exists() && !plan.backup().unwrap().exists());
    assert_eq!(Migration::plan(&target, &paths)?.destination(), third);
    assert_eq!(selection(&paths)?, original);
    assert_eq!(
        fs::read_to_string(manifest)?,
        manifest_for(id, PERSONAL_SOURCE)
    );
    Ok(())
}

#[test]
fn publishing_a_reviewed_copy_never_replaces_even_an_empty_directory() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let from = temp.path().join("staging");
    let to = temp.path().join("restored-workspace");
    fs::create_dir(&from)?;
    fs::write(from.join("draft"), "unpublished")?;
    fs::create_dir(&to)?;
    assert!(publish(&from, &to).is_err());
    assert_eq!(fs::read_dir(&to)?.count(), 0);
    let next = destination(to)?;
    assert_eq!(next, temp.path().join("restored-workspace-2"));
    publish(&from, &next)?;
    assert_eq!(fs::read(next.join("draft"))?, b"unpublished");
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn reopening_a_copy_can_start_the_selected_service_without_losing_a_concurrent_choice() -> Result<()>
{
    use mcbtodo_platform::workspace::manifest::{CURRENT_CONTRACT, manifest_for};
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().canonicalize()?);
    paths.prepare_state()?;
    let make = |name: &str| -> Result<_> {
        let root = paths.data_dir().join(name);
        let id = Id::new_v4();
        super::super::tests::create_control(&root)?;
        fs::write(
            root.join(".mcb/manifest.toml"),
            manifest_for(id, CURRENT_CONTRACT),
        )?;
        Ok((root, id))
    };
    let (copy, id) = make("upgraded-workspace-2")?;
    let (other, other_id) = make("another")?;
    let (missing, old_id) = make("upgraded-workspace")?;
    location::select(&paths, &missing, old_id)?;
    fs::rename(&missing, paths.home_dir().join("retired"))?;
    let before = selection(&paths)?.unwrap();
    let open = || -> Result<()> {
        // The same resolution required by the managed unit before start.
        assert_eq!(location::resolve(&paths, None)?, copy);
        Ok(())
    };
    let select = |success: bool, concurrent: bool| {
        open_selected(&paths, &copy, id, Some(&before), || {
            open()?;
            if concurrent {
                location::select(&paths, &other, other_id)?;
            }
            ensure!(success, "service refused to start");
            Ok(())
        })
    };
    assert!(select(false, false).is_err());
    assert_eq!(selection(&paths)?.as_deref(), Some(before.as_str()));
    for success in [false, true] {
        let error = select(success, true).unwrap_err();
        assert_eq!(SetupIssue::classify(&error), Some(SetupIssue::RootChanged));
        assert_eq!(location::resolve(&paths, None)?, other);
        paths.compare_write_state(
            &paths.state_dir().join("workspace.json"),
            selection(&paths)?.as_deref(),
            before.as_bytes(),
        )?;
    }
    select(true, false)?;
    open()
}

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing to the paired core with SQLite backup and restore"]
fn restore_rejects_changes_after_review_and_keeps_the_original() -> Result<()> {
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let core = installed()?;
    let temp = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(temp.path().canonicalize()?);
    paths.prepare_state()?;
    let root = paths.data_dir().join("original");
    let command = |vault: &Path| {
        let mut cmd = core.workspace_command(&paths);
        cmd.arg("--vault").arg(vault);
        cmd
    };
    let created: Cursor = read(
        Kind::Empty,
        command(&root).args(["workspace", "init", "before"]),
    )?;
    location::select(&paths, &root, created.root)?;
    #[cfg(unix)]
    {
        let user: UserView = read(Kind::Current, command(&root).args(["user", "add", "Alice"]))?;
        let id = user.id.to_string();
        read::<serde_json::Value>(
            Kind::Current,
            command(&root).args(["grant", &id, "--rights", "read,write"]),
        )?;
        read::<serde_json::Value>(
            Kind::Current,
            command(&root)
                .args(["session", "open", &id, "--out"])
                .arg(paths.home_dir().join("ticket")),
        )?;
    }
    fs::write(root.join("draft"), b"preserve me")?;
    let source: Cursor = read(Kind::Current, command(&root).args(["workspace", "head"]))?;
    let initial = selection(&paths)?;
    let archive = paths.home_dir().join("archive");
    read::<serde_json::Value>(Kind::Current, command(&root).arg("backup").arg(&archive))?;
    let database = root.join(".mcb/workspace.sqlite3");
    let original = fs::read(&database)?;
    let snapshot = fs::read(archive.join("workspace.sqlite3"))?;

    let plan = Migration::plan(&Target::discover(&paths, Some(&archive))?, &paths)?;
    let restored = plan.prepare(&paths, None)?;
    let review = restored.review();
    assert_eq!(review.source, source);
    let extra_member = usize::from(cfg!(unix));
    assert_eq!(review.users, 1 + extra_member);
    assert_eq!(review.closed_sessions, extra_member);
    assert_eq!(review.inactive_grants, extra_member);
    assert_eq!(review.management_grants, 1);
    assert_eq!(fs::read(plan.destination().join("draft"))?, b"preserve me");
    assert_eq!(selection(&paths)?, initial);

    read::<serde_json::Value>(
        Kind::Current,
        command(plan.destination()).args(["workspace", "add", "new write"]),
    )?;
    let stale = restored
        .connect(&paths, Tz::UTC, None)
        .err()
        .context("stale review accepted")?;
    assert_eq!(
        SetupIssue::classify(&stale),
        Some(SetupIssue::RootChanged),
        "{stale:#}"
    );
    assert_eq!(selection(&paths)?, initial);
    assert_eq!(fs::read(database)?, original);
    assert_eq!(fs::read(archive.join("workspace.sqlite3"))?, snapshot);
    assert_eq!(fs::read(root.join("draft"))?, b"preserve me");
    Ok(())
}
