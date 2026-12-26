//! Drive the real CLI/MCP entry points. Corrupt only the outgoing receipt,
//! after a real user's transaction has reached the SQLite workspace.
#![cfg(all(target_os = "linux", feature = "meros-graph"))]

use anyhow::{Result, ensure};
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_domain::{
    Id,
    workspace::{
        Cursor, Receipt,
        access::{Admin, Caller, Right},
        service::{Command, Reply},
    },
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::workspace::{Access, read_authorized, write_result};
use serde_json::{Value, json};
use std::{
    io::{self, Write},
    os::unix::net::UnixListener,
    process::{Command as Process, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
enum Principal {
    Named,
    NamedScoped,
    Owner,
}

fn exercise(
    principal: Principal,
    args: &[&str],
    input: impl FnOnce(&Cursor) -> String,
    mut corrupt: impl FnMut(&mut Receipt),
) -> Result<(Output, Vec<Receipt>, usize)> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.prepare_state()?;
    let root = paths.vault_root();
    let mut owner = Resident::new(Workspace::create(&root, "Receipt tests")?, 8)?;
    let mut cli = Process::new(env!("CARGO_BIN_EXE_mcbtodo"));
    cli.env_clear().env("HOME", home.path());
    let key = mcbtodo_protocol::workspace::secret();
    match principal {
        Principal::Named | Principal::NamedScoped => {
            let Reply::User(user) = owner.handle(Command::Admin(Admin::AddUser {
                name: "Peer".into(),
            }))?
            else {
                unreachable!()
            };
            let user = user.id;
            owner.handle(Command::Admin(Admin::Grant {
                subject: mcbtodo_domain::workspace::access::Subject::User(user),
                rights: [Right::Read, Right::Write].into(),
                via: None,
            }))?;
            let id = Id::new_v4();
            let head = owner.status()?.head;
            let (ticket, verifier) = Access::issue(&head, id, head.root);
            let file = paths.state_dir().join("ticket");
            paths.write_state_file(&file, &ticket)?;
            owner.handle(Command::Admin(Admin::Open { id, user, verifier }))?;
            cli.env("MCB_SESSION", file);
            if matches!(principal, Principal::NamedScoped) {
                cli.arg("--scope").arg(head.root.to_string());
            }
        }
        Principal::Owner => {
            paths.write_state_file(&paths.socket_path().with_extension("owner"), key.as_bytes())?;
        }
    }
    let base = owner.status()?.head;
    let root = root.canonicalize()?;
    let listener = UnixListener::bind(paths.socket_path())?;
    listener.set_nonblocking(true)?;
    let mut child = cli
        .args(args)
        .current_dir(home.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input(&base).as_bytes())?;
    let mut exchanges = 0;
    let mut receipts = vec![];
    let deadline = Instant::now() + Duration::from_secs(8);
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            child.kill()?;
            child.wait()?;
            anyhow::bail!("workspace client did not exit");
        }
        let mut stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        let (caller, operation) =
            read_authorized(&mut stream, &root, (base.root, base.epoch), &key)?;
        // A historical receipt may legitimately originate from another frontend.
        let inner = match &operation {
            Command::Scoped { operation, .. } => operation.as_ref(),
            command => command,
        };
        if let Command::Receipt { request_id } = inner {
            let mut work = request(&base);
            work["request_id"] = json!(request_id);
            owner.handle_as(
                Caller {
                    input: "mcp".into(),
                    session: caller.session.clone(),
                },
                Command::Work(serde_json::from_value(work)?),
            )?;
        }
        let mut reply = owner.handle_as(caller, operation)?;
        exchanges += 1;
        if let Reply::Receipt(r) = &mut reply {
            receipts.push(r.clone());
            corrupt(r);
        }
        write_result(&mut stream, Ok(reply))?;
    }
    let out = child.wait_with_output()?;
    ensure!(owner.status()?.head.seq == base.seq + 1, "{out:?}");
    Ok((out, receipts, exchanges))
}

fn request(base: &Cursor) -> Value {
    json!({"request_id":Id::new_v4(), "base":base, "actions":[
        {"op":"add", "id":Id::new_v4(), "home":base.root, "title":"Once"}
    ]})
}

#[test]
fn mcp_requires_the_bound_actor_even_on_a_durable_retry() -> Result<()> {
    let mut attempt = 0;
    let (out, receipts, exchanges) = exercise(
        Principal::Named,
        &["mcp", "serve", "--allow-work-changes"],
        |base| {
            let mut lines = vec![
                json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
                    "protocolVersion":"2025-11-25","clientInfo":{"name":"test","version":"1"},"capabilities":{}
                }}),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            ];
            let req = request(base);
            for id in 1..=8 {
                lines.push(
                    json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{
                        "name":"workspace_submit","arguments":{"request":req}
                    }}),
                );
            }
            lines.iter().map(|v| format!("{v}\n")).collect()
        },
        |r| {
            attempt += 1;
            let actor = r.actor.as_mut().unwrap();
            match attempt {
                1 => actor.user = Id::new_v4(),
                2 => actor.session = Some(Id::new_v4()),
                3 => actor.scope = Id::new_v4(),
                4 => actor.input = "cli".into(),
                5 => r.actor = None,
                6 => r.cursor.seq += 1,
                7 => r.request_id = Id::new_v4(),
                8 => {}
                _ => panic!("client retried a write"),
            }
        },
    )?;
    assert!(out.status.success(), "{out:?}");
    assert_eq!(exchanges, 2 + 8); // capabilities, read authorization, one exchange per call
    assert_eq!(receipts.len(), 8);
    assert!(receipts.iter().all(|r| r == &receipts[0]));
    let replies: Vec<Value> = serde_json::Deserializer::from_slice(&out.stdout)
        .into_iter()
        .collect::<serde_json::Result<_>>()?;
    assert_eq!(replies.len(), 9);
    for reply in &replies[1..8] {
        let result = &reply["result"];
        assert_eq!(result["isError"], true, "{reply}");
        assert!(result.get("structuredContent").is_none());
        let message = result["content"][0]["text"].as_str().unwrap();
        assert!(
            message.contains("outcome unknown")
                && message.contains(&receipts[0].request_id.to_string()),
            "{message}"
        );
    }
    assert_eq!(
        replies[8]["result"]["structuredContent"],
        json!(receipts[0])
    );
    Ok(())
}

#[test]
fn cli_rejects_unrelated_daily_and_prepared_receipts_without_resubmitting() -> Result<()> {
    for (principal, prepared, missing_session) in [
        (Principal::Named, false, false),
        (Principal::Named, true, true),
        (Principal::Named, true, false),
        (Principal::NamedScoped, true, true),
        (Principal::NamedScoped, true, false),
        (Principal::Owner, true, false),
        (Principal::Owner, false, false),
    ] {
        let (out, receipts, exchanges) = exercise(
            principal,
            if prepared {
                &["workspace", "apply"]
            } else {
                &["add", "Once", "--json"]
            },
            |base| {
                if prepared {
                    request(base).to_string()
                } else {
                    String::new()
                }
            },
            |r| {
                let actor = r.actor.as_mut().unwrap();
                if missing_session {
                    actor.session = None;
                } else {
                    actor.user = Id::new_v4();
                }
            },
        )?;
        assert_eq!(exchanges, if prepared { 2 } else { 3 });
        assert_eq!(receipts.len(), 1);
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        let message = String::from_utf8(out.stderr)?;
        assert!(
            message.contains("outcome unknown")
                && message.contains(&receipts[0].request_id.to_string()),
            "{message}"
        );
    }
    Ok(())
}

#[test]
fn only_managers_can_audit_a_previous_epoch_of_the_same_root() -> Result<()> {
    let previous = Id::new_v4();
    let lookup = |principal, change: fn(&mut Receipt)| {
        exercise(
            principal,
            &["workspace", "receipt", &Id::new_v4().to_string()],
            |_| String::new(),
            |r| {
                r.cursor.epoch = previous;
                change(r);
            },
        )
    };
    let (out, mut receipts, _) = lookup(Principal::Owner, |_| {})?;
    assert!(out.status.success(), "{out:?}");
    let mut expected = receipts.pop().unwrap();
    expected.cursor.epoch = previous;
    assert_eq!(serde_json::from_slice::<Receipt>(&out.stdout)?, expected);
    for (out, _, _) in [
        lookup(Principal::Named, |_| {})?,
        lookup(Principal::Owner, |r| r.cursor.root = Id::new_v4())?,
        lookup(Principal::Owner, |r| r.cursor.epoch = Id::nil())?,
        lookup(Principal::Owner, |r| r.request_id = Id::new_v4())?,
    ] {
        assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
    }
    Ok(())
}

#[test]
fn named_cli_can_query_its_own_mcp_receipt_only() -> Result<()> {
    for (principal, wrong_user) in [
        (Principal::Named, false),
        (Principal::Named, true),
        (Principal::NamedScoped, false),
        (Principal::NamedScoped, true),
    ] {
        let (out, receipts, _) = exercise(
            principal,
            &["workspace", "receipt", &Id::new_v4().to_string()],
            |_| String::new(),
            |r| {
                if wrong_user {
                    r.actor.as_mut().unwrap().user = Id::new_v4();
                }
            },
        )?;
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].actor.as_ref().unwrap().input, "mcp");
        if wrong_user {
            assert!(!out.status.success() && out.stdout.is_empty(), "{out:?}");
        } else {
            assert!(out.status.success(), "{out:?}");
            assert_eq!(serde_json::from_slice::<Receipt>(&out.stdout)?, receipts[0]);
        }
    }
    Ok(())
}

#[test]
fn segments_mcp_scoped_write_and_read_use_same_id_and_full_calendar() -> Result<()> {
    let item = Id::new_v4();
    let blocks = json!([
        {"start":"2026-12-15T01:00:00Z","end":"2026-12-15T02:00:00Z"},
        {"start":"2026-12-17T15:30:00Z","end":"2026-12-17T16:30:00Z"}
    ]);
    let (out, receipts, _) = exercise(
        Principal::NamedScoped,
        &["mcp", "serve", "--allow-work-changes"],
        |base| {
            let req = json!({"base":base,"request_id":Id::new_v4(),"actions":[
                {"op":"add","home":base.root,"id":item,"title":"A report"},
                {"op":"segments","id":item,"blocks":blocks}
            ]});
            [
                json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
                    "protocolVersion":"2025-11-25","clientInfo":{"name":"test","version":"1"},"capabilities":{}
                }}),
                json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"workspace_submit","arguments":{"request":req}}}),
                json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"daily_show","arguments":{"target":item}}}),
            ].iter().map(|v|format!("{v}\n")).collect()
        },
        |_| {},
    )?;
    assert!(out.status.success(), "{out:?}");
    let replies: Vec<Value> = serde_json::Deserializer::from_slice(&out.stdout)
        .into_iter()
        .collect::<serde_json::Result<_>>()?;
    assert!(replies[1].to_string().contains("segments"));
    assert_eq!(receipts.len(), 1);
    let row = &replies[3]["result"]["structuredContent"]["rows"][0]["item"];
    assert_eq!(row["id"], json!(item), "{:?}", replies[3]);
    assert_eq!(row["block"], blocks[0]);
    assert_eq!(row["extra_blocks"][0], blocks[1]);
    Ok(())
}
