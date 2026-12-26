//! Run with a compatible core selected through MCB_RUNTIME_DIR. An interrupted
//! process has already staged its result. Recovery never needs a model account.
#![cfg(all(target_os = "linux", feature = "host", feature = "native-agent"))]

use anyhow::{Result, ensure};
use mcbtodo_client::{
    Utc,
    desk::{
        Assignment, BackgroundState, Desk, DeskAction, Performer, RunStatus, RunUpdate,
        WriteStatus, workspace::Target,
    },
    host::WorkspacePaths,
};
use mcbtodo_domain::Id;
use std::{fs, io::Write, os::unix::fs::OpenOptionsExt};

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at a core implementing the current workspace contract"]
fn a_full_size_staged_delivery_survives_restart_and_can_only_be_recovered_once() -> Result<()> {
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    let root = paths.vault_root();
    let target = Target::discover(&paths, Some(&root))?;
    let zone = chrono_tz::UTC;
    let (_, initial) = target.connect(&paths, Some(zone), None, "交付测试");
    let mut desk = initial?;
    desk.execute(DeskAction::Add("交付检查".into()))?;
    let item = desk.view.rows[0].item.id;
    let run = Id::new_v4();
    let executor = Performer::Agent("offline".into());
    desk.assign_work(
        item,
        Assignment {
            executor: Some(executor.clone()),
            ..Default::default()
        },
    )?;
    desk.update_runs(vec![RunUpdate::Start {
        item,
        run,
        executor,
        at: Utc::now() - chrono::Duration::minutes(1),
    }])?;
    assert_eq!(desk.write_status(), WriteStatus::Ready);
    let before = desk.view.cursor.clone();
    let lock = paths.state_dir().join(format!(
        "job-{}-{}-{}-{item}-{run}.lock",
        before.root,
        before.epoch,
        desk.user_id()
    ));
    paths.write_state_file(&lock, b"")?;
    paths.write_state_file(&lock.with_extension("sent"), b"1")?;
    drop(desk);

    // Simulate a worker losing its connection after saving the end record.
    let result = "汉字\"\n".repeat(1024);
    assert_eq!(result.len(), 8192);
    let at = Utc::now();
    let bytes = serde_json::to_vec(&RunUpdate::Finish {
        item,
        run,
        at,
        success: true,
        result: result.clone(),
    })?;
    let staged = lock.with_extension("result");
    let mut file = fs::File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staged)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    let mut reopened = Desk::calendar(&paths, root.clone(), zone, None, None)?;
    let saved = BackgroundState::ResultSaved;
    assert_eq!(reopened.background_state(item, run)?, Some(saved));
    assert!(
        reopened
            .recover_background(item, run, BackgroundState::Interrupted)
            .is_err()
    );
    // A second temporary outage during recovery must leave the only
    // copy untouched, even if the worker is no longer alive.
    let socket = paths.socket_path();
    let offline = socket.with_extension("offline");
    fs::rename(&socket, &offline)?;
    let attempted = reopened.recover_background(item, run, saved);
    fs::rename(offline, socket)?;
    assert!(attempted.is_err());
    assert_eq!(reopened.view.cursor, before);
    assert_eq!(fs::read(&staged)?, bytes);
    reopened.recover_background(item, run, saved)?;
    assert_eq!(reopened.write_status(), WriteStatus::Ready);
    assert!(!staged.try_exists()? && !lock.try_exists()?);
    assert!(reopened.recover_background(item, run, saved).is_err());
    drop(reopened);
    let verified = Desk::calendar(&paths, root, zone, None, None)?;
    assert_eq!(verified.view.cursor.seq, before.seq + 1);
    let runs = &verified.view.rows[0].item.execution.runs;
    assert_eq!(runs.len(), 1);
    assert_eq!(runs[0].id, run);
    assert_eq!(runs[0].ended, Some(at));
    assert_eq!(runs[0].status, RunStatus::PendingReview);
    assert_eq!(runs[0].result, result);
    Ok(())
}
