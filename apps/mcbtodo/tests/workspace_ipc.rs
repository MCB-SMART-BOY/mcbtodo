//! Exercise admission and recovery against the current daemon with a private writer ticket.
#![cfg(all(target_os = "linux", feature = "meros-graph"))]

use anyhow::{Result, ensure};
use mcbtodo_application::workspace::{Resident, Workspace};
use mcbtodo_domain::{
    Id,
    workspace::{
        Action, Cursor, Request,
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
    path::PathBuf,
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

fn writer(paths: &WorkspacePaths) -> Result<(PathBuf, Id, Cursor)> {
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
    owner.handle(Command::Admin(Admin::Open {
        id: session,
        user: user.id,
        verifier,
    }))?;
    Ok((file, session, owner.status()?.head))
}

#[test]
fn only_the_current_workspace_contract_can_commit_a_ticketed_write() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let (ticket, session, base) = writer(&paths)?;
    let access = Access::from_file(&ticket, "cli")?;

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
    let current = wire::PROTOCOL_VERSION;
    let unsupported = current.wrapping_add(1);
    for (version, contract) in [
        (unsupported, None),
        (unsupported, Some(wire::WORKSPACE_CONTRACT)),
        (current, None),
        (current, Some("unknown-contract")),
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
    let Reply::Receipt(receipt) = submit(current, Some(wire::WORKSPACE_CONTRACT))?? else {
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

#[test]
fn sdk_reconciles_pending_writes_after_restart() -> Result<()> {
    use mcbtodo_client::{Credentials, DailyAction, SubmitOutcome, TimeZone, host};

    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let (ticket, _, base) = writer(&paths)?;
    let connect = || host::connect(&paths, None, Credentials::from_file(&ticket)?);
    let owner = start(&paths)?;
    let session = connect()?.session(None)?;
    let create = session.prepare_daily(
        session.identity()?.cursor(),
        TimeZone::UTC,
        [DailyAction::Add {
            title: "One".into(),
        }],
    )?;
    let SubmitOutcome::Acknowledged(first) = session.submit(&create) else {
        anyhow::bail!("creation was not acknowledged")
    };
    drop(owner);

    // A retried write must return its first receipt even across a daemon restart.
    let _replacement = start(&paths)?;
    let fresh = connect()?;
    assert_eq!(session.reconcile(&create.pending())?, first);
    let SubmitOutcome::Acknowledged(retry) = session.submit(&create) else {
        anyhow::bail!("retry was not acknowledged")
    };
    assert_eq!(retry, first);
    let done = session.prepare_daily(
        first.cursor(),
        TimeZone::UTC,
        [DailyAction::Complete(first.created()[0])],
    )?;
    let SubmitOutcome::Acknowledged(second) = session.submit(&done) else {
        anyhow::bail!("completion was not acknowledged")
    };
    assert_eq!(second.cursor().sequence(), base.seq + 2);
    assert_eq!(fresh.session(None)?.reconcile(&done.pending())?, second);
    Ok(())
}
