use super::*;
use Right::*;
use mcbtodo_domain::workspace::access::{Grant, RosterEdit, Subject};

fn add(app: &mut Resident, name: &str) -> Result<Id> {
    let Reply::User(user) = app.handle(Command::Admin(Admin::AddUser { name: name.into() }))?
    else {
        unreachable!()
    };
    Ok(user.id)
}

fn login(id: Id) -> Caller {
    Caller {
        session: Some((id, id.simple().to_string().repeat(2))),
        input: "shell".into(),
    }
}

fn ticket(user: Id, id: Id) -> Command {
    let (_, verifier) = login(id).session.unwrap();
    Command::Admin(Admin::OpenManagement { id, user, verifier })
}

fn issue(subject: Subject, rights: &[Right], via: Option<Id>) -> Command {
    Command::Admin(Admin::Grant {
        subject,
        via,
        rights: rights.iter().copied().collect(),
    })
}

fn granted(reply: Reply) -> Grant {
    let Reply::Grant(g) = reply else {
        unreachable!()
    };
    g
}

fn revoke(id: Id) -> Command {
    Command::Admin(Admin::Revoke { id })
}

fn roster(team: Id, remove: Option<Id>, add: Option<Id>) -> Command {
    Command::Admin(Admin::EditRoster(RosterEdit {
        team,
        remove,
        add,
        session: None,
    }))
}

fn local_path(app: &Resident) -> Result<(Id, Id)> {
    let state = app.workspace.current()?;
    let user = state.local_user().unwrap().id;
    Ok((user, state.management_grant(user).unwrap().id))
}

#[test]
fn delegation_depth_counts_the_direct_grant_and_survives_reopen() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let member = |app: &mut Resident, depth| -> Result<(Id, Id)> {
        let user = add(app, &format!("member-{depth}"))?;
        let id = Id::new_v4();
        let (_, verifier) = login(id).session.unwrap();
        app.handle(Command::Admin(Admin::Open { id, user, verifier }))?;
        Ok((user, id))
    };
    let (first, mut holder) = member(&mut app, 1)?;
    let rights = [Read, Delegate];
    let direct = grant(&mut app, first, &rights)?;
    let mut parent = direct;
    for depth in 2..=32 {
        let (next, session) = member(&mut app, depth)?;
        let child = issue(Subject::User(next), &rights, Some(parent));
        parent = granted(app.handle_as(login(holder), child)?).id;
        holder = session;
    }

    let (last, peer) = member(&mut app, 33)?;
    let before = app.workspace.snapshot()?;
    let too_deep = issue(Subject::User(last), &rights, Some(parent));
    let error = app.handle_as(login(holder), too_deep).unwrap_err();
    assert_eq!(
        error.downcast_ref::<FailureCode>(),
        Some(&FailureCode::InvalidRequest)
    );
    assert_eq!(app.workspace.snapshot()?, before);
    drop(app);

    let mut app = Resident::new(Workspace::open(dir.path())?, 8)?;
    assert_eq!(app.workspace.snapshot()?, before);
    app.handle_as(login(holder), Command::Head)?;
    let denied = |app: &mut Resident, id| {
        let error = app.handle_as(login(id), Command::Head).unwrap_err();
        assert_eq!(
            error.downcast_ref::<FailureCode>(),
            Some(&FailureCode::PermissionDenied)
        );
    };
    denied(&mut app, peer);
    grant(&mut app, last, &[Read])?;
    app.handle(revoke(direct))?;
    denied(&mut app, holder);
    app.handle_as(login(peer), Command::Head)?;
    Ok(())
}

#[test]
fn ordinary_sessions_never_inherit_management_and_never_supply_a_backup_path() -> Result<()> {
    let (dir, mut app) = setup(16)?;
    let (local, initial) = local_path(&app)?;
    let (alice, ordinary) = user(&mut app, "Alice")?;
    let bob = add(&mut app, "Bob")?;
    let own = grant(&mut app, alice, &[Read, Write, Delegate])?;
    let admin = Id::new_v4();
    assert!(app.handle(ticket(alice, admin)).is_err());
    let path = grant(&mut app, alice, &[Manage, Delegate])?;
    let after = Id::new_v4();
    let (_, verifier) = login(after).session.unwrap();
    let Reply::Session(s) = app.handle(Command::Admin(Admin::Open {
        id: after,
        user: alice,
        verifier,
    }))?
    else {
        unreachable!()
    };
    assert!(!s.management);
    let before = app.workspace.head().clone();
    for caller in [named(ordinary), login(after)] {
        let Reply::Capabilities(caps) = app.handle_as(caller, Command::Capabilities)? else {
            unreachable!()
        };
        assert!(!caps.identity.user.owner);
        assert_eq!(caps.identity.rights, [Read, Write, Delegate].into());
    }
    let delegated = || issue(Subject::User(bob), &[Manage], Some(path));
    for command in [
        Command::Show,
        Command::Admin(Admin::Users),
        ticket(alice, admin),
        issue(Subject::User(bob), &[Manage], None),
        issue(Subject::User(bob), &[Manage], Some(own)),
        delegated(),
        revoke(path),
        roster(before.root, None, Some(bob)),
    ] {
        assert!(app.handle_as(named(ordinary), command).is_err());
    }
    let Reply::ScopeAccess(mine) =
        app.handle_as(named(ordinary), Command::Admin(Admin::ScopeAccess))?
    else {
        unreachable!()
    };
    assert!(mine.users.is_empty() && mine.rosters.is_empty());
    assert_eq!(mine.grants.iter().map(|g| g.id).collect::<Vec<_>>(), [own]);
    assert!(app.handle(revoke(initial)).is_err());
    assert_eq!(&before, app.workspace.head());

    let Reply::Session(s) = app.handle(ticket(alice, admin))? else {
        unreachable!()
    };
    assert!(s.management);
    let Reply::Users(users) = app.handle_as(login(admin), Command::Admin(Admin::Users))? else {
        unreachable!()
    };
    assert!(users.iter().any(|u| u.id == alice && u.owner));
    let ordinary_child =
        granted(app.handle_as(login(admin), issue(Subject::User(bob), &[Read], Some(own)))?);
    assert_eq!(ordinary_child.parent, Some(own));
    let grant = granted(app.handle_as(login(admin), delegated())?);
    assert_eq!(grant.parent, Some(path));
    assert!(app.handle_as(named(ordinary), revoke(grant.id)).is_err());
    let work = request(&app, vec![rename(A, "admin edit")]);
    let Reply::Receipt(r) = app.handle_as(login(admin), Command::Work(work.clone()))? else {
        unreachable!()
    };
    assert_eq!(r.actor.as_ref().unwrap().grant, Some(path));
    for command in [
        Command::Work(work),
        Command::Work(request(
            &app,
            vec![Action::Undo {
                commit: r.commit.unwrap(),
            }],
        )),
        Command::Receipt {
            request_id: r.request_id,
        },
    ] {
        assert!(app.handle_as(named(ordinary), command).is_err());
    }
    app.handle(revoke(initial))?;
    assert!(app.handle(Command::Whoami).is_err());
    assert!(
        app.handle_as(login(admin), Command::Admin(Admin::Close { id: admin }))
            .is_err()
    );
    // Granting authority again does not resurrect a retired local binding.
    app.handle_as(login(admin), issue(Subject::User(local), &[Manage], None))?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    assert!(app.handle(Command::Whoami).is_err());
    let Reply::Identity(i) = app.handle_as(login(admin), Command::Whoami)? else {
        unreachable!()
    };
    assert!(i.user.owner && i.rights.contains(&Manage));
    let Reply::Grants(grants) = app.handle_as(named(ordinary), Command::Admin(Admin::Grants))?
    else {
        unreachable!()
    };
    assert_eq!(grants.len(), 2);
    assert!(
        grants
            .iter()
            .all(|g| g.id == own || g.id == ordinary_child.id)
    );
    Ok(())
}

#[test]
fn replacing_one_member_retires_their_delegations_across_projects() -> Result<()> {
    let (dir, mut app) = setup(16)?;
    let home = app.workspace.head().root;
    let [team, alpha, beta] = [(); 3].map(|_| Id::new_v4());
    submit(
        &mut app,
        [(team, "Leads"), (alpha, "Alpha"), (beta, "Beta")]
            .into_iter()
            .map(|(id, name)| Action::Scope {
                id,
                home,
                name: name.into(),
                project: (id != team).then(Default::default),
            })
            .collect(),
    )?;
    let outgoing = add(&mut app, "Alice")?;
    let incoming = add(&mut app, "Bob")?;
    let reader = add(&mut app, "Carol")?;
    let partner = add(&mut app, "Dana")?;
    app.handle(roster(team, None, Some(outgoing)))?;
    app.handle(roster(team, None, Some(partner)))?;
    let scoped = |scope, operation| Command::Scoped {
        scope,
        operation: Box::new(operation),
    };
    let open = |app: &mut Resident, scope, user| -> Result<Id> {
        let id = Id::new_v4();
        let (_, verifier) = login(id).session.unwrap();
        app.handle(scoped(
            scope,
            Command::Admin(Admin::Open { id, user, verifier }),
        ))?;
        Ok(id)
    };
    let rights_for = |app: &mut Resident, scope, ticket| -> Result<_> {
        let Reply::Identity(i) = app.handle_as(login(ticket), Command::Whoami)? else {
            unreachable!()
        };
        assert_eq!(i.scope, scope);
        Ok(i.rights)
    };
    let personal =
        granted(app.handle(scoped(alpha, issue(Subject::User(outgoing), &[Read], None)))?);
    let rights = [Read, Write, Delegate];
    let mut projects = Vec::new();
    for scope in [alpha, beta] {
        let parent = granted(app.handle(scoped(scope, issue(Subject::Team(team), &rights, None)))?);
        let old = open(&mut app, scope, outgoing)?;
        let new = open(&mut app, scope, incoming)?;
        let peer = open(&mut app, scope, reader)?;
        assert_eq!(rights_for(&mut app, scope, old)?, rights.into());
        assert!(rights_for(&mut app, scope, new)?.is_empty());
        let delegate = || issue(Subject::User(reader), &[Read], Some(parent.id));
        let child = granted(app.handle_as(login(old), delegate())?);
        app.handle_as(login(peer), Command::Head)?;
        // Same parent, recipient and right. Only the issuer distinguishes this path.
        let independent = if scope == beta {
            let other = open(&mut app, scope, partner)?;
            Some(granted(app.handle_as(login(other), delegate())?))
        } else {
            None
        };
        projects.push((old, new, peer, parent, child, independent));
    }

    let check = |app: &mut Resident, rejoined: bool| -> Result<()> {
        for (old, new, peer, parent, child, independent) in &projects {
            let scope = parent.scope;
            let former = match (rejoined, scope == alpha) {
                (true, _) => rights.into(),
                (false, true) => [Read].into(),
                (false, false) => Default::default(),
            };
            assert_eq!(rights_for(app, scope, *old)?, former);
            assert_eq!(rights_for(app, scope, *new)?, rights.into());
            let read = app.handle_as(login(*peer), Command::Head);
            let state = app.workspace.current()?;
            assert!(state.active(parent) && state.active(&personal));
            assert!(state.grant(child.id).unwrap().revoked);
            let live: Vec<_> = state.available_grants(reader, scope).collect();
            assert_eq!(live, independent.iter().collect::<Vec<_>>());
            if independent.is_some() {
                read?;
            } else {
                assert_eq!(
                    read.unwrap_err().downcast_ref::<FailureCode>(),
                    Some(&FailureCode::PermissionDenied)
                );
            }
        }
        Ok(())
    };
    let before = app.workspace.head().seq;
    app.handle(roster(team, Some(outgoing), Some(incoming)))?;
    assert_eq!(app.workspace.head().seq, before + 1);
    check(&mut app, false)?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    check(&mut app, false)?;
    app.handle(roster(team, None, Some(outgoing)))?;
    check(&mut app, true)?;
    drop(app);
    check(&mut Resident::new(Workspace::open(dir.path())?, 16)?, true)
}

#[test]
fn removal_cuts_only_the_team_path_and_never_reactivates_old_tickets_or_children() -> Result<()> {
    let (dir, mut app) = setup(16)?;
    let team = app.workspace.head().root;
    let (alice, ordinary) = user(&mut app, "Alice")?;
    let bob = add(&mut app, "Bob")?;
    let peer = add(&mut app, "reader")?;
    grant(&mut app, alice, &[Read])?;
    let personal = grant(&mut app, alice, &[Manage])?;
    let shared = granted(app.handle(issue(Subject::Team(team), &[Manage, Delegate], None))?);
    app.handle(roster(team, None, Some(alice)))?;
    let pc = Id::new_v4();
    let mobile = Id::new_v4();
    app.handle(ticket(alice, pc))?;
    let delegate = || issue(Subject::User(bob), &[Manage], Some(shared.id));
    let delegated = granted(app.handle_as(login(pc), delegate())?);
    app.handle(ticket(bob, mobile))?;
    let organization =
        granted(app.handle_as(login(pc), issue(Subject::User(peer), &[Read], None))?);
    assert_eq!(organization.issuer, alice);
    assert_eq!(organization.parent, None);
    app.handle(roster(team, Some(alice), None))?;
    assert!(app.handle_as(login(mobile), Command::Whoami).is_err());
    assert!(app.handle_as(login(pc), delegate()).is_err());
    let Reply::Receipt(survivor) = app.handle_as(login(pc), roster(team, None, Some(alice)))?
    else {
        unreachable!()
    };
    assert_eq!(survivor.actor.unwrap().grant, Some(personal));
    assert!(!app.workspace.current()?.is_manager(bob));
    let fresh = granted(app.handle_as(login(pc), delegate())?);
    assert_ne!(fresh.id, delegated.id);
    assert!(app.handle_as(login(mobile), Command::Whoami).is_err());
    app.handle(revoke(personal))?;
    app.handle_as(login(pc), Command::Admin(Admin::Users))?;
    app.handle(revoke(shared.id))?;
    assert!(app.handle_as(login(pc), Command::Whoami).is_err());
    grant(&mut app, alice, &[Manage])?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    let state = app.workspace.current()?;
    assert!(state.grant(delegated.id).unwrap().revoked);
    assert!(!state.active(&fresh));
    assert!(state.active(&organization));
    assert!(state.session(pc).unwrap().closed);
    assert!(state.session(mobile).unwrap().closed);
    assert!(!state.session(ordinary).unwrap().closed);
    assert!(app.handle_as(login(pc), Command::Whoami).is_err());
    let Reply::Identity(i) = app.handle_as(named(ordinary), Command::Whoami)? else {
        unreachable!()
    };
    assert!(!i.user.owner);
    assert_eq!(i.rights, [Read].into());
    Ok(())
}

#[test]
fn common_ancestor_revoke_replacement_and_ticket_close_must_leave_a_usable_path() -> Result<()> {
    let (dir, mut app) = setup(16)?;
    let (_, initial) = local_path(&app)?;
    let team = app.workspace.head().root;
    let alice = add(&mut app, "Alice")?;
    let bob = add(&mut app, "Bob")?;
    let (carol, ordinary) = user(&mut app, "Carol")?;
    app.handle(roster(team, None, Some(alice)))?;
    let parent = granted(app.handle(issue(Subject::Team(team), &[Manage, Delegate], None))?);
    // The historical admission field is valid only when importing old history.
    let legacy = Command::Admin(Admin::EditRoster(RosterEdit {
        team,
        remove: None,
        add: Some(carol),
        session: Some(ordinary),
    }));
    assert!(app.handle(legacy).is_err());
    let pc = Id::new_v4();
    let mobile = Id::new_v4();
    app.handle(ticket(alice, pc))?;
    let child = granted(app.handle_as(
        login(pc),
        issue(Subject::User(bob), &[Manage], Some(parent.id)),
    )?);
    app.handle(ticket(bob, mobile))?;
    app.handle(revoke(initial))?;
    let call = |app: &mut Resident, cmd| app.handle_as(login(mobile), cmd);
    let close = |id| Command::Admin(Admin::Close { id });
    // Both management tickets currently depend on the same path.
    assert!(call(&mut app, revoke(parent.id)).is_err());
    call(&mut app, close(pc))?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    let before = app.workspace.head().clone();
    for command in [
        revoke(parent.id),
        revoke(child.id),
        roster(team, Some(alice), None),
        roster(team, Some(alice), Some(carol)),
        close(mobile),
    ] {
        assert!(call(&mut app, command).is_err());
        assert_eq!(app.workspace.head(), &before);
        assert!(app.workspace.current()?.active(&child));
    }
    call(&mut app, issue(Subject::User(carol), &[Manage], None))?;
    assert!(call(&mut app, revoke(parent.id)).is_err());
    assert!(
        app.handle_as(named(ordinary), Command::Admin(Admin::Users))
            .is_err()
    );
    let spare = Id::new_v4();
    call(&mut app, ticket(carol, spare))?;
    call(&mut app, revoke(parent.id))?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    assert!(call(&mut app, Command::Whoami).is_err());
    assert!(!app.workspace.current()?.active(&child));
    app.handle_as(login(spare), Command::Admin(Admin::Users))?;
    assert!(app.handle_as(login(spare), close(spare)).is_err());
    Ok(())
}

#[cfg(unix)]
#[test]
fn restore_without_local_binding_requires_an_explicit_manager_when_ambiguous() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let (local, initial) = local_path(&app)?;
    let team = app.workspace.head().root;
    let (alice, ordinary) = user(&mut app, "Alice")?;
    let bob = add(&mut app, "Bob")?;
    let reader = grant(&mut app, alice, &[Read])?;
    grant(&mut app, alice, &[Manage])?;
    app.handle(roster(team, None, Some(bob)))?;
    granted(app.handle(issue(Subject::Team(team), &[Manage], None))?);
    app.handle(ticket(alice, Id::new_v4()))?;
    app.handle(revoke(initial))?;

    let temp = tempfile::tempdir()?;
    let bundle = temp.path().join("backup");
    let restored = temp.path().join("restored");
    app.workspace.backup(&bundle)?;
    Workspace::verify_backup(&bundle)?;
    assert!(Workspace::restore(&bundle, &restored).is_err());
    assert!(Workspace::restore_as(&bundle, &restored, local).is_err());
    assert!(!restored.exists());
    Workspace::restore_as(&bundle, &restored, bob)?;
    let mut app = Resident::new(Workspace::open(&restored)?, 16)?;
    let state = app.workspace.current()?;
    assert!(state.is_manager(alice) && state.is_manager(bob));
    assert_eq!(state.local_user().unwrap().id, bob);
    assert!(state.sessions().all(|s| s.closed));
    assert!(state.grant(reader).unwrap().revoked);
    assert!(app.handle_as(named(ordinary), Command::Whoami).is_err());
    assert!(app.handle(roster(team, Some(bob), None)).is_err());
    Ok(())
}

#[test]
fn only_root_management_grants_count_and_scoped_tickets_stay_scoped() -> Result<()> {
    let (dir, mut app) = setup(16)?;
    let (local, initial) = local_path(&app)?;
    let root = app.workspace.head().root;
    let team = Id::new_v4();
    submit(
        &mut app,
        vec![Action::Scope {
            id: team,
            home: root,
            name: "research group".into(),
            project: None,
        }],
    )?;
    let scoped = |operation| Command::Scoped {
        scope: team,
        operation: Box::new(operation),
    };
    let alice = add(&mut app, "Alice")?;
    let ordinary = Id::new_v4();
    let (_, verifier) = login(ordinary).session.unwrap();
    app.handle(scoped(Command::Admin(Admin::Open {
        id: ordinary,
        user: alice,
        verifier,
    })))?;
    app.handle(scoped(issue(Subject::User(alice), &[Read], None)))?;
    assert!(
        app.handle(scoped(issue(Subject::User(alice), &[Manage], None)))
            .is_err()
    );
    assert!(
        app.handle(issue(Subject::User(alice), &[Read, Manage], None))
            .is_err()
    );
    app.handle(roster(team, None, Some(alice)))?;
    app.handle(roster(team, None, Some(local)))?;
    let shared = granted(app.handle(issue(Subject::Team(team), &[Manage], None))?);
    assert!(app.handle(scoped(roster(team, Some(alice), None))).is_err());
    assert!(app.handle(scoped(ticket(alice, Id::new_v4()))).is_err());
    app.handle(revoke(initial))?;
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 16)?;
    assert_eq!(local_path(&app)?, (local, shared.id));
    let Reply::Identity(i) = app.handle_as(login(ordinary), Command::Whoami)? else {
        unreachable!()
    };
    assert_eq!(i.scope, team);
    assert_eq!(i.rights, [Read].into());
    assert!(!i.user.owner);
    let root_view = Command::Scoped {
        scope: root,
        operation: Box::new(Command::Head),
    };
    assert!(app.handle_as(login(ordinary), root_view).is_err());
    assert!(
        app.handle_as(login(ordinary), Command::Admin(Admin::Users))
            .is_err()
    );
    assert!(app.handle(revoke(shared.id)).is_err());
    assert!(app.handle(roster(team, Some(local), None)).is_err());
    Ok(())
}

#[test]
fn reviewed_roster_changes_require_a_manager_and_the_unchanged_access_snapshot() -> Result<()> {
    let (_dir, mut app) = setup(16)?;
    let (alice, ordinary) = user(&mut app, "Alice")?;
    let bob = add(&mut app, "Bob")?;
    let root = app.workspace.head().root;
    app.handle(roster(root, None, Some(alice)))?;
    let before = app.workspace.head().clone();
    let replace = |base| Command::Scoped {
        scope: root,
        operation: Box::new(Command::AdminAt {
            base,
            operation: Admin::EditRoster(RosterEdit {
                team: root,
                remove: Some(alice),
                add: Some(bob),
                session: None,
            }),
        }),
    };
    app.handle(issue(Subject::Team(root), &[Read, Write], None))?;
    let current = app.workspace.head().clone();
    let denied = app
        .handle_as(named(ordinary), replace(current.clone()))
        .unwrap_err();
    assert_eq!(
        denied.downcast_ref::<FailureCode>(),
        Some(&FailureCode::PermissionDenied)
    );
    let stale = app.handle(replace(before)).unwrap_err();
    assert_eq!(
        stale.downcast_ref::<FailureCode>(),
        Some(&FailureCode::Conflict)
    );
    assert_eq!(app.workspace.head(), &current);
    assert_eq!(
        app.workspace.current()?.roster(root).collect::<Vec<_>>(),
        [alice]
    );
    let Reply::Receipt(receipt) = app.handle(replace(current.clone()))? else {
        unreachable!()
    };
    assert_eq!(receipt.cursor.seq, current.seq + 1);
    assert_eq!(
        app.workspace.current()?.roster(root).collect::<Vec<_>>(),
        [bob]
    );
    assert!(
        !app.workspace
            .current()?
            .available_grants(alice, root)
            .any(|g| g.rights.contains(&Write))
    );
    assert!(
        app.workspace
            .current()?
            .available_grants(bob, root)
            .any(|g| g.rights.contains(&Write))
    );
    Ok(())
}
