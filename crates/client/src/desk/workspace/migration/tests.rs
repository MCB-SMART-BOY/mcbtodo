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
#[ignore = "requires MCB_TEST_OLD_CORE and MCB_RUNTIME_DIR pointing to a compatible new core"]
fn real_migration_with_ordinary_grants_sessions_and_restore() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().canonicalize()?;
    let paths = WorkspacePaths::from_home(home.clone());
    paths.prepare_state()?;
    let root = paths.data_dir().join("upgraded-workspace");
    let old = |args: &[&str]| -> Result<serde_json::Value> {
        let result =
            Command::new(std::env::var_os("MCB_TEST_OLD_CORE").context("missing old core")?)
                .env_clear()
                .env("HOME", &home)
                .env("USERPROFILE", &home)
                .arg("--vault")
                .arg(&root)
                .args(args)
                .output()?;
        ensure!(
            result.status.success(),
            "old core: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(serde_json::from_slice(&result.stdout)?)
    };
    old(&["workspace", "init", "before"])?;
    old(&["workspace", "use"])?;
    old(&["workspace", "add", "keep this"])?;
    // The previous Windows writer exposed workspace operations only.
    #[cfg(unix)]
    {
        old(&["user", "add", "Alice"])?;
        let users = old(&["user", "list"])?;
        let alice = users
            .as_array()
            .unwrap()
            .iter()
            .find(|u| u["name"] == "Alice")
            .unwrap()["id"]
            .as_str()
            .unwrap();
        old(&["grant", alice, "--rights", "read,write"])?;
        old(&[
            "session",
            "open",
            alice,
            "--out",
            home.join("ticket").to_str().unwrap(),
        ])?;
    }
    fs::write(root.join("draft"), "preserve me")?;
    let source: Cursor = serde_json::from_value(old(&["workspace", "head"])?)?;
    let original = fs::read(root.join(".mcb/workspace.sqlite3"))?;
    let initial = selection(&paths)?;
    let plan = Migration::plan(&Target::discover(&paths, None)?, &paths)?;
    assert_eq!(
        plan.destination(),
        paths.data_dir().join("upgraded-workspace-2")
    );
    let lock = OwnerLock::acquire(&root.join(".mcb"))?;
    let error = plan
        .prepare(&paths, None)
        .err()
        .context("running source should be rejected")?;
    assert_eq!(
        SetupIssue::classify(&error),
        Some(SetupIssue::OwnerBusy),
        "{error:#}"
    );
    assert!(!plan.destination().exists() && !plan.backup().unwrap().exists());
    drop(lock);
    let ready = plan.prepare(&paths, None)?;
    assert_eq!(selection(&paths)?, initial);
    assert_eq!(ready.review().source, source);
    let extra_member = usize::from(cfg!(unix));
    assert_eq!(ready.review().users, 1 + extra_member);
    assert_eq!(ready.review().closed_sessions, extra_member);
    assert_eq!(ready.review().inactive_grants, extra_member);
    assert_eq!(ready.review().management_grants, 1);
    assert_eq!(fs::read(root.join(".mcb/workspace.sqlite3"))?, original);
    assert_eq!(
        fs::read(plan.backup().unwrap().join(".mcb/workspace.sqlite3"))?,
        original
    );
    assert_eq!(fs::read(plan.destination().join("draft"))?, b"preserve me");
    assert!(
        ready
            .select_after::<()>(&paths, || bail!("connection failed"))
            .is_err()
    );
    assert_eq!(selection(&paths)?, initial);
    let report = ready.review().head.clone();
    #[cfg(target_os = "linux")]
    {
        let alternate = home.join("another-current-root");
        let core = installed()?;
        let cursor: Cursor = read(
            Kind::Empty,
            core.workspace_command(&paths)
                .arg("--vault")
                .arg(&alternate)
                .args(["workspace", "init", "another"]),
        )?;
        for success in [true, false] {
            let result = ready.select_after(&paths, || {
                assert_eq!(location::resolve(&paths, None)?, plan.destination());
                location::select(&paths, &alternate, cursor.root)?;
                ensure!(success, "connection failed");
                Ok(())
            });
            assert_eq!(
                SetupIssue::classify(&result.unwrap_err()),
                Some(SetupIssue::RootChanged)
            );
            assert_eq!(location::resolve(&paths, None)?, alternate);
            paths.compare_write_state(
                &paths.state_dir().join("workspace.json"),
                selection(&paths)?.as_deref(),
                initial.as_ref().unwrap().as_bytes(),
            )?;
        }
    }
    drop(ready);
    let core = installed()?;
    let archive = home.join("archive");
    let _: serde_json::Value = read(
        Kind::Current,
        core.workspace_command(&paths)
            .arg("--vault")
            .arg(plan.destination())
            .arg("backup")
            .arg(&archive),
    )?;
    let restore = Migration::plan(&Target::discover(&paths, Some(&archive))?, &paths)?;
    let restored = restore.prepare(&paths, None)?;
    assert_eq!(restored.review().source, report);
    assert_eq!(selection(&paths)?, initial);
    let _: serde_json::Value = read(
        Kind::Current,
        core.workspace_command(&paths)
            .arg("--vault")
            .arg(restore.destination())
            .args(["workspace", "add", "new write"]),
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
    assert_eq!(fs::read(root.join(".mcb/workspace.sqlite3"))?, original);
    Ok(())
}
