//! Exercise the daemon's admission boundary without a CLI capabilities probe
//! or a local manifest check. Every frame carries the same valid write.
#![cfg(all(target_os = "linux", feature = "meros-graph"))]

use anyhow::{Result, ensure};
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_domain::{
    Id,
    workspace::{
        Action, Request,
        access::{Admin, Right, Subject},
        service::{Command, Reply},
    },
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{
    ProtocolError, wire,
    workspace::{Access, ExchangeError, Failure, FailureCode, request_typed},
};
use serde_json::json;
use std::{
    io::Write,
    os::unix::net::UnixStream,
    process::{Child, Command as Process},
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(10);

struct Service(Child);

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(paths: &WorkspacePaths) -> Result<Service> {
    let home = paths.home_dir();
    let mut service = Service(
        Process::new(env!("CARGO_BIN_EXE_mcbtodo"))
            .current_dir(home)
            .env_clear()
            .env("HOME", home)
            .arg("serve")
            .spawn()?,
    );
    let deadline = Instant::now() + TIMEOUT;
    while UnixStream::connect(paths.socket_path()).is_err() {
        ensure!(
            service.0.try_wait()?.is_none(),
            "daemon stopped during startup"
        );
        ensure!(Instant::now() < deadline, "daemon did not start");
        thread::sleep(Duration::from_millis(10));
    }
    Ok(service)
}

#[test]
fn only_the_current_workspace_contract_can_commit_a_ticketed_write() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    paths.prepare_state()?;
    let mut owner = Resident::new(Workspace::create(&paths.vault_root(), "IPC")?, 8)?;
    let Reply::User(user) = owner.handle(Command::Admin(Admin::AddUser {
        name: "Writer".into(),
    }))?
    else {
        unreachable!()
    };
    owner.handle(Command::Admin(Admin::Grant {
        subject: Subject::User(user.id),
        rights: [Right::Read, Right::Write].into(),
        via: None,
    }))?;
    let head = owner.status()?.head;
    let session = Id::new_v4();
    let (ticket, verifier) = Access::issue(&head, session, head.root);
    let file = paths.state_dir().join("writer.ticket");
    paths.write_state_file(&file, &ticket)?;
    let access = Access::from_file(&file, "cli")?;
    owner.handle(Command::Admin(Admin::Open {
        id: session,
        user: user.id,
        verifier,
    }))?;
    let base = owner.status()?.head;
    drop(owner);

    let service = start(&paths)?;
    let root = paths.vault_root().canonicalize()?;
    let socket = paths.socket_path();
    let request_id = Id::new_v4();
    let item = Id::new_v4();
    let write = Command::Work(Request {
        request_id,
        base: base.clone(),
        actions: vec![Action::Add {
            id: item,
            home: base.root,
            title: "Once".into(),
            requires: vec![],
        }],
    });
    let body = json!({
        "access": access,
        "root": root.as_os_str().as_encoded_bytes(),
        "identity": [base.root, base.epoch],
        "operation": write,
    });
    let submit = |version: u16, contract: Option<&str>| -> Result<_, ProtocolError> {
        let mut frame = json!({"protocol_version":version,"body":body});
        if let Some(contract) = contract {
            frame["workspace_contract"] = contract.into();
        }
        let bytes = serde_json::to_vec(&frame)?;
        assert!(bytes.len() <= wire::MAX_FRAME_BYTES as usize);
        let mut stream = UnixStream::connect(&socket)?;
        stream.set_read_timeout(Some(TIMEOUT))?;
        stream.set_write_timeout(Some(TIMEOUT))?;
        stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
        stream.write_all(&bytes)?;
        wire::read::<Result<Reply, Failure>>(&mut stream)
    };
    let send = |operation| request_typed(&socket, &root, Some(&base), &access, operation, TIMEOUT);
    let lookup = Command::Receipt { request_id };
    for (version, contract) in [
        (9, None),
        (11, None),
        (11, Some("segments-v2.plan-set-v1")),
        (12, None),
        (12, Some("segments-v2.plan-set-v1")),
    ] {
        let result = submit(version, contract);
        if version != wire::PROTOCOL_VERSION {
            // A cross-generation diagnostic has no contract or business reply.
            assert!(matches!(result, Err(ProtocolError::UnsupportedContract)));
        } else {
            let failure = result?.unwrap_err();
            assert_eq!(failure.code, FailureCode::UnsupportedVersion);
            assert_eq!(failure.request_id, None);
        }
        assert_eq!(send(&Command::Head)?, Reply::Head(base.clone()));
        assert!(matches!(
            send(&lookup),
            Err(ExchangeError::Rejected(f)) if f.code == FailureCode::ReceiptUnavailable
                && f.request_id == Some(request_id)
        ));
    }

    // The same bytes inside the supported envelope must be admissible.
    let Reply::Receipt(receipt) = submit(12, Some(wire::WORKSPACE_CONTRACT))?? else {
        unreachable!()
    };
    assert_eq!(receipt.created, [item]);
    assert_eq!(receipt.cursor.seq, base.seq + 1);
    assert_eq!(receipt.actor.as_ref().unwrap().session, Some(session));
    assert_eq!(send(&lookup)?, Reply::Receipt(receipt.clone()));
    assert_eq!(send(&write)?, Reply::Receipt(receipt.clone()));
    drop(service);
    let cold = Workspace::open(&root)?;
    assert_eq!(cold.head(), &receipt.cursor);
    assert_eq!(cold.receipt(request_id)?, Some(receipt));
    Ok(())
}
