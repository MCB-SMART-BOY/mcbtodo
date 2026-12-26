use super::*;
use std::os::unix::fs::symlink;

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

#[test]
fn copy_rejects_aliases_and_keeps_unpublished_drafts_private() -> Result<()> {
    let home = tempfile::tempdir()?;
    let source = home.path().join("source");
    fs::create_dir(&source)?;
    let draft = source.join("draft");
    fs::write(&draft, "unpublished")?;
    let copy = home.path().join("copy");
    copy::workspace(&source, &copy)?;
    assert_eq!(fs::read(copy.join("draft"))?, b"unpublished");
    assert_eq!(
        fs::metadata(copy.join("draft"))?.permissions().mode() & 0o777,
        0o600
    );
    fs::hard_link(&draft, source.join("hard-link"))?;
    assert!(copy::workspace(&source, &home.path().join("reject-hard-link")).is_err());
    fs::remove_file(source.join("hard-link"))?;
    symlink(home.path(), source.join("link"))?;
    assert!(copy::workspace(&source, &home.path().join("reject-link")).is_err());
    Ok(())
}

#[test]
fn plan_is_read_only_and_refuses_nested_output() -> Result<()> {
    use mcbtodo_platform::workspace::manifest::{PERSONAL_SOURCE, manifest_for};
    let temp = tempfile::tempdir()?;
    let home = temp.path().canonicalize()?;
    let paths = WorkspacePaths::from_home(home.clone());
    let root = home.join("legacy");
    fs::create_dir_all(root.join(".mcb"))?;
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

#[test]
#[ignore = "requires MCB_TEST_OLD_CORE and MCB_RUNTIME_DIR pointing to a compatible new core"]
fn real_migration_with_ordinary_grants_sessions_and_restore() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let home = temp.path().canonicalize()?;
    let paths = WorkspacePaths::from_home(home.clone());
    let root = home.join("legacy");
    let old = |args: &[&str]| -> Result<serde_json::Value> {
        let result =
            Command::new(std::env::var_os("MCB_TEST_OLD_CORE").context("missing old core")?)
                .env_clear()
                .env("HOME", &home)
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
    fs::write(root.join("draft"), "preserve me")?;
    let source: Cursor = serde_json::from_value(old(&["workspace", "head"])?)?;
    let original = fs::read(root.join(".mcb/workspace.sqlite3"))?;
    let initial = selection(&paths)?;
    let plan = Migration::plan(&Target::discover(&paths, None)?, &paths)?;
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
    assert_eq!(ready.review().users, 2);
    assert_eq!(ready.review().closed_sessions, 1);
    assert_eq!(ready.review().inactive_grants, 1);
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
