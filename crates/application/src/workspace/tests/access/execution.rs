use super::*;
use chrono::{DateTime, Duration, Utc};
use mcbtodo_domain::workspace::{Assignment, Performer, RunStatus, RunUpdate};

fn assign(id: Id, executor: Performer) -> Action {
    Action::Assign {
        id,
        assignment: Assignment {
            executor: Some(executor),
            reviewer: Some(Performer::Me),
            observers: vec![Performer::Person("participant".into())],
        },
    }
}

fn start(item: Id, run: Id, executor: Performer, at: DateTime<Utc>) -> Action {
    Action::Run {
        update: RunUpdate::Start {
            item,
            run,
            executor,
            at,
        },
    }
}

fn finish(item: Id, run: Id, at: DateTime<Utc>, success: bool, result: &str) -> Action {
    Action::Run {
        update: RunUpdate::Finish {
            item,
            run,
            at,
            success,
            result: result.into(),
        },
    }
}

fn review(item: Id, run: Id, approve: bool, feedback: &str) -> Action {
    Action::Run {
        update: RunUpdate::Review {
            item,
            run,
            approve,
            feedback: feedback.into(),
        },
    }
}

#[test]
fn independent_execution_batches_keep_real_times_snapshots_and_every_attempt() -> Result<()> {
    let (dir, mut app) = setup(16)?;
    let now = Utc::now() - Duration::hours(2);
    let minute = Duration::minutes(1);
    let before = TimeBlock {
        start: now + Duration::days(1),
        end: now + Duration::days(2),
    };
    let after = TimeBlock {
        start: now - Duration::days(1),
        end: now,
    };
    let original = app.workspace.current()?.item(A).unwrap().clone();
    let mut old = serde_json::to_value(&original)?;
    assert!(old.get("execution").is_none());
    assert_eq!(
        serde_json::from_value::<mcbtodo_domain::workspace::WorkItem>(old.take())?,
        original
    );
    let bot = |name: &str| Performer::Agent(name.into());
    for id in [A, B] {
        submit(
            &mut app,
            vec![Action::Schedule {
                id,
                block: Some(before),
            }],
        )?;
    }
    submit(
        &mut app,
        vec![
            assign(A, bot("Codex")),
            assign(B, bot("OpenCode")),
            assign(C, Performer::Me),
        ],
    )?;
    let [a, b, c] = std::array::from_fn(|_| Id::new_v4());
    let one = start(A, a, bot("Codex"), now);
    let two = start(B, b, bot("OpenCode"), now);
    let initial = app.workspace.head().clone();
    for bad in [
        start(C, c, Performer::Me, now), // unmet dependency
        start(B, b, bot("wrong"), now),
        start(B, b, bot("OpenCode"), before.start),
        start(B, Id::nil(), bot("OpenCode"), now),
        one.clone(),
    ] {
        assert!(submit(&mut app, vec![one.clone(), bad]).is_err());
        assert_eq!(app.workspace.head(), &initial);
        assert!(
            app.workspace
                .current()?
                .item(A)
                .unwrap()
                .execution
                .runs
                .is_empty()
        );
    }
    let req = request(&app, vec![one.clone(), two]);
    let initial_receipt = app.submit(&req)?;
    assert_eq!(initial_receipt.cursor.seq, initial.seq + 1);
    assert_eq!(app.submit(&req)?, initial_receipt);
    assert!(submit(&mut app, vec![one.clone()]).is_err());
    submit(
        &mut app,
        vec![Action::Schedule {
            id: A,
            block: Some(after),
        }],
    )?;
    // Even an interruption after a new blocker was added can be recorded.
    submit(
        &mut app,
        vec![Action::Require {
            id: B,
            prerequisite: A,
            present: true,
        }],
    )?;
    let saved = app.workspace.head().clone();
    let success = finish(A, a, now + minute, true, "first result");
    for bad in [
        finish(B, b, now - minute, false, "interrupted"),
        finish(B, b, now + minute, false, "  "),
        finish(B, c, now + minute, false, "wrong attempt"),
        finish(B, b, now + minute, false, &"x".repeat(8193)),
    ] {
        assert!(submit(&mut app, vec![success.clone(), bad]).is_err());
        assert_eq!(app.workspace.head(), &saved);
        assert_eq!(
            app.workspace.current()?.item(A).unwrap().execution.runs[0].status,
            RunStatus::Running
        );
    }
    submit(
        &mut app,
        vec![success, finish(B, b, now + minute, false, "interrupted")],
    )?;
    assert!(submit(&mut app, vec![start(A, c, bot("Codex"), now + minute)]).is_err());
    assert!(submit(&mut app, vec![review(A, a, false, "")]).is_err());
    assert!(submit(&mut app, vec![review(B, b, true, "")]).is_err());
    submit(&mut app, vec![assign(A, Performer::Person("Pat".into()))])?;
    submit(&mut app, vec![review(A, a, false, "add references")])?;
    assert!(submit(&mut app, vec![review(A, a, true, "")]).is_err());
    let pat = Performer::Person("Pat".into());
    assert!(submit(&mut app, vec![start(A, a, pat.clone(), now + minute)]).is_err());
    submit(&mut app, vec![start(A, c, pat.clone(), now + minute)])?;
    submit(
        &mut app,
        vec![finish(A, c, now + minute * 2, true, "updated result")],
    )?;
    submit(&mut app, vec![review(A, c, true, "")])?;
    let head = app.workspace.head().clone();
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    assert_eq!(app.workspace.head(), &head);
    let Reply::View(view) = app.handle(Command::Query {
        query: Query::Show {
            targets: vec![A.to_string(), B.to_string()],
        },
        timezone: "UTC".into(),
        date: None,
        limit: None,
    })?
    else {
        unreachable!()
    };
    let first = &view.rows.iter().find(|r| r.item.id == A).unwrap().item;
    assert_eq!(first.home, original.home);
    assert_eq!(first.status, original.status);
    assert_eq!(first.block, Some(after));
    let [prior, latest] = first.execution.runs.as_slice() else {
        panic!("expected both attempts")
    };
    assert_eq!(prior.planned, Some(before));
    assert_eq!(prior.started, now);
    assert_eq!(prior.ended, Some(now + minute));
    assert_eq!(prior.status, RunStatus::Returned);
    assert_eq!(prior.feedback, "add references");
    assert_eq!(prior.executor, bot("Codex"));
    assert_eq!(
        prior.reviewed_with.as_ref().unwrap().executor,
        Some(pat.clone())
    );
    assert_eq!(latest.planned, Some(after));
    assert_eq!(latest.executor, pat);
    assert_eq!(latest.status, RunStatus::Approved);
    assert_eq!(latest.result, "updated result");
    let second = &view.rows.iter().find(|r| r.item.id == B).unwrap().item;
    assert_eq!(second.execution.runs[0].status, RunStatus::Failed);
    assert_eq!(second.execution.runs[0].result, "interrupted");
    Ok(())
}

#[test]
fn roles_never_grant_access_or_rebind_me_to_the_viewer() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let owner = app.workspace.current()?.local_user().unwrap().id;
    let (user, ticket) = user(&mut app, "participant")?;
    grant(&mut app, user, &[Right::Read])?;
    let work = |app: &mut Resident, actions| {
        app.handle_as(named(ticket), Command::Work(request(app, actions)))
    };
    submit(&mut app, vec![assign(A, Performer::Me)])?;
    assert!(work(&mut app, vec![assign(A, Performer::Me)]).is_err());
    let grant_id = grant(&mut app, user, &[Right::Read, Right::Write])?;
    let at = Utc::now() - Duration::minutes(1);
    let run = Id::new_v4();
    let begin = start(A, run, Performer::Me, at);
    assert!(work(&mut app, vec![begin.clone()]).is_err());
    assert_eq!(
        app.workspace
            .current()?
            .item(A)
            .unwrap()
            .execution
            .assigned_by,
        Some(owner)
    );
    assert!(work(&mut app, vec![assign(A, Performer::Me)]).is_err());
    submit(&mut app, vec![assign(A, Performer::Member(user))])?;
    work(&mut app, vec![start(A, run, Performer::Member(user), at)])?;
    work(&mut app, vec![finish(A, run, at, true, "private outcome")])?;
    assert!(work(&mut app, vec![review(A, run, true, "")]).is_err());
    submit(&mut app, vec![review(A, run, true, "")])?;
    let item = app.workspace.current()?.item(A).unwrap();
    let attempt = &item.execution.runs[0];
    assert_eq!(attempt.assigned_by, owner);
    assert_eq!(attempt.started_by, user);
    assert_eq!(attempt.ended_by, Some(user));
    assert_eq!(attempt.reviewed_by, Some(owner));
    let other = Id::new_v4();
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: other,
                home: root,
                name: "Other".into(),
                project: None,
            },
            Action::Move { id: A, home: other },
            Action::Collect {
                scope: root,
                item: A,
            },
        ],
    )?;
    assert!(
        work(
            &mut app,
            vec![assign(B, Performer::Me), assign(A, Performer::Me)]
        )
        .is_err()
    );
    assert!(
        app.workspace
            .current()?
            .item(B)
            .unwrap()
            .execution
            .is_empty()
    );
    let board = board(&mut app, ticket, None)?;
    assert!(!board.view.rows.iter().any(|r| r.item.id == A));
    assert!(!serde_json::to_string(&board)?.contains("private outcome"));
    app.handle(Command::Admin(Admin::Revoke { id: grant_id }))?;
    assert!(work(&mut app, vec![assign(B, Performer::Me)]).is_err());
    Ok(())
}

#[test]
fn unfinished_runs_stay_visible_in_the_home_board_until_review() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let home = app.workspace.head().root;
    let [id, run, other] = std::array::from_fn(|_| Id::new_v4());
    let created = submit(
        &mut app,
        vec![Action::Add {
            id,
            home,
            title: "Background".into(),
            requires: vec![],
        }],
    )?;
    let create_scope = Action::Scope {
        id: other,
        home,
        name: "Other".into(),
        project: None,
    };
    let bot = Performer::Agent("codex".into());
    let at = Utc::now() - Duration::minutes(1);
    submit(&mut app, vec![assign(id, bot.clone())])?;
    submit(&mut app, vec![start(id, run, bot, at)])?;
    let inbox = Action::Inbox { id, present: true };
    let relocate = Action::Move { id, home: other };
    let collect = Action::Collect {
        scope: other,
        item: id,
    };
    let before = app.workspace.head().clone();
    for actions in [
        vec![inbox.clone()],
        vec![create_scope.clone(), inbox.clone()],
        vec![create_scope.clone(), relocate.clone()],
        vec![Action::Undo {
            commit: created.commit.unwrap(),
        }],
    ] {
        assert!(submit(&mut app, actions).is_err());
        assert_eq!(app.workspace.head(), &before);
    }
    // Only the committed location matters. Collection is independent.
    submit(
        &mut app,
        vec![create_scope, collect, relocate, Action::Move { id, home }],
    )?;
    submit(
        &mut app,
        vec![Action::Remove {
            scope: other,
            item: id,
        }],
    )?;
    submit(&mut app, vec![finish(id, run, at, true, "draft")])?;
    let before = app.workspace.head().clone();
    assert!(submit(&mut app, vec![inbox.clone()]).is_err());
    assert_eq!(app.workspace.head(), &before);
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 8)?;
    let board = app.board_projection(Some(home), UTC, None, None, true)?;
    let work = &board
        .view
        .rows
        .iter()
        .find(|row| row.item.id == id)
        .unwrap()
        .item;
    assert_eq!(work.execution.runs[0].status, RunStatus::PendingReview);
    submit(&mut app, vec![review(id, run, false, "fix typo")])?;
    submit(&mut app, vec![inbox])?;
    let item = app.workspace.current()?.item(id).unwrap();
    assert!(item.inbox);
    assert_eq!(item.execution.runs[0].feedback, "fix typo");
    Ok(())
}

#[test]
fn pending_review_move_requires_the_current_recorder_in_the_destination() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let home = app.workspace.head().root;
    let other = Id::new_v4();
    submit(
        &mut app,
        vec![Action::Scope {
            id: other,
            home,
            name: "Destination".into(),
            project: None,
        }],
    )?;
    let (member, ticket) = member_account(&mut app, "reviewer")?;
    let grant_id = grant(&mut app, member, &[Right::Read, Right::Write])?;
    let at = Utc::now() - Duration::minutes(1);
    let run = Id::new_v4();
    let bot = Performer::Agent("codex".into());
    as_user(&mut app, ticket, assign(A, bot.clone()))?;
    as_user(&mut app, ticket, start(A, run, bot.clone(), at))?;
    as_user(&mut app, ticket, finish(A, run, at, true, "draft"))?;
    let relocate = Action::Move { id: A, home: other };
    // 'Me' stays bound to the assigning user, even when an owner moves it.
    assert!(submit(&mut app, vec![relocate.clone()]).is_err());
    submit(
        &mut app,
        vec![Action::Assign {
            id: A,
            assignment: Assignment {
                executor: Some(bot.clone()),
                reviewer: Some(Performer::Member(member)),
                observers: vec![],
            },
        }],
    )?;
    assert!(submit(&mut app, vec![relocate.clone()]).is_err());
    let destination_grant = |rights: &[Right]| Command::Scoped {
        scope: other,
        operation: Box::new(Command::Admin(Admin::Grant {
            subject: mcbtodo_domain::workspace::access::Subject::User(member),
            rights: rights.iter().copied().collect(),
            via: None,
        })),
    };
    app.handle(destination_grant(&[Right::Read]))?;
    assert!(submit(&mut app, vec![relocate.clone()]).is_err());
    app.handle(destination_grant(&[Right::Read, Right::Write]))?;
    submit(&mut app, vec![relocate.clone()])?;
    submit(&mut app, vec![Action::Move { id: A, home }])?;
    app.handle(Command::Admin(Admin::Revoke { id: grant_id }))?;
    assert!(as_user(&mut app, ticket, review(A, run, true, "")).is_err());
    // The owner can still recover the review and move it without losing its history.
    submit(&mut app, vec![assign(A, bot)])?;
    submit(&mut app, vec![relocate])?;
    submit(&mut app, vec![review(A, run, true, "")])?;
    let item = app.workspace.current()?.item(A).unwrap();
    assert_eq!(item.home, other);
    assert_eq!(item.execution.runs[0].started_by, member);
    assert_eq!(item.execution.runs[0].status, RunStatus::Approved);
    Ok(())
}

#[test]
fn closing_an_attempt_survives_status_changes_and_running_assignment_is_frozen() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let at = Utc::now() - Duration::minutes(1);
    let run = Id::new_v4();
    submit(&mut app, vec![assign(A, Performer::Me)])?;
    submit(&mut app, vec![start(A, run, Performer::Me, at)])?;
    let new = assign(A, Performer::Person("other".into()));
    assert!(submit(&mut app, vec![new.clone()]).is_err());
    submit(&mut app, vec![Action::Done { items: vec![A] }])?;
    submit(&mut app, vec![finish(A, run, at, true, "submitted")])?;
    submit(&mut app, vec![new])?;
    submit(&mut app, vec![Action::Reopen { items: vec![A] }])?;
    submit(&mut app, vec![review(A, run, true, "")])?;
    let work = app.workspace.current()?.item(A).unwrap();
    assert!(work.status.is_active());
    assert_eq!(work.execution.runs[0].status, RunStatus::Approved);
    assert_eq!(work.execution.runs[0].executor, Performer::Me);
    Ok(())
}

// Multiple live accounts require distinct verifier fixtures in SQLite.
fn member_login(ticket: Id) -> Caller {
    Caller {
        session: Some((ticket, ticket.simple().to_string().repeat(2))),
        input: "sdk".into(),
    }
}

fn member_account(app: &mut Resident, name: &str) -> Result<(Id, Id)> {
    let Reply::User(account) = app.handle(Command::Admin(Admin::AddUser { name: name.into() }))?
    else {
        unreachable!()
    };
    let id = Id::new_v4();
    let (_, verifier) = member_login(id).session.unwrap();
    app.handle(Command::Admin(Admin::Open {
        id,
        user: account.id,
        verifier,
    }))?;
    Ok((account.id, id))
}

fn as_user(app: &mut Resident, ticket: Id, action: Action) -> Result<Reply> {
    app.handle_as(
        member_login(ticket),
        Command::Work(request(app, vec![action])),
    )
}

fn roster(
    app: &mut Resident,
    ticket: Id,
) -> Result<Vec<mcbtodo_domain::workspace::access::ScopeMember>> {
    let Reply::ScopeMembers {
        scope,
        cursor,
        members,
    } = app.handle_as(member_login(ticket), Command::ScopeMembers)?
    else {
        unreachable!()
    };
    assert_eq!(scope, app.workspace.head().root);
    assert_eq!(&cursor, app.workspace.head());
    Ok(members)
}

#[test]
fn scope_members_exclude_ungranted_accounts_and_preserve_review_identity() -> Result<()> {
    let (dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let owner = app.workspace.current()?.local_user().unwrap().id;
    let (exec, et) = member_account(&mut app, "worker")?;
    let (reviewer, rt) = member_account(&mut app, "reviewer")?;
    let (observer, ot) = member_account(&mut app, "observer")?;
    let (absent, unbound) = member_account(&mut app, "private elsewhere")?;
    let right = grant(&mut app, exec, &[Right::Read, Right::Write])?;
    let review_right = grant(&mut app, reviewer, &[Right::Read, Right::Write])?;
    grant(&mut app, observer, &[Right::Read])?;
    let readers = roster(&mut app, ot)?;
    assert_eq!(readers.len(), 4);
    assert!(
        readers
            .iter()
            .any(|u| u.id == owner && u.owner && u.can_execute && u.can_review)
    );
    assert!(
        readers
            .iter()
            .any(|u| u.id == exec && u.name == "worker" && u.can_execute && u.can_review)
    );
    assert!(
        readers
            .iter()
            .any(|u| u.id == observer && !u.can_execute && !u.can_review)
    );
    assert!(!readers.iter().any(|u| u.id == absent));
    assert!(roster(&mut app, unbound).is_err());
    let member = Performer::Member;
    let roles = |executor, reviewer, observers| Action::Assign {
        id: A,
        assignment: Assignment {
            executor: Some(member(executor)),
            reviewer: Some(member(reviewer)),
            observers,
        },
    };
    for bad in [
        roles(observer, reviewer, vec![]),
        roles(exec, observer, vec![]),
        roles(exec, reviewer, vec![member(absent)]),
        roles(exec, reviewer, vec![member(Id::nil())]),
        roles(exec, reviewer, vec![member(owner), Performer::Me]),
    ] {
        assert!(submit(&mut app, vec![bad]).is_err());
    }
    let assignment = roles(exec, reviewer, vec![member(observer)]);
    submit(&mut app, vec![assignment.clone()])?;
    let run = Id::new_v4();
    let at = Utc::now() - Duration::minutes(1);
    let begin = start(A, run, member(exec), at);
    assert!(submit(&mut app, vec![begin.clone()]).is_err());
    assert!(as_user(&mut app, rt, begin.clone()).is_err());
    let req = request(&app, vec![begin]);
    let reply = app.handle_as(member_login(et), Command::Work(req.clone()))?;
    let end = finish(A, run, at, true, "work finished");
    assert!(submit(&mut app, vec![end.clone()]).is_err());
    assert!(as_user(&mut app, rt, end.clone()).is_err());
    as_user(&mut app, et, end)?;
    assert_eq!(
        app.handle_as(member_login(et), Command::Work(req.clone()))?,
        reply
    );
    let approve = review(A, run, true, "reviewed");
    assert!(as_user(&mut app, et, approve.clone()).is_err());
    assert!(as_user(&mut app, et, roles(exec, exec, vec![])).is_err());
    assert!(submit(&mut app, vec![approve.clone()]).is_err());
    app.handle(Command::Admin(Admin::Revoke { id: review_right }))?;
    assert!(as_user(&mut app, rt, approve.clone()).is_err());
    assert!(!roster(&mut app, et)?.iter().any(|u| u.id == reviewer));
    grant(&mut app, reviewer, &[Right::Read, Right::Write])?;
    as_user(&mut app, rt, approve)?;
    app.handle(Command::Admin(Admin::Revoke { id: right }))?;
    assert!(app.handle_as(member_login(et), Command::Work(req)).is_err());
    assert!(submit(&mut app, vec![assignment]).is_err());
    let elsewhere = Id::new_v4();
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: elsewhere,
                home: root,
                name: "other".into(),
                project: None,
            },
            Action::Collect {
                scope: elsewhere,
                item: A,
            },
        ],
    )?;
    assert!(
        app.handle(Command::Scoped {
            scope: elsewhere,
            operation: Box::new(Command::Work(request(&app, vec![assign(A, Performer::Me)])))
        })
        .is_err()
    );
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 8)?;
    let historical = &app.workspace.current()?.item(A).unwrap().execution.runs[0];
    assert_eq!(historical.executor, member(exec));
    assert_eq!(historical.started_by, exec);
    assert_eq!(historical.ended_by, Some(exec));
    assert_eq!(historical.reviewed_by, Some(reviewer));
    assert_eq!(historical.status, RunStatus::Approved);
    assert!(!roster(&mut app, ot)?.iter().any(|u| u.id == exec));
    Ok(())
}

#[test]
fn text_roles_never_look_up_accounts_and_revocation_only_allows_owner_interruption() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let owner = app.workspace.current()?.local_user().unwrap().id;
    let (u, t) = member_account(&mut app, "worker")?;
    let rights = grant(&mut app, u, &[Right::Read, Right::Write])?;
    let at = Utc::now() - Duration::minutes(1);
    let name = Performer::Person("worker".into());
    submit(&mut app, vec![assign(A, name.clone())])?;
    let attempt = Id::new_v4();
    assert!(as_user(&mut app, t, start(A, attempt, name.clone(), at)).is_err());
    submit(&mut app, vec![start(A, attempt, name, at)])?;
    let agent = Performer::Agent("Codex".into());
    let run = Id::new_v4();
    as_user(&mut app, t, assign(B, agent.clone()))?;
    assert!(submit(&mut app, vec![start(B, run, agent.clone(), at)]).is_err());
    as_user(&mut app, t, start(B, run, agent, at))?;
    let interrupted = finish(B, run, at, false, "access revoked");
    assert!(submit(&mut app, vec![interrupted.clone()]).is_err());
    app.handle(Command::Admin(Admin::Revoke { id: rights }))?;
    assert!(as_user(&mut app, t, interrupted.clone()).is_err());
    assert!(submit(&mut app, vec![finish(B, run, at, true, "forged")]).is_err());
    submit(&mut app, vec![interrupted])?;
    let recorded = &app.workspace.current()?.item(B).unwrap().execution.runs[0];
    assert_eq!(recorded.status, RunStatus::Failed);
    assert_eq!(recorded.started_by, u);
    assert_eq!(recorded.ended_by, Some(owner));
    Ok(())
}

#[test]
fn revoked_delegation_cannot_start_work_and_other_live_paths_still_count() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let (lead, lt) = member_account(&mut app, "lead")?;
    let (worker, wt) = member_account(&mut app, "worker")?;
    let rights = grant(
        &mut app,
        lead,
        &[Right::Read, Right::Write, Right::Delegate],
    )?;
    let read = grant(&mut app, worker, &[Right::Read])?;
    app.handle_as(
        member_login(lt),
        Command::Admin(Admin::Grant {
            subject: mcbtodo_domain::workspace::access::Subject::User(worker),
            rights: [Right::Read, Right::Write].into(),
            via: Some(rights),
        }),
    )?;
    let member = Performer::Member(worker);
    submit(&mut app, vec![assign(A, member.clone())])?;
    let at = Utc::now() - Duration::seconds(1);
    let run = Id::new_v4();
    let begin = start(A, run, member, at);
    assert!(
        roster(&mut app, wt)?
            .iter()
            .any(|m| m.id == worker && m.can_execute)
    );
    app.handle(Command::Admin(Admin::Revoke { id: rights }))?;
    assert!(
        roster(&mut app, wt)?
            .iter()
            .any(|m| m.id == worker && !m.can_execute)
    );
    assert!(as_user(&mut app, wt, begin.clone()).is_err());
    grant(&mut app, worker, &[Right::Read, Right::Write])?;
    as_user(&mut app, wt, begin)?;
    app.handle(Command::Admin(Admin::Revoke { id: read }))?;
    assert!(
        submit(
            &mut app,
            vec![finish(A, run, at, false, "incorrect interruption")]
        )
        .is_err()
    );
    as_user(&mut app, wt, finish(A, run, at, true, "done"))?;
    Ok(())
}

#[test]
fn stopping_binds_the_starter_or_recovery_owner_and_preserves_failed_history() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let owner = app.workspace.current()?.local_user().unwrap().id;
    let (worker, ticket) = member_account(&mut app, "worker")?;
    let (peer, other) = member_account(&mut app, "peer")?;
    let rights = grant(&mut app, worker, &[Right::Read, Right::Write])?;
    grant(&mut app, peer, &[Right::Read, Right::Write])?;
    let at = Utc::now() - Duration::minutes(1);
    let agent = Performer::Agent("codex".into());
    let begin = |run| start(A, run, agent.clone(), at);
    let stop = |run, at, reason: &str| Action::Run {
        update: RunUpdate::Stop {
            item: A,
            run,
            at,
            reason: reason.into(),
        },
    };
    let [first, second, third] = std::array::from_fn(|_| Id::new_v4());
    as_user(&mut app, ticket, assign(A, agent.clone()))?;
    as_user(&mut app, ticket, begin(first))?;
    as_user(&mut app, ticket, finish(A, first, at, false, "failed"))?;
    as_user(&mut app, ticket, begin(second))?;
    for bad in [
        stop(first, at, "wrong run"),
        stop(second, at - Duration::seconds(1), "too early"),
        stop(second, at, " "),
        stop(second, at, &"x".repeat(8193)),
    ] {
        assert!(as_user(&mut app, ticket, bad).is_err());
    }
    let cancel = stop(second, at, "主动停止");
    assert!(submit(&mut app, vec![cancel.clone()]).is_err());
    assert!(as_user(&mut app, other, cancel.clone()).is_err());
    as_user(&mut app, ticket, cancel.clone())?;
    assert!(as_user(&mut app, ticket, cancel).is_err());
    assert!(as_user(&mut app, ticket, review(A, second, true, "")).is_err());
    as_user(&mut app, ticket, begin(third))?;
    app.handle(Command::Admin(Admin::Revoke { id: rights }))?;
    let interrupted = stop(third, at, "进程中断，人工确认");
    assert!(as_user(&mut app, ticket, interrupted.clone()).is_err());
    assert!(as_user(&mut app, other, interrupted.clone()).is_err());
    submit(&mut app, vec![interrupted])?;
    drop(app);
    let app = Resident::new(Workspace::open(dir.path())?, 8)?;
    let runs = &app.workspace.current()?.item(A).unwrap().execution.runs;
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].status, RunStatus::Failed);
    assert_eq!(runs[1].status, RunStatus::Stopped);
    assert_eq!(runs[1].result, "主动停止");
    assert_eq!(runs[1].ended_by, Some(worker));
    assert_eq!(runs[1].ended, Some(at));
    assert_eq!(runs[2].status, RunStatus::Stopped);
    assert_eq!(runs[2].result, "进程中断，人工确认");
    assert_eq!(runs[2].started_by, worker);
    assert_eq!(runs[2].ended_by, Some(owner));
    Ok(())
}

#[test]
fn ordinary_writer_cannot_take_over_an_assignment_after_getting_a_management_grant() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (writer, ordinary) = member_account(&mut app, "assistant")?;
    grant(&mut app, writer, &[Right::Read, Right::Write])?;
    let assign_to = |name: &str| assign(A, Performer::Person(name.into()));
    app.handle(Command::Work(request(&app, vec![assign_to("initial")])))?;
    grant(&mut app, writer, &[Right::Manage])?;
    let before = app.workspace.head().clone();
    let error = as_user(&mut app, ordinary, assign_to("replacement")).unwrap_err();
    assert_eq!(
        error.downcast_ref::<FailureCode>(),
        Some(&FailureCode::PermissionDenied)
    );
    assert_eq!(app.workspace.head(), &before);
    Ok(())
}

#[test]
fn only_the_starter_can_supply_one_reviewed_summary_for_an_agent_receipt() -> Result<()> {
    use mcbtodo_domain::workspace::AgentDelivery;
    let (_dir, mut app) = setup(16)?;
    let (starter, ticket) = member_account(&mut app, "starter")?;
    let (peer, other) = member_account(&mut app, "peer")?;
    grant(&mut app, starter, &[Right::Read, Right::Write])?;
    grant(&mut app, peer, &[Right::Read, Right::Write])?;
    let at = Utc::now() - Duration::minutes(2);
    let agent = Performer::Agent("fixture".into());
    let begin = |run| start(A, run, agent.clone(), at);
    let receive = |run| Action::Run {
        update: RunUpdate::Receive { item: A, run, at },
    };
    let deliver = |run, text: &str| Action::Run {
        update: RunUpdate::Deliver {
            item: A,
            run,
            result: text.into(),
        },
    };
    let [first, second, third] = std::array::from_fn(|_| Id::new_v4());
    as_user(&mut app, ticket, assign(A, agent.clone()))?;
    as_user(&mut app, ticket, begin(first))?;
    assert!(as_user(&mut app, other, receive(first)).is_err());
    assert!(as_user(&mut app, ticket, deliver(first, "too early")).is_err());
    as_user(&mut app, ticket, receive(first))?;
    let before = app.workspace.current()?.item(A).unwrap().execution.runs[0].clone();
    assert_eq!(before.agent_delivery, Some(AgentDelivery::ReceiptOnly));
    assert!(as_user(&mut app, other, deliver(first, "peer")).is_err());
    assert!(submit(&mut app, vec![deliver(first, "owner")]).is_err());
    for bad in [
        deliver(second, "wrong"),
        deliver(first, " "),
        deliver(first, &"x".repeat(8193)),
    ] {
        assert!(as_user(&mut app, ticket, bad).is_err());
    }
    as_user(&mut app, ticket, deliver(first, "verified excerpt"))?;
    let mut expected = before.clone();
    expected.agent_delivery = Some(AgentDelivery::Shared);
    expected.result = "verified excerpt".into();
    assert_eq!(
        app.workspace.current()?.item(A).unwrap().execution.runs[0],
        expected
    );
    assert!(as_user(&mut app, ticket, deliver(first, "again")).is_err());
    as_user(&mut app, ticket, review(A, first, false, "return"))?;
    as_user(&mut app, ticket, begin(second))?;
    // A legacy result with identical text must never gain delivery rights.
    as_user(
        &mut app,
        ticket,
        finish(A, second, at, true, &before.result),
    )?;
    assert!(as_user(&mut app, ticket, deliver(second, "forged")).is_err());
    let old = serde_json::to_value(&app.workspace.current()?.item(A).unwrap().execution.runs[1])?;
    assert!(old.get("agent_delivery").is_none());
    as_user(&mut app, ticket, review(A, second, false, "return"))?;
    as_user(&mut app, ticket, begin(third))?;
    as_user(&mut app, ticket, receive(third))?;
    as_user(&mut app, ticket, review(A, third, false, "return"))?;
    assert!(as_user(&mut app, ticket, deliver(third, "too late")).is_err());
    Ok(())
}

#[test]
fn assigned_channel_checks_member_and_returns_only_the_original_commit() -> Result<()> {
    let (dir, mut app) = setup(0)?;
    let scope = app.workspace.head().root;
    let (worker, ticket) = user(&mut app, "worker")?;
    let Reply::User(other) = app.handle(Command::Admin(Admin::AddUser {
        name: "other".into(),
    }))?
    else {
        unreachable!()
    };
    let write = grant(&mut app, worker, &[Right::Read, Right::Write])?;
    grant(&mut app, other.id, &[Right::Read, Right::Write])?;
    let mut open = |user, tag: &str| -> Result<Caller> {
        let id = Id::new_v4();
        let verifier = tag.repeat(64);
        app.handle(Command::Admin(Admin::Open {
            id,
            user,
            verifier: verifier.clone(),
        }))?;
        Ok(Caller {
            session: Some((id, verifier)),
            input: "shell".into(),
        })
    };
    let stranger = open(other.id, "2")?;
    let second = open(worker, "3")?;
    submit(
        &mut app,
        vec![
            assign(A, Performer::Member(worker)),
            assign(B, Performer::Agent("worker".into())),
            assign(C, Performer::Member(worker)),
        ],
    )?;
    let scoped = |operation| Command::Scoped {
        scope,
        operation: Box::new(operation),
    };
    let status = |item| scoped(Command::RunStatus { item });
    assert!(app.handle(status(A)).is_err());
    assert!(
        app.handle_as(
            Caller {
                session: stranger.session.clone(),
                input: "shell".into()
            },
            status(A)
        )
        .is_err()
    );
    assert!(
        app.handle_as(named(ticket), Command::RunStatus { item: A })
            .is_err()
    );
    assert!(app.handle_as(named(ticket), status(B)).is_err());
    let Reply::RunStatus(blocked) = app.handle_as(named(ticket), status(C))? else {
        unreachable!()
    };
    assert!(!blocked.ready && !blocked.can_start && !blocked.can_finish);
    let Reply::RunStatus(initial) = app.handle_as(named(ticket), status(A))? else {
        unreachable!()
    };
    assert!(initial.can_start && !initial.can_finish);
    let run = Id::new_v4();
    let request_id = Id::new_v4();
    let submit_one = |item, base, request_id, run, action| {
        scoped(Command::SubmitRun {
            item,
            base,
            request_id,
            run,
            action,
        })
    };
    let start = |item| {
        submit_one(
            item,
            initial.base.clone(),
            request_id,
            run,
            AssignedRun::Start,
        )
    };
    assert!(app.handle_as(named(ticket), start(C)).is_err());
    assert!(app.handle_as(stranger, start(A)).is_err());
    assert_eq!(app.workspace.head(), &initial.base);
    let original = app.handle_as(named(ticket), start(A))?;
    let Reply::RunReceipt(Some(first)) = &original else {
        unreachable!()
    };
    assert_eq!(first.status, RunStatus::Running);
    assert_eq!(first.cursor.seq, initial.base.seq + 1);
    assert!(app.handle_as(named(ticket), start(A)).is_err());
    let Reply::RunStatus(running) = app.handle_as(named(ticket), status(A))? else {
        unreachable!()
    };
    assert!(running.can_finish && !running.can_start);
    assert_eq!(running.run, Some(run));
    let finish_id = Id::new_v4();
    let finish = |id| {
        submit_one(
            A,
            running.base.clone(),
            finish_id,
            id,
            AssignedRun::Finish {
                success: true,
                result: "private report".into(),
            },
        )
    };
    assert!(app.handle_as(named(ticket), finish(Id::new_v4())).is_err());
    let submitted = app.handle_as(named(ticket), finish(run))?;
    let Reply::RunReceipt(Some(last)) = &submitted else {
        unreachable!()
    };
    assert_eq!(last.status, RunStatus::PendingReview);
    assert!(!serde_json::to_string(&submitted)?.contains("private report"));
    let Reply::RunStatus(waiting) = app.handle_as(named(ticket), status(A))? else {
        unreachable!()
    };
    assert!(!waiting.can_start && !waiting.can_finish);
    submit(&mut app, vec![review(A, run, true, "checked")])?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 0)?;
    let before = app.workspace.head().clone();
    let lookup = |item, request_id, run, operation| {
        scoped(Command::RunReceipt {
            item,
            request_id,
            run,
            operation,
        })
    };
    let read = || lookup(A, request_id, run, RunOperation::Start);
    assert_eq!(app.handle_as(named(ticket), read())?, original);
    assert_eq!(
        app.handle_as(
            named(ticket),
            lookup(A, finish_id, run, RunOperation::Finish)
        )?,
        submitted
    );
    assert_eq!(app.handle_as(second, read())?, Reply::RunReceipt(None));
    for bad in [
        lookup(C, request_id, run, RunOperation::Start),
        lookup(A, request_id, Id::new_v4(), RunOperation::Start),
        lookup(A, request_id, run, RunOperation::Stop),
        lookup(A, Id::new_v4(), run, RunOperation::Start),
    ] {
        assert_eq!(app.handle_as(named(ticket), bad)?, Reply::RunReceipt(None));
    }
    assert_eq!(app.workspace.head(), &before);
    app.handle(Command::Admin(Admin::Revoke { id: write }))?;
    assert!(app.handle_as(named(ticket), read()).is_err());
    assert!(app.handle_as(named(ticket), status(A)).is_err());
    Ok(())
}
