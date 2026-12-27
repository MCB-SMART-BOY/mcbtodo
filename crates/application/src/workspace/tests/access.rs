use super::*;
use mcbtodo_domain::{
    Edit,
    planning::{PlanRequest, PlanResponse},
    workspace::access::{Admin, Caller, Right},
};

mod admission;
mod citations;
mod execution;
mod management;
mod plan_proof;

#[test]
fn visible_grants_are_scoped_and_revocation_cascades() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let (reviewer, ticket) = user(&mut app, "reviewer")?;
    let Reply::User(other) = app.handle(Command::Admin(Admin::AddUser {
        name: "writer".into(),
    }))?
    else {
        unreachable!()
    };
    let writer = other.id;
    let parent = grant(&mut app, reviewer, &[Right::Read, Right::Delegate])?;
    let independent = grant(&mut app, writer, &[Right::Read, Right::Draft])?;
    let list = || Command::Admin(Admin::ScopeAccess);
    let Reply::ScopeAccess(mine) = app.handle_as(named(ticket), list())? else {
        unreachable!()
    };
    assert!(mine.users.is_empty());
    assert_eq!(mine.grants.len(), 1);
    assert_eq!(mine.grants[0].id, parent);
    app.handle_as(
        named(ticket),
        Command::Admin(Admin::Grant {
            subject: mcbtodo_domain::workspace::access::Subject::User(writer),
            rights: [Right::Read].into(),
            via: Some(parent),
        }),
    )?;
    let Reply::ScopeAccess(all) = app.handle(list())? else {
        unreachable!()
    };
    assert_eq!(all.users.len(), 3);
    assert_eq!(all.grants.len(), 4); // Includes the bootstrap management grant.
    app.handle(Command::AdminAt {
        base: all.cursor,
        operation: Admin::Revoke { id: parent },
    })?;
    assert!(app.handle_as(named(ticket), list()).is_err());
    let Reply::ScopeAccess(remaining) = app.handle(list())? else {
        unreachable!()
    };
    assert_eq!(remaining.grants.len(), 2);
    assert!(remaining.grants.iter().any(|g| g.id == independent));
    assert!(
        remaining
            .grants
            .iter()
            .any(|g| g.rights.contains(&Right::Manage))
    );
    Ok(())
}

#[test]
fn reviewed_grants_still_require_the_current_version_and_issuer() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let (user_id, ticket) = user(&mut app, "reviewer")?;
    let base = app.workspace.head().clone();
    let scoped = |at: &Cursor, operation| Command::Scoped {
        scope: base.root,
        operation: Box::new(Command::AdminAt {
            base: at.clone(),
            operation,
        }),
    };
    let give = scoped(
        &base,
        Admin::Grant {
            subject: mcbtodo_domain::workspace::access::Subject::User(user_id),
            rights: [Right::Read, Right::Delegate].into(),
            via: None,
        },
    );
    assert!(app.handle_as(named(ticket), give.clone()).is_err());
    assert!(app.handle(scoped(&base, Admin::Users)).is_err());
    let Reply::Grant(g) = app.handle(give.clone())? else {
        unreachable!()
    };
    let updated = app.workspace.head().clone();
    assert!(app.handle(give).is_err());
    let revoke = Admin::Revoke { id: g.id };
    let stale = app.handle(scoped(&base, revoke.clone())).unwrap_err();
    assert_eq!(
        stale.downcast_ref::<FailureCode>(),
        Some(&FailureCode::Conflict)
    );
    assert!(
        app.handle_as(named(ticket), scoped(&updated, revoke.clone()))
            .is_err()
    );
    assert_eq!(&updated, app.workspace.head());
    let Reply::Grant(g) = app.handle(scoped(&updated, revoke))? else {
        unreachable!()
    };
    assert!(g.revoked && board(&mut app, ticket, None).is_err());
    Ok(())
}

fn named(ticket: Id) -> Caller {
    Caller {
        session: Some((ticket, "1".repeat(64))),
        input: "shell".into(),
    }
}
fn user(app: &mut Resident, name: &str) -> Result<(Id, Id)> {
    let Reply::User(u) = app.handle(Command::Admin(Admin::AddUser { name: name.into() }))? else {
        unreachable!()
    };
    let id = Id::new_v4();
    app.handle(Command::Admin(Admin::Open {
        id,
        user: u.id,
        verifier: "1".repeat(64),
    }))?;
    Ok((u.id, id))
}
fn grant(app: &mut Resident, user: Id, rights: &[Right]) -> Result<Id> {
    let Reply::Grant(g) = app.handle(Command::Admin(Admin::Grant {
        subject: mcbtodo_domain::workspace::access::Subject::User(user),
        rights: rights.iter().copied().collect(),
        via: None,
    }))?
    else {
        unreachable!()
    };
    Ok(g.id)
}
fn board(s: &mut Resident, t: Id, prior: Option<&BoardUpdate>) -> Result<Box<BoardUpdate>> {
    let Reply::Board(b) = s.handle_as(
        named(t),
        Command::Board {
            calendar: false,
            timezone: "UTC".into(),
            date: None,
            since: prior.map(|b| (b.view.cursor.clone(), b.view.date)),
        },
    )?
    else {
        unreachable!()
    };
    Ok(b)
}
fn plan(request: PlanRequest) -> Command {
    Command::Plan {
        timezone: "UTC".into(),
        request,
    }
}

#[test]
fn inbox_schedule_is_one_scoped_decision_with_no_partial_filing() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (u, ticket) = user(&mut app, "inbox-writer")?;
    grant(&mut app, u, &[Right::Read])?;
    let id = Id::new_v4();
    let other = Id::new_v4();
    let hidden = Id::new_v4();
    let occupied = TimeBlock {
        start: "2026-12-21T08:00:00Z".parse()?,
        end: "2026-12-21T09:00:00Z".parse()?,
    };
    let free = TimeBlock {
        start: occupied.end,
        end: "2026-12-21T10:00:00Z".parse()?,
    };
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: other,
                home: root,
                name: "other".into(),
                project: None,
            },
            Action::Add {
                id: hidden,
                home: other,
                title: "private-reservation".into(),
                requires: vec![],
            },
            Action::Schedule {
                id: hidden,
                block: Some(occupied),
            },
            Action::Add {
                id,
                home: root,
                title: "Inbox".into(),
                requires: vec![],
            },
            Action::Inbox { id, present: true },
        ],
    )?;
    let initial = app.workspace.current()?.item(id).unwrap().clone();
    let pair = |one, two, block| {
        vec![
            Action::Inbox {
                id: one,
                present: false,
            },
            Action::Schedule {
                id: two,
                block: Some(block),
            },
        ]
    };
    let daily = |request, preview, confirm| Command::Scoped {
        scope: root,
        operation: Box::new(Command::Daily {
            request,
            timezone: "UTC".into(),
            preview,
            confirm,
        }),
    };
    let stale = request(&app, pair(id, id, free));
    for preview in [false, true] {
        let err = app
            .handle_as(named(ticket), daily(stale.clone(), preview, None))
            .unwrap_err();
        assert_eq!(
            err.downcast_ref::<FailureCode>(),
            Some(&FailureCode::PermissionDenied)
        );
    }
    grant(&mut app, u, &[Right::Read, Right::Write])?;
    let head = app.workspace.head().clone();
    let err = app
        .handle_as(named(ticket), daily(stale, false, None))
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<FailureCode>(),
        Some(&FailureCode::Conflict)
    );
    for actions in [pair(id, A, free), pair(A, A, free), pair(id, hidden, free)] {
        let req = request(&app, actions);
        assert!(
            app.handle_as(named(ticket), daily(req, false, None))
                .is_err()
        );
    }
    let req = request(&app, pair(id, id, occupied));
    let Reply::Review(conflict) = app.handle_as(named(ticket), daily(req.clone(), true, None))?
    else {
        panic!("expected overlap review");
    };
    assert_eq!(conflict.conflicts.len(), 1);
    assert!(conflict.conflicts[0].contains("其他范围已占用"));
    assert!(!conflict.conflicts[0].contains("private-reservation"));
    assert!(matches!(
        app.handle_as(named(ticket), daily(req, false, Some("obsolete".into())))?,
        Reply::Review(_)
    ));
    let req = request(&app, pair(id, id, free));
    let Reply::Review(review) = app.handle_as(named(ticket), daily(req.clone(), true, None))?
    else {
        panic!("expected read-only review");
    };
    assert!(review.conflicts.is_empty());
    assert!(
        review
            .changes
            .iter()
            .any(|msg| msg.contains("inbox true → false"))
    );
    assert_eq!(app.workspace.head(), &head);
    assert_eq!(app.workspace.current()?.item(id), Some(&initial));
    let save = daily(request(&app, pair(id, id, occupied)), false, None);
    let Reply::Receipt(receipt) = app.handle_as(named(ticket), save.clone())? else {
        panic!("expected a single accepted decision");
    };
    assert_eq!(receipt.cursor.seq, head.seq + 1);
    assert!(receipt.created.is_empty());
    let work = app.workspace.current()?.item(id).unwrap();
    assert_eq!(work.id, id);
    assert_eq!(work.rev, initial.rev + 1);
    assert_eq!(work.block, Some(occupied));
    assert!(!work.inbox);
    let Reply::Receipt(retry) = app.handle_as(named(ticket), save)? else {
        unreachable!()
    };
    assert_eq!(retry.commit, receipt.commit);
    assert_eq!(app.workspace.head(), &receipt.cursor);

    // Read + write is sufficient even for an explicit overlap review.
    // The user cannot see or change the work in the other Scope.
    let req = request(
        &app,
        vec![Action::Schedule {
            id,
            block: Some(TimeBlock {
                start: occupied.start,
                end: free.end,
            }),
        }],
    );
    let Reply::Review(review) = app.handle_as(named(ticket), daily(req.clone(), true, None))?
    else {
        panic!("expected an explicit preview");
    };
    assert_eq!(review.conflicts, [format!("{id} · 其他范围已占用")]);
    assert!(matches!(
        app.handle_as(named(ticket), daily(req, false, Some(review.proof)))?,
        Reply::Receipt(_)
    ));
    assert_eq!(
        app.workspace.current()?.item(hidden).unwrap().block,
        Some(occupied)
    );
    Ok(())
}

#[test]
fn omitted_work_leaving_scope_neither_leaks_nor_strands_an_approval() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (u, t) = user(&mut app, "reviewer")?;
    grant(&mut app, u, &Right::ORDINARY)?;
    let decide = |app: &mut Resident, request| -> Result<_> {
        let Reply::Plan(PlanResponse::Plan(p)) = app.handle_as(named(t), plan(request))? else {
            unreachable!()
        };
        Ok(*p)
    };
    let edit = |id: Id| Edit::Rename {
        target: id.to_string(),
        revision: None,
        title: format!("rename {id}"),
    };
    let p = decide(
        &mut app,
        PlanRequest::Draft {
            source: "cli".into(),
            edits: vec![edit(A), edit(B)],
        },
    )?;
    let mut rows = p.choices();
    rows[0].selected = false;
    let p = decide(
        &mut app,
        PlanRequest::Revise {
            id: p.id,
            proof: p.proof,
            rows,
        },
    )?;
    let p = decide(
        &mut app,
        PlanRequest::Apply {
            id: p.id,
            proof: p.proof,
        },
    )?;
    let child = Id::new_v4();
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: child,
                home: root,
                name: "elsewhere".into(),
                project: None,
            },
            Action::Move { id: A, home: child },
        ],
    )?;
    let p = decide(&mut app, PlanRequest::Show { id: p.id })?;
    assert_eq!(p.rows.len(), 1);
    assert_eq!(p.rows[0].id, B);
    let undone = decide(
        &mut app,
        PlanRequest::Undo {
            id: p.id,
            proof: p.proof,
        },
    )?;
    assert_eq!(undone.rows.len(), 1);
    assert_eq!(app.workspace.current()?.item(B).unwrap().title, "Review");
    Ok(())
}

#[test]
fn scope_notes_need_a_separate_grant_and_never_cross_home_or_revision() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (u, t) = user(&mut app, "author")?;
    grant(&mut app, u, &[Right::Read, Right::Draft])?;
    let child = Id::new_v4();
    let put = |id, home, media: &str, text: &str| Action::Put {
        id,
        home,
        media: media.into(),
        text: text.into(),
    };
    let link = |item, resource| Action::Link {
        id: Id::new_v4(),
        item,
        resource,
    };
    let [doc, foreign, internal, code, unlinked, large] = std::array::from_fn(|_| Id::new_v4());
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: child,
                home: root,
                name: "other".into(),
                project: None,
            },
            put(doc, root, "text/markdown", "old"),
            link(root, doc),
            put(foreign, child, "text/markdown", "outside"),
            link(root, foreign),
            Action::Collect {
                scope: root,
                item: foreign,
            },
            put(internal, root, "text/markdown", "work only"),
            link(A, internal),
            put(code, root, "text/x-nushell", "script"),
            link(root, code),
            put(unlinked, root, "text/markdown", "unlinked"),
            put(large, root, "text/markdown", &"x".repeat(16 * 1024 + 1)),
            link(root, large),
        ],
    )?;
    let older = app.workspace.resource(doc)?.unwrap().revision;
    submit(&mut app, vec![put(doc, root, "text/markdown", "current")])?;
    assert!(app.handle_as(named(t), Command::ScopeNotes).is_err());
    let consent = grant(&mut app, u, &[Right::Read, Right::Notes])?;
    let Reply::ScopeNotes(view) = app.handle_as(named(t), Command::ScopeNotes)? else {
        unreachable!()
    };
    assert_eq!(view.notes.len(), 2);
    assert_eq!(view.basis().omitted_count(), 1);
    assert_eq!(
        app.workspace.current()?.note_basis(root).unwrap(),
        view.basis()
    );
    let Reply::Environment(index) = app.handle_as(
        named(t),
        Command::Environment {
            timezone: "UTC".into(),
            date: "2026-12-18".parse()?,
        },
    )?
    else {
        unreachable!()
    };
    assert_eq!(index.labels.len(), 1);
    assert_eq!(index.labels[&doc], "current");
    assert!(!index.labels.contains_key(&large));
    let row = view.notes.iter().find(|n| n.resource == doc).unwrap();
    assert_eq!(row.text.as_deref(), Some("current"));
    assert_ne!(row.revision, older);
    assert!(
        view.notes
            .iter()
            .any(|n| n.resource == large && n.text.is_none())
    );
    assert!(
        app.handle_as(
            named(t),
            Command::Read {
                id: doc,
                revision: Some(older)
            }
        )
        .is_err()
    );
    let mut more = Vec::new();
    for _ in 0..16 {
        let id = Id::new_v4();
        more.push(put(id, root, "text/markdown", "note"));
        more.push(link(root, id));
    }
    submit(&mut app, more)?;
    let Reply::ScopeNotes(view) = app.handle_as(named(t), Command::ScopeNotes)? else {
        unreachable!()
    };
    assert_eq!((view.notes.len(), view.omitted), (16, 2));
    assert_eq!(
        view.basis().omitted_count(),
        2 + view.notes.iter().filter(|n| n.text.is_none()).count()
    );
    assert_eq!(
        app.workspace.current()?.note_basis(root).unwrap(),
        view.basis()
    );
    app.handle(Command::Admin(Admin::Revoke { id: consent }))?;
    assert!(app.handle_as(named(t), Command::ScopeNotes).is_err());
    assert!(app.handle_as(named(t), Command::Head).is_ok());
    Ok(())
}

#[test]
fn collection_and_old_plan_do_not_grant_access_after_move() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (u, t) = user(&mut app, "peer")?;
    grant(&mut app, u, &Right::ORDINARY)?;
    let Reply::Plan(PlanResponse::Plan(p)) = app.handle_as(
        named(t),
        plan(PlanRequest::Draft {
            source: "cli".into(),
            edits: vec![Edit::Rename {
                target: A.to_string(),
                revision: None,
                title: "sensitive".into(),
            }],
        }),
    )?
    else {
        unreachable!()
    };
    let first = board(&mut app, t, None)?;
    assert_eq!(first.plans.as_ref().unwrap().len(), 1);
    let child = Id::new_v4();
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: child,
                home: root,
                name: "private".into(),
                project: None,
            },
            Action::Move { id: A, home: child },
            Action::Collect {
                item: A,
                scope: root,
            },
        ],
    )?;
    let after = board(&mut app, t, Some(&first))?;
    assert!(after.reset && after.plans.as_ref().unwrap().is_empty());
    assert!(after.view.rows.iter().all(|r| r.item.id != A));
    assert_eq!(after.scopes.as_ref().unwrap().len(), 1);
    assert!(
        app.handle_as(named(t), plan(PlanRequest::Show { id: p.id }))
            .is_err()
    );
    assert!(
        app.handle_as(
            named(t),
            plan(PlanRequest::Apply {
                id: p.id,
                proof: p.proof
            })
        )
        .is_err()
    );
    assert!(
        app.handle_as(
            named(t),
            Command::Apply(request(&app, vec![rename(A, "leaked")]))
        )
        .is_err()
    );
    let resolve = |key: &str| Command::Resolve {
        targets: vec![key.into()],
    };
    let missing = app.handle_as(named(t), resolve("missing")).unwrap_err();
    assert_eq!(
        app.handle_as(named(t), resolve("Draft"))
            .unwrap_err()
            .to_string(),
        missing.to_string()
    );
    assert!(app.handle(resolve("Draft")).is_ok());
    assert!(app.handle_as(named(t), Command::Show).is_err());
    submit(&mut app, vec![Action::Move { id: A, home: root }])?;
    let again = board(&mut app, t, Some(&after))?;
    assert!(again.reset && again.plans.as_ref().unwrap().len() == 1);
    Ok(())
}

#[test]
fn project_dates_follow_session_visibility_and_refresh_only_the_directory() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let home = app.workspace.head().root;
    let project = Id::new_v4();
    let other = Id::new_v4();
    let create = |id, name: &str| Action::Scope {
        id,
        home,
        name: name.into(),
        project: Some(Default::default()),
    };
    submit(
        &mut app,
        vec![create(project, "Mine"), create(other, "Private")],
    )?;
    let Reply::User(reader) = app.handle(Command::Admin(Admin::AddUser {
        name: "reader".into(),
    }))?
    else {
        unreachable!()
    };
    let user = reader.id;
    let ticket = Id::new_v4();
    let scoped = |operation| Command::Scoped {
        scope: project,
        operation: Box::new(Command::Admin(operation)),
    };
    app.handle(scoped(Admin::Open {
        id: ticket,
        user,
        verifier: "1".repeat(64),
    }))?;
    app.handle(scoped(Admin::Grant {
        subject: mcbtodo_domain::workspace::access::Subject::User(user),
        rights: [Right::Read, Right::Write].into(),
        via: None,
    }))?;
    let before = board(&mut app, ticket, None)?;
    let day = NaiveDate::from_ymd_opt(2027, 3, 1).unwrap();
    let deadline = |id| Action::Project {
        id,
        active: None,
        due: Some(day),
        clear_active: false,
        clear_due: false,
    };
    let req = request(&app, vec![deadline(project)]);
    assert!(app.handle_as(named(ticket), Command::Apply(req)).is_err());
    submit(&mut app, vec![deadline(other)])?;
    let hidden = board(&mut app, ticket, Some(&before))?;
    // Without a retained patch window the board resets to the same
    // permitted directory. A hidden change cannot expose another project.
    let incremental = cfg!(feature = "meros-graph");
    assert_eq!(hidden.reset, !incremental);
    if incremental {
        assert!(hidden.scopes.is_none());
    } else {
        assert_eq!(hidden.scopes, before.scopes);
        let visible = hidden.scopes.as_ref().unwrap();
        assert_eq!(visible.len(), 1);
        assert_eq!(visible[0].id, project);
        assert!(visible[0].home.is_none());
    }
    submit(&mut app, vec![deadline(project)])?;
    let after = board(&mut app, ticket, Some(&hidden))?;
    assert_eq!(after.reset, !incremental);
    assert!(after.view.rows.is_empty() && after.removed.is_empty());
    let query = Command::Scopes { on: Some(day) };
    let Reply::Scopes(rows) = app.handle_as(named(ticket), query.clone())? else {
        unreachable!()
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, project);
    assert!(rows[0].home.is_none());
    assert_eq!(rows[0].project.unwrap().due, Some(day));
    assert_eq!(after.scopes.as_ref(), Some(&rows));
    let Reply::Scopes(all) = app.handle(query)? else {
        unreachable!()
    };
    assert_eq!(all.len(), 2);
    Ok(())
}

#[test]
fn independent_grants_do_not_combine_and_revocation_keeps_other_paths() -> Result<()> {
    use Right::*;
    let (_dir, mut app) = setup(16)?;
    let (u, t) = user(&mut app, "a")?;
    let Reply::User(peer) = app.handle(Command::Admin(Admin::AddUser { name: "b".into() }))? else {
        unreachable!()
    };
    let g1 = grant(&mut app, u, &[Read, Delegate])?;
    let g2 = grant(&mut app, u, &[Read, Write])?;
    let give = |via| {
        Command::Admin(Admin::Grant {
            subject: mcbtodo_domain::workspace::access::Subject::User(peer.id),
            rights: [Read, Write].into(),
            via: Some(via),
        })
    };
    for g in [g1, g2] {
        assert!(app.handle_as(named(t), give(g)).is_err());
    }
    let Reply::Grants(grants) = app.handle_as(named(t), Command::Admin(Admin::Grants))? else {
        unreachable!()
    };
    assert_eq!(grants.len(), 2);
    let mut spoof = named(t);
    spoof.session.as_mut().unwrap().1 = "0".repeat(64);
    assert!(app.handle_as(spoof, Command::Whoami).is_err());
    let key = request(&app, vec![rename(A, "edited")]);
    let reply = app.handle_as(named(t), Command::Work(key.clone()))?;
    app.handle(Command::Admin(Admin::Revoke { id: g1 }))?;
    assert_eq!(app.handle_as(named(t), Command::Work(key.clone()))?, reply);
    app.handle(Command::Admin(Admin::Revoke { id: g2 }))?;
    assert!(app.handle_as(named(t), Command::Work(key.clone())).is_err());
    assert!(app.handle_as(named(t), Command::Head).is_err());
    app.handle(Command::Admin(Admin::Close { id: t }))?;
    assert!(app.handle_as(named(t), Command::Whoami).is_err());
    assert!(app.handle(Command::Head).is_ok());
    Ok(())
}

#[test]
fn daily_confirm_is_bound_to_user_authority_and_exact_inputs() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (u, t) = user(&mut app, "writer")?;
    grant(&mut app, u, &[Right::Read, Right::Write])?;
    // Management entitlement must not turn this writer's ticket into a reviewer.
    grant(&mut app, u, &[Right::Manage])?;
    let daily = |request: &Request, confirm| Command::Daily {
        request: request.clone(),
        timezone: "UTC".into(),
        preview: false,
        confirm,
    };
    let apply =
        |app: &mut Resident, req: &Request, confirm| app.handle_as(named(t), daily(req, confirm));
    let done = request(&app, vec![Action::Done { items: vec![B, A] }]);
    let Reply::Review(review) = apply(&mut app, &done, None)? else {
        panic!("batch was not reviewed")
    };
    let err = apply(&mut app, &done, Some(review.proof.clone())).unwrap_err();
    assert!(err.to_string().contains("decide"));
    assert_eq!(
        err.downcast_ref::<FailureCode>(),
        Some(&FailureCode::PermissionDenied)
    );
    assert_eq!(&review.base, app.workspace.head());
    grant(&mut app, u, &[Right::Read, Right::Decide])?;
    let fresh = request(&app, done.actions);
    let Reply::Review(current) = apply(&mut app, &fresh, Some(review.proof))? else {
        panic!("accepted stale proof")
    };
    let Reply::Receipt(receipt) = apply(&mut app, &fresh, Some(current.proof))? else {
        panic!("missing receipt")
    };
    assert_eq!(receipt.completed, [A, B]);
    let commit = receipt.commit.unwrap();
    let undo = request(&app, vec![Action::Undo { commit }]);
    for command in [daily(&undo, None), Command::Apply(undo.clone())] {
        let err = app.handle(command).unwrap_err();
        assert_eq!(
            err.downcast_ref::<FailureCode>(),
            Some(&FailureCode::PermissionDenied)
        );
    }
    assert_eq!(app.workspace.head(), &undo.base);
    Ok(())
}

#[test]
fn scoped_completion_filters_unlock_and_cannot_undo_foreign_batch() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (u, t) = user(&mut app, "peer")?;
    grant(&mut app, u, &[Right::Read, Right::Write])?;
    let child = Id::new_v4();
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: child,
                home: root,
                name: "private".into(),
                project: None,
            },
            Action::Move { id: C, home: child },
        ],
    )?;
    let work =
        |app: &mut Resident, a| app.handle_as(named(t), Command::Work(request(app, vec![a])));
    let Reply::Receipt(r) = work(&mut app, Action::Done { items: vec![A, B] })? else {
        unreachable!()
    };
    assert!(r.unlocked.is_empty());
    assert_eq!(
        app.workspace.receipt(r.request_id)?.unwrap().unlocked,
        vec![C]
    );
    work(
        &mut app,
        Action::Undo {
            commit: r.commit.unwrap(),
        },
    )?;
    let batch = submit(
        &mut app,
        vec![Action::Done {
            items: vec![A, B, C],
        }],
    )?;
    assert!(
        work(
            &mut app,
            Action::Undo {
                commit: batch.commit.unwrap()
            }
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn environment_does_not_export_a_foreign_home_or_turn_membership_into_authority() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (u, t) = user(&mut app, "viewer")?;
    let [child, local, foreign, link, foreign_link] = std::array::from_fn(|_| Id::new_v4());
    let date = "2026-12-19".parse()?;
    let description = |id, home| Action::Put {
        id,
        home,
        media: "text/markdown".into(),
        text: "# Scope".into(),
    };
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: child,
                home: root,
                name: "private".into(),
                project: None,
            },
            Action::Move { id: A, home: child },
            Action::Due {
                id: A,
                due: Some(date),
            },
            Action::Due {
                id: B,
                due: Some(date),
            },
            Action::Collect {
                scope: root,
                item: A,
            },
            Action::Collect {
                scope: root,
                item: child,
            },
            description(local, root),
            description(foreign, child),
            Action::Link {
                id: link,
                item: root,
                resource: local,
            },
            Action::Link {
                id: foreign_link,
                item: root,
                resource: foreign,
            },
            Action::Collect {
                scope: root,
                item: foreign,
            },
        ],
    )?;
    let inventory = || Command::Environment {
        timezone: "UTC".into(),
        date,
    };
    let Reply::Environment(owner) = app.handle(inventory())? else {
        unreachable!()
    };
    assert_eq!(owner.today, [A, B].into());
    assert_eq!(owner.items.len(), 3);
    assert_eq!(owner.members.len(), 3);
    assert_eq!(owner.resources.len(), 2);
    assert!(app.handle_as(named(t), inventory()).is_err());
    let write = grant(&mut app, u, &[Right::Read, Right::Write])?;
    let Reply::Environment(view) = app.handle_as(named(t), inventory())? else {
        unreachable!()
    };
    assert!(!view.editable);
    assert_eq!(view.scopes.len(), 1);
    assert!(view.members.is_empty() && view.resources.is_empty() && view.labels.is_empty());
    assert_eq!(view.today, [B].into());
    assert_eq!(view.items.len(), 2);
    assert_eq!(view.relations.len(), 1);
    let dep = &view.relations[0];
    assert_eq!((dep.source, dep.target), (C, B));
    let notes = grant(&mut app, u, &Right::ORDINARY)?;
    let Reply::Environment(view) = app.handle_as(named(t), inventory())? else {
        unreachable!()
    };
    assert_eq!(view.resources.len(), 1);
    assert_eq!(view.resources[0].id, local);
    assert_eq!(view.labels.len(), 1);
    assert_eq!(view.labels[&local], "Scope");
    assert_eq!(view.relations.len(), 2);
    assert!(view.relations.iter().any(|r| r.id == link));
    for edit in [
        Management::Unlink { id: link },
        Management::RenameScope {
            id: root,
            name: "hijack".into(),
        },
        Management::Batch(vec![Action::Collect {
            scope: root,
            item: local,
        }]),
    ] {
        let cmd = Command::Manage {
            base: view.cursor.clone(),
            request_id: Id::new_v4(),
            edit,
        };
        assert!(app.handle_as(named(t), cmd).is_err());
    }
    assert!(
        app.handle(Command::Manage {
            base: view.cursor.clone(),
            request_id: Id::new_v4(),
            edit: Management::Unlink { id: dep.id }
        })
        .is_err()
    );
    assert_eq!(app.workspace.head(), &view.cursor);
    app.handle(Command::Admin(Admin::Revoke { id: notes }))?;
    let Reply::Environment(view) = app.handle_as(named(t), inventory())? else {
        unreachable!()
    };
    assert!(view.resources.is_empty());
    app.handle(Command::Admin(Admin::Revoke { id: write }))?;
    assert!(app.handle_as(named(t), inventory()).is_err());
    Ok(())
}

#[test]
fn subject_scopes_follow_direct_roster_and_keep_independent_paths_after_reopen() -> Result<()> {
    use mcbtodo_domain::workspace::access::{RosterEdit, Subject};
    let (dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (student, pc) = user(&mut app, "student")?;
    let Reply::User(other) = app.handle(Command::Admin(Admin::AddUser {
        name: "other".into(),
    }))?
    else {
        unreachable!()
    };
    let other = other.id;
    let mobile = Id::new_v4();
    app.handle(Command::Admin(Admin::Open {
        id: mobile,
        user: other,
        verifier: "2".repeat(64),
    }))?;
    let other_caller = || Caller {
        session: Some((mobile, "2".repeat(64))),
        input: "shell".into(),
    };
    let (team, nested) = (Id::new_v4(), Id::new_v4());
    submit(
        &mut app,
        vec![
            Action::Scope {
                id: team,
                home: root,
                name: "lab".into(),
                project: None,
            },
            Action::Scope {
                id: nested,
                home: team,
                name: "nested".into(),
                project: None,
            },
            Action::Collect {
                scope: team,
                item: nested,
            },
        ],
    )?;
    let join = |team, user, present: bool| {
        Command::Admin(Admin::EditRoster(RosterEdit {
            team,
            remove: (!present).then_some(user),
            add: present.then_some(user),
            session: None,
        }))
    };
    let share = |rights| {
        Command::Admin(Admin::Grant {
            subject: Subject::Team(team),
            rights,
            via: None,
        })
    };
    let rights = |app: &mut Resident, ticket| -> Result<_> {
        let Reply::Identity(i) = app.handle_as(named(ticket), Command::Whoami)? else {
            unreachable!()
        };
        Ok(i.rights)
    };
    assert!(app.handle_as(named(pc), join(team, student, true)).is_err());
    assert!(app.handle(join(team, team, true)).is_err());
    assert!(
        submit(
            &mut app,
            vec![Action::Collect {
                scope: team,
                item: student
            }]
        )
        .is_err()
    );
    let Reply::Grant(g) = app.handle(share([Right::Read, Right::Write].into()))? else {
        unreachable!()
    };
    assert_eq!(g.subject, Subject::Team(team));
    app.handle(join(nested, other, true))?;
    app.handle(join(team, student, true))?;
    assert!(
        submit(
            &mut app,
            vec![Action::Remove {
                scope: team,
                item: student
            }]
        )
        .is_err()
    );
    assert!(board(&mut app, pc, None).is_ok());
    assert!(app.handle_as(other_caller(), Command::Head).is_err());
    assert!(app.handle_as(named(pc), join(team, other, true)).is_err());
    assert!(
        app.handle_as(named(pc), Command::Admin(Admin::Roster { team }))
            .is_err()
    );
    assert!(
        app.handle_as(
            named(pc),
            Command::Scoped {
                scope: team,
                operation: Box::new(Command::Head)
            }
        )
        .is_err()
    );
    grant(&mut app, student, &[Right::Read])?;
    let swap = Command::Admin(Admin::EditRoster(RosterEdit {
        team,
        remove: Some(student),
        add: Some(other),
        session: None,
    }));
    let before = app.workspace.head().seq;
    let Reply::Receipt(r) = app.handle(swap.clone())? else {
        unreachable!()
    };
    assert_eq!(r.cursor.seq, before + 1);
    assert!(app.handle(swap).is_err());
    assert_eq!(rights(&mut app, pc)?, [Right::Read].into());
    assert!(app.handle_as(other_caller(), Command::Head).is_ok());
    app.handle(join(team, student, true))?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    assert!(rights(&mut app, pc)?.contains(&Right::Write));
    assert!(app.handle_as(other_caller(), Command::Head).is_ok());
    app.handle(join(team, student, false))?;
    assert_eq!(rights(&mut app, pc)?, [Right::Read].into());
    let Reply::Grants(gs) = app.handle_as(other_caller(), Command::Admin(Admin::Grants))? else {
        unreachable!()
    };
    assert_eq!(gs, vec![g.clone()]);
    let Reply::ScopeAccess(mine) =
        app.handle_as(other_caller(), Command::Admin(Admin::ScopeAccess))?
    else {
        unreachable!()
    };
    assert!(mine.users.is_empty() && mine.rosters.is_empty());
    let Reply::ScopeAccess(owner) = app.handle(Command::Admin(Admin::ScopeAccess))? else {
        unreachable!()
    };
    assert!(owner.covers_user(&g, other));
    assert!(!owner.covers_user(&g, student));
    app.handle(Command::Admin(Admin::Revoke { id: g.id }))?;
    assert!(app.handle_as(other_caller(), Command::Head).is_err());
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    assert!(app.handle_as(other_caller(), Command::Head).is_err());
    assert_eq!(rights(&mut app, pc)?, [Right::Read].into());
    Ok(())
}

#[test]
fn team_work_records_the_real_actor_and_cannot_lend_rights_to_a_personal_delegation() -> Result<()>
{
    use Right::*;
    use mcbtodo_domain::workspace::access::RosterEdit;
    let (_dir, mut app) = setup(8)?;
    let team = app.workspace.head().root;
    let (student, ticket) = user(&mut app, "researcher")?;
    let Reply::User(agent) = app.handle(Command::Admin(Admin::AddUser {
        name: "agent".into(),
    }))?
    else {
        unreachable!()
    };
    let parent = grant(&mut app, student, &[Read, Delegate])?;
    let Reply::Grant(shared) = app.handle(Command::Admin(Admin::Grant {
        subject: mcbtodo_domain::workspace::access::Subject::Team(team),
        via: None,
        rights: [Read, Write].into(),
    }))?
    else {
        unreachable!()
    };
    let edit = |remove, add| {
        Command::Admin(Admin::EditRoster(RosterEdit {
            team,
            remove,
            add,
            session: None,
        }))
    };
    app.handle(edit(None, Some(student)))?;
    for via in [parent, shared.id] {
        assert!(
            app.handle_as(
                named(ticket),
                Command::Admin(Admin::Grant {
                    subject: mcbtodo_domain::workspace::access::Subject::User(agent.id),
                    rights: [Read, Write].into(),
                    via: Some(via)
                })
            )
            .is_err()
        );
    }
    let work = |app: &Resident| Command::Work(request(app, vec![rename(A, "by researcher")]));
    let Reply::Receipt(result) = app.handle_as(named(ticket), work(&app))? else {
        unreachable!()
    };
    let actor = result.actor.unwrap();
    assert_eq!(
        (actor.user, actor.grant, actor.session),
        (student, Some(shared.id), Some(ticket))
    );
    app.handle(edit(Some(student), None))?;
    assert!(app.handle_as(named(ticket), work(&app)).is_err());
    assert!(app.handle_as(named(ticket), Command::Head).is_ok());
    Ok(())
}

#[test]
fn rejoining_cannot_revive_old_delegations_or_their_descendants() -> Result<()> {
    use mcbtodo_domain::workspace::access::{Right::*, RosterEdit, Subject};
    let (dir, mut app) = setup(16)?;
    let team = app.workspace.head().root;
    let (a, pc) = user(&mut app, "student")?;
    let add = |name: &str| Command::Admin(Admin::AddUser { name: name.into() });
    let Reply::User(b) = app.handle(add("assistant"))? else {
        unreachable!()
    };
    let Reply::User(c) = app.handle(add("reader"))? else {
        unreachable!()
    };
    let mobile = Id::new_v4();
    app.handle(Command::Admin(Admin::Open {
        id: mobile,
        user: b.id,
        verifier: "2".repeat(64),
    }))?;
    let other = || Caller {
        session: Some((mobile, "2".repeat(64))),
        input: "shell".into(),
    };
    let edit = |remove, add| {
        Command::Admin(Admin::EditRoster(RosterEdit {
            team,
            remove,
            add,
            session: None,
        }))
    };
    app.handle(edit(None, Some(a)))?;
    let give = |subject, via| {
        Command::Admin(Admin::Grant {
            subject,
            via,
            rights: [Read, Delegate].into(),
        })
    };
    let Reply::Grant(g) = app.handle(give(Subject::Team(team), None))? else {
        unreachable!()
    };
    let delegate = || give(Subject::User(b.id), Some(g.id));
    assert!(
        app.handle_as(other(), give(Subject::User(c.id), Some(g.id)))
            .is_err()
    );
    let Reply::Grant(first) = app.handle_as(named(pc), delegate())? else {
        unreachable!()
    };
    let Reply::Grant(leaf) = app.handle_as(other(), give(Subject::User(c.id), Some(first.id)))?
    else {
        unreachable!()
    };
    let independent = grant(&mut app, b.id, &[Read, Write])?;
    app.handle(edit(Some(a), Some(b.id)))?;
    assert!(app.handle_as(named(pc), delegate()).is_err());
    let Reply::Grant(second) = app.handle_as(other(), give(Subject::User(c.id), Some(g.id)))?
    else {
        unreachable!()
    };
    app.handle(edit(None, Some(a)))?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    let state = app.workspace.current()?;
    assert!(state.grant(first.id).unwrap().revoked);
    assert!(!state.active(&first));
    assert!(!state.active(&leaf));
    assert!(state.active(&second));
    assert!(state.active(state.grant(independent).unwrap()));
    let Reply::Grant(fresh) = app.handle_as(named(pc), delegate())? else {
        unreachable!()
    };
    assert_ne!(fresh.id, first.id);
    app.handle(edit(Some(a), None))?;
    app.handle(edit(None, Some(a)))?;
    let state = app.workspace.current()?;
    assert!(state.grant(fresh.id).unwrap().revoked);
    assert!(state.active(&second));
    assert!(!state.active(&leaf));
    Ok(())
}

#[test]
fn note_basis_survives_unrelated_changes_but_never_refreshes_a_stale_draft() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (u, t) = user(&mut app, "planner")?;
    grant(&mut app, u, &[Right::Read, Right::Draft, Right::Decide])?;
    let doc = Id::new_v4();
    let link = Id::new_v4();
    let write = |body: &str| Action::Put {
        id: doc,
        home: root,
        media: "text/markdown".into(),
        text: body.into(),
    };
    submit(
        &mut app,
        vec![
            write("private notes"),
            Action::Link {
                id: link,
                item: root,
                resource: doc,
            },
        ],
    )?;
    let notes_grant = grant(&mut app, u, &[Right::Read, Right::Notes])?;
    let Reply::ScopeNotes(notes) = app.handle_as(named(t), Command::ScopeNotes)? else {
        unreachable!()
    };
    let basis = serde_json::json!({"scope":root, "scope_revision":app.workspace.current()?.scope(root).unwrap().rev,
        "notes":[{"resource":doc, "link":link, "revision":notes.notes[0].revision, "included":true}], "omitted":0});
    let draft: PlanRequest = serde_json::from_value(serde_json::json!({
        "action":"draft_from_notes", "source":"MCP", "basis":basis, "edits":[Edit::Rename {
            target:A.to_string(),revision:None,title:"new work".into()
        }]
    }))?;
    let call = |app: &mut Resident, request| -> Result<_> {
        let Reply::Plan(PlanResponse::Plan(p)) = app.handle_as(named(t), plan(request))? else {
            unreachable!()
        };
        Ok(*p)
    };
    let p = call(&mut app, draft.clone())?;
    assert_eq!(serde_json::to_value(&p)?["basis"], basis);
    assert!(!serde_json::to_string(&p)?.contains("private notes"));
    let show = PlanRequest::Show { id: p.id };
    let before = board(&mut app, t, None)?;
    assert!(before.plans.as_ref().unwrap().iter().any(|s| s.id == p.id));
    app.handle(Command::Admin(Admin::Revoke { id: notes_grant }))?;
    let after = board(&mut app, t, Some(&before))?;
    assert!(after.reset && !after.plans.as_ref().unwrap().iter().any(|s| s.id == p.id));
    assert!(call(&mut app, show.clone()).is_err());
    assert!(call(&mut app, draft.clone()).is_err());
    grant(&mut app, u, &[Right::Read, Right::Notes])?;
    assert_eq!(call(&mut app, show.clone())?.proof, p.proof);
    submit(&mut app, vec![write("new notes")])?;
    assert!(call(&mut app, draft).is_err());
    let stale = call(&mut app, show)?;
    assert_ne!(stale.proof, p.proof);
    assert!(
        stale
            .issues
            .iter()
            .any(|s| s.reason == mcbtodo_domain::planning::PlanIssueReason::NotesChanged)
    );
    assert!(
        call(
            &mut app,
            PlanRequest::Revise {
                id: p.id,
                proof: stale.proof.clone(),
                rows: p.choices()
            }
        )
        .is_err()
    );
    for proof in [p.proof, stale.proof] {
        assert!(call(&mut app, PlanRequest::Apply { id: p.id, proof }).is_err());
    }
    assert_ne!(app.workspace.current()?.item(A).unwrap().title, "new work");
    Ok(())
}
