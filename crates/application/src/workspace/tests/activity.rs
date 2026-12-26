use super::*;
use chrono::{DateTime, Utc};
use mcbtodo_domain::workspace::access::{Admin, Right};

fn scoped(scope: Id, operation: Command) -> Command {
    Command::Scoped {
        scope,
        operation: Box::new(operation),
    }
}

fn on(day: NaiveDate) -> Command {
    Command::Activity {
        timezone: "UTC".into(),
        start: day,
        through: day,
    }
}

fn activity(reply: Reply) -> Box<Activity> {
    let Reply::Activity(result) = reply else {
        panic!("expected activity")
    };
    result
}

fn detail(event: &mcbtodo_domain::workspace::Event) -> ActivityEvent {
    ActivityEvent {
        item: event.item,
        status: event.status,
        at_micros: event.at_micros,
    }
}

fn instant(receipt: &Receipt) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp_micros(receipt.events[0].at_micros).unwrap()
}

#[test]
fn review_uses_transition_time_not_deadlines_or_current_status() -> Result<()> {
    let (dir, mut service) = setup(0)?;
    let due: NaiveDate = "2001-01-01".parse()?;
    submit(
        &mut service,
        vec![Action::Due {
            id: A,
            due: Some(due),
        }],
    )?;
    let done = submit(&mut service, vec![Action::Done { items: vec![A] }])?;
    let reopen = submit(
        &mut service,
        vec![Action::Undo {
            commit: done.commit.unwrap(),
        }],
    )?;
    drop(service);
    let mut service = Resident::new(Workspace::open(dir.path())?, 0)?;
    assert_eq!(activity(service.handle(on(due))?).completed, 0);
    let start = instant(&done).date_naive();
    let through = instant(&reopen).date_naive();
    let range = |start, through, timezone: &str| Command::Activity {
        start,
        through,
        timezone: timezone.into(),
    };
    let result = activity(service.handle(range(start, through, "UTC"))?);
    assert_eq!(result.cursor, reopen.cursor);
    assert_eq!(result.scope, reopen.cursor.root);
    assert_eq!(
        (result.completed, result.reopened, result.omitted),
        (1, 1, 0)
    );
    assert_eq!(
        result.events,
        [detail(&reopen.events[0]), detail(&done.events[0])]
    );
    // These two civil dates are always distinct for the same instant.
    let west = chrono_tz::Pacific::Honolulu;
    let east = chrono_tz::Pacific::Kiritimati;
    let local = instant(&done).with_timezone(&west).date_naive();
    assert_eq!(
        activity(service.handle(range(local, local, west.name()))?).completed,
        1
    );
    assert_eq!(
        activity(service.handle(range(local, local, east.name()))?).completed,
        0
    );
    assert!(service.handle(range(start, due, "UTC")).is_err());
    assert!(service.handle(range(due, start, "UTC")).is_err());
    assert!(service.handle(range(start, through, "bad zone")).is_err());
    assert_eq!(service.workspace.head(), &reopen.cursor);
    Ok(())
}

#[test]
fn complete_counts_survive_truncated_detail_and_empty_window() -> Result<()> {
    let (_dir, mut service) = setup(0)?;
    let home = service.workspace.head().root;
    let items: Vec<_> = (10..140).map(Id::from_u128).collect();
    let actions = items
        .iter()
        .map(|&id| Action::Add {
            id,
            home,
            title: id.to_string(),
            requires: vec![],
        })
        .collect();
    submit(&mut service, actions)?;
    let done = submit(&mut service, vec![Action::Done { items }])?;
    let day = instant(&done).date_naive();
    let result = activity(service.handle(on(day))?);
    assert_eq!(result.recent.len(), 8);
    assert!(
        result
            .recent
            .iter()
            .all(|r| r.kind == RecentKind::WorkCreated)
    );
    assert_eq!(
        (result.completed, result.reopened, result.omitted),
        (130, 0, 2)
    );
    assert_eq!(
        result.events,
        done.events
            .iter()
            .rev()
            .take(128)
            .map(detail)
            .collect::<Vec<_>>()
    );
    assert!(
        activity(service.handle(on(day.succ_opt().unwrap()))?)
            .events
            .is_empty()
    );
    Ok(())
}

#[test]
fn session_history_cannot_follow_moves_or_revocation() -> Result<()> {
    let (_dir, mut service) = setup(4)?;
    let root = service.workspace.head().root;
    let child = Id::new_v4();
    let resource = Id::new_v4();
    submit(
        &mut service,
        vec![
            Action::Scope {
                id: child,
                home: root,
                name: "Private".into(),
                project: None,
            },
            Action::Move { id: A, home: child },
            Action::Put {
                id: resource,
                home: root,
                media: "text/markdown".into(),
                text: "Note".into(),
            },
        ],
    )?;
    let done = submit(&mut service, vec![Action::Done { items: vec![A, B] }])?;
    let day = instant(&done).date_naive();
    let Reply::User(user) = service.handle(Command::Admin(Admin::AddUser {
        name: "Reader".into(),
    }))?
    else {
        unreachable!()
    };
    let id = Id::new_v4();
    let verifier = "1".repeat(64);
    service.handle(Command::Admin(Admin::Open {
        id,
        user: user.id,
        verifier: verifier.clone(),
    }))?;
    let caller = || Caller {
        session: Some((id, verifier.clone())),
        input: "shell".into(),
    };
    assert!(service.handle_as(caller(), on(day)).is_err());
    let Reply::Grant(grant) = service.handle(Command::Admin(Admin::Grant {
        subject: mcbtodo_domain::workspace::access::Subject::User(user.id),
        rights: Right::ORDINARY.into_iter().collect(),
        via: None,
    }))?
    else {
        unreachable!()
    };
    let revision = service.workspace.resource(resource)?.unwrap().revision;
    let create = Command::Manage {
        request_id: Id::new_v4(),
        base: service.workspace.head().clone(),
        edit: Management::FromResource {
            resource,
            revision,
            title: "Task".into(),
            item: Id::new_v4(),
        },
    };
    assert!(service.handle_as(caller(), create).is_err());
    let visible = activity(service.handle_as(caller(), on(day))?);
    assert!(visible.recent.is_empty());
    assert_eq!(visible.completed, 1);
    assert_eq!(visible.events[0].item, B);
    assert!(service.handle_as(caller(), scoped(child, on(day))).is_err());
    submit(
        &mut service,
        vec![
            Action::Move { id: A, home: root },
            Action::Move { id: B, home: child },
            Action::Collect {
                scope: root,
                item: B,
            },
        ],
    )?;
    assert_eq!(activity(service.handle_as(caller(), on(day))?).completed, 0);
    assert_eq!(
        activity(service.handle(scoped(child, on(day)))?).events[0].item,
        A
    );
    assert_eq!(activity(service.handle(on(day))?).events[0].item, B);
    service.handle(Command::Admin(Admin::Revoke { id: grant.id }))?;
    assert!(service.handle_as(caller(), on(day)).is_err());
    Ok(())
}

#[test]
fn markdown_work_is_atomic_and_retries_pin_the_original_revision() -> Result<()> {
    let (dir, mut service) = setup(8)?;
    let root = service.workspace.head().root;
    let home = Id::new_v4();
    let resource = Id::new_v4();
    let plain = Id::new_v4();
    let put = |id, media: &str, text: &str| Action::Put {
        id,
        home,
        media: media.into(),
        text: text.into(),
    };
    submit(
        &mut service,
        vec![
            Action::Scope {
                id: home,
                home: root,
                name: "Plans".into(),
                project: None,
            },
            put(resource, "text/markdown", "Idea"),
            put(plain, "text/plain", "Plain"),
        ],
    )?;
    let revision = service.workspace.resource(resource)?.unwrap().revision;
    let plain_revision = service.workspace.resource(plain)?.unwrap().revision;
    let base = service.workspace.head().clone();
    let request_id = Id::new_v4();
    let item = Id::new_v4();
    let command = |resource, revision| Command::Manage {
        request_id,
        base: base.clone(),
        edit: Management::FromResource {
            resource,
            revision,
            title: "Implement".into(),
            item,
        },
    };
    let create = scoped(home, command(resource, revision));
    let mut wire = serde_json::to_value(command(resource, revision))?;
    assert_eq!(
        serde_json::from_value::<Command>(wire.clone())?,
        command(resource, revision)
    );
    wire["manage"]["edit"]["from_resource"]["due"] = "2027-01-10".into();
    assert!(serde_json::from_value::<Command>(wire).is_err());
    for denied in [
        command(resource, revision),
        scoped(home, command(resource, Id::new_v4())),
        scoped(home, command(plain, plain_revision)),
        scoped(
            home,
            Command::Manage {
                request_id,
                base: base.clone(),
                edit: Management::Batch(vec![Action::Add {
                    id: item,
                    home,
                    title: "Task".into(),
                    requires: vec![],
                }]),
            },
        ),
    ] {
        assert!(service.handle(denied).is_err());
        assert_eq!(service.workspace.head(), &base);
        assert!(service.workspace.current()?.item(item).is_none());
    }
    let response = service.handle(create.clone())?;
    let Reply::Receipt(receipt) = &response else {
        unreachable!()
    };
    assert_eq!(receipt.cursor.seq, base.seq + 1);
    assert_eq!(
        receipt.created,
        [item, Id::new_v5(&item, revision.as_bytes())]
    );
    let Reply::Environment(environment) = service.handle(scoped(
        home,
        Command::Environment {
            timezone: "UTC".into(),
            date: Utc::now().date_naive(),
        },
    ))?
    else {
        unreachable!()
    };
    assert_eq!(environment.cursor, receipt.cursor);
    let task = environment.items.iter().find(|w| w.id == item).unwrap();
    assert_eq!(
        (task.home, task.due, task.block, task.inbox),
        (home, None, None, false)
    );
    assert!(
        environment
            .relations
            .iter()
            .any(|r| r.kind == RelationKind::Describes && r.source == item && r.target == resource)
    );
    let latest = submit(
        &mut service,
        vec![put(resource, "text/markdown", "Updated")],
    )?;
    drop(service);
    let mut service = Resident::new(Workspace::open(dir.path())?, 0)?;
    assert_eq!(service.handle(create)?, response);
    assert!(
        service
            .handle(scoped(home, command(resource, Id::new_v4())))
            .is_err()
    );
    assert_eq!(service.workspace.head(), &latest.cursor);
    assert_eq!(service.workspace.read(resource, Some(revision))?, b"Idea");
    assert_eq!(service.workspace.read(resource, None)?, b"Updated");
    let complete = request(&service, vec![Action::Done { items: vec![item] }]);
    let Reply::Receipt(done) = service.handle(scoped(
        home,
        Command::Daily {
            request: complete,
            timezone: "UTC".into(),
            preview: false,
            confirm: None,
        },
    ))?
    else {
        panic!("expected direct completion")
    };
    let day = instant(&done).date_naive();
    let result = activity(service.handle(scoped(home, on(day)))?);
    assert_eq!(result.events, [detail(&done.events[0])]);
    assert_eq!(
        result
            .recent
            .iter()
            .map(|r| (r.id, r.seq, r.kind))
            .collect::<Vec<_>>(),
        [
            (resource, latest.cursor.seq, RecentKind::Markdown),
            (item, receipt.cursor.seq, RecentKind::WorkCreated),
            (plain, base.seq, RecentKind::Resource),
        ]
    );
    assert_eq!(
        activity(service.handle(scoped(home, on(day.pred_opt().unwrap())))?).recent,
        result.recent
    );
    assert_eq!(activity(service.handle(on(day))?).completed, 0);
    Ok(())
}

#[test]
fn recent_edits_follow_current_ownership_and_exclude_withdrawn_work() -> Result<()> {
    let (dir, mut service) = setup(0)?;
    let home = service.workspace.head().root;
    let child = Id::new_v4();
    let moved = submit(
        &mut service,
        vec![
            Action::Scope {
                id: child,
                home,
                name: "Private".into(),
                project: None,
            },
            Action::Move { id: A, home: child },
        ],
    )?;
    let edited = submit(
        &mut service,
        vec![Action::Edit {
            id: B,
            title: "Review again".into(),
        }],
    )?;
    let id = Id::new_v4();
    let added = submit(
        &mut service,
        vec![Action::Add {
            id,
            home,
            title: "Temporary".into(),
            requires: vec![],
        }],
    )?;
    submit(
        &mut service,
        vec![Action::Undo {
            commit: added.commit.unwrap(),
        }],
    )?;
    drop(service);
    let mut service = Resident::new(Workspace::open(dir.path())?, 0)?;
    let recent = activity(service.handle(on("2024-02-29".parse()?))?).recent;
    assert_eq!(
        recent
            .iter()
            .map(|r| (r.id, r.seq, r.kind))
            .collect::<Vec<_>>(),
        [
            (B, edited.cursor.seq, RecentKind::WorkUpdated),
            (child, moved.cursor.seq, RecentKind::Scope),
            (C, 1, RecentKind::WorkCreated),
        ]
    );
    Ok(())
}
