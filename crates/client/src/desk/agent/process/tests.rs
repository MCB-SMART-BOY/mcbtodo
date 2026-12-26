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
    profile.run(
        prompt,
        |bytes| {
            output.extend_from_slice(bytes);
            Ok(())
        },
        &Control::default(),
        true,
        || Ok(()),
    )?;
    Ok(String::from_utf8(output)?)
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
    assert!(pi.pi_settings().is_err());
    pi.endpoint = Some("http://127.0.0.1:9090/v1".into());
    assert!(pi.pi_settings().is_ok());
    pi.args.push("--tools".into());
    assert!(pi.pi_settings().is_err());
    pi.args.clear();
    pi.program = "/usr/bin/other".into();
    assert!(pi.pi_settings().is_err());
    Ok(())
}

#[test]
#[ignore = "requires /usr/bin/pi and bubblewrap with unprivileged user namespaces"]
fn pi_talks_to_loopback_without_tools_or_user_home() -> Result<()> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let mut pi = profile("/usr/bin/pi", Protocol::Pi);
    pi.model = Some("test-pi".into());
    pi.endpoint = Some(format!("http://{}/v1", listener.local_addr()?));
    listener.set_nonblocking(true)?;
    let worker = thread::spawn(move || -> Result<Value> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut connection = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(15))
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
            "unexpected route"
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
    });
    let output = isolated(&pi, "技能内容测试\n".as_bytes());
    let request = worker.join().unwrap()?;
    assert_eq!(request["model"], "test-pi");
    assert!(request["tools"].as_array().is_none_or(Vec::is_empty));
    assert!(request["messages"].to_string().contains("技能内容测试"));
    let answer = output?;
    assert_eq!(answer.trim(), "Pi local reply");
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
