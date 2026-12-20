//! Exercise the same desk protocol used by the GUI, through a real daemon.
use super::*;
use mcbtodo_client::desk::Desk;
use mcbtodo_domain::workspace::Member;

fn put(id: Id, home: Id, media: &str, text: &str) -> Action {
    Action::Put {
        id,
        home,
        media: media.into(),
        text: text.into(),
    }
}

#[test]
fn shared_objects_change_home_independently_of_membership_and_survive_restart() -> Result<()> {
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    let parent = Workspace::create(&root, "Root")?.head().root;
    let daemon = start(&paths, &root, false)?;
    let open = || {
        Desk::calendar(
            &paths,
            root.clone(),
            chrono_tz::Asia::Shanghai,
            Some("2026-12-19".parse()?),
            None,
        )
    };
    let mut desk = open()?;
    desk.send("/add 发布")?;
    desk.send("/time 00:15 01:00")?;
    let work = desk.focus.unwrap();
    let [child, doc, link, data] = std::array::from_fn(|_| Id::new_v4());
    let before = desk.view.cursor.seq;
    desk.manage(vec![
        Action::Scope {
            id: child,
            home: parent,
            name: "准备".into(),
            project: None,
        },
        put(doc, child, "text/markdown", "# 初稿"),
        Action::Link {
            id: link,
            item: child,
            resource: doc,
        },
        put(data, parent, "text/csv", "工作,数量\n发布,1"),
        Action::Collect {
            scope: child,
            item: work,
        },
        Action::Collect {
            scope: child,
            item: data,
        },
        Action::Collect {
            scope: child,
            item: parent,
        },
        Action::Collect {
            scope: parent,
            item: child,
        },
    ])?;
    assert_eq!(desk.view.cursor.seq, before + 1);
    assert_eq!(desk.scope_path(child), "Root / 准备");
    desk.enter_scope(child)?;
    assert_eq!(desk.view.rows.len(), 1);
    let inventory = desk.environment()?;
    assert!(inventory.editable);
    assert_eq!(inventory.items.len(), 1);
    assert_eq!(inventory.items[0].home, parent);
    assert_eq!(inventory.today, [work].into());
    assert_eq!(inventory.members.len(), 4);
    assert_eq!(inventory.resources.len(), 2);
    assert_eq!(inventory.labels[&doc], "初稿");
    assert!(!inventory.labels.contains_key(&data));
    let first = inventory
        .resources
        .iter()
        .find(|r| r.id == doc)
        .unwrap()
        .revision;
    assert_eq!(desk.read_resource(doc, first)?, "# 初稿");
    assert!(desk.read_resource(data, first).is_err());
    let mut other = open()?;
    other.manage(vec![put(doc, child, "text/markdown", "# 修订稿")])?;
    assert!(desk.environment_if_current()?.is_none());
    assert!(desk.environment().is_err());
    let stale = || vec![put(doc, child, "text/markdown", "# 过期")];
    assert!(desk.manage(stale()).is_err());
    desk.refresh()?;
    assert_eq!(
        desk.environment_if_current()?.unwrap().cursor,
        desk.view.cursor
    );
    assert!(desk.manage_at(inventory.cursor, stale()).is_err());
    let base = desk.view.cursor.clone();
    assert!(
        desk.manage(vec![Action::Move {
            id: parent,
            home: child
        }])
        .is_err()
    );
    assert!(desk.rename_scope(base.clone(), child, " ".into()).is_err());
    assert!(
        desk.manage(vec![Action::Done { items: vec![work] }])
            .is_err()
    );
    desk.rename_scope(base, parent, "工作区".into())?;
    assert_eq!(desk.scope_path(child), "工作区 / 准备");
    desk.manage(vec![
        Action::Move {
            id: work,
            home: child,
        },
        Action::Remove {
            scope: child,
            item: work,
        },
        Action::Collect {
            scope: parent,
            item: work,
        },
        Action::Collect {
            scope: parent,
            item: doc,
        },
        Action::Collect {
            scope: parent,
            item: link,
        },
    ])?;
    assert!(desk.unlink(desk.view.cursor.clone(), link).is_err());
    desk.manage(vec![Action::Remove {
        scope: parent,
        item: link,
    }])?;
    desk.unlink(desk.view.cursor.clone(), link)?;
    let accepted = desk.environment()?;
    assert!(accepted.relations.is_empty());
    assert_eq!(accepted.labels[&doc], "修订稿");
    assert_eq!(accepted.items[0].home, child);
    assert_eq!(desk.view.rows.len(), 1);
    assert!(accepted.members.contains(&Member {
        scope: parent,
        item: work
    }));
    let second = accepted
        .resources
        .iter()
        .find(|r| r.id == doc)
        .unwrap()
        .revision;
    assert_ne!(first, second);
    drop(daemon);
    let _daemon = start(&paths, &root, false)?;
    let mut desk = open()?;
    assert_eq!(desk.environment()?, accepted);
    assert_eq!(desk.read_resource(doc, first)?, "# 初稿");
    assert_eq!(desk.read_resource(doc, second)?, "# 修订稿");
    assert!(
        desk.manage(vec![Action::Link {
            id: link,
            item: child,
            resource: doc
        }])
        .is_err()
    );
    desk.manage(vec![Action::Remove {
        scope: parent,
        item: work,
    }])?;
    assert!(desk.view.rows.is_empty());
    assert!(desk.environment()?.today.contains(&work));
    desk.set_day(Some("2026-12-20".parse()?))?;
    assert!(desk.environment()?.today.is_empty());
    Ok(())
}

#[test]
fn retry_uses_the_original_request_and_scope_after_a_lost_reply() -> Result<()> {
    use mcbtodo_domain::workspace::service::Management;
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().into());
    let root = paths.vault_root();
    let base = Workspace::create(&root, "Root")?.head().clone();
    let socket = paths.socket_path();
    let daemon = start(&paths, &root, false)?;
    let [request_id, id] = std::array::from_fn(|_| Id::new_v4());
    let create = |scope, name: &str| Command::Scoped {
        scope,
        operation: Box::new(Command::Manage {
            request_id,
            base: base.clone(),
            edit: Management::Batch(vec![Action::Scope {
                id,
                home: base.root,
                name: name.into(),
                project: None,
            }]),
        }),
    };
    let command = create(base.root, "Review");
    let mut stream = UnixStream::connect(&socket)?;
    write_command(&mut stream, &socket, &root, &command)?;
    drop(stream);
    let deadline = Instant::now() + Duration::from_secs(10);
    let first = loop {
        if let Ok(Reply::Receipt(receipt)) =
            request(&socket, &root, Command::Receipt { request_id })
        {
            break receipt;
        }
        ensure!(Instant::now() < deadline, "missing initial receipt");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(first.created, [id]);
    assert_eq!(first.cursor.seq, base.seq + 1);
    drop(daemon);
    let _daemon = start(&paths, &root, false)?;
    assert_eq!(
        request(&socket, &root, command)?,
        Reply::Receipt(first.clone())
    );
    assert!(request(&socket, &root, create(base.root, "Different")).is_err());
    assert!(request(&socket, &root, create(id, "Review")).is_err());
    assert_eq!(
        request(&socket, &root, Command::Head)?,
        Reply::Head(first.cursor)
    );
    Ok(())
}
