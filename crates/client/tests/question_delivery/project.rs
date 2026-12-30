//! Exercise exactly the same window, project selection and launch checks
//! against self-contained protocol peers and the optional installed clients.
use super::local::local_agent;
use anyhow::{Result, ensure};
use mcbtodo_client::desk::{Desk, DeskAction, QuestionProgress};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) const MARKER: &str = "project-only-rule-8f1221";
pub(super) const WORK: &str = "reviewed-work-only-bb037d";
pub(super) const ANSWER: &str = "received-project-rule";

type Configure = fn(&str, &Path, &Path) -> Result<(PathBuf, String)>;

pub(super) fn launch(name: &str, case: &str, installed: Option<Configure>) -> Result<()> {
    if let Ok(selected) = std::env::var("PROJECT_AGENT") {
        ensure!(selected == name);
        return exercise(name);
    }
    if installed.is_some() {
        let executable = Path::new("/usr/bin").join(name);
        ensure!(
            executable.is_file(),
            "installed test requires {}",
            executable.display()
        );
    }
    let home = tempfile::tempdir()?;
    let home = home.path();
    let bin = home.join("bin");
    let project = home.join("Project A");
    fs::create_dir(&bin)?;
    fs::create_dir(&project)?;
    fs::write(
        project.join("AGENTS.md"),
        format!("# Project\n\n{MARKER}\n"),
    )?;
    let program = bin.join(name);
    fs::write(
        &program,
        r#"#!/usr/bin/bash
set -eu
[[ $PWD == "$HOME/Project A" && $PWD == "$(pwd -P)" && $SAMPLE_TOOL == available ]]
[[ -z ${MCB_RUNTIME_DIR+x} && -z ${MCBTODO_TOKEN+x} && -z ${CODEX_THREAD_ID+x} ]]
[[ -z ${MSGVAULT_SECRET+x} && -z ${OPENCODE_SERVER_PASSWORD+x} ]]
[[ $# == 1 && ($1 == app-server || $1 == acp) ]]
printf '%s\n' "$1" >> "$HOME/launches"
if [[ -f "$HOME/early" ]]; then
  read -r init
  printf '%s\n' 'private-diagnostic' >&2
  exit 1
fi
if [[ -n ${SAMPLE_REPLAY:-} ]]; then
  export PROJECT_RPC="$1"
  # Keep the Rust test harness's own stdout off the JSON-RPC stream.
  exec "$SAMPLE_REPLAY" --ignored --exact project::desktop_project_env --nocapture 2>&1 >/dev/null
fi
exec "/usr/bin/${0##*/}" "$@"
"#,
    )?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    let config = installed
        .map(|prepare| prepare(name, home, &project))
        .transpose()?;
    if let Some((file, data)) = &config {
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, data)?;
    }
    let executable = std::env::current_exe()?;
    let mut cmd = Command::new(&executable);
    cmd.env_clear();
    if installed.is_none() {
        cmd.env("SAMPLE_REPLAY", &executable);
    }
    let status = cmd
        .env("HOME", home)
        .env(
            "PATH",
            std::env::join_paths([bin.as_path(), Path::new("/usr/bin")])?,
        )
        .env(
            "MCB_RUNTIME_DIR",
            std::env::var_os("MCB_RUNTIME_DIR").unwrap(),
        )
        .env("OPENCODE_DISABLE_MODELS_FETCH", "1")
        .env("SAMPLE_TOOL", "available")
        .env("CODEX_THREAD_ID", "removed")
        .env("MCBTODO_TOKEN", "removed")
        .env("MSGVAULT_SECRET", "removed")
        .env("OPENCODE_SERVER_PASSWORD", "removed")
        .env("PROJECT_AGENT", name)
        .args(["--ignored", "--exact", case, "--nocapture"])
        .status()?;
    ensure!(status.success(), "{name} project fixture failed");
    if let Some((file, data)) = config {
        assert_eq!(fs::read_to_string(file)?, data);
    }
    Ok(())
}

fn question() -> DeskAction {
    DeskAction::Ask {
        prompt: "What rules apply?".into(),
        focus: false,
    }
}

/// Both real protocol peers use the selected executable, even with a
/// working namesake first on PATH. Review and activation must not spawn.
fn manual_entry(desk: &mut Desk, name: &str, project: &Path, root: &Path) -> Result<()> {
    use std::os::unix::fs::symlink;
    let automatic = root.join("bin").join(name);
    let custom = root.join("my tools");
    fs::create_dir(&custom)?;
    let program = custom.join(name);
    let link = custom.join("picked agent");
    let marker = root.join("picked");
    let wrapper = fs::read_to_string(&automatic)?.replace(
        "set -eu",
        r#"set -eu
echo selected >> "$HOME/picked"
if [[ -e "$HOME/swap-entry" ]]; then
  ln -sfn "$HOME/bin/$PROJECT_AGENT" "$HOME/my tools/picked agent"
fi"#,
    );
    fs::write(&program, &wrapper)?;
    let review = |path: &Path| desk.review_agent_project_at(name, project, path);
    for invalid in [Path::new(name), &custom, &program, &link] {
        assert!(review(invalid).is_err());
    }
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    symlink(&program, &link)?;
    let selected = review(&link)?;
    assert_eq!(selected.program(), program);
    desk.select_project_agent(selected.clone())?;
    assert!(!marker.exists());
    desk.ask_checked(question(), &[], |_| Ok(()))?;
    assert_eq!(desk.question_progress(), QuestionProgress::Received);
    assert_eq!(fs::read_to_string(&marker)?, "selected\n");
    assert_eq!(
        fs::read_to_string(root.join("launches"))?.lines().count(),
        1
    );

    // Even a replaced symlink to the *same* target invalidates the review.
    let old = custom.join("old");
    fs::rename(&link, &old)?;
    symlink(&program, &link)?;
    assert!(desk.select_project_agent(selected).is_err());
    let reject = |desk: &mut Desk| {
        assert!(
            desk.ask_checked(question(), &[], |_| panic!("stale destination"))
                .is_err()
        );
        assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    };
    reject(desk);
    let fresh = desk.review_agent_project_at(name, project, &link)?;
    desk.select_project_agent(fresh)?;
    fs::remove_file(&link)?;
    symlink(&automatic, &link)?;
    reject(desk);
    let direct = desk.review_agent_project_at(name, project, &program)?;
    desk.select_project_agent(direct)?;
    fs::rename(&program, custom.join("original"))?;
    fs::write(&program, wrapper)?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    reject(desk);
    fs::remove_file(&program)?;
    reject(desk);
    assert_eq!(fs::read_to_string(&marker)?, "selected\n");
    assert_eq!(
        fs::read_to_string(root.join("launches"))?.lines().count(),
        1
    );
    // The entry can also change after spawn while the peer initializes.
    fs::rename(custom.join("original"), &program)?;
    fs::remove_file(&link)?;
    symlink(&program, &link)?;
    desk.select_project_agent(desk.review_agent_project_at(name, project, &link)?)?;
    fs::write(root.join("swap-entry"), "")?;
    assert!(desk.ask_checked(question(), &[], |_| Ok(())).is_err());
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    assert_eq!(fs::read_link(&link)?, automatic);
    assert_eq!(fs::read_to_string(&marker)?, "selected\nselected\n");
    fs::remove_file(root.join("launches"))?;
    Ok(())
}

fn exercise(name: &str) -> Result<()> {
    let home = std::env::home_dir().unwrap();
    let dir = home.join("Project A");
    let (shell, _daemon, paths, _home) = local_agent()?;
    assert!(shell.supports_project_program_selection());
    assert!(!shell.can_select_project_agent());
    assert!(shell.review_agent_project(name, &dir).is_err());
    assert!(
        shell
            .review_agent_project_at(name, &dir, &home.join("bin").join(name))
            .is_err()
    );
    let mut desk = Desk::calendar(&paths, paths.vault_root(), chrono_tz::UTC, None, None)?;
    assert!(desk.can_select_project_agent());
    assert!(desk.project_picker_root().is_err());
    assert!(shell.project_picker_root().is_err());
    if std::env::var_os("SAMPLE_REPLAY").is_some() {
        let mut manual = desk.clone();
        manual_entry(&mut manual, name, &dir, &home)?;
        assert!(desk.agent_project().is_none());
        let reopened = Desk::calendar(&paths, paths.vault_root(), chrono_tz::UTC, None, None)?;
        assert!(reopened.agent_project().is_none());
    }
    let reviewed = desk.review_agent_project(name, &dir)?;
    assert_eq!(reviewed.program(), home.join("bin").join(name));
    assert_eq!(reviewed.path(), dir);
    assert!(!format!("{reviewed:?}").contains("Project A"));
    desk.select_project_agent(reviewed.clone())?;
    assert!(desk.active_model().is_none());
    use std::os::unix::fs::MetadataExt as _;
    assert_eq!(
        desk.project_picker_root()?.metadata()?.ino(),
        dir.metadata()?.ino()
    );
    assert!(desk.independent_view().agent_project().is_none());
    assert!(desk.send("/ask indirect").is_err());
    assert!(desk.execute(question()).is_err());
    assert!(desk.execute_recorded(question()).is_err());
    assert!(!home.join("launches").exists());
    desk.ask_checked(question(), &[], |_| Ok(()))?;
    assert_eq!(desk.question_progress(), QuestionProgress::Received);
    assert_eq!(
        desk.question_reply().unwrap().text,
        format!("{name} · {ANSWER}")
    );
    // A work title appears in the native request only after an explicit
    // attachment. Selecting the same directory again must not revive it.
    desk.execute(DeskAction::Add(WORK.into()))?;
    let item = desk
        .view
        .rows
        .iter()
        .find(|row| row.item.title == WORK)
        .unwrap()
        .item
        .id;
    desk.focus = Some(item);
    let attached = || DeskAction::Ask {
        prompt: "Review this work".into(),
        focus: true,
    };
    desk.ask_checked(attached(), &[], |_| Ok(()))?;
    assert_eq!(
        desk.question_reply().unwrap().text,
        format!("{name} · received-work")
    );
    // Installed Codex keeps the server across turns. The single-turn
    // fixture exits after a reply, and project ACP starts a fresh process.
    let first_pair = if name == "codex" && std::env::var_os("SAMPLE_REPLAY").is_none() {
        1
    } else {
        2
    };
    let launches = || -> std::io::Result<usize> {
        Ok(fs::read_to_string(home.join("launches"))?.lines().count())
    };
    assert_eq!(launches()?, first_pair);
    let original = desk.agent_project().cloned();
    let mut replacement = desk.clone();
    replacement.select_project_agent(reviewed.clone())?;
    assert_ne!(replacement.agent_project(), original.as_ref());
    assert!(replacement.question_reply().is_none());
    // Even an exact same-program and same-directory re-selection in the
    // pre-dispatch callback invalidates the already checked materials.
    assert!(
        desk.ask_checked(attached(), &[], |worker| {
            *worker = replacement;
            Ok(())
        })
        .is_err()
    );
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    assert_eq!(launches()?, first_pair);
    desk.ask_checked(question(), &[], |_| Ok(()))?;
    assert_eq!(
        desk.question_reply().unwrap().text,
        format!("{name} · {ANSWER}")
    );
    assert_eq!(launches()?, first_pair + 1);
    // Changing the selected work in another window also blocks the old
    // version before releasing the prompt.
    let mut writer = desk.independent_view();
    assert!(
        desk.ask_checked(attached(), &[], |_| writer
            .execute(DeskAction::Add("changed".into())))
            .is_err()
    );
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    assert_eq!(launches()?, first_pair + 1);
    desk.poll_workspace()?;
    // Exercise startup failure even when the previous server is still alive.
    desk.select_project_agent(reviewed.clone())?;
    fs::write(home.join("early"), "")?;
    let error = desk.ask_checked(question(), &[], |_| Ok(())).unwrap_err();
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    assert_eq!(
        error.downcast_ref::<mcbtodo_client::desk::AgentProcessExit>(),
        Some(&mcbtodo_client::desk::AgentProcessExit::Project)
    );
    let diagnostic = format!("{error:#}");
    assert!(!diagnostic.contains("private-diagnostic"));
    assert!(!diagnostic.contains("bubblewrap"), "{diagnostic}");
    assert!(diagnostic.contains("本机"), "{diagnostic}");
    let first = desk.conversation_id();
    desk.execute(DeskAction::NewChat("other".into()))?;
    assert!(desk.agent_project().is_none());
    assert!(desk.project_picker_root().is_err());
    assert!(desk.select_project_agent(reviewed.clone()).is_err());
    desk.execute(DeskAction::Switch(first))?;
    assert!(desk.agent_project().is_none());
    desk.select_project_agent(reviewed)?;
    fs::rename(&dir, home.join("before"))?;
    fs::create_dir(&dir)?;
    assert!(desk.project_picker_root().is_err());
    assert!(
        desk.ask_checked(question(), &[], |_| panic!("changed project"))
            .is_err()
    );
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    assert_eq!(launches()?, first_pair + 2);
    Ok(())
}
