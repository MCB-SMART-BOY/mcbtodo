use super::*;
use mcbtodo_domain::time::Deadline;
use mcbtodo_protocol::{ViewCache, wire};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

fn enqueue(server: &mut Server, request: Request) -> Receiver<Reply> {
    let (peer, rx) = Responder::channel();
    server.ipc.queue.push_back((request, peer));
    rx
}

fn settle(server: &mut Server) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(3);
    server.dispatch();
    while server.ipc.busy() {
        assert!(Instant::now() < deadline, "ticket did not wake the loop");
        server.ipc.poll(
            &server.endpoint,
            Some(&Timespec {
                tv_sec: 3,
                tv_nsec: 0,
            }),
        )?;
        server.complete_flight();
        server.dispatch();
    }
    Ok(())
}

fn fixture() -> Result<(tempfile::TempDir, Server, Tz, DateSpan)> {
    fixture_with_options(crate::TEST_OPTIONS)
}

fn fixture_with_options(
    options: RuntimeOptions,
) -> Result<(tempfile::TempDir, Server, Tz, DateSpan)> {
    let dir = tempfile::Builder::new()
        .permissions(fs::Permissions::from_mode(0o700))
        .tempdir()?;
    let paths = WorkspacePaths::from_home(dir.path().to_owned());
    paths.initialize()?;
    let timezone = paths.load_config()?.timezone;
    let folder = paths.vault_root().join("projects/demo");
    fs::create_dir_all(&folder)?;
    mcbtodo_vault::projection::initialize_vault_id(&paths.vault_root())?;
    fs::write(
        folder.join("project.md"),
        format!(
            "---\nschema: mcbtodo.project/v1\nid: {}\n---\n# Demo\n",
            Uuid::new_v4()
        ),
    )?;
    let day = "2026-12-18".parse()?;
    Ok((
        dir,
        Server::open(paths, options)?,
        timezone,
        DateSpan::new(day, day)?,
    ))
}

#[test]
fn open_and_managed_preflight_survive_owner_recreation() -> Result<()> {
    use mcbtodo_application::meros_graph::RuntimeError;

    for managed_writes in [false, true] {
        let options = RuntimeOptions {
            managed_writes,
            ..crate::TEST_OPTIONS
        };
        let (_dir, mut server, tz, window) = fixture_with_options(options)?;
        let runtime = &mut server.runtime;
        let root = runtime.paths().vault_root();
        let supported = !mcbtodo_vault::VaultWatcher::new(&root)?.has_pending()?;
        for deadline in [
            Some(Deadline::Date {
                value: window.start(),
            }),
            None,
        ] {
            let mut cache = ViewCache::default();
            cache.apply(
                &cache.request(tz.name(), window),
                runtime.query_views(tz, window, None),
            )?;
            let id = cache.outline()[0].id;
            let ticket = runtime.work_unit_graph.as_ref().unwrap().submit_command(
                &root,
                tz,
                None,
                move |commands| commands.set_current_deadline(id, deadline),
            )?;
            let receipt = ticket.wait()??;
            if supported {
                assert_eq!(receipt.writes.incremental_checks, 1);
                assert_eq!(receipt.writes.metadata_checks, usize::from(!managed_writes));
            } else {
                assert!(receipt.writes.scans > 0);
            }
            // Simulate losing a receipt and rebuilding the owner from disk.
            assert!(
                runtime
                    .finish_write(tz, Err(RuntimeError::ResponseLost))
                    .is_err()
            );
        }
    }
    Ok(())
}

#[test]
fn dropped_foreground_hint_blocks_frame_replay_before_audit() -> Result<()> {
    for managed_writes in [false, true] {
        let options = RuntimeOptions {
            managed_writes,
            ..crate::TEST_OPTIONS
        };
        let (_dir, mut server, tz, window) = fixture_with_options(options)?;
        let runtime = &mut server.runtime;
        let mut cache = ViewCache::default();
        cache.apply(
            &cache.request(tz.name(), window),
            runtime.query_views(tz, window, None),
        )?;
        let request = cache.request(tz.name(), window);
        let path = runtime
            .paths()
            .vault_root()
            .join("projects/demo/project.md");
        fs::write(
            &path,
            fs::read_to_string(&path)?.replace("Demo", "External"),
        )?;
        assert!(runtime.watch_changes(true).is_some());
        cache.apply(&request, runtime.query_views(tz, window, cache.version()))?;
        assert_eq!(cache.outline()[0].title, "External");
    }
    Ok(())
}

// Occupy the owner without holding the Vault lock. No timing assumption
// about the OS scheduler is needed to admit followers during a query.
fn pause_owner(server: &Server, timezone: Tz) -> Result<mpsc::Sender<()>> {
    let (release, wait) = mpsc::channel();
    let ticket = server
        .runtime
        .work_unit_graph
        .as_ref()
        .unwrap()
        .submit_command(
            server.runtime.paths().vault_root(),
            timezone,
            None,
            move |_| {
                let _ = wait.recv_timeout(Duration::from_secs(5));
                Err(WriteError::StaleRevision { id: Uuid::nil() })
            },
        )?;
    drop(ticket);
    Ok(release)
}

#[test]
fn one_pending_observation_serves_peers_but_never_crosses_a_write() -> Result<()> {
    let (_dir, mut server, timezone, window) = fixture()?;
    // Unsupported filesystems always take the independent read path.
    if mcbtodo_vault::VaultWatcher::new(&server.runtime.paths().vault_root())?.has_pending()? {
        return Ok(());
    }
    let release = pause_owner(&server, timezone)?;
    let mut cache = ViewCache::default();
    let reset = cache.request(timezone.name(), window);
    let first = enqueue(&mut server, reset.clone());
    server.dispatch();
    let follower = enqueue(&mut server, reset.clone());
    let status = enqueue(&mut server, Request::Status);
    server.complete_flight();
    server.dispatch();
    assert_eq!(server.ipc.flight.as_ref().unwrap().readers.len(), 2);
    assert!(matches!(
        status.try_recv()?,
        Reply::One(Response::Status(_))
    ));
    assert!(first.try_recv().is_err());
    release.send(())?;
    settle(&mut server)?;
    let (Reply::Shared(a), Reply::Shared(b)) = (first.try_recv()?, follower.try_recv()?) else {
        panic!("expected one shared reset");
    };
    assert!(Arc::ptr_eq(&a, &b));
    cache.apply(&reset, wire::read_views(&mut a.bytes().unwrap())?)?;
    let request = cache.request(timezone.name(), window);
    let before = enqueue(&mut server, request.clone());
    let write = enqueue(
        &mut server,
        Request::SetDeadline {
            id: cache.outline()[0].id,
            revision: cache.outline()[0].revision.clone(),
            deadline: Some(Deadline::Date {
                value: window.start(),
            }),
        },
    );
    let after = enqueue(&mut server, request.clone());
    settle(&mut server)?;
    let Reply::Shared(quiet) = before.try_recv()? else {
        panic!("missing empty patch")
    };
    cache.apply(&request, wire::read_views(&mut quiet.bytes().unwrap())?)?;
    assert!(cache.calendar().is_empty());
    assert!(matches!(
        write.try_recv()?,
        Reply::One(Response::DeadlineSet { synced: true })
    ));
    let Reply::Shared(patch) = after.try_recv()? else {
        panic!("missing patch")
    };
    cache.apply(&request, wire::read_views(&mut patch.bytes().unwrap())?)?;
    assert_eq!(cache.calendar()[0].id, cache.outline()[0].id);
    let later = enqueue(&mut server, request.clone());
    settle(&mut server)?;
    let Reply::Shared(replay) = later.try_recv()? else {
        panic!("missing replay")
    };
    assert!(Arc::ptr_eq(&patch, &replay));

    let lock = fs::File::open(
        server
            .runtime
            .paths()
            .vault_root()
            .join(".mcbtodo-vault.lock"),
    )?;
    lock.lock()?;
    let blocked = enqueue(&mut server, request);
    server.dispatch();
    assert!(matches!(
        blocked.try_recv()?,
        Reply::One(Response::Error { .. })
    ));
    drop(lock);
    // Failure detached the local subscribers. An apparently current
    // client must still rehydrate them on the next observation.
    let reconnect = enqueue(&mut server, cache.request(timezone.name(), window));
    settle(&mut server)?;
    assert!(matches!(
        reconnect.try_recv()?,
        Reply::One(Response::Views { base: None, .. })
    ));
    Ok(())
}

#[test]
fn headless_command_publishes_reminders_without_a_watcher_tick() -> Result<()> {
    let (_dir, mut server, timezone, _) = fixture()?;
    let before = server.runtime.vault_watch_status().version;
    let reminder_id = Uuid::new_v4();
    let at = chrono::DateTime::parse_from_rfc3339("2099-11-20T09:00:00Z")?
        .with_timezone(&timezone)
        .fixed_offset();
    let receipt = enqueue(
        &mut server,
        Request::CreateReminder {
            reminder_id,
            target_id: None,
            title: "Review".into(),
            at,
        },
    );
    settle(&mut server)?;
    assert!(matches!(
        receipt.try_recv()?,
        Reply::One(Response::ReminderCreated { synced: true, .. })
    ));
    assert_eq!(server.runtime.reminder_snapshot().1[0].id, reminder_id);
    assert_ne!(server.runtime.vault_watch_status().version, before);
    Ok(())
}

#[test]
fn external_edits_or_a_different_base_or_window_end_a_flight() -> Result<()> {
    for barrier in ["edit", "base", "window"] {
        let (_dir, mut server, timezone, window) = fixture()?;
        let release = pause_owner(&server, timezone)?;
        let request = ViewCache::default().request(timezone.name(), window);
        let first = enqueue(&mut server, request.clone());
        server.dispatch();
        let mut next = request.clone();
        if barrier == "edit" {
            let path = server
                .runtime
                .paths()
                .vault_root()
                .join("projects/demo/project.md");
            fs::write(
                &path,
                fs::read_to_string(&path)?.replace("Demo", "External"),
            )?;
        } else if let Request::Views { base, through, .. } = &mut next {
            if barrier == "window" {
                *through = through.succ_opt().unwrap();
            } else {
                *base = Some(Uuid::new_v4());
            }
        }
        let follower = enqueue(&mut server, next);
        server.complete_flight();
        assert_eq!(server.ipc.flight.as_ref().unwrap().readers.len(), 1);
        assert_eq!(server.ipc.queue.len(), 1);
        release.send(())?;
        settle(&mut server)?;
        for rx in [first, follower] {
            let Reply::One(Response::Views { base: None, .. }) = rx.try_recv()? else {
                panic!("expected separate resets for {barrier}")
            };
        }
    }
    Ok(())
}

#[test]
fn late_reader_cannot_join_a_finished_observation_after_a_lost_hint() -> Result<()> {
    let (_dir, mut server, timezone, window) = fixture()?;
    let root = server.runtime.paths().vault_root();
    let release = pause_owner(&server, timezone)?;
    let request = ViewCache::default().request(timezone.name(), window);
    let first = enqueue(&mut server, request.clone());
    server.dispatch();
    release.send(())?;
    // A subsequent no-op on the same owner fences completion of the
    // first observation without polling its ticket or reading the Vault.
    let fence = server
        .runtime
        .work_unit_graph
        .as_ref()
        .unwrap()
        .submit_command(&root, timezone, None, |_| {
            Err(WriteError::StaleRevision { id: Uuid::nil() })
        })?;
    assert!(fence.wait()?.is_err());
    let project = root.join("projects/demo/project.md");
    fs::write(
        &project,
        fs::read_to_string(&project)?.replace("Demo", "After"),
    )?;
    assert!(server.runtime.watch_changes(true).is_some());
    let later = enqueue(&mut server, request.clone());
    server.complete_flight();
    assert_eq!(server.ipc.queue.len(), 1);
    settle(&mut server)?;
    for (rx, expected) in [(first, "Demo"), (later, "After")] {
        let Reply::One(response) = rx.try_recv()? else {
            panic!("expected separate observations")
        };
        let mut cache = ViewCache::default();
        cache.apply(&request, response)?;
        assert_eq!(cache.outline()[0].title, expected);
    }
    Ok(())
}

mod daily {
    use super::*;
    use mcbtodo_domain::WorkUnitStatus;
    use mcbtodo_protocol::{DailyPage, DailyQuery, DailyResult};

    const MAPPING: &str = "30000000-0000-4000-8000-000000000002";
    const SPEC: &str = "30000000-0000-4000-8000-000000000001";
    const TRANSLATION: &str = "30000000-0000-4000-8000-000000000003";

    fn seed(server: &Server) -> Result<std::path::PathBuf> {
        let root = server.runtime.paths().vault_root();
        let target = root.join("projects/rust-os");
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/vault/projects/rust-os");
        fs::create_dir_all(target.join("tasks"))?;
        fs::create_dir_all(target.join("units"))?;
        for name in [
            "project.md",
            "tasks/memory.md",
            "units/mapping.md",
            "units/read-spec.md",
            "units/translation.md",
        ] {
            fs::copy(source.join(name), target.join(name))?;
        }
        fs::create_dir_all(root.join("reminders"))?;
        fs::write(
            root.join("reminders/review.md"),
            format!(
                "---\nschema: mcbtodo.reminder/v1\nid: {}\ntarget_id: {MAPPING}\nschedule:\n  kind: once\n  at:\n    value: '2099-11-21T09:00:00Z'\n    timezone: UTC\n---\n# Review\n",
                Uuid::new_v4()
            ),
        )?;
        Ok(target.join("units"))
    }

    fn request(query: DailyQuery) -> Request {
        Request::Daily {
            query,
            limit: 100,
            offset: 0,
            version: None,
        }
    }
    fn send(server: &mut Server, request: Request) -> Result<Response> {
        let rx = enqueue(server, request);
        settle(server)?;
        let Reply::One(response) = rx.try_recv()? else {
            panic!("expected small reply")
        };
        Ok(response)
    }
    fn page(server: &mut Server, query: DailyQuery) -> Result<Box<DailyPage>> {
        match send(server, request(query))? {
            Response::Daily(page) => Ok(page),
            other => panic!("expected small page, got {other:?}"),
        }
    }

    #[test]
    fn done_refuses_a_busy_writer_without_waiting_or_enqueuing_a_retry() -> Result<()> {
        let (_dir, mut server, tz, _) = fixture()?;
        seed(&server)?;
        let root = server.runtime.paths().vault_root();
        let file = fs::File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".mcbtodo-vault.lock"))?;
        file.lock()?;
        let reply = send(
            &mut server,
            Request::Done {
                target: MAPPING.into(),
                revision: None,
            },
        );
        file.unlock()?;
        assert!(
            matches!(reply?,Response::Error {code:ErrorCode::Rejected,message} if message.contains("busy"))
        );
        assert_eq!(
            mcbtodo_vault::VaultStore::new(&root, tz).work_unit_completion_watermark()?,
            0
        );
        Ok(())
    }

    #[test]
    fn done_is_an_ordered_write_barrier_and_publishes_exactly_one_event() -> Result<()> {
        let (_dir, mut server, tz, window) = fixture()?;
        seed(&server)?;
        let why = DailyQuery::Why {
            target: TRANSLATION.into(),
        };
        assert_eq!(page(&mut server, why.clone())?.total, 1);
        let show = DailyQuery::Show {
            target: MAPPING.into(),
        };
        let DailyResult::Show { revision, .. } = page(&mut server, show.clone())?.data else {
            unreachable!()
        };
        let mut cache = ViewCache::default();
        cache.apply(
            &cache.request(tz.name(), window),
            server.runtime.query_views(tz, window, None),
        )?;
        assert_eq!(server.runtime.reminder_snapshot().1.len(), 1);
        let command = |target: &str, revision| Request::Done {
            target: target.into(),
            revision,
        };
        assert!(matches!(
            send(&mut server, command(TRANSLATION, None))?,
            Response::Error {
                code: ErrorCode::Rejected,
                ..
            }
        ));
        let first = enqueue(
            &mut server,
            command("实现 Sv39 页表映射", Some(revision.clone())),
        );
        let retry = enqueue(&mut server, command(MAPPING, None));
        let stale = enqueue(&mut server, command(MAPPING, Some(revision.clone())));
        let after = enqueue(&mut server, request(why));
        settle(&mut server)?;
        let Reply::One(Response::Done(receipt)) = first.try_recv()? else {
            panic!("missing commit")
        };
        assert!(receipt.completed && receipt.projection_warning.is_none());
        assert_eq!(receipt.unlocked.len(), 1);
        assert_eq!(receipt.unlocked[0].id.to_string(), TRANSLATION);
        let Reply::One(Response::Done(again)) = retry.try_recv()? else {
            panic!("missing retry")
        };
        assert!(!again.completed && again.unlocked.is_empty() && again.event_id.is_none());
        assert_eq!(again.revision, receipt.revision);
        assert!(matches!(
            stale.try_recv()?,
            Reply::One(Response::Error {
                code: ErrorCode::StaleRevision,
                ..
            })
        ));
        let Reply::One(Response::Daily(page)) = after.try_recv()? else {
            panic!("missing after")
        };
        assert_eq!(page.total, 0);
        assert!(server.runtime.reminder_snapshot().1.is_empty());
        let paths = server.runtime.paths();
        let root = paths.vault_root();
        let events =
            mcbtodo_vault::VaultStore::new(&root, tz).work_unit_completion_export_page(0)?;
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].origin_device_id,
            Some(paths.load_or_create_device_identity()?)
        );
        assert_eq!(events[0].observed_revision, revision);
        assert_eq!(Some(events[0].event.event_id), receipt.event_id);
        cache.apply(
            &cache.request(tz.name(), window),
            server.runtime.query_views(tz, window, cache.version()),
        )?;
        let vault = mcbtodo_vault::Vault::load(&root, tz)?;
        assert_eq!(
            cache.graph(),
            mcbtodo_application::project_work_unit_graph(&vault).nodes
        );
        assert_eq!(
            cache.outline(),
            mcbtodo_application::project_outline(&vault)
        );
        assert_eq!(
            cache.calendar(),
            mcbtodo_application::project_calendar(&vault, window)?
        );
        Ok(())
    }

    #[test]
    fn done_batch_is_one_barrier_with_topological_events_and_final_unlocks() -> Result<()> {
        let (_dir, mut server, tz, window) = fixture()?;
        let units = seed(&server)?;
        let file = units.join("read-spec.md");
        fs::write(
            &file,
            fs::read_to_string(&file)?.replace("status: completed", "status: todo"),
        )?;
        let why = DailyQuery::Why {
            target: TRANSLATION.into(),
        };
        assert_eq!(page(&mut server, why.clone())?.total, 1);
        let mut cache = ViewCache::default();
        cache.apply(
            &cache.request(tz.name(), window),
            server.runtime.query_views(tz, window, None),
        )?;
        let paths = server.runtime.paths();
        let root = paths.vault_root();
        let store = mcbtodo_vault::VaultStore::new(&root, tz);
        let batch = |targets: Vec<&str>| Request::DoneBatch {
            targets: targets.into_iter().map(str::to_owned).collect(),
        };
        for invalid in [vec![SPEC, TRANSLATION], vec![SPEC, "Unknown"]] {
            assert!(matches!(
                send(&mut server, batch(invalid))?,
                Response::Error { .. }
            ));
            assert!(store.work_unit_completed_events()?.is_empty());
            assert!(fs::read_to_string(&file)?.contains("status: todo"));
        }
        let submitted = enqueue(
            &mut server,
            batch(vec!["实现 Sv39 页表映射", SPEC, MAPPING]),
        );
        let retry = enqueue(&mut server, batch(vec![SPEC, MAPPING]));
        let after = enqueue(&mut server, request(why));
        settle(&mut server)?;
        let Reply::One(Response::DoneBatch(receipt)) = submitted.try_recv()? else {
            panic!("no batch receipt")
        };
        assert!(receipt.projection_warning.is_none());
        assert_eq!(receipt.items.len(), 2);
        assert_eq!(receipt.items[0].id.to_string(), MAPPING);
        assert_eq!(receipt.items[1].id.to_string(), SPEC);
        assert_eq!(receipt.unlocked.len(), 1);
        assert_eq!(receipt.unlocked[0].id.to_string(), TRANSLATION);
        let Reply::One(Response::DoneBatch(again)) = retry.try_recv()? else {
            panic!("no retry")
        };
        assert!(again.items.iter().all(|item| item.event_id.is_none()));
        assert!(again.unlocked.is_empty());
        let Reply::One(Response::Daily(page)) = after.try_recv()? else {
            panic!("no subsequent read")
        };
        assert_eq!(page.total, 0);
        assert!(server.runtime.reminder_snapshot().1.is_empty());
        let events = store.work_unit_completion_export_page(0)?;
        assert_eq!(events.len(), 2);
        for (event, item) in events.iter().zip(receipt.items.iter().rev()) {
            assert_eq!(Some(event.event.event_id), item.event_id);
            assert_eq!(
                event.origin_device_id,
                Some(server.runtime.paths().load_or_create_device_identity()?)
            );
        }
        cache.apply(
            &cache.request(tz.name(), window),
            server.runtime.query_views(tz, window, cache.version()),
        )?;
        let vault = mcbtodo_vault::Vault::load(&root, tz)?;
        assert_eq!(
            cache.graph(),
            mcbtodo_application::project_work_unit_graph(&vault).nodes
        );
        assert_eq!(
            cache.outline(),
            mcbtodo_application::project_outline(&vault)
        );
        assert_eq!(
            cache.calendar(),
            mcbtodo_application::project_calendar(&vault, window)?
        );
        Ok(())
    }

    #[test]
    fn done_resolves_under_lock_and_excludes_external_unlocks() -> Result<()> {
        let (_dir, mut server, _, _) = fixture()?;
        let units = seed(&server)?;
        let title = "实现 Sv39 页表映射";
        let show = DailyQuery::Show {
            target: title.into(),
        };
        let DailyResult::Show { revision, .. } = page(&mut server, show)?.data else {
            unreachable!()
        };
        let command = |target: &str, revision| Request::Done {
            target: target.into(),
            revision,
        };
        let path = units.join("translation.md");
        let original = fs::read_to_string(&path)?;
        fs::write(&path, original.replace("实现地址转换", title))?;
        assert!(matches!(
            send(&mut server, command(title, None))?,
            Response::Error {
                code: ErrorCode::Conflict,
                ..
            }
        ));
        fs::write(&path, original.replace(&format!("[{MAPPING}]"), "[]"))?;
        let file = units.join("mapping.md");
        let old = fs::read_to_string(&file)?;
        fs::write(&file, old.replace(title, "rename"))?;
        assert!(matches!(
            send(&mut server, command(title, None))?,
            Response::Error {
                code: ErrorCode::NotFound,
                ..
            }
        ));
        assert!(matches!(
            send(&mut server, command(MAPPING, Some(revision)))?,
            Response::Error {
                code: ErrorCode::StaleRevision,
                ..
            }
        ));
        let Response::Done(receipt) = send(&mut server, command("rename", None))? else {
            panic!("missing completion")
        };
        assert!(receipt.completed && receipt.unlocked.is_empty());
        let DailyResult::Next { items } = page(&mut server, DailyQuery::Next)?.data else {
            unreachable!()
        };
        assert_eq!(items[0].id.to_string(), TRANSLATION);
        fs::write(
            &path,
            original.replace("depends_on:", "status: cancelled\ndepends_on:"),
        )?;
        assert!(matches!(
            send(&mut server, command(TRANSLATION, None))?,
            Response::Error {
                code: ErrorCode::Rejected,
                ..
            }
        ));
        Ok(())
    }

    #[test]
    fn daily_queries_observe_status_edges_parents_and_calendar_at_one_version() -> Result<()> {
        let (_dir, mut server, tz, _) = fixture()?;
        let units = seed(&server)?;
        let next = page(&mut server, DailyQuery::Next)?;
        assert_eq!(next.timezone, tz.name());
        let DailyResult::Next { items } = next.data else {
            unreachable!()
        };
        assert_eq!(items.len(), 1);
        let mapping = &items[0];
        assert_eq!(mapping.id.to_string(), MAPPING);
        assert_eq!(mapping.status, WorkUnitStatus::InProgress);
        assert_eq!(
            (&mapping.project[..], &mapping.task[..]),
            ("Rust OS", "内存管理")
        );
        assert!(!mapping.blocked);
        assert_eq!(server.runtime.reminder_snapshot().1.len(), 1);
        let why = DailyQuery::Why {
            target: "实现地址转换".into(),
        };
        let reasons = page(&mut server, why.clone())?;
        assert_eq!(next.version, reasons.version);
        let DailyResult::Why { item, blockers } = reasons.data else {
            unreachable!()
        };
        assert!(item.blocked);
        assert_eq!(blockers, std::slice::from_ref(mapping));
        let show = DailyQuery::Show {
            target: MAPPING.into(),
        };
        for offset in 0..=2 {
            let Response::Daily(part) = send(
                &mut server,
                Request::Daily {
                    query: show.clone(),
                    limit: 1,
                    offset,
                    version: Some(next.version),
                },
            )?
            else {
                panic!("show failed")
            };
            assert_eq!(part.total, 3);
            assert_eq!(part.next_offset, (offset < 2).then_some(offset + 1));
            let DailyResult::Show {
                prerequisites,
                dependents,
                blocks,
                revision,
                ..
            } = part.data
            else {
                unreachable!()
            };
            assert_eq!(blocks.len(), usize::from(offset == 0));
            assert!(!revision.is_empty());
            match offset {
                0 => assert!(prerequisites.is_empty() && dependents.is_empty()),
                1 => {
                    assert_eq!(prerequisites[0].id.to_string(), SPEC);
                    assert!(dependents.is_empty());
                }
                _ => {
                    assert_eq!(dependents[0].id.to_string(), TRANSLATION);
                    assert!(prerequisites.is_empty());
                }
            }
        }
        let today = DailyQuery::Today {
            date: Some("2026-11-25".parse()?),
        };
        let day = page(&mut server, today.clone())?;
        assert_eq!(day.version, next.version);
        let DailyResult::Today { items, .. } = day.data else {
            unreachable!()
        };
        assert!(items.iter().any(|i| i.id == mapping.id));
        let file = units.join("mapping.md");
        let original = fs::read_to_string(&file)?;
        fs::write(
            &file,
            original
                .replace("in_progress", "completed")
                .replace("实现 Sv39 页表映射", "新版")
                .replace("2026-11-25", "2026-11-26"),
        )?;
        // A lost foreground hint must not leave a stale query or reminder.
        server.runtime.watch_changes(true);
        let stale = Request::Daily {
            query: show,
            limit: 1,
            offset: 1,
            version: Some(next.version),
        };
        assert!(matches!(
            send(&mut server, stale)?,
            Response::Error {
                code: ErrorCode::StaleRevision,
                ..
            }
        ));
        assert!(server.runtime.reminder_snapshot().1.is_empty());
        let ready = page(&mut server, DailyQuery::Next)?;
        assert_ne!(next.version, ready.version);
        let DailyResult::Next { items } = ready.data else {
            unreachable!()
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id.to_string(), TRANSLATION);
        assert_eq!(page(&mut server, why)?.total, 0);
        let DailyResult::Today { items, .. } = page(&mut server, today)?.data else {
            unreachable!()
        };
        assert!(items.iter().all(|i| i.id != mapping.id));
        assert!(matches!(
            send(
                &mut server,
                request(DailyQuery::Show {
                    target: mapping.title.clone()
                })
            )?,
            Response::Error {
                code: ErrorCode::NotFound,
                ..
            }
        ));
        let new_title = DailyQuery::Show {
            target: "新版".into(),
        };
        page(&mut server, new_title.clone())?;
        let other = units.join("translation.md");
        fs::write(
            &other,
            fs::read_to_string(&other)?.replace("实现地址转换", "新版"),
        )?;
        let Response::Error {
            code: ErrorCode::Conflict,
            message,
        } = send(&mut server, request(new_title.clone()))?
        else {
            panic!("ambiguous title was accepted")
        };
        assert!(
            message.contains(MAPPING)
                && message.contains(TRANSLATION)
                && !message.contains("Rust OS")
                && !message.contains("内存管理")
                && !message.contains("新版")
        );
        fs::remove_file(&other)?;
        assert_eq!(page(&mut server, new_title)?.total, 2);
        assert_eq!(page(&mut server, DailyQuery::Next)?.total, 0);
        fs::write(&file, "malformed")?;
        assert!(matches!(
            send(&mut server, request(DailyQuery::Next))?,
            Response::Error {
                code: ErrorCode::Internal,
                ..
            }
        ));
        fs::write(&file, original)?;
        assert_eq!(page(&mut server, DailyQuery::Next)?.total, 1);
        Ok(())
    }

    #[test]
    fn daily_failed_lookup_still_advances_views_and_rejects_unsafe_targets() -> Result<()> {
        let (_dir, mut server, tz, window) = fixture()?;
        let units = seed(&server)?;
        let title = "实现 Sv39 页表映射";
        let lookup = DailyQuery::Show {
            target: title.into(),
        };
        let first = page(&mut server, lookup.clone())?;
        let mut cache = ViewCache::default();
        cache.apply(
            &cache.request(tz.name(), window),
            server.runtime.query_views(tz, window, None),
        )?;
        assert_eq!(page(&mut server, lookup.clone())?.version, first.version);
        let path = units.join("mapping.md");
        let original = fs::read_to_string(&path)?;
        fs::write(&path, original.replace(title, "123"))?;
        assert!(matches!(
            send(&mut server, request(lookup))?,
            Response::Error {
                code: ErrorCode::NotFound,
                ..
            }
        ));
        let req = cache.request(tz.name(), window);
        let response = server.runtime.query_views(tz, window, cache.version());
        assert!(
            matches!(&response,Response::Views{base:Some(base),..} if Some(*base)==cache.version())
        );
        cache.apply(&req, response)?;
        assert!(cache.graph().iter().any(|n| n.title == "123"));
        assert!(matches!(
            send(
                &mut server,
                request(DailyQuery::Show {
                    target: "123".into()
                })
            )?,
            Response::Error {
                code: ErrorCode::InvalidRequest,
                ..
            }
        ));
        let reserved = Uuid::new_v4().to_string();
        fs::write(&path, original.replace(title, &reserved))?;
        assert!(matches!(
            send(&mut server, request(DailyQuery::Show { target: reserved }))?,
            Response::Error {
                code: ErrorCode::NotFound,
                ..
            }
        ));
        for (limit, offset, version) in [(0, 0, None), (101, 0, None), (1, 1, None)] {
            assert!(matches!(
                send(
                    &mut server,
                    Request::Daily {
                        query: DailyQuery::Next,
                        limit,
                        offset,
                        version
                    }
                )?,
                Response::Error {
                    code: ErrorCode::InvalidRequest,
                    ..
                }
            ));
        }
        Ok(())
    }

    #[test]
    fn daily_headless_dependency_write_invalidates_blockers_and_unlocks_one_successor() -> Result<()>
    {
        let (_dir, mut server, _, _) = fixture()?;
        seed(&server)?;
        let target = TRANSLATION.to_owned();
        let why = DailyQuery::Why {
            target: target.clone(),
        };
        let before = page(&mut server, why.clone())?;
        assert_eq!(before.total, 1);
        assert_eq!(page(&mut server, DailyQuery::Next)?.total, 1);
        let show = page(&mut server, DailyQuery::Show { target })?;
        let DailyResult::Show { item, revision, .. } = show.data else {
            unreachable!()
        };
        let request = Request::SetWorkUnitDependencies {
            target: item.id,
            prerequisites: vec![],
            revision,
        };
        assert!(matches!(
            send(&mut server, request)?,
            Response::WorkUnitDependenciesSet { synced: true }
        ));
        let after = page(&mut server, why)?;
        assert_ne!(before.version, after.version);
        assert_eq!(after.total, 0);
        let DailyResult::Next { items } = page(&mut server, DailyQuery::Next)?.data else {
            unreachable!()
        };
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].id, item.id);
        let show = page(
            &mut server,
            DailyQuery::Show {
                target: MAPPING.into(),
            },
        )?;
        let DailyResult::Show { dependents, .. } = show.data else {
            unreachable!()
        };
        assert!(dependents.is_empty());
        Ok(())
    }

    #[test]
    fn daily_today_is_resolved_once_in_the_workspace_timezone() -> Result<()> {
        let (_dir, mut server, tz, _) = fixture()?;
        let release = pause_owner(&server, tz)?;
        let before = chrono::Utc::now().with_timezone(&tz).date_naive();
        let implicit = request(DailyQuery::Today { date: None });
        let reply = enqueue(&mut server, implicit.clone());
        server.dispatch();
        let job = &mut server.ipc.flight.as_mut().unwrap().job;
        let Pending::Daily {
            request:
                DailyRequest {
                    query: DailyQuery::Today { date: Some(day) },
                    ..
                },
            ..
        } = job
        else {
            panic!("access date must be bound at admission")
        };
        let date = *day;
        let after = chrono::Utc::now().with_timezone(&tz).date_naive();
        assert!(date == before || date == after);
        // A leader from yesterday cannot absorb a follower after midnight.
        *day = before.pred_opt().unwrap();
        assert_eq!(job.matching_timezone(&implicit), None);
        release.send(())?;
        settle(&mut server)?;
        let Reply::One(Response::Daily(page)) = reply.try_recv()? else {
            panic!("missing today")
        };
        assert!(matches!(page.data,DailyResult::Today{date:observed,..} if observed==date));
        Ok(())
    }

    #[test]
    fn calendar_and_today_share_publication_across_writes_lost_hints_and_midnight() -> Result<()> {
        use mcbtodo_protocol::ViewRow;
        let (_dir, mut server, tz, window) = fixture()?;
        let day = window.start();
        let calendar = Request::Calendar {
            start: day,
            through: day,
            timezone: tz.name().into(),
        };
        let mut cache = ViewCache::default();
        cache.apply(
            &cache.request(tz.name(), window),
            server.runtime.query_views(tz, window, None),
        )?;
        let release = pause_owner(&server, tz)?;
        let a = enqueue(&mut server, calendar.clone());
        server.dispatch();
        let b = enqueue(
            &mut server,
            Request::CalendarStream {
                start: day,
                through: day,
                timezone: tz.name().into(),
            },
        );
        let written = enqueue(
            &mut server,
            Request::SetDeadline {
                id: cache.outline()[0].id,
                revision: cache.outline()[0].revision.clone(),
                deadline: Some(Deadline::Date { value: day }),
            },
        );
        let c = enqueue(&mut server, calendar.clone());
        let status = enqueue(&mut server, Request::Status);
        server.dispatch();
        server.complete_flight();
        assert!(matches!(
            status.try_recv()?,
            Reply::One(Response::Status(_))
        ));
        assert!(c.try_recv().is_err());
        if server
            .runtime
            .work_unit_graph
            .as_ref()
            .unwrap()
            .can_replay()
        {
            assert_eq!(server.ipc.flight.as_ref().unwrap().readers.len(), 2);
        }
        release.send(())?;
        settle(&mut server)?;
        for before in [a, b] {
            assert!(
                matches!(before.try_recv()?, Reply::One(Response::Calendar {items}) if items.is_empty())
            );
        }
        assert!(matches!(
            written.try_recv()?,
            Reply::One(Response::DeadlineSet { synced: true })
        ));
        assert!(
            matches!(c.try_recv()?, Reply::One(Response::Calendar {items}) if items.len()==1 && items[0].title=="Demo")
        );
        let update = cache.request(tz.name(), window);
        cache.apply(
            &update,
            server.runtime.query_views(tz, window, cache.version()),
        )?;
        let before = server.runtime.vault_watch_status().version;
        let root = server.runtime.paths().vault_root();
        let file = root.join("projects/demo/project.md");
        fs::write(&file, fs::read_to_string(&file)?.replace("Demo", "Next"))?;
        // The event loop consumed its hint. The source still owes this observation.
        assert!(server.runtime.watch_changes(true).is_some());
        let Response::Calendar { items } = send(&mut server, calendar)? else {
            panic!("missing calendar")
        };
        assert_eq!(items[0].title, "Next");
        let current = server.runtime.vault_watch_status().version;
        assert_ne!(before, current);
        let today = page(&mut server, DailyQuery::Today { date: Some(day) })?;
        let DailyResult::Today {
            items: today_items, ..
        } = today.data
        else {
            panic!("expected today")
        };
        assert_eq!(today_items, items);
        let update = cache.request(tz.name(), window);
        let patch = server.runtime.query_views(tz, window, cache.version());
        assert!(
            matches!(&patch,Response::Views{rows,..} if rows.iter().any(|row|matches!(row,ViewRow::CalendarReplace{index:0,..})) && !rows.iter().any(|row|matches!(row,ViewRow::CalendarClear)))
        );
        cache.apply(&update, patch)?;
        let fresh = mcbtodo_vault::Vault::load(&root, tz)?;
        assert_eq!(
            cache.calendar(),
            mcbtodo_application::project_calendar(&fresh, window)?
        );
        assert_eq!(cache.calendar(), items);
        let tomorrow = day.succ_opt().unwrap();
        assert_eq!(
            page(
                &mut server,
                DailyQuery::Today {
                    date: Some(tomorrow)
                }
            )?
            .total,
            0
        );
        assert!(
            matches!(send(&mut server,Request::Calendar{start:tomorrow,through:tomorrow,timezone:tz.name().into()})?,Response::Calendar{items} if items.is_empty())
        );
        let other = if tz == chrono_tz::UTC {
            chrono_tz::Asia::Shanghai
        } else {
            chrono_tz::UTC
        };
        let mut remote = ViewCache::default();
        let req = remote.request(other.name(), window);
        remote.apply(&req, send(&mut server, req.clone())?)?;
        assert_eq!(
            remote.calendar(),
            mcbtodo_application::project_calendar_in_timezone(&fresh, window, other)?
        );
        assert_eq!(current, server.runtime.vault_watch_status().version);
        Ok(())
    }

    #[test]
    fn daily_identical_flights_join_until_a_write_and_leave_timers_responsive() -> Result<()> {
        let (_dir, mut server, tz, window) = fixture()?;
        let query = DailyQuery::Today {
            date: Some(window.start()),
        };
        let mut cache = ViewCache::default();
        cache.apply(
            &cache.request(tz.name(), window),
            server.runtime.query_views(tz, window, None),
        )?;
        if !server
            .runtime
            .work_unit_graph
            .as_ref()
            .unwrap()
            .can_replay()
        {
            return Ok(());
        }
        let release = pause_owner(&server, tz)?;
        let first = enqueue(&mut server, request(query.clone()));
        server.dispatch();
        let second = enqueue(&mut server, request(query.clone()));
        let write = enqueue(
            &mut server,
            Request::SetDeadline {
                id: cache.outline()[0].id,
                revision: cache.outline()[0].revision.clone(),
                deadline: Some(Deadline::Date {
                    value: window.start(),
                }),
            },
        );
        let later = enqueue(&mut server, request(query));
        let status = enqueue(&mut server, Request::Status);
        server.dispatch();
        server.complete_flight();
        assert_eq!(server.ipc.flight.as_ref().unwrap().readers.len(), 2);
        assert!(matches!(
            status.try_recv()?,
            Reply::One(Response::Status(_))
        ));
        assert!(later.try_recv().is_err());
        release.send(())?;
        settle(&mut server)?;
        let Reply::One(Response::Daily(a)) = first.try_recv()? else {
            panic!("missing first reply")
        };
        let Reply::One(Response::Daily(b)) = second.try_recv()? else {
            panic!("missing second reply")
        };
        assert_eq!(a, b);
        assert_eq!(a.total, 0);
        assert!(matches!(
            write.try_recv()?,
            Reply::One(Response::DeadlineSet { synced: true })
        ));
        let Reply::One(Response::Daily(c)) = later.try_recv()? else {
            panic!("missing final reply")
        };
        assert_ne!(c.version, a.version);
        assert_eq!(c.total, 1);
        Ok(())
    }
}

#[cfg(feature = "meros-graph")]
#[test]
fn confirmed_feedback_survives_a_failed_projection_without_private_diagnostics() -> Result<()> {
    use mcbtodo_application::meros_graph::{MerosGraphError, PublishedCommand};
    use mcbtodo_domain::ProjectionWarning;
    let (_dir, mut server, zone, _) = fixture()?;
    let request = Uuid::new_v4();
    let published = |detail: &str| {
        Arc::new(PublishedCommand {
            feedback: request,
            update: Err(MerosGraphError::Mismatch(detail.into())),
            owner_wait_ns: 0,
            write_ns: 0,
            writes: Default::default(),
        })
    };
    for detail in ["private-path", "private-title"] {
        let (receipt, warning) = server
            .runtime
            .finish_command(zone, Ok(Ok(published(detail))))?;
        assert_eq!(receipt, request);
        assert_eq!(warning, Some(ProjectionWarning::InvalidGraph));
    }
    Ok(())
}

#[test]
fn private_write_causes_do_not_cross_the_socket_or_hide_publication_uncertainty() {
    let private = || anyhow::anyhow!("private-title /private/path");
    for (error, expected) in [
        (
            WriteError::InvalidDocument(private()),
            ErrorCode::InvalidRequest,
        ),
        (
            WriteError::BatchUncertain(private()),
            ErrorCode::OutcomeUnknown,
        ),
    ] {
        let response = write_reply(Err(error), "work", Uuid::new_v4(), |_, _| {
            panic!("no confirmed document")
        });
        let Response::Error { code, message } = response else {
            panic!("expected failure")
        };
        assert_eq!(code, expected);
        assert!(!message.contains("private"));
    }
}
