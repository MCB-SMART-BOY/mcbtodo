use super::*;
use mcbtodo_domain::workspace::{
    Binding, TargetKind,
    access::{RosterEdit, Subject},
};

fn binding() -> Binding {
    Binding {
        vault: Id::new_v4(),
        epoch: Id::new_v4(),
        kind: TargetKind::Resource,
        pin: Some("ab".repeat(32)),
    }
}

fn manage(app: &Resident, edit: Management) -> Command {
    Command::Manage {
        request_id: Id::new_v4(),
        base: app.workspace.head().clone(),
        edit,
    }
}

fn scoped(scope: Id, operation: Command) -> Command {
    Command::Scoped {
        scope,
        operation: Box::new(operation),
    }
}

fn inventory() -> Command {
    Command::Environment {
        timezone: "UTC".into(),
        date: NaiveDate::from_ymd_opt(2027, 3, 1).unwrap(),
    }
}

#[test]
fn ordinary_grants_cannot_discover_uncollected_citations_or_submit_them() -> Result<()> {
    let (_dir, mut app) = setup(8)?;
    let (reader, ticket) = user(&mut app, "reader")?;
    grant(&mut app, reader, &Right::ORDINARY)?;
    let edge = Id::new_v4();
    let target = Id::new_v4();
    let binding = binding();
    let cite = Action::Cite {
        id: edge,
        item: A,
        target,
        binding: binding.clone(),
    };
    let request = request(&app, vec![cite.clone()]);
    let create = manage(&app, Management::Batch(vec![cite]));
    for attempt in [
        Command::Apply(request.clone()),
        Command::Work(request.clone()),
        Command::Daily {
            request: request.clone(),
            timezone: "UTC".into(),
            preview: true,
            confirm: None,
        },
    ] {
        assert!(app.handle(attempt.clone()).is_err());
        assert!(app.handle_as(named(ticket), attempt).is_err());
    }
    assert!(app.handle_as(named(ticket), create.clone()).is_err());
    assert_eq!(app.workspace.head(), &request.base);
    let Reply::Receipt(receipt) = app.handle(create)? else {
        unreachable!()
    };
    assert_eq!(receipt.created, [edge]);
    let Reply::Environment(owner) = app.handle(inventory())? else {
        unreachable!()
    };
    assert!(owner.resources.is_empty());
    assert!(
        owner
            .relations
            .iter()
            .any(|row| row.id == edge && row.binding == Some(binding.clone()))
    );
    for command in [
        inventory(),
        Command::ScopeNotes,
        Command::Scopes { on: None },
    ] {
        let json = serde_json::to_string(&app.handle_as(named(ticket), command)?)?;
        for id in [edge, target, binding.vault, binding.epoch] {
            assert!(!json.contains(&id.to_string()));
        }
        assert!(!json.contains(binding.pin.as_ref().unwrap()));
    }
    for command in [
        Command::Receipt {
            request_id: receipt.request_id,
        },
        Command::Changes {
            base: request.base,
            limit: 10,
        },
        Command::Show,
        manage(&app, Management::Unlink { id: edge }),
        manage(
            &app,
            Management::ReplaceCitation {
                id: edge,
                replacement: Id::new_v4(),
                target,
                binding,
            },
        ),
    ] {
        assert!(app.handle_as(named(ticket), command).is_err());
    }
    assert_eq!(app.workspace.head(), &receipt.cursor);
    Ok(())
}

#[test]
fn citation_visibility_requires_the_current_team_grant_and_exact_home_collection() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let root = app.workspace.head().root;
    let (reader, ticket) = user(&mut app, "reader")?;
    let old = grant(
        &mut app,
        reader,
        &[Right::Read, Right::Notes, Right::Write, Right::Delegate],
    )?;
    let [team, shared, private, elsewhere] = std::array::from_fn(|_| Id::new_v4());
    let cite = |id, item| Action::Cite {
        id,
        item,
        target: Id::new_v4(),
        binding: binding(),
    };
    let collect = |item| Action::Collect { scope: root, item };
    let publish = |app: &Resident, actions| manage(app, Management::Batch(actions));
    app.handle(publish(
        &app,
        vec![
            Action::Scope {
                id: team,
                home: root,
                name: "Reviewers".into(),
                project: None,
            },
            cite(shared, root),
            cite(private, A),
            collect(A),
            collect(shared),
        ],
    ))?;
    app.handle(scoped(team, publish(&app, vec![cite(elsewhere, team)])))?;
    // Collecting a relation from another home can organize it for a manager
    // but cannot publish it to readers of the collecting scope.
    app.handle(publish(&app, vec![collect(elsewhere)]))?;

    let roster = |remove, add| {
        Command::Admin(Admin::EditRoster(RosterEdit {
            team,
            remove,
            add,
            session: None,
        }))
    };
    app.handle(roster(None, Some(reader)))?;
    let visible = |app: &mut Resident| -> Result<Vec<Id>> {
        let Reply::Environment(env) = app.handle_as(named(ticket), inventory())? else {
            unreachable!()
        };
        assert!(env.members.is_empty() && env.resources.is_empty());
        Ok(env
            .relations
            .iter()
            .filter(|r| r.kind == RelationKind::Cites)
            .map(|r| r.id)
            .collect())
    };
    assert!(visible(&mut app)?.is_empty());
    let issue = |subject, via| {
        Command::Admin(Admin::Grant {
            subject,
            rights: [Right::Read, Right::Citations].into(),
            via,
        })
    };
    let Reply::Grant(path) = app.handle(issue(Subject::Team(team), None))? else {
        unreachable!()
    };
    assert_eq!(visible(&mut app)?, [shared]);
    let Reply::Capabilities(cap) = app.handle_as(named(ticket), Command::Capabilities)? else {
        unreachable!()
    };
    assert!(cap.identity.rights.contains(&Right::Citations));
    let before = app.workspace.head().clone();
    // A personal Delegate path cannot borrow Citations from a team grant.
    for via in [old, path.id] {
        assert!(
            app.handle_as(named(ticket), issue(Subject::User(reader), Some(via)))
                .is_err()
        );
    }
    for action in [
        collect(private),
        Action::Remove {
            scope: root,
            item: shared,
        },
    ] {
        let edit = publish(&app, vec![action.clone()]);
        assert!(app.handle_as(named(ticket), edit.clone()).is_err());
        assert!(app.handle(scoped(team, edit)).is_err());
        assert!(
            app.handle_as(named(ticket), Command::Work(request(&app, vec![action])))
                .is_err()
        );
    }
    assert_eq!(app.workspace.head(), &before);
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 8)?;
    assert_eq!(visible(&mut app)?, [shared]);
    app.handle(roster(Some(reader), None))?;
    assert!(visible(&mut app)?.is_empty());
    app.handle(roster(None, Some(reader)))?;
    assert_eq!(visible(&mut app)?, [shared]);
    app.handle(publish(
        &app,
        vec![Action::Remove {
            scope: root,
            item: shared,
        }],
    ))?;
    assert!(visible(&mut app)?.is_empty());
    app.handle(publish(&app, vec![collect(private)]))?;
    app.handle(Command::Admin(Admin::Revoke { id: old }))?;
    assert!(app.handle_as(named(ticket), Command::ScopeNotes).is_err());
    assert_eq!(visible(&mut app)?, [private]);
    grant(&mut app, reader, &[Right::Read])?;
    app.handle(Command::Admin(Admin::Revoke { id: path.id }))?;
    assert!(visible(&mut app)?.is_empty());
    drop(app);
    let mut app = Resident::new(Workspace::open(dir.path())?, 8)?;
    assert!(visible(&mut app)?.is_empty());
    Ok(())
}

#[test]
fn a_moved_citation_is_replaced_atomically_and_replays_after_restart() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let root = app.workspace.head().root;
    let child = Id::new_v4();
    let edge = Id::new_v4();
    let replacement = Id::new_v4();
    let mut binding = binding();
    let cite = Action::Cite {
        id: edge,
        item: C,
        target: A,
        binding: binding.clone(),
    };
    let create = manage(
        &app,
        Management::Batch(vec![
            Action::Scope {
                id: child,
                home: root,
                name: "Review".into(),
                project: None,
            },
            cite,
        ]),
    );
    let first = app.handle(create.clone())?;
    assert_eq!(app.handle(create.clone())?, first);
    let movement = manage(
        &app,
        Management::Batch(vec![Action::Move { id: C, home: child }]),
    );
    app.handle(movement)?;
    let moved = app
        .workspace
        .current()?
        .relations()
        .find(|r| r.id == edge)
        .unwrap();
    assert_eq!((moved.home, moved.rev), (child, 2));
    let before = app.workspace.head().clone();
    binding.pin = None;
    let change = manage(
        &app,
        Management::ReplaceCitation {
            id: edge,
            replacement,
            target: A,
            binding: binding.clone(),
        },
    );
    assert!(app.handle(change.clone()).is_err());
    assert!(
        app.handle(manage(&app, Management::Unlink { id: edge }))
            .is_err()
    );
    assert_eq!(app.workspace.head(), &before);
    let change = scoped(child, change);
    let committed = app.handle(change.clone())?;
    let Reply::Receipt(receipt) = &committed else {
        unreachable!()
    };
    assert_eq!(receipt.created, [replacement]);
    assert_eq!(receipt.cursor.seq, before.seq + 1);
    let page = app.changes(before.clone(), 10)?;
    assert_eq!(page.batches.len(), 1);
    assert!(matches!(&page.batches[0].changes[..],
        [Change::RemovedRelation(old), Change::Relation(new)]
            if old.id == edge && new.id == replacement && new.source == old.source && new.binding == Some(binding.clone())
    ));
    drop(app);
    let mut cold = Resident::new(Workspace::open(dir.path())?, 8)?;
    assert_eq!(cold.handle(create)?, first);
    assert_eq!(cold.handle(change.clone())?, committed);
    assert_eq!(cold.changes(before, 10)?, page);
    let mut mismatched = change;
    if let Command::Scoped { operation, .. } = &mut mismatched
        && let Command::Manage {
            edit: Management::ReplaceCitation { target, .. },
            ..
        } = &mut **operation
    {
        *target = B;
    }
    assert!(cold.handle(mismatched).is_err());
    assert_eq!(cold.workspace.head(), &receipt.cursor);
    let remove = scoped(child, manage(&cold, Management::Unlink { id: replacement }));
    let removed = cold.handle(remove.clone())?;
    assert_eq!(cold.handle(remove)?, removed);
    let state = cold.workspace.current()?;
    assert!(state.relations().all(|r| r.kind != RelationKind::Cites));
    assert!(state.prerequisites(C).any(|id| id == A));
    Ok(())
}

#[test]
fn weekly_segments_survive_citation_revocation_and_cold_reopen() -> Result<()> {
    let (dir, mut app) = setup(8)?;
    let root = app.workspace.head().root;
    let (reader, ticket) = user(&mut app, "reader")?;
    grant(&mut app, reader, &[Right::Read])?;
    let sharing = grant(&mut app, reader, &[Right::Read, Right::Citations])?;
    let edge = Id::new_v4();
    let source = binding();
    let target = Id::new_v4();
    let blocks = vec![
        TimeBlock {
            start: "2027-03-02T10:00:00Z".parse()?,
            end: "2027-03-02T11:00:00Z".parse()?,
        },
        TimeBlock {
            start: "2027-03-04T10:00:00Z".parse()?,
            end: "2027-03-04T11:00:00Z".parse()?,
        },
    ];
    let scheduled = submit(
        &mut app,
        vec![Action::Segments {
            id: A,
            blocks: blocks.clone(),
        }],
    )?;
    let cite = manage(
        &app,
        Management::Batch(vec![
            Action::Cite {
                id: edge,
                item: A,
                target,
                binding: source.clone(),
            },
            Action::Collect {
                scope: root,
                item: edge,
            },
        ]),
    );
    let accepted = app.handle(cite.clone())?;
    let check = |app: &mut Resident, shared: bool| -> Result<()> {
        let Reply::Week(week) = app.handle_as(
            named(ticket),
            Command::Week {
                date: Some("2027-03-01".parse()?),
                timezone: "UTC".into(),
            },
        )?
        else {
            unreachable!()
        };
        let rows = week
            .rows
            .iter()
            .filter(|row| row.id == A)
            .collect::<Vec<_>>();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].blocks, blocks);
        let json = serde_json::to_string(&week)?;
        for id in [edge, target, source.vault, source.epoch] {
            assert!(!json.contains(&id.to_string()));
        }
        let Reply::Environment(visible) = app.handle_as(named(ticket), inventory())? else {
            unreachable!()
        };
        assert_eq!(visible.relations.iter().any(|r| r.id == edge), shared);
        Ok(())
    };
    check(&mut app, true)?;
    app.handle(Command::Admin(Admin::Revoke { id: sharing }))?;
    check(&mut app, false)?;
    let head = app.workspace.head().clone();
    drop(app);
    let mut cold = Resident::new(Workspace::open(dir.path())?, 8)?;
    check(&mut cold, false)?;
    assert_eq!(
        cold.workspace.receipt(scheduled.request_id)?,
        Some(scheduled)
    );
    assert_eq!(cold.handle(cite)?, accepted);
    assert_eq!(*cold.workspace.head(), head);
    let Reply::Environment(owner) = cold.handle(inventory())? else {
        unreachable!()
    };
    let saved = owner.relations.iter().find(|r| r.id == edge).unwrap();
    assert_eq!((saved.source, saved.target), (A, target));
    assert_eq!(saved.binding.as_ref(), Some(&source));
    Ok(())
}
