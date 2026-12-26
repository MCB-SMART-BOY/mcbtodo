//! Exercise two independent SDK windows, a real resident, and a local
//! process whose only transport is the child's private stdin/stdout.
#![cfg(all(target_os = "linux", feature = "host", feature = "native-agent"))]

use anyhow::{Result, ensure};
use mcbtodo_client::{
    Utc,
    desk::{
        AgentDelivery, Assignment, Desk, DeskAction, Performer, QuestionProgress, RunStatus,
        RunUpdate, WriteStatus,
    },
    host::WorkspacePaths,
};
use mcbtodo_domain::Id;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at the current core"]
fn long_question_polling_dispatch_evidence_and_one_checked_delivery() -> Result<()> {
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    let root = paths.vault_root();
    // Start an isolated resident directly. Never inspect, replace or use
    // the host's installed systemd unit or a user's persistent workspace.
    let core =
        std::path::PathBuf::from(std::env::var_os("MCB_RUNTIME_DIR").unwrap()).join("mcbtodo");
    let launch = || {
        let mut child = std::process::Command::new(&core);
        child
            .env_clear()
            .env("HOME", home.path())
            .env("PATH", "/usr/bin")
            .env("TZ", "UTC")
            .stdout(std::process::Stdio::null());
        child
    };
    struct Resident(std::process::Child);
    impl Drop for Resident {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    ensure!(
        launch()
            .args(["workspace", "init", "问答交付"])
            .status()?
            .success()
    );
    let mut resident = Resident(launch().arg("serve").spawn()?);
    let zone = chrono_tz::UTC;
    let deadline = Instant::now() + Duration::from_secs(6);
    let mut desk = loop {
        match Desk::open(&paths, root.clone(), zone, None) {
            Ok(d) => break d,
            Err(e) if resident.0.try_wait()?.is_some() || Instant::now() >= deadline => {
                return Err(e);
            }
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    };
    desk.execute(DeskAction::Add("计时工作".into()))?;
    let item = desk.view.rows[0].item.id;
    desk.focus = Some(item);
    let executor = Performer::Agent("fixture".into());
    desk.assign_work(
        item,
        Assignment {
            executor: Some(executor.clone()),
            ..Default::default()
        },
    )?;
    let config = paths.config_path().with_file_name("shell-agents.toml");
    let dir = config.parent().unwrap();
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    let program = dir.join("local-fixture");
    fs::write(
        &program,
        r#"#!/usr/bin/bash
set -eu
dir=${0%/*}
/usr/bin/cat >> "$dir/inputs"
if [[ -f "$dir/lost" ]]; then exit 1; fi
while [[ ! -f "$dir/release" ]]; do /usr/bin/sleep .05; done
printf '%s\n' '{"message":"private answer"}'
"#,
    )?;
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    fs::write(
        &config,
        format!(
            "[agents.fixture]\nprogram = {}\ntimeout_ms = 12000\n",
            serde_json::json!(program)
        ),
    )?;
    desk.send("/agent fixture")?;
    let ask = |focus| DeskAction::Ask {
        prompt: "private prompt".into(),
        focus,
    };
    let lock = paths
        .state_dir()
        .join(format!("chat-{}.lock", desk.conversation_id()));
    let other = fs::File::open(lock)?;
    other.try_lock()?;
    assert!(
        desk.ask_checked(ask(true), &[], |_| panic!("timed before acquiring lock"))
            .is_err()
    );
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    drop(other);
    fs::set_permissions(&program, fs::Permissions::from_mode(0o600))?;
    assert!(
        desk.ask_checked(ask(true), &[], |_| panic!("timed with unusable program"))
            .is_err()
    );
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700))?;
    assert!(!dir.join("inputs").exists());

    let mut peer = Desk::open(&paths, root.clone(), zone, None)?;
    let mut shown = Arc::new(desk.clone());
    let worker = thread::spawn(move || -> Result<Desk> {
        desk.ask_checked(ask(false), &[], |_| Ok(()))?;
        Ok(desk)
    });
    let deadline = Instant::now() + Duration::from_secs(6);
    while !dir.join("inputs").exists() && !worker.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    peer.execute(DeskAction::Add("来自另一窗口".into()))?;
    assert!(Desk::poll_question_board(&mut shown)?);
    assert!(
        shown
            .view
            .rows
            .iter()
            .any(|r| r.item.title == "来自另一窗口")
    );
    assert!(shown.agent_running());
    assert!(
        !shown
            .messages
            .iter()
            .any(|m| m.text.contains("private prompt"))
    );
    fs::write(dir.join("release"), b"")?;
    let mut desk = worker.join().expect("worker")?;
    assert_eq!(desk.question_progress(), QuestionProgress::Received);
    assert!(desk.merge_question_board(&shown));
    assert_eq!(desk.view.cursor, peer.view.cursor);
    assert!(
        desk.messages
            .last()
            .unwrap()
            .text
            .contains("private answer")
    );

    fs::write(dir.join("lost"), b"")?;
    assert!(desk.ask_checked(ask(false), &[], |_| Ok(())).is_err());
    assert_eq!(desk.question_progress(), QuestionProgress::Unknown);
    fs::remove_file(dir.join("lost"))?;
    desk.focus = Some(item);
    let run = Id::new_v4();
    desk.ask_checked(ask(true), &[], |d| {
        d.update_runs(vec![RunUpdate::Start {
            item,
            run,
            executor,
            at: Utc::now(),
        }])?;
        ensure!(d.write_status() == WriteStatus::Ready);
        Ok(())
    })?;
    assert_eq!(desk.question_progress(), QuestionProgress::Received);
    desk.update_runs(vec![RunUpdate::Receive {
        item,
        run,
        at: Utc::now(),
    }])?;
    let observed = |d: &Desk| {
        d.view
            .rows
            .iter()
            .find(|r| r.item.id == item)
            .unwrap()
            .item
            .execution
            .runs[0]
            .clone()
    };
    peer.refresh()?;
    let receipt = observed(&peer);
    assert_eq!(receipt.agent_delivery, Some(AgentDelivery::ReceiptOnly));
    assert!(!receipt.result.contains("private"));
    let submit = || RunUpdate::Deliver {
        item,
        run,
        result: "reviewed excerpt".into(),
    };
    desk.update_runs(vec![submit()])?;
    assert!(desk.update_runs(vec![submit()]).is_err());
    peer.refresh()?;
    let shared = observed(&peer);
    assert_eq!(shared.ended, receipt.ended);
    assert_eq!(shared.agent_delivery, Some(AgentDelivery::Shared));
    assert_eq!(shared.status, RunStatus::PendingReview);
    assert_eq!(shared.result, "reviewed excerpt");
    peer.update_runs(vec![RunUpdate::Review {
        item,
        run,
        approve: true,
        feedback: "verified".into(),
    }])?;
    desk.refresh()?;
    assert_eq!(observed(&desk).status, RunStatus::Approved);
    assert_eq!(fs::read_to_string(dir.join("inputs"))?.lines().count(), 3);
    Ok(())
}
