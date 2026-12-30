use super::{mount_work, projection::snapshot};
use anyhow::Result;
use std::{
    fs::{self, File},
    os::unix::fs::symlink,
    process::Command,
};
use tempfile::tempdir;

#[test]
fn restricted_opencode_sends_no_extra_title_prompts_or_grants() {
    for (tools, skills, count) in [(false, true, 1), (true, false, 2), (true, true, 3)] {
        let config = super::opencode_config("http://127.0.0.1:1234/v1", "demo", tools, skills);
        assert_eq!(config["agents"]["title"]["disabled"], true);
        assert_eq!(config["default_agent"], "mcbtodo");
        let rules = config["agents"]["mcbtodo"]["permissions"]
            .as_array()
            .unwrap();
        assert_eq!(rules.len(), count);
        assert_eq!(rules[0]["effect"], "deny");
        assert!(rules[1..].iter().all(|p| p["effect"] == "ask"));
    }
}

#[test]
fn root_view_is_pinned_and_fresh_and_excludes_private_or_executable_config() -> Result<()> {
    let base = tempdir()?;
    let vault = tempdir()?;
    let path = vault.path().join("work");
    fs::create_dir_all(&path)?;
    let skill = ".agents/skills/agenda/SKILL.md";
    let hidden = [
        ".mcb/workspace.sqlite3",
        ".agents/private.md",
        ".codex/config.toml",
        ".opencode/plugins/example.js",
        "opencode.json",
        "opencode.jsonc",
        "node_modules/package/index.js",
        "notes/.env",
    ];
    for name in hidden
        .into_iter()
        .chain([skill, "AGENTS.md", "notes/计划.md"])
    {
        let file = path.join(name);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, name)?;
    }
    let root = File::open(&path)?;
    let original = vault.path().join("old");
    fs::rename(&path, &original)?;
    fs::create_dir(&path)?;
    fs::write(path.join("AGENTS.md"), "wrong")?;
    let view = snapshot(base.path(), &root)?;
    for name in [skill, "AGENTS.md", "notes/计划.md"] {
        assert_eq!(fs::read_to_string(view.path().join(name))?, name);
    }
    for name in hidden {
        assert!(!view.path().join(name).exists());
    }
    fs::write(original.join(skill), "new")?;
    assert_eq!(fs::read_to_string(view.path().join(skill))?, skill);
    let next = snapshot(base.path(), &root)?;
    assert_eq!(fs::read_to_string(next.path().join(skill))?, "new");
    Ok(())
}

#[test]
fn aliases_tickets_and_excess_data_abort_before_launch_and_discard_the_copy() -> Result<()> {
    let base = tempdir()?;
    let vault = tempdir()?;
    let root = File::open(vault.path())?;
    let control = vault.path().join(".mcb");
    fs::create_dir(&control)?;
    let db = control.join("workspace.sqlite3");
    fs::write(&db, "private")?;
    let alias = vault.path().join("AGENTS.md");
    symlink(&db, &alias)?;
    assert!(snapshot(base.path(), &root).is_err());
    fs::remove_file(&alias)?;
    fs::hard_link(&db, &alias)?;
    assert!(snapshot(base.path(), &root).is_err());
    fs::remove_file(&alias)?;
    symlink(&control, vault.path().join(".agents"))?;
    assert!(snapshot(base.path(), &root).is_err());
    fs::remove_file(vault.path().join(".agents"))?;
    fs::write(
        &alias,
        br#"{"secret":"test","root":"r","epoch":"e","id":"i","scope":"s"}"#,
    )?;
    assert!(snapshot(base.path(), &root).is_err());
    File::create(&alias)?.set_len(64 * 1024 * 1024 + 1)?;
    assert!(snapshot(base.path(), &root).is_err());
    assert_eq!(fs::read_dir(base.path())?.count(), 0);
    Ok(())
}

#[test]
#[ignore = "requires bubblewrap and unprivileged user namespaces"]
fn actual_mount_is_read_only_and_isolated_work_stays_private() -> Result<()> {
    let base = tempdir()?;
    let vault = tempdir()?;
    let file = vault.path().join("AGENTS.md");
    fs::write(&file, "rules")?;
    fs::create_dir(vault.path().join(".mcb"))?;
    let root = File::open(vault.path())?;
    for (trusted, script) in [
        (None, "test ! -e AGENTS.md && echo ok > local"),
        (
            Some(&root),
            "test -f AGENTS.md && test ! -e .mcb && test ! -e local && ! (echo no > AGENTS.md) && ! (echo no > fresh)",
        ),
        (None, "test ! -e AGENTS.md && test -f local"),
    ] {
        let mut command = Command::new("/usr/bin/bwrap");
        command.env_clear().args([
            "--unshare-all",
            "--cap-drop",
            "ALL",
            "--ro-bind",
            "/usr",
            "/usr",
            "--symlink",
            "usr/lib",
            "/lib",
            "--symlink",
            "usr/lib64",
            "/lib64",
        ]);
        let _view = mount_work(&mut command, base.path(), trusted)?;
        let out = command
            .args(["--chdir", "/work", "--", "/usr/bin/sh", "-c", script])
            .output()?;
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert_eq!(fs::read_to_string(file)?, "rules");
    Ok(())
}
