//! Lose a real committed response between the owner and SDK, before MCP can
//! encode it. Count attempted writes, since cursor equality alone can hide a retry.
use super::*;
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_domain::workspace::service::{Command as Request, Reply};
use mcbtodo_protocol::workspace::{read_authorized, secret, write_result};
use std::{io, os::unix::net::UnixListener};

fn once(f: &Fixture, item: &str, name: &str, arguments: Value) -> Result<(Value, usize)> {
    let root = WorkspacePaths::from_home(f.home.path().to_owned())
        .vault_root()
        .canonicalize()?;
    let mut owner = Resident::new(Workspace::open(&root)?, 8)?;
    let base = owner.status()?.head;
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.prepare_state()?;
    let key = secret();
    let listener = UnixListener::bind(paths.socket_path())?;
    listener.set_nonblocking(true)?;
    let mut peer = Process(
        f.peer()
            .env("HOME", home.path())
            .args(["mcp", "serve", "--allow-run", item])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let frame = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
        "_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},
        "name":name, "arguments":arguments
    }});
    writeln!(peer.0.stdin.take().unwrap(), "{frame}")?;
    let mut writes = 0;
    let deadline = Instant::now() + Duration::from_secs(10);
    while peer.0.try_wait()?.is_none() {
        ensure!(Instant::now() < deadline, "MCP did not exit");
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let (caller, request) = read_authorized(&mut stream, &root, (base.root, base.epoch), &key)?;
        let submit = matches!(&request, Request::Scoped { operation, .. }
            if matches!(operation.as_ref(), Request::SubmitRun { .. }));
        let reply = owner.handle_as(caller, request)?;
        if submit {
            writes += 1;
            assert!(matches!(reply, Reply::RunReceipt(Some(_))));
            continue; // Commit succeeded. Close the socket before returning any bytes.
        }
        write_result(&mut stream, Ok(reply))?;
    }
    assert!(peer.0.wait()?.success());
    let frame: Value = serde_json::from_reader(peer.0.stdout.take().unwrap())?;
    assert_eq!(frame["id"], 1);
    assert!(frame.get("error").is_none());
    assert!(!frame.to_string().contains(PRIVATE));
    Ok((frame, writes))
}

#[test]
fn a_lost_owner_reply_is_unknown_then_checked_after_reopening_sqlite() -> Result<()> {
    let mut f = Fixture::new("read,write")?;
    let item = cli(f.scoped(), &["add", PRIVATE, "--ids"], None)?;
    f.prepare_and_apply(&["assign", &item, &f.member])?;
    let base = f.json(&["workspace", "head"])?;
    f.service.0.kill()?;
    f.service.0.wait()?;
    let key = Uuid::new_v4();
    let run = Uuid::new_v4();
    let args = json!({"base":base,"request_id":key,"run":run});
    let (lost, writes) = once(&f, &item, "run_start", args)?;
    assert_eq!(writes, 1);
    assert_eq!(lost["result"]["isError"], true);
    let error = &lost["result"]["structuredContent"];
    assert_eq!(error["outcome"], "unknown");
    assert_eq!(error["action"], "check_receipt");
    assert!(error.get("commit").is_none());
    let query = json!({"request_id":key,"run":run,"operation":"start"});
    for field in ["request_id", "run", "operation"] {
        assert_eq!(error[field], query[field]);
    }
    let (checked, writes) = once(&f, &item, "run_receipt", query)?;
    assert_eq!(writes, 0);
    assert_ne!(checked["result"]["isError"], true);
    let receipt = &checked["result"]["structuredContent"];
    assert_eq!(receipt["item"], item);
    assert_eq!(receipt["status"], "running");
    assert!(receipt["commit"].is_string());
    for field in ["request_id", "run", "operation"] {
        assert_eq!(receipt[field], error[field]);
    }
    assert_eq!(receipt["cursor"]["seq"], base["seq"].as_u64().unwrap() + 1);
    Ok(())
}
