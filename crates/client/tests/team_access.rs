//! Exercise a full calendar week, roster replacement and replay on a private IPC 12 resident.
#![cfg(all(feature = "host", feature = "interactive", target_os = "linux"))]

use anyhow::{Context, Result, ensure};
use mcbtodo_client::{
    Credentials, GrantOutcome,
    desk::{Desk, GrantEdit, ScopeRight::*},
    host::{self, WorkspacePaths},
    workspace::Subject,
};

#[test]
#[ignore = "requires MCB_RUNTIME_DIR pointing at a core implementing IPC 12"]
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
            // Failed assertions can leave leases open in earlier variables.
            let deadline = Instant::now() + Duration::from_secs(4);
            while self.0.try_wait().is_ok_and(|r| r.is_none()) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = self.0.kill();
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
    let mut desk = Desk::calendar(&paths, root.clone(), chrono_tz::UTC, None, None)?;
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
    use mcbtodo_client::{
        desk::{Assignment, Performer, RunUpdate, environment::ResourceEdit},
        model::Id,
        workspace::{Action, Request},
    };
    let course_name = "课程";
    desk.refresh()?;
    desk.edit_resource(
        desk.view.cursor.clone(),
        ResourceEdit::Child {
            home: team,
            name: course_name.into(),
        },
    )?;
    desk.refresh()?;
    let course = desk
        .scopes
        .iter()
        .find(|s| s.name == course_name)
        .context("course")?
        .id;
    let report = Id::new_v4();
    let project = Id::new_v4();
    for (home, id, title) in [(team, project, "校园影展"), (course, report, "课堂报告")] {
        owner
            .session(Some(home.to_string().parse()?))?
            .workspace()
            .work(Request {
                request_id: Id::new_v4(),
                base: workspace.head()?,
                actions: vec![Action::Add {
                    id,
                    home,
                    title: title.into(),
                    requires: vec![],
                }],
            })?;
    }
    desk.refresh()?;
    desk.edit_resource(
        desk.view.cursor.clone(),
        ResourceEdit::Collect {
            scope: team,
            item: report,
        },
    )?;
    desk.refresh()?;
    use mcbtodo_client::{
        desk::{DeskAction, RunStatus},
        workspace::{PlanRequest, TimeBlock},
    };
    desk.focus = Some(project);
    let segments = vec![
        TimeBlock {
            start: "2026-12-22T09:00:00Z".parse()?,
            end: "2026-12-22T10:00:00Z".parse()?,
        },
        TimeBlock {
            start: "2026-12-24T13:00:00Z".parse()?,
            end: "2026-12-24T15:00:00Z".parse()?,
        },
    ];
    desk.set_segments(project, &desk.view.cursor.clone(), segments.clone())?;
    desk.edit_resource(
        desk.view.cursor.clone(),
        ResourceEdit::Create {
            home: team,
            markdown: true,
            text: "# 影展\n周四交初稿".into(),
        },
    )?;
    desk.refresh()?;
    let date = "2026-12-24".parse()?;
    let week = desk.my_week(date)?;
    let bound = owner.session(None)?.week(date, chrono_tz::UTC)?;
    assert!(
        bound
            .rows
            .iter()
            .all(|r| r.targets.len() == 1 && r.targets[0].to_string() == team.to_string())
    );
    assert_eq!(week.rows.len(), 2);
    assert_eq!(
        week.rows.iter().find(|i| i.id == report).unwrap().targets,
        [course, team]
    );
    let mut member = member;
    member.refresh()?;
    let own = member.my_week(date)?;
    assert_eq!(own.rows.len(), 1);
    assert_eq!(own.rows[0].id, project);
    assert_eq!(own.rows[0].blocks, segments);
    assert!(!own.rows[0].can_draft);
    assert!(!own.names.contains_key(&course));
    assert!(
        member
            .draft_week_deadlines(&own.cursor, course, &[(report, date)])
            .is_err()
    );
    desk.draft_week_deadlines(&week.cursor, course, &[(report, date)])?;
    assert_eq!(desk.scope, course);
    assert_eq!(desk.plan.as_ref().unwrap().rows[0].id, report);
    assert_eq!(desk.view.rows[0].item.due, None);
    desk.enter_scope(team)?;
    desk.refresh()?;
    assert!(
        desk.draft_week_deadlines(&week.cursor, team, &[(project, date)])
            .is_err()
    );
    desk.execute(DeskAction::Notes)?;
    let notes = workspace.notes()?;
    let note = &notes.notes[0];
    desk.draft_week_deadlines(&desk.view.cursor.clone(), team, &[(project, date)])?;
    let plan = desk.plan.clone().context("material draft")?;
    assert!(plan.basis.is_some());
    desk.refresh()?;
    desk.edit_resource(
        desk.view.cursor.clone(),
        ResourceEdit::Revise {
            home: team,
            id: note.resource,
            expected_revision: Some(note.revision),
            media: "text/markdown".into(),
            text: "# 影展\n周四交带海报的初稿".into(),
        },
    )?;
    assert!(
        workspace
            .plan(
                chrono_tz::UTC,
                PlanRequest::Apply {
                    id: plan.id,
                    proof: plan.proof
                }
            )
            .is_err()
    );
    desk.refresh()?;
    assert_eq!(
        desk.view
            .rows
            .iter()
            .find(|r| r.item.id == project)
            .unwrap()
            .item
            .due,
        None
    );
    desk.execute(DeskAction::Notes)?;
    desk.draft_week_deadlines(&desk.view.cursor.clone(), team, &[(project, date)])?;
    desk.execute(DeskAction::Review)?;
    desk.execute(DeskAction::Confirm)?;
    let follow = Id::new_v4();
    owner.session(None)?.workspace().work(Request {
        request_id: Id::new_v4(),
        base: workspace.head()?,
        actions: vec![Action::Add {
            id: follow,
            home: team,
            title: "发布首映通知".into(),
            requires: vec![project],
        }],
    })?;
    desk.refresh()?;
    desk.assign_work(
        project,
        Assignment {
            executor: Some(Performer::Me),
            reviewer: Some(Performer::Member(alice)),
            observers: vec![],
        },
    )?;
    let run = Id::new_v4();
    desk.update_runs(vec![RunUpdate::Start {
        item: project,
        run,
        executor: Performer::Me,
        at: "2026-12-22T09:00:00Z".parse()?,
    }])?;
    desk.update_runs(vec![RunUpdate::Finish {
        item: project,
        run,
        at: "2026-12-22T09:45:00Z".parse()?,
        success: true,
        result: "初稿".into(),
    }])?;
    desk.focus = Some(project);
    desk.complete(project, &desk.view.cursor.clone())?;
    assert!(
        desk.view
            .rows
            .iter()
            .any(|r| r.item.id == follow && r.ready)
    );
    let pending = desk.team_duties_at(&desk.scope_access()?)?;
    assert!(
        pending
            .iter()
            .any(|d| d.user == alice && d.work == project && d.role == "待复核" && d.completed)
    );
    let review = || RunUpdate::Review {
        item: project,
        run,
        approve: false,
        feedback: "补上日期".into(),
    };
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
    let mut successor = desk.switch_member_in(&changed, bob)?;
    member.refresh()?;
    assert!(member.update_runs(vec![review()]).is_err());
    assert!(successor.update_runs(vec![review()]).is_err());
    desk.refresh()?;
    desk.assign_work(
        project,
        Assignment {
            executor: Some(Performer::Me),
            reviewer: Some(Performer::Member(bob)),
            observers: vec![],
        },
    )?;
    successor.refresh()?;
    successor.update_runs(vec![review()])?;
    desk.refresh()?;
    let returned = desk.team_duties_at(&desk.scope_access()?)?;
    assert!(returned.iter().any(|d| d.user == desk.user_id()
        && d.work == project
        && d.role == "退回跟进"
        && d.completed));
    assert!(!returned.iter().any(|d| d.user == alice));
    assert!(successor.can_write_work() && !successor.is_owner());
    let end = workspace.head()?;
    // Simulate a crash with open window leases. An orderly EOF intentionally waits for them.
    resident.0.kill()?;
    drop(resident);
    let mut restart = Resident(
        cli()
            .args(["serve", "--attached"])
            .stdin(Stdio::piped())
            .spawn()?,
    );
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        ensure!(restart.0.try_wait()?.is_none(), "restarted resident exited");
        match workspace.head() {
            Ok(h) => {
                assert_eq!(h, end);
                break;
            }
            Err(e) if Instant::now() >= until => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    let saved = Desk::calendar(&paths, root.clone(), chrono_tz::UTC, Some(date), None)?;
    let work = &saved
        .view
        .rows
        .iter()
        .find(|r| r.item.id == project)
        .context("saved project")?
        .item;
    assert!(!work.status.is_active());
    assert_eq!(work.due, Some(date));
    assert_eq!(work.blocks().collect::<Vec<_>>(), segments);
    assert_eq!(work.execution.runs[0].status, RunStatus::Returned);
    assert_eq!(work.execution.runs[0].reviewed_by, Some(bob));
    assert!(
        saved
            .view
            .rows
            .iter()
            .any(|r| r.item.id == follow && r.ready)
    );
    assert!(
        saved
            .my_week(date)?
            .rows
            .iter()
            .any(|r| r.id == report && r.home == course)
    );
    member.refresh()?;
    assert!(!member.my_week(date)?.rows.iter().any(|r| r.id == report));
    eprintln!(
        "PASS week {date} work={project} report={report} reviewer={bob} next={follow} head={} segments=2 old_basis=rejected status=completed review=returned next_ready=true",
        end.seq
    );
    let team_read = grants
        .iter()
        .find(|g| g.rights.contains(&Read))
        .context("work grant")?;
    let revoked =
        desk.update_scope_access(&desk.scope_access()?, GrantEdit::Revoke(team_read.id))?;
    assert!(matches!(revoked, GrantOutcome::Acknowledged(_)));
    assert!(successor.scope_access().is_err());
    drop(successor);
    assert_eq!(member.scope_access()?.grants.len(), 1);
    drop(member);
    drop(desk);
    drop(saved);
    Ok(())
}
