use super::*;
use crate::desk::agent::Control;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    thread,
};

fn profile(program: &str, protocol: Protocol) -> Profile {
    Profile {
        program: program.into(),
        protocol,
        args: vec![],
        env: vec![],
        tools: false,
        endpoint: None,
        model: None,
        timeout_ms: Some(10000),
    }
}

fn isolated(profile: &Profile, prompt: &[u8]) -> Result<String> {
    let mut output = Vec::new();
    let reply = profile.run(
        prompt,
        |bytes| {
            output.extend_from_slice(bytes);
            Ok(())
        },
        &Control::default(),
        true,
        || Ok(()),
    )?;
    Ok(reply.unwrap_or(String::from_utf8(output)?))
}

#[test]
fn text_never_parses_tool_claims_or_edits_and_requires_complete_utf8() -> Result<()> {
    let text = r#"中文{"edits":[{"action":"clear"}]}"#;
    let mut decoder = stream::Decoder::default();
    for byte in text.as_bytes() {
        decoder.feed_text(&[*byte])?;
    }
    let (response, tools) = decoder.finish_text()?;
    assert_eq!(response.message, text);
    assert!(tools.is_empty() && response.edits.is_empty());
    let mut partial = stream::Decoder::default();
    partial.feed_text(&[0xe4])?;
    assert!(partial.finish_text().is_err());
    assert!(stream::Decoder::default().feed_text(b"\x1b[31m").is_err());
    assert_eq!(plain_input(br#"{"prompt":"hello"}"#)?, "hello\n");
    let prompt = plain_input(br#"{"prompt":"when","focus":{"title":"what"},"timezone":"UTC"}"#)?;
    assert!(prompt.contains("what") && prompt.contains("UTC") && prompt.starts_with("when\n"));
    Ok(())
}

#[test]
fn pi_allows_only_the_local_service_and_fixed_flags() -> Result<()> {
    let mut pi = profile("/usr/bin/pi", Protocol::Pi);
    pi.model = Some("test".into());
    pi.endpoint = Some("https://example.org/v1".into());
    assert!(pi.rpc_settings().is_err());
    pi.endpoint = Some("http://127.0.0.1:9090/v1".into());
    assert!(pi.rpc_settings().is_ok());
    pi.args.push("--tools".into());
    assert!(pi.rpc_settings().is_err());
    pi.args.clear();
    pi.program = "/usr/bin/other".into();
    assert!(pi.rpc_settings().is_err());
    Ok(())
}

#[test]
#[ignore = "requires /usr/bin/pi and bubblewrap with unprivileged user namespaces"]
fn pi_talks_to_loopback_without_tools_or_user_home() -> Result<()> {
    local_chat("/usr/bin/pi", Protocol::Pi)
}

#[test]
#[ignore = "requires /usr/bin/omp and bubblewrap with unprivileged user namespaces"]
fn omp_talks_to_loopback_without_tools_or_user_home() -> Result<()> {
    local_chat("/usr/bin/omp", Protocol::Omp)
}

#[test]
#[ignore = "requires /usr/bin/pi and /usr/bin/omp with Linux user namespaces"]
fn native_read_only_commands_do_not_contact_a_model() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    listener.set_nonblocking(true)?;
    for (path, protocol, command, text) in [
        ("/usr/bin/pi", Protocol::Pi, "/session", "Pi 临时会话"),
        ("/usr/bin/omp", Protocol::Omp, "/tools", "No tools"),
        ("/usr/bin/omp", Protocol::Omp, "/context", "Context window"),
    ] {
        let mut local = profile(path, protocol);
        local.model = Some("test-mcb".into());
        local.endpoint = Some(format!("http://{}/v1", listener.local_addr()?));
        let reply = isolated(&local, command.as_bytes())?;
        assert!(reply.contains(text));
        assert!(matches!(listener.accept(), Err(e) if e.kind()==ErrorKind::WouldBlock));
    }
    Ok(())
}

fn local_chat(path: &str, protocol: Protocol) -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let mut pi = profile(path, protocol);
    pi.model = Some("test-pi".into());
    pi.endpoint = Some(format!("http://{}/v1", listener.local_addr()?));
    listener.set_nonblocking(true)?;
    let worker = thread::spawn(move || serve_text(&listener));

    let output = isolated(&pi, "技能内容测试\n".as_bytes());
    let request = worker.join().unwrap()?;
    let answer = output?;
    assert_eq!(request["model"], "test-pi");
    assert!(request["tools"].as_array().is_none_or(Vec::is_empty));
    assert!(request["messages"].to_string().contains("技能内容测试"));
    assert_eq!(answer.trim(), "Pi local reply");
    Ok(())
}

fn serve_text(listener: &TcpListener) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(8);
    // A configured model must not cause endpoint discovery or a second
    // request. Keep this tiny server strict even if a provider adds probes.
    let mut connection = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10))
            }
            Err(e) => return Err(e.into()),
        }
    };
    connection.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut reader = BufReader::new(&connection);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    ensure!(
        line.starts_with("POST /v1/chat/completions "),
        "unexpected program discovery or model route"
    );
    let mut length = None;
    loop {
        line.clear();
        ensure!(reader.read_line(&mut line)? > 0, "missing headers");
        if line.trim().is_empty() {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = Some(n.trim().parse::<usize>()?);
        }
    }
    let n = length.context("no request size")?;
    ensure!(n < 256 * 1024, "request too large");
    let mut body = vec![0; n];
    reader.read_exact(&mut body)?;
    let request: Value = serde_json::from_slice(&body)?;
    let frame = json!({"id":"test", "object":"chat.completion.chunk", "created":1, "model":"test-pi", "choices":[{"index":0,"delta":{"role":"assistant","content":"Pi local reply"},"finish_reason":"stop"}]});
    let body = format!("data: {frame}\n\ndata: [DONE]\n\n");
    write!(
        connection,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    Ok(request)
}

fn temporary_program(path: &str, protocol: Protocol, endpoint: String) -> Adapter {
    let mut p = profile(path, protocol);
    p.model = Some("test-pi".into());
    p.endpoint = Some(endpoint);
    Adapter {
        name: protocol.label().into(),
        profile: std::sync::Arc::new(p),
        skills: vec![],
        picked: None,
        continuity: Default::default(),
    }
}

#[test]
fn retention_cancel_targets_only_the_running_adapter_even_for_independent_turns() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (mut desk, _) = super::super::tests::configured_desk(&home)?;
    for protocol in [Protocol::Pi, Protocol::Omp] {
        let program = || temporary_program("/unused", protocol, "http://127.0.0.1:1234/v1".into());
        desk.agent = Some(program());
        desk.set_agent_session_continuity(true)?;
        let mut stale = desk.clone();
        stale.agent = Some(program());
        stale.set_agent_session_continuity(true)?;
        let mut foreign = desk.clone();
        std::sync::Arc::make_mut(&mut foreign.view).cursor.epoch = mcbtodo_domain::Id::new_v4();
        assert!(!desk.cancel_agent());
        for sent in [false, true] {
            desk.set_agent_session_continuity(true)?;
            let _turn = desk.start_turn()?;
            if sent {
                desk.turn.mark_sent();
            }
            assert!(!foreign.cancel_agent());
            assert!(!desk.agent_session_expired());
            assert!(stale.cancel_agent());
            assert_eq!(desk.turn.sent(), sent);
            assert!(desk.agent_session_expired());
            assert!(!stale.agent_session_expired());
            assert!(!desk.cancel_agent());
        }
    }
    Ok(())
}

#[test]
fn opt_in_is_shared_only_with_the_same_chat_and_selection() -> Result<()> {
    let home = tempfile::tempdir()?;
    let (mut desk, _) = super::super::tests::configured_desk(&home)?;
    assert!(desk.agent_session_continuity().is_none());
    let program = || {
        temporary_program(
            "/usr/bin/pi",
            Protocol::Pi,
            "http://127.0.0.1:1234/v1".into(),
        )
    };
    desk.agent = Some(program());
    let view = desk.clone();
    assert_eq!(desk.agent_session_continuity(), Some((false, false)));
    view.set_agent_session_continuity(true)?;
    assert_eq!(desk.agent_session_continuity(), Some((true, false)));
    let mut changed = desk.clone();
    std::sync::Arc::make_mut(&mut changed.view).cursor.epoch = mcbtodo_domain::Id::new_v4();
    assert!(changed.agent_session_expired());
    let result = changed
        .agent
        .as_ref()
        .unwrap()
        .continued_text(&changed, "untrusted", &|| {
            panic!("must not try to dispatch before checking identity")
        });
    assert!(result.is_some_and(|r| r.is_err()));
    assert!(desk.agent_session_expired());
    view.set_agent_session_continuity(false)?;
    assert!(!desk.agent_session_expired());
    desk.set_agent_session_continuity(true)?;
    desk.agent = Some(program());
    assert_eq!(desk.agent_session_continuity(), Some((false, false)));
    assert_eq!(view.agent_session_continuity(), Some((true, false)));
    let _busy = desk.start_turn()?;
    assert!(desk.set_agent_session_continuity(true).is_err());
    Ok(())
}

#[test]
#[ignore = "requires Linux user namespaces and real /usr/bin/pi and /usr/bin/omp"]
fn retained_program_sends_only_new_text_while_the_program_remembers() -> Result<()> {
    for (path, protocol, command) in [
        ("/usr/bin/pi", Protocol::Pi, "/session"),
        ("/usr/bin/omp", Protocol::Omp, "/context"),
    ] {
        let temp = tempfile::tempdir()?;
        let (mut desk, _) = super::super::tests::configured_desk(&temp)?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        listener.set_nonblocking(true)?;
        desk.agent = Some(temporary_program(
            path,
            protocol,
            format!("http://{}/v1", listener.local_addr()?),
        ));
        desk.set_agent_session_continuity(true)?;
        let call = |prompt: &str| -> Result<String> {
            let _turn = desk.start_turn()?;
            desk.turn.enable_input(&desk);
            let ((reply, tools), connection) = desk
                .agent
                .as_ref()
                .unwrap()
                .continued_text(&desk, prompt, &|| Ok(()))
                .context("missing enabled session")??;
            connection.accept();
            assert!(tools.is_empty() && reply.edits.is_empty());
            Ok(reply.message)
        };
        for (step, text) in ["第一轮蓝杉", "第二轮白帆"].iter().enumerate() {
            let service = listener.try_clone()?;
            let worker = thread::spawn(move || serve_text(&service));
            let answer =
                call(text).with_context(|| format!("{} prompt {step}", protocol.label()))?;
            let body = worker.join().unwrap()?;
            assert_eq!(answer.trim(), "Pi local reply");
            assert_eq!(desk.agent_session_continuity(), Some((true, true)));
            let messages = body["messages"].to_string();
            assert_eq!(messages.matches("第一轮蓝杉").count(), 1);
            assert_eq!(messages.matches("第二轮白帆").count(), step);
            assert_eq!(messages.matches("Pi local reply").count(), step);
            assert!(body["tools"].as_array().is_none_or(Vec::is_empty));
            let report = call(command)
                .with_context(|| format!("{} local report {step}", protocol.label()))?;
            assert!(!report.is_empty());
            assert!(matches!(listener.accept(),Err(e) if e.kind()==ErrorKind::WouldBlock));
        }
        desk.set_agent_session_continuity(false)?;
        assert!(
            desk.agent
                .as_ref()
                .unwrap()
                .continued_text(&desk, "not enabled", &|| Ok(()))
                .is_none()
        );
        assert!(matches!(listener.accept(), Err(e) if e.kind()==ErrorKind::WouldBlock));
    }
    Ok(())
}

#[test]
#[ignore = "requires Linux bubblewrap with unprivileged user namespaces"]
fn plain_and_json_programs_have_no_real_home_or_vault() -> Result<()> {
    let cat = profile("/usr/bin/cat", Protocol::Text);
    assert_eq!(isolated(&cat, b"/done\n")?, "/done\n");
    let env = profile("/usr/bin/env", Protocol::Text);
    let vars = isolated(&env, b"")?;
    assert!(vars.contains("HOME=/home\n"));
    assert!(!vars.contains("MCB_SESSION") && !vars.contains("API_KEY"));
    let vault = tempfile::tempdir()?;
    let sentinel = vault.path().join("private");
    fs::write(&sentinel, "do not share")?;
    let mut check = profile("/usr/bin/test", Protocol::Json);
    check.args = vec!["!".into(), "-e".into(), sentinel.display().to_string()];
    isolated(&check, b"")?;
    Ok(())
}

#[test]
#[ignore = "requires jq and Linux bubblewrap with unprivileged user namespaces"]
fn documented_json_adapter_and_inflight_revocation() -> Result<()> {
    let mut jq = profile("/usr/bin/jq", Protocol::Json);
    jq.args = vec!["-c".into(), "{message: (.focus.title // .prompt)}".into()];
    let output = isolated(&jq, br#"{"prompt":"check","focus":{"title":"summary"}}"#)?;
    let response = Response::decode(output.as_bytes(), false)?;
    assert_eq!(response.message, "summary");
    let mut slow = profile("/usr/bin/sleep", Protocol::Text);
    slow.args = vec!["6".into()];
    let grants = std::cell::Cell::new(true);
    let result = slow.run(
        b"",
        |_| Ok(()),
        &Control::default(),
        true,
        || {
            ensure!(grants.replace(false), "revoked");
            Ok(())
        },
    );
    assert_eq!(result.unwrap_err().to_string(), "revoked");
    Ok(())
}
