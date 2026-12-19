use super::*;
use mcbtodo_domain::{
    Edit,
    planning::{PlanRequest, PlanResponse},
    workspace::access::{Admin, Caller, Right},
};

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
        user,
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
fn collection_and_old_plan_do_not_grant_access_after_move() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let root = app.workspace.head().root;
    let (u, t) = user(&mut app, "peer")?;
    grant(&mut app, u, &Right::ALL)?;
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
                project: false,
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
            user: peer.id,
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
                project: false,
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
