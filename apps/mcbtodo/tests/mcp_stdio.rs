//! Exercise the real stdio adapter with an isolated Markdown home.
#![cfg(target_os = "linux")]

use anyhow::Result;
use mcbtodo_platform::WorkspacePaths;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    process::{Child, Command, Stdio},
};

const MARKER: &str = "SYNTHETIC_PRIVATE_VALUE";
const WORK: &str = "20000000-0000-4000-8000-000000000001";

fn done() -> Value {
    json!({"id":WORK,"expected_revision":"a".repeat(64)})
}

fn call(paths: &WorkspacePaths, name: &str, args: Value) -> Result<Child> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_mcbtodo"))
        .env_clear()
        .env("HOME", paths.home_dir())
        .arg("--vault")
        .arg(paths.vault_root())
        .args(["mcp", "serve", "--allow-daily-writes"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let request = json!({"jsonrpc":"2.0","id":"stdio","method":"tools/call","params":{
        "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},
        "name":name,"arguments":args
    }});
    writeln!(child.stdin.take().unwrap(), "{request}")?;
    Ok(child)
}

fn result(child: Child) -> Result<Value> {
    let output = child.wait_with_output()?;
    assert!(output.status.success());
    for bytes in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains(MARKER));
    }
    let mut response: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(response["id"], "stdio");
    assert_eq!(response["result"]["resultType"], "complete");
    Ok(response["result"].take())
}

#[test]
fn private_input_and_absent_daemon_are_not_lost_writes() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.prepare_state()?;
    fs::create_dir(paths.vault_root())?;
    for (name, args, code, action) in [
        (
            "daily_review",
            json!({"limit":MARKER}),
            "invalid_arguments",
            "fix_arguments",
        ),
        ("daily_done", done(), "unavailable", "check_service"),
    ] {
        let r = result(call(&paths, name, args)?)?;
        assert_eq!(r["isError"], true);
        let error = &r["structuredContent"];
        assert_eq!(error["outcome"], "not_sent");
        assert_eq!(error["code"], code);
        assert_eq!(error["action"], action);
    }
    Ok(())
}

// Read one real IPC request. Keep listening until the process exits to detect
// an automatic resend even if it would have produced the same receipt.
fn respond_once(reply: Option<mcbtodo_protocol::Response>) -> Result<Value> {
    use mcbtodo_protocol::{Request, wire};
    use std::{
        io::{self, Read},
        os::unix::net::UnixListener,
        thread,
        time::{Duration, Instant},
    };

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.prepare_state()?;
    fs::create_dir(paths.vault_root())?;
    let listener = UnixListener::bind(paths.socket_path())?;
    listener.set_nonblocking(true)?;
    let mut child = call(&paths, "daily_done", done())?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut socket = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                assert!(child.try_wait()?.is_none(), "unexpected MCP exit");
                thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e.into()),
        }
    };
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    assert!(matches!(wire::read(&mut socket)?, Request::Done { target, .. } if target == WORK));
    if let Some(reply) = reply {
        wire::write_reply(&mut socket, reply)?;
    } else {
        // Hold the stream open past the daemon client's deadline. Wait for
        // the client to close it rather than manufacturing an early EOF.
        socket.set_read_timeout(Some(Duration::from_secs(10)))?;
        assert_eq!(socket.read(&mut [0])?, 0);
    }
    drop(socket);
    let response = result(child)?;
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    Ok(response)
}

#[test]
fn markdown_rejection_timeout_mismatched_reply_and_confirmed_warning() -> Result<()> {
    use mcbtodo_domain::{DoneReceipt, Id, ProjectionWarning};
    use mcbtodo_protocol::{ErrorCode, Response};

    let confirmed = |id| {
        Response::Done(Box::new(DoneReceipt {
            id,
            title: "Synthetic work".into(),
            revision: "b".repeat(64),
            completed: true,
            event_id: Some(Id::new_v4()),
            unlocked: vec![],
            projection_warning: Some(ProjectionWarning::RefreshFailed),
        }))
    };
    let rejected = Response::Error {
        code: ErrorCode::StaleRevision,
        message: format!("outcome unknown\n/{MARKER}?session={MARKER}"),
    };
    for (reply, outcome, code, action) in [
        (Some(rejected), "rejected", "stale_revision", "refresh"),
        (None, "unknown", "outcome_unknown", "check_work"),
        (
            Some(confirmed(Id::new_v4())),
            "unknown",
            "invalid_response",
            "check_work",
        ),
    ] {
        let response = respond_once(reply)?;
        assert_eq!(response["isError"], true);
        let error = &response["structuredContent"];
        assert_eq!(error["outcome"], outcome);
        assert_eq!(error["code"], code);
        assert_eq!(error["action"], action);
        assert!(error.get("projection_warning").is_none());
        assert!(error.get("title").is_none());
    }
    let response = respond_once(Some(confirmed(WORK.parse()?)))?;
    assert_ne!(response["isError"], true);
    let receipt = &response["structuredContent"];
    assert_eq!(receipt["outcome"], "confirmed");
    assert_eq!(receipt["id"], WORK);
    assert_eq!(receipt["completed"], true);
    assert!(receipt["event_id"].is_string());
    assert_eq!(receipt["projection_warning"], "refresh_failed");
    assert_eq!(receipt["action"], "refresh");
    Ok(())
}
