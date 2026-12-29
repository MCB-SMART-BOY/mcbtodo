use super::*;
use mcbtodo_domain::{
    Id,
    workspace::{Cursor, service::View},
};
use mcbtodo_platform::WorkspacePaths;
use std::fs;

#[test]
fn an_active_reply_stays_cancellable_across_chat_change_attempts() -> Result<()> {
    use crate::desk::DeskAction;

    let home = tempfile::tempdir()?;
    let (mut desk, _) = configured_desk(&home)?;
    desk.send("第一段")?;
    let first = desk.conversation_id();
    desk.execute_recorded(DeskAction::NewChat("第二段".into()))?;
    let active = desk.conversation_id();
    desk.send_ephemeral("/help")?;
    let turn = desk.start_turn()?;
    *desk.stream.lock().unwrap() = desk.messages.last().cloned();
    assert!(desk.streaming().is_some());
    let mut stale = desk.clone();
    stale.scope = Id::new_v4();
    assert!(stale.streaming().is_none());
    assert!(desk.execute_recorded(DeskAction::Switch(first)).is_err());
    assert!(desk.send("/chat-new 新对话").is_err());
    assert!(desk.send("/chat-title 新标题").is_err());
    assert_eq!(desk.conversation_id(), active);
    assert_eq!(desk.conversations().len(), 2);
    assert!(desk.cancel_agent());
    assert!(desk.streaming().is_none());
    assert!(desk.send("/switch 2").is_err());
    drop(turn);
    desk.execute_recorded(DeskAction::Switch(first))?;
    assert_eq!(desk.conversation_id(), first);
    Ok(())
}

#[test]
fn output_is_data_and_cannot_supply_authority_or_choose_targets() {
    let text = Response::decode(br#"{"message":"/confirm"}"#, false).unwrap();
    assert_eq!(text.message, "/confirm");
    assert!(text.edits.is_empty());
    let change = br#"{"edits":[{"action":"due","date":"2027-01-01"}]}"#;
    assert!(Response::decode(change, false).is_err());
    assert_eq!(Response::decode(change, true).unwrap().edits.len(), 1);
    for response in [
        r#"{"message":"a","message":"b"}"#,
        r#"{"message":"\u001b[31m"}"#,
        r#"{"message":"ok","user":"owner"}"#,
        r#"{"edits":[{"action":"edit","title":"x","target":"another"}]}"#,
        r#"{"edits":[{"action":"clear","scope":"another"}]}"#,
        r#"{"edits":[{"action":"apply"}]}"#,
        r#"{"edits":[{"action":"edit","title":"a","title":"b"}]}"#,
        r#"{"edits":[{"action":"clear"},{"action":"clear"},{"action":"clear"},{"action":"clear"}]}"#,
        r#"{"message":"one"} {"message":"two"}"#,
    ] {
        assert!(
            Response::decode(response.as_bytes(), true).is_err(),
            "{response}"
        );
    }
    assert!(Response::decode(b"{\"message\":\"\xff\"}", true).is_err());
}

pub(super) fn configured_desk(home: &tempfile::TempDir) -> Result<(Desk, PathBuf)> {
    #[cfg(unix)]
    use std::os::unix::fs::DirBuilderExt;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let config = paths.config_path().with_file_name(FILE);
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(config.parent().unwrap())?;
    let mut desk = Desk::from_view(
        paths.socket_path(),
        paths.data_dir(),
        chrono_tz::UTC,
        None,
        View {
            cursor: Cursor {
                root: Id::new_v4(),
                epoch: Id::new_v4(),
                seq: 3,
                digest: "private".into(),
            },
            timezone: "UTC".into(),
            date: "2026-12-19".parse()?,
            rows: vec![],
        },
    );
    desk.paths = Some(paths);
    Ok((desk, config))
}

#[cfg(not(all(target_os = "linux", feature = "native-agent")))]
#[test]
fn interactive_alone_never_selects_an_installed_adapter() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (mut desk, config) = configured_desk(&home)?;
    fs::write(config, "[agents.helper]\nprogram='/usr/bin/cat'")?;
    assert!(desk.profiles()?.is_empty());
    assert_eq!(desk.agent_choices(), ["local"]);
    assert!(desk.send("/agent helper").is_err());
    assert!(desk.services("codex").is_err());
    assert!(desk.service_options("pi").is_err());
    let service = ModelService {
        id: Id::new_v4(),
        name: "loopback".into(),
        endpoint: "http://127.0.0.1:11434".into(),
        model: "local".into(),
        default: false,
    };
    assert!(
        desk.save_service_binding("pi", None, &service, &[])
            .is_err()
    );
    assert!(desk.native_program("opencode").is_err());
    assert_eq!(desk.agent_name(), "local");
    assert!(desk.send("/ask hello").is_err());
    Ok(())
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
#[test]
fn local_only_until_explicit_selection_and_profile_changes_invalidate_dispatch() -> Result<()> {
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir()?;
    let (mut desk, config) = configured_desk(&home)?;
    desk.send("never pass this to any agent")?;
    assert!(desk.send("/ask hello").is_err());
    desk.send("/agent")?;
    assert_eq!(desk.agent_name(), "local");
    fs::write(&config, "[agents.helper]\nprogram='relative'")?;
    assert!(desk.send("/agent helper").is_err());
    fs::write(&config, "[agents.helper]\nprogram='/does/not/exist'")?;
    desk.confirm = true;
    desk.send("/agent helper")?;
    assert_eq!(desk.agent_name(), "helper");
    assert!(desk.accepts_focus_edits());
    assert!(!desk.confirm);
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    {
        let _turn = desk.start_turn()?;
        assert!(desk.select_agent("local").is_err());
        assert_eq!(desk.agent_name(), "helper");
        desk.turn.ask("read", "file")?;
        let request = desk.agent_approval().unwrap();
        let mut stale = desk.clone();
        stale.scope = Id::new_v4();
        assert!(stale.agent_approval().is_none());
        assert!(!stale.answer_agent(request.id, true));
        assert!(!stale.cancel_agent());
        let window = desk.independent_view();
        assert_eq!(window.agent_name(), "local");
        assert!(!window.agent_running() && window.agent_approval().is_none());
        assert!(!window.answer_agent(request.id, true) && !window.cancel_agent());
        assert!(desk.answer_agent(request.id, false));
    }
    assert_eq!(desk.payload("hello", false)?, b"{\"prompt\":\"hello\"}\n");
    assert!(desk.payload("hello", true).is_err());
    // A typed plain prompt never grants access to the selected work.
    assert_eq!(
        desk.payload("--focus hello", false)?,
        b"{\"prompt\":\"--focus hello\"}\n"
    );
    assert!(
        desk.select_agent_choice(AgentSelection::Select("helper --local".into()))
            .is_err()
    );
    assert_eq!(desk.agent_name(), "helper");
    fs::write(&config, "[agents.helper]\nprogram='/changed'")?;
    assert!(
        desk.send("/ask hello")
            .unwrap_err()
            .to_string()
            .contains("配置已变化")
    );
    let action = crate::desk::DeskAction::Ask {
        prompt: "private".into(),
        focus: false,
    };
    let err = desk
        .ask_checked(action, &[], |_| panic!("started with changed profile"))
        .unwrap_err();
    assert!(err.to_string().contains("配置已变化"));
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    fs::rename(&config, home.path().join("other"))?;
    symlink(home.path().join("other"), &config)?;
    assert!(desk.send("/agent helper").is_err());
    desk.send("/agent local")?;
    assert_eq!(desk.agent_name(), "local");
    Ok(())
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
#[test]
fn process_bounds_cover_both_output_and_waiting_for_exit() -> Result<()> {
    use std::{io::Write, time::Duration};
    // Reuse this Rust test executable as the child. A filter marks the
    // subprocess without passing a test secret or changing the environment.
    const CHILD: &str = "--skip=mcb-stdio-child";
    if std::env::args().any(|arg| arg == CHILD) {
        let request = std::io::read_to_string(std::io::stdin())?;
        match request.as_str() {
            "large" => std::io::stdout().write_all(&vec![b'x'; LIMIT + 1])?,
            "slow" => std::thread::sleep(Duration::from_secs(10)),
            _ => anyhow::bail!("unexpected request"),
        }
        return Ok(());
    }
    let mut agent = Profile {
        program: std::env::current_exe()?,
        protocol: Protocol::Json,
        args: [
            "--exact",
            "desk::agent::tests::process_bounds_cover_both_output_and_waiting_for_exit",
            "--nocapture",
            CHILD,
        ]
        .map(String::from)
        .into(),
        timeout_ms: Some(3_000),
        model: None,
        env: vec![],
        tools: false,
        endpoint: None,
    };
    let oversized = agent
        .run(b"large", |_| Ok(()), &Control::default(), false, || Ok(()))
        .unwrap_err();
    assert!(oversized.to_string().contains("64 KiB"), "{oversized}");
    agent.timeout_ms = Some(100);
    let expired = agent
        .run(b"slow", |_| Ok(()), &Control::default(), false, || Ok(()))
        .unwrap_err();
    assert!(expired.to_string().contains("超时"), "{expired}");
    Ok(())
}

#[test]
fn stream_decodes_split_utf8_and_interleaved_tool_outcomes_before_eof() -> Result<()> {
    let mut decoder = stream::Decoder::default();
    let events = concat!(
        "{\"delta\":\"检查\"}\n",
        "{\"tool\":{\"id\":\"a\",\"name\":\"read\",\"status\":\"running\"}}\n",
        "{\"tool\":{\"id\":\"b\",\"name\":\"find\",\"status\":\"running\"}}\n"
    );
    let mut published = 0;
    for byte in events.as_bytes().chunks(1) {
        published += usize::from(decoder.feed(byte)?);
    }
    assert_eq!(published, 3);
    let partial = decoder.preview("line");
    assert_eq!(partial.text, "line · 检查");
    assert_eq!(partial.tools.len(), 2);
    assert_eq!(partial.tools[0].status, "running");
    assert_eq!(partial.actor.as_deref(), Some("line"));
    decoder.feed(
        br#"{"tool":{"id":"b","name":"find","status":"failed","detail":"unavailable"}}
{"tool":{"id":"a","name":"read","status":"completed","detail":"/done"}}
{"delta":"..."}
{"message":"OK"}"#,
    )?;
    let (reply, tools) = decoder.finish(false)?;
    assert_eq!(reply.message, "检查...OK");
    assert!(reply.edits.is_empty());
    assert_eq!(tools[0].status, "completed");
    assert_eq!(tools[0].detail, "/done");
    assert_eq!(tools[1].status, "failed");
    Ok(())
}

#[test]
fn malformed_or_incomplete_reports_cannot_authorize_a_draft() {
    let running = r#"{"tool":{"id":"a","name":"read","status":"running"}}"#;
    let done = r#"{"tool":{"id":"a","name":"read","status":"completed"}}"#;
    let final_result = r#"{"edits":[{"action":"clear"}]}"#;
    for bad in [
        running.into(),
        done.into(),
        format!("{running}\n{running}\n{done}"),
        format!("{running}\n{done}\n{done}"),
        format!("{running}\n{}", done.replace("read", "write")),
        r#"{"delta":"a","message":"mix"}"#.into(),
        r#"{"tool":{"id":"a","name":"read","status":"running","command":"rm"}}"#.into(),
        r#"{"delta":"\u001b"}"#.into(),
        r#"{"message":"finished"}"#.into(),
    ] {
        assert!(
            Response::decode(format!("{bad}\n{final_result}").as_bytes(), true).is_err(),
            "{bad}"
        );
    }
    assert!(Response::decode(br#"{"delta":"hello"}"#, false).is_err());
    assert!(
        Response::decode(
            format!("{running}\n{done}\n{final_result}").as_bytes(),
            false
        )
        .is_err()
    );
}

#[cfg(all(target_os = "linux", feature = "native-agent"))]
#[test]
fn interactive_terminals_are_never_chat_or_job_recipients() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (mut desk, config) = configured_desk(&home)?;
    fs::write(
        &config,
        "[agents.console]\nprogram='/usr/bin/cat'\nprotocol='tui'\n[agents.edit]\nprogram='/usr/bin/cat'\nprotocol='cli'\n[agents.peer]\nprogram='/usr/bin/cat'\nprotocol='acp'",
    )?;
    let programs = desk.agent_programs()?;
    for (name, mode) in [("console", "tui"), ("edit", "cli"), ("peer", "acp")] {
        assert!(
            programs
                .iter()
                .any(|p| p.name == name && p.protocol == mode)
        );
        assert_eq!(
            desk.agent_choices().iter().any(|n| n == name),
            mode != "tui"
        );
    }
    desk.send("/agent edit")?;
    assert!(desk.send("/agent console").is_err());
    assert_eq!(desk.agent_name(), "edit");
    assert!(desk.send("/agent peer --existing").is_err());
    desk.send("/agent peer")?;
    assert!(!desk.agent_access().tools);
    Ok(())
}
