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

fn exercise(name: &str) -> Result<()> {
    let home = std::env::home_dir().unwrap();
    let dir = home.join("Project A");
    let (shell, _daemon, paths, _home) = local_agent()?;
    assert!(!shell.can_select_project_agent());
    assert!(shell.review_agent_project(name, &dir).is_err());
    let mut desk = Desk::calendar(&paths, paths.vault_root(), chrono_tz::UTC, None, None)?;
    assert!(desk.can_select_project_agent());
    let reviewed = desk.review_agent_project(name, &dir)?;
    assert_eq!(reviewed.program(), home.join("bin").join(name));
    assert_eq!(reviewed.path(), dir);
    assert!(!format!("{reviewed:?}").contains("Project A"));
    desk.select_project_agent(reviewed.clone())?;
    assert!(desk.active_model().is_none());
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
    assert_eq!(
        fs::read_to_string(home.join("launches"))?.lines().count(),
        2
    );
    desk.ask_checked(question(), &[], |_| Ok(()))?;
    assert_eq!(
        desk.question_reply().unwrap().text,
        format!("{name} · {ANSWER}")
    );
    // Changing the selected work in another window also blocks the old
    // version before releasing the prompt.
    let mut writer = desk.independent_view();
    assert!(
        desk.ask_checked(attached(), &[], |_| writer
            .execute(DeskAction::Add("changed".into())))
            .is_err()
    );
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    desk.poll_workspace()?;
    fs::write(home.join("early"), "")?;
    let error = desk.ask_checked(question(), &[], |_| Ok(())).unwrap_err();
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    let diagnostic = format!("{error:#}");
    assert!(!diagnostic.contains("private-diagnostic"));
    assert!(!diagnostic.contains("bubblewrap"), "{diagnostic}");
    assert!(diagnostic.contains("本机"), "{diagnostic}");
    let first = desk.conversation_id();
    desk.execute(DeskAction::NewChat("other".into()))?;
    assert!(desk.agent_project().is_none());
    assert!(desk.select_project_agent(reviewed.clone()).is_err());
    desk.execute(DeskAction::Switch(first))?;
    assert!(desk.agent_project().is_none());
    desk.select_project_agent(reviewed)?;
    fs::rename(&dir, home.join("before"))?;
    fs::create_dir(&dir)?;
    assert!(
        desk.ask_checked(question(), &[], |_| panic!("changed project"))
            .is_err()
    );
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    assert_eq!(
        fs::read_to_string(home.join("launches"))?.lines().count(),
        4
    );
    Ok(())
}
