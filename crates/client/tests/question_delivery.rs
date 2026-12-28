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

struct Resident(std::process::Child);
impl Drop for Resident {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn local_agent() -> Result<(Desk, Resident, WorkspacePaths, tempfile::TempDir)> {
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
if [[ -f "$dir/suggestion" ]]; then /usr/bin/cat "$dir/suggestion"; exit 0; fi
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
    Ok((desk, resident, paths, home))
}

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at the current core"]
fn long_question_polling_dispatch_evidence_and_one_checked_delivery() -> Result<()> {
    let (mut desk, _resident, paths, _home) = local_agent()?;
    let dir = paths.config_path().parent().unwrap().to_path_buf();
    let program = dir.join("local-fixture");
    let root = paths.vault_root();
    let zone = chrono_tz::UTC;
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
    assert!(desk.question_reply().is_none());
    assert_eq!(desk.interrupted_prompt(), Some("/ask private prompt"));
    let reopened = Desk::open(&paths, root, zone, None)?;
    assert_eq!(reopened.interrupted_prompt(), desk.interrupted_prompt());
    desk.reset_turn_progress();
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    assert_eq!(desk.interrupted_prompt(), reopened.interrupted_prompt());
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

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at the current core"]
fn agent_and_manual_drafts_bind_only_the_attached_middle_interval() -> Result<()> {
    use mcbtodo_domain::{edit::Edit, planning::PlanStatus, workspace::TimeBlock};
    use serde_json::{Value, json};
    let (mut desk, _resident, paths, _home) = local_agent()?;
    let dir = paths.config_path().parent().unwrap().to_path_buf();
    fs::write(dir.join("release"), b"")?;
    let slot = |hour| TimeBlock {
        start: format!("2027-01-05T{hour:02}:00:00Z").parse().unwrap(),
        end: format!("2027-01-05T{:02}:00:00Z", hour + 1)
            .parse()
            .unwrap(),
    };
    desk.execute(DeskAction::Add("三段工作".into()))?;
    let item = desk.view.rows[0].item.id;
    desk.focus = Some(item);
    let stale = desk.view.cursor.clone();
    let before = [slot(9), slot(13), slot(17)];
    desk.set_segments(item, &stale, before.to_vec())?;
    let mut peer = Desk::open(&paths, paths.vault_root(), chrono_tz::Asia::Shanghai, None)?;
    let verify = |peer: &mut Desk, expected: &[TimeBlock]| -> Result<()> {
        peer.refresh()?;
        let work = &peer
            .view
            .rows
            .iter()
            .find(|r| r.item.id == item)
            .unwrap()
            .item;
        assert_eq!(work.blocks().collect::<Vec<_>>(), expected);
        Ok(())
    };
    let ask = |desk: &mut Desk, edit: Value| -> Result<()> {
        fs::write(
            dir.join("suggestion"),
            serde_json::to_vec(&json!({"edits":[edit]}))?,
        )?;
        desk.ask_checked(
            DeskAction::Ask {
                focus: true,
                prompt: "调整第二段".into(),
            },
            &[],
            |_| Ok(()),
        )
    };
    let mut schedule = json!({"action":"schedule","start":"2027-01-05T15:00","end":"16:00"});
    assert!(ask(&mut desk, schedule.clone()).is_err());
    assert_eq!(desk.question_progress(), QuestionProgress::Received);
    let input = fs::read_to_string(dir.join("inputs"))?;
    let payload: Value = serde_json::from_str(&input)?;
    assert_eq!(
        payload["focus"]["extra_blocks"],
        json!([slot(13), slot(17)])
    );
    assert!(ask(&mut desk, json!({"action":"unschedule","remove":slot(12)})).is_err());
    assert!(desk.plans.is_empty());
    verify(&mut peer, &before)?;

    schedule["replace"] = payload["focus"]["extra_blocks"][0].clone();
    ask(&mut desk, schedule)?;
    let plan = desk.plan.as_ref().expect("shared proposal");
    assert_eq!(plan.status, PlanStatus::Draft);
    assert_eq!(plan.source, "agent:fixture");
    let Edit::Schedule {
        replace: Some(old), ..
    } = plan.rows[0].edit
    else {
        panic!("no source")
    };
    assert_eq!(old.start_utc(), slot(13).start);
    assert_eq!(old.end_utc(), slot(13).end);
    verify(&mut peer, &before)?;

    // A second window in another time zone approves, undoes and redoes.
    peer.select_plan(plan.id)?;
    let after = [slot(9), slot(15), slot(17)];
    for (command, expected) in [
        (DeskAction::Review, after),
        (DeskAction::Undo, before),
        (DeskAction::Redo, after),
    ] {
        peer.execute(command)?;
        peer.execute(DeskAction::Confirm)?;
        verify(&mut desk, &expected)?;
    }
    desk.focus = Some(item);
    desk.execute(DeskAction::NewPlan)?;
    let seen = desk.view.cursor.clone();
    assert!(desk.set_segments(item, &seen, before.to_vec()).is_err());
    assert!(
        desk.draft_segment(item, &stale, Some(slot(15)), None)
            .is_err()
    );
    assert!(
        desk.draft_segment(item, &seen, None, Some(slot(19)))
            .is_err()
    );
    desk.draft_segment(item, &seen, Some(slot(15)), None)?;
    verify(&mut peer, &after)?;
    desk.execute(DeskAction::Review)?;
    desk.execute(DeskAction::Confirm)?;
    verify(&mut peer, &[slot(9), slot(17)])?;
    desk.execute(DeskAction::Undo)?;
    desk.execute(DeskAction::Confirm)?;
    verify(&mut peer, &after)
}

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at the current core"]
fn repeated_question_keeps_the_second_reply_when_its_draft_receipt_is_lost() -> Result<()> {
    use mcbtodo_client::desk::UnconfirmedPlan;
    use mcbtodo_domain::{planning::PlanResponse, workspace::service::Reply};
    use mcbtodo_protocol::{
        wire,
        workspace::{Failure, write_result},
    };
    use std::os::unix::net::{UnixListener, UnixStream};

    let (mut desk, _resident, paths, _home) = local_agent()?;
    let dir = paths.config_path().parent().unwrap().to_path_buf();
    fs::write(dir.join("release"), b"")?;
    desk.execute(DeskAction::Add("initial".into()))?;
    desk.focus = Some(desk.view.rows[0].item.id);
    let ask = || DeskAction::Ask {
        prompt: "same question".into(),
        focus: true,
    };
    desk.ask_checked(ask(), &[], |_| Ok(()))?;
    assert_eq!(
        desk.messages.last().unwrap().text,
        "fixture · private answer"
    );

    let first_worker = desk.clone();
    // Forward the small synthetic frames to the actual owner. Lose exactly
    // one response, after the new draft and its identity have been returned.
    fs::write(
        dir.join("suggestion"),
        br#"{"tool":{"id":"2","name":"local","status":"running"}}
{"tool":{"id":"2","name":"local","status":"completed","detail":"private tool B"}}
{"message":"private answer B","edits":[{"action":"edit","title":"new title"}]}
"#,
    )?;
    let socket = paths.socket_path();
    let original = socket.with_extension("source");
    fs::rename(&socket, &original)?;
    let relay = UnixListener::bind(&socket)?;
    let peer = thread::spawn(move || -> Result<Id> {
        for connection in relay.incoming().take(48) {
            let mut downstream = connection?;
            let mut upstream = UnixStream::connect(&original)?;
            let request: serde_json::Value = wire::read(&mut downstream)?;
            wire::write(&mut upstream, &request)?;
            let reply: Result<Reply, Failure> = wire::read(&mut upstream)?;
            if let Ok(Reply::Plan(PlanResponse::Plan(plan))) = reply {
                fs::rename(&original, &socket)?;
                return Ok(plan.id);
            }
            write_result(&mut downstream, reply)?;
        }
        anyhow::bail!("missing draft")
    });
    let error = desk.ask_checked(ask(), &[], |_| Ok(())).unwrap_err();
    assert!(error.is::<UnconfirmedPlan>());
    let plan = peer.join().unwrap()?;
    assert_eq!(desk.question_progress(), QuestionProgress::Received);
    let reply = desk.messages.last().unwrap();
    assert_eq!(reply.text, "fixture · private answer B");
    assert_eq!(reply.actor.as_deref(), Some("fixture"));
    assert_eq!(reply.tools[0].detail, "private tool B");
    assert_eq!(reply.plan, None);
    assert_eq!(desk.question_reply(), Some(reply));
    assert_eq!(
        first_worker.question_reply().unwrap().text,
        "fixture · private answer"
    );
    let mut stale = desk.clone();
    stale.scope = Id::new_v4();
    assert!(stale.question_reply().is_none());
    assert!(desk.interrupted_prompt().is_none());
    let messages = desk.messages.clone();
    assert!(
        desk.ask_checked(
            DeskAction::Ask {
                prompt: "--focus same question".into(),
                focus: false,
            },
            &[],
            |_| panic!("not dispatched")
        )
        .is_err()
    );
    assert_eq!(desk.question_progress(), QuestionProgress::NotSent);
    assert!(desk.question_reply().is_none());
    assert_eq!(desk.messages, messages);
    assert!(!format!("{error:#}").contains("private"));
    desk.refresh()?;
    assert_eq!(desk.plans.len(), 1);
    assert_eq!(desk.plans[0].id, plan);
    assert_eq!(fs::read_to_string(dir.join("inputs"))?.lines().count(), 2);
    Ok(())
}

#[path = "question_delivery/project.rs"]
mod project;
