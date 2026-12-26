//! Exercise both IPC 9 roster contracts against a fresh, private workspace.
//! Run separately with the released 0.10.0 binary and the updated runtime.
#![cfg(all(feature = "host", feature = "interactive", target_os = "linux"))]

use anyhow::{Context, Result, ensure};
use mcbtodo_client::{
    Credentials, GrantOutcome,
    desk::{Desk, GrantEdit, ScopeRight::*},
    host::{self, WorkspacePaths},
    workspace::Subject,
};

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at a core implementing IPC 9"]
fn reviewed_rosters_never_downgrade_and_management_needs_its_own_ticket() -> Result<()> {
    ensure!(std::env::var_os("MCB_RUNTIME_DIR").is_some());
    ensure!(std::env::var_os("MCB_SESSION").is_none() && std::env::var_os("MCB_VAULT").is_none());
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().canonicalize()?);
    let root = paths.home_dir().join("workspace");
    // Own the child explicitly so a pre-installed systemd user unit is
    // never started or modified, even on a developer's machine.
    use std::{
        process::{Child, Command, Stdio},
        time::{Duration, Instant},
    };
    struct Resident(Child);
    impl Drop for Resident {
        fn drop(&mut self) {
            drop(self.0.stdin.take());
            let _ = self.0.wait();
        }
    }
    let core = host::installed()?;
    let cli = || {
        let mut command = Command::new(core.path());
        command
            .env_clear()
            .env("HOME", paths.home_dir())
            .arg("--vault")
            .arg(&root);
        command
    };
    ensure!(
        cli()
            .args(["workspace", "init", "Team"])
            .stdout(Stdio::null())
            .status()?
            .success()
    );
    let mut resident = Resident(
        cli()
            .args(["serve", "--attached"])
            .stdin(Stdio::piped())
            .spawn()?,
    );
    let until = Instant::now() + Duration::from_secs(8);
    let owner = loop {
        ensure!(resident.0.try_wait()?.is_none(), "test resident exited");
        match host::connect(&paths, Some(&root), Credentials::from_env()?) {
            Ok(owner) => break owner,
            Err(e) if Instant::now() >= until => return Err(e.into()),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    let desk = Desk::calendar(&paths, root.clone(), chrono_tz::UTC, None, None)?;
    let mut workspace = owner.session(None)?.workspace();
    let team = desk.scope;
    let alice = desk.add_workspace_member(&desk.scope_access()?, "Alice")?;
    let bob = desk.add_workspace_member(&desk.scope_access()?, "Bob")?;
    // The fixture works on both cores. All reviewed changes below must use AdminAt.
    workspace.edit_roster(team, None, Some(alice))?;
    let before = desk.scope_access()?;
    let (members, grants) = desk.team_access_at(&before, team)?;
    assert_eq!(members, [alice]);
    assert!(grants.is_empty());
    let work = desk.grant_team_at(&before, team, [Read, Write].into())?;
    assert!(matches!(work, GrantOutcome::Acknowledged(_)));
    assert!(desk.team_access_at(&before, team).is_err());
    assert!(
        desk.edit_team_at(&before, team, Some(alice), Some(bob))
            .is_err()
    );
    assert_eq!(workspace.roster(team)?, [alice]);
    let management = desk.grant_team_at(&desk.scope_access()?, team, [Manage, Delegate].into())?;
    assert!(matches!(management, GrantOutcome::Acknowledged(_)));
    let personal = desk.update_scope_access(
        &desk.scope_access()?,
        GrantEdit::Give {
            user: alice,
            rights: [Read].into(),
        },
    )?;
    assert!(matches!(personal, GrantOutcome::Acknowledged(_)));
    let reviewed = desk.scope_access()?;
    let (_, grants) = desk.team_access_at(&reviewed, team)?;
    assert_eq!(grants.len(), 2);
    assert!(grants.iter().all(|g| g.subject == Subject::Team(team)));
    assert!(reviewed.users.iter().any(|u| u.id == alice && u.owner));
    let member = desk.switch_member_in(&reviewed, alice)?;
    assert!(member.can_write_work());
    assert!(!member.is_owner() && !member.has_right(Manage) && !member.has_right(Delegate));
    assert!(member.team_access_at(&reviewed, team).is_err());
    assert!(
        member
            .edit_team_at(&reviewed, team, Some(alice), Some(bob))
            .is_err()
    );
    let visible = member.scope_access()?;
    assert!(visible.users.is_empty() && visible.rosters.is_empty());
    assert_eq!(visible.grants.len(), 2);
    let ticket = paths.home_dir().join("manager");
    workspace.issue_ticket(alice, &ticket, true)?;
    let manager = host::connect(&paths, Some(&root), Credentials::from_file(&ticket)?)?;
    assert!(manager.capabilities().identity().is_owner());
    let current = desk.scope_access()?;
    let replace = desk.edit_team_at(&current, team, Some(alice), Some(bob));
    if owner.capabilities().build() == "0.10.0" {
        let error = replace.unwrap_err().to_string();
        assert!(
            error.contains("0.10.0") && error.contains("mcbtodo team"),
            "{error}"
        );
        assert_eq!(workspace.roster(team)?, [alice]);
        assert_eq!(desk.scope_access()?, current);
        return Ok(());
    }
    replace?;
    let changed = desk.scope_access()?;
    assert_eq!(changed.cursor.seq, current.cursor.seq + 1);
    assert_eq!(workspace.roster(team)?, [bob]);
    assert!(manager.session(None).is_err());
    assert_eq!(member.scope_access()?.grants.len(), 1);
    let successor = desk.switch_member_in(&changed, bob)?;
    assert!(successor.can_write_work() && !successor.is_owner());
    let team_read = grants
        .iter()
        .find(|g| g.rights.contains(&Read))
        .context("work grant")?;
    let revoked =
        desk.update_scope_access(&desk.scope_access()?, GrantEdit::Revoke(team_read.id))?;
    assert!(matches!(revoked, GrantOutcome::Acknowledged(_)));
    assert!(successor.scope_access().is_err());
    assert_eq!(member.scope_access()?.grants.len(), 1);
    Ok(())
}
