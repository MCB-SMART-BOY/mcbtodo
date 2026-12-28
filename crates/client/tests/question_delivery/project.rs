//! Run the installed native clients against a local replay endpoint, with
//! synthetic home and project directories and no inherited account material.
use super::*;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    process::Command,
};

const MARKER: &str = "project-only-rule-8f1221";
const WORK: &str = "reviewed-work-only-bb037d";
const ANSWER: &str = "received-project-rule";

fn reply(mut socket: TcpStream) -> Result<()> {
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(&socket).take(4 << 20);
    let mut headers = String::new();
    while !headers.ends_with("\r\n\r\n") {
        ensure!(headers.len() < 16384 && reader.read_line(&mut headers)? != 0);
    }
    if headers.starts_with("GET ") {
        let models = r#"{"data":[{"id":"gpt-5"}]}"#;
        write!(
            socket,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{models}",
            models.len()
        )?;
        return Ok(());
    }
    let size: usize = headers
        .lines()
        .find_map(|s| {
            s.to_ascii_lowercase()
                .strip_prefix("content-length:")?
                .trim()
                .parse()
                .ok()
        })
        .unwrap_or(0);
    ensure!((1..=4 << 20).contains(&size));
    let mut body = vec![0; size];
    reader.read_exact(&mut body)?;
    let input: Value = serde_json::from_slice(&body)?;
    let answer = if input.to_string().contains(WORK) {
        "received-work"
    } else if input.to_string().contains(MARKER) {
        ANSWER
    } else {
        "no-project-rule"
    };
    let codex = headers.starts_with("POST /v1/responses ");
    ensure!(codex || headers.starts_with("POST /v1/chat/completions "));
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n"
    )?;
    if codex {
        let message = |text: &str| json!({"type":"message","id":"msg_1","role":"assistant","content":[{"type":"output_text","text":text}]});
        let response = json!({"id":"resp_1"});
        for event in [
            json!({"type":"response.created","response":response}),
            json!({"type":"response.output_item.added","item":message("")}),
            json!({"type":"response.output_text.delta","delta":answer}),
            json!({"type":"response.output_item.done","item":message(answer)}),
            json!({"type":"response.completed","response":response}),
        ] {
            writeln!(
                socket,
                "event: {}\ndata: {event}\n",
                event["type"].as_str().unwrap()
            )?;
        }
    } else {
        for (delta, stop) in [
            (json!({"role":"assistant"}), None),
            (json!({"content":answer}), None),
            (json!({}), Some("stop")),
        ] {
            let event = json!({"id":"chatcmpl_1","object":"chat.completion.chunk","model":input["model"],"created":1797657600,"choices":[{"index":0,"delta":delta,"finish_reason":stop}]});
            writeln!(socket, "data: {event}\n")?;
        }
        writeln!(socket, "data: [DONE]\n")?;
    }
    Ok(())
}

fn launch_fixture(name: &str) -> Result<()> {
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
exec "/usr/bin/${0##*/}" "$@"
"#,
    )?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let endpoint = format!("http://{}/v1", listener.local_addr()?);
    thread::spawn(move || {
        for socket in listener.incoming().flatten() {
            thread::spawn(move || {
                let _ = reply(socket);
            });
        }
    });
    let (config, data) = if name == "codex" {
        (
            home.join(".codex/config.toml"),
            format!(
                r#"
model="gpt-5"
model_provider="sample"
[model_providers.sample]
name="Local"
wire_api="responses"
base_url="{endpoint}"
request_max_retries=0
stream_max_retries=0
[projects."{}"]
trust_level="trusted"
"#,
                project.display()
            ),
        )
    } else {
        (home.join(".config/opencode/opencode.json"), json!({
            "model":"sample/gpt-5",
            "providers":{"sample":{"package":"@opencode/ai/providers/openai-compatible",
                "settings":{"baseURL":endpoint,"apiKey":"fixture"},"models":{"gpt-5":{"modelID":"gpt-5"}}}}
        }).to_string())
    };
    fs::create_dir_all(config.parent().unwrap())?;
    fs::write(&config, &data)?;
    let executable = std::env::current_exe()?;
    let status = Command::new(executable)
        .env_clear()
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
        .args([
            "--ignored",
            "--exact",
            "project::desktop_project_env",
            "--nocapture",
        ])
        .status()?;
    ensure!(status.success(), "{name} project fixture failed");
    assert_eq!(fs::read_to_string(config)?, data);
    Ok(())
}

fn question() -> DeskAction {
    DeskAction::Ask {
        prompt: "What rules apply?".into(),
        focus: false,
    }
}

#[test]
#[ignore = "requires MCB_RUNTIME_DIR and installed Linux Codex and OpenCode"]
fn desktop_project_env() -> Result<()> {
    let Ok(name) = std::env::var("PROJECT_AGENT") else {
        launch_fixture("codex")?;
        return launch_fixture("opencode");
    };
    let home = std::env::home_dir().unwrap();
    let dir = home.join("Project A");
    let (shell, _daemon, paths, _home) = local_agent()?;
    assert!(!shell.can_select_project_agent());
    assert!(shell.review_agent_project(&name, &dir).is_err());
    let mut desk = Desk::calendar(&paths, paths.vault_root(), chrono_tz::UTC, None, None)?;
    assert!(desk.can_select_project_agent());
    let reviewed = desk.review_agent_project(&name, &dir)?;
    assert_eq!(reviewed.program(), home.join("bin").join(&name));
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
