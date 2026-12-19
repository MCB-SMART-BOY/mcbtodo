use super::*;
use std::process::Command;

const BOTH: [Engine; 2] = [Engine::Sqlite, Engine::Log];

fn identity(mode: Mode) -> Identity {
    Identity {
        workspace: Id::from_u128(10),
        epoch: Id::from_u128(20),
        mode,
    }
}
fn doc(key: u128, title: &str, dep: Option<u128>) -> Document {
    let id = Id::from_u128(key);
    let deps = dep
        .map(|d| Id::from_u128(d).to_string())
        .unwrap_or_default();
    Document::from_source(format!("work-items/{id}.md"),format!("---\nschema: mcbtodo.work-item/v2\nid: {id}\nstatus: todo\ndepends_on: [{deps}]\n---\n\n# {title}\n")).unwrap()
}
fn change(old: &Document, new: Document) -> Change {
    Change {
        id: old.id,
        before: Some(old.digest.clone()),
        after: Some(new),
    }
}
fn edit(parent: &Cursor, seq: u128, changes: Vec<Change>) -> Request {
    Request {
        id: Id::from_u128(100 + seq),
        parent: parent.clone(),
        origin: Origin::Application,
        events: vec![Event {
            id: Id::from_u128(10000 - seq),
            document: changes[0].id,
            kind: "edit".into(),
            payload: seq.to_string(),
        }],
        changes,
    }
}
fn initial(path: &Path, engine: Engine, mode: Mode) -> Result<Authority> {
    Authority::create(
        path,
        engine,
        identity(mode),
        vec![doc(1, "One", None), doc(2, "Two", Some(1))],
    )
}
fn pair(head: &Cursor) -> Result<Vec<Request>> {
    let n = head.version as u128;
    let first = edit(
        head,
        n,
        vec![change(
            &doc(1, if n == 0 { "One" } else { "Updated" }, None),
            doc(1, "Pending", None),
        )],
    );
    let next = edit(
        &first.receipt()?.cursor,
        n + 1,
        vec![change(&doc(1, "Pending", None), doc(1, "Updated", None))],
    );
    Ok(vec![first, next])
}

#[test]
fn atomic_groups_receipts_pages_and_epoch_fences() -> Result<()> {
    let mut heads = vec![];
    for engine in BOTH {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("store");
        let mut owner = initial(&path, engine, Mode::Managed)?;
        assert_owner_busy(&path);
        let start = owner.head().clone();
        let group = pair(&start)?;
        let mut broken = group.clone();
        broken[1].events = broken[0].events.clone();
        assert!(owner.submit(broken).is_err());
        assert_eq!(owner.head(), &start);
        assert_eq!(owner.documents()[&Id::from_u128(1)].title, "One");
        assert!(owner.events().is_empty() && owner.receipt(group[0].id).is_none());
        let mut wrong = group[0].clone();
        wrong.origin = Origin::External;
        assert!(owner.submit(vec![wrong]).is_err());
        let receipts = owner.submit(group.clone())?;
        assert_eq!(owner.submit(group.clone())?, receipts);
        let mut conflict = group[0].clone();
        conflict.events[0].payload.push('!');
        assert!(owner.submit(vec![conflict]).is_err());
        let head = owner.head().clone();
        heads.push(head.clone());
        assert_eq!(head.version, 2);
        let mut fake = start.clone();
        fake.digest = head.digest.clone();
        assert!(owner.read(&fake, 1).is_err());
        assert!(matches!(owner.read_view(&start, 1)?, Page::Reset { .. }));
        assert!(matches!(owner.read_view(&start,2)?,Page::Delta(d) if d.len()==2));
        assert!(matches!(owner.read_view(&head,0)?,Page::Delta(d) if d.is_empty()));
        owner.checkpoint()?;
        for i in 0..2 {
            let Page::Delta(row) = owner.read(&group[i].parent, 1)? else {
                panic!()
            };
            assert_eq!(
                row,
                vec![Commit {
                    request: group[i].clone(),
                    receipt: receipts[i].clone()
                }]
            );
        }
        owner.compact()?;
        drop(owner);
        assert!(
            Authority::open(&path, &start)
                .err()
                .unwrap()
                .to_string()
                .starts_with("head mismatch:")
        );
        let mut owner = Authority::resume(&path, &start)?;
        assert_eq!(owner.submit(group.clone())?, receipts);
        let Page::Reset {
            head: reset,
            documents,
            events,
        } = owner.read(&start, 1)?
        else {
            panic!()
        };
        assert_eq!(reset, head);
        assert_eq!(
            documents,
            owner.documents().values().cloned().collect::<Vec<_>>()
        );
        assert_eq!(
            events,
            group
                .iter()
                .flat_map(|r| r.events.clone())
                .collect::<Vec<_>>()
        );
        assert!(matches!(owner.read(&head,1)?,Page::Delta(d) if d.is_empty()));
        let restore = tmp.path().join("restore");
        let mut restored = owner.restore_into(&restore, engine, Mode::Open)?;
        assert_ne!(restored.head().identity.epoch, head.identity.epoch);
        assert_eq!(restored.head().identity.workspace, head.identity.workspace);
        assert_eq!(restored.head().version, 0);
        assert_eq!(
            restored.ordered_events().cloned().collect::<Vec<_>>(),
            events
        );
        assert!(restored.submit(group.clone()).is_err());
        assert!(restored.read(&start, 1).is_err());
        assert!(restored.receipt(group[0].id).is_none());
        drop(restored);
        assert_eq!(
            Authority::resume(&restore, &head)
                .err()
                .unwrap()
                .to_string(),
            "cursor ahead of head"
        );
        Authority::inspect(&restore)?.snapshot(chrono_tz::UTC)?;
    }
    assert_eq!(heads[0], heads[1]);
    Ok(())
}

#[test]
fn validate_final_graph_external_edits_and_typed_fields() -> Result<()> {
    for engine in BOTH {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("db");
        let mut a = initial(&dir, engine, Mode::Open)?;
        let one = doc(1, "One", None);
        let two = doc(2, "Two", Some(1));
        let mut r = edit(a.head(), 1, vec![change(&one, doc(1, "One", Some(2)))]);
        r.origin = Origin::External;
        assert!(a.submit(vec![r.clone()]).is_err()); // cycle
        let mut invalid = r.clone();
        invalid.changes[0].after = Some(doc(1, "One", Some(42)));
        assert!(a.submit(vec![invalid]).is_err());
        let mut forged = r.clone();
        forged.changes[0]
            .after
            .as_mut()
            .unwrap()
            .dependencies
            .clear();
        assert!(a.submit(vec![forged]).is_err());
        let mut missing = r.clone();
        missing.changes[0].after = None;
        assert!(a.submit(vec![missing]).is_err());
        r.changes.push(change(&two, doc(2, "Two", None)));
        let done = a.submit(vec![r.clone(), r.clone()])?;
        assert_eq!(done[0], done[1]);
        let mut stale = edit(a.head(), 2, r.changes.clone());
        assert!(a.submit(vec![stale.clone()]).is_err());
        stale.changes = vec![
            change(&doc(1, "One", Some(2)), one.clone()),
            change(&doc(2, "Two", None), two),
        ];
        a.submit(vec![stale])?;
        r.id = Id::new_v4();
        r.events.clear();
        assert!(a.submit(vec![r]).is_err()); // ABA, matching document bytes
        drop(a);
        let loaded = Authority::inspect(&dir)?;
        assert_eq!(loaded.head().version, 2);
        loaded.snapshot(chrono_tz::UTC)?;
    }
    Ok(())
}

#[test]
fn interrupted_writer() -> Result<()> {
    let Some(path) = std::env::var_os("MCB_AUTHORITY_CHILD") else {
        return Ok(());
    };
    let path = Path::new(&path);
    let point = std::env::var("MCB_AUTHORITY_EXIT")?;
    INTERRUPT.set(point.clone()).unwrap();
    if point == "manifest-staged" {
        initial(path, Engine::Sqlite, Mode::Open)?;
    } else if point.starts_with("log-tail-") {
        let witness = serde_json::from_str(&fs::read_to_string(path.with_extension("witness"))?)?;
        Authority::repair_tail(path, &witness)?;
    } else {
        let mut a = Authority::inspect(path)?;
        if point.contains("checkpoint") {
            a.checkpoint()?;
        } else if point.contains("compact") || point.contains("prune") {
            a.compact()?;
        } else {
            a.submit(pair(a.head())?)?;
        }
    }
    panic!("interruption hook missed: {point}")
}

fn stop(path: &Path, phase: &str) -> Result<()> {
    let output = Command::new(std::env::current_exe()?)
        .args([
            "--exact",
            "authority::tests::interrupted_writer",
            "--nocapture",
        ])
        .env("MCB_AUTHORITY_CHILD", path)
        .env("MCB_AUTHORITY_EXIT", phase)
        .output()?;
    assert_eq!(
        output.status.code(),
        Some(73),
        "{phase}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn process_exit_matrix_no_partial_group_or_duplicate_effects() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let incomplete = tmp.path().join("incomplete");
    stop(&incomplete, "manifest-staged")?;
    let error = Authority::inspect(&incomplete).err().unwrap();
    assert_eq!(
        error
            .downcast_ref::<std::io::Error>()
            .map(std::io::Error::kind),
        Some(std::io::ErrorKind::NotFound)
    );
    assert!(initial(&incomplete, Engine::Sqlite, Mode::Open).is_err());
    // Expected visible version and compacted floor after process death,
    // including a complete log frame still in the kernel page cache.
    for (point, version, floor) in [
        ("sqlite-staged", 2, 0),
        ("sqlite-committed", 4, 0),
        ("sqlite-checkpoint", 2, 0),
        ("sqlite-prune", 2, 0),
        ("sqlite-pruned", 2, 2),
        ("sqlite-compacted", 2, 2),
        ("log-partial", 2, 0),
        ("log-written", 4, 0),
        ("log-synced", 4, 0),
        ("log-checkpoint-staged", 2, 0),
        ("log-checkpoint-installed", 2, 0),
        ("log-compact-staged", 2, 0),
        ("log-compact-installed", 2, 2),
        ("log-compact-synced", 2, 2),
    ] {
        let dir = tmp.path().join(point);
        let engine = if point.starts_with("log") {
            Engine::Log
        } else {
            Engine::Sqlite
        };
        let mut a = initial(&dir, engine, Mode::Open)?;
        let first = pair(a.head())?;
        let receipts = a.submit(first.clone())?;
        let before = a.head().clone();
        let next = pair(&before)?;
        let final_head = next[1].receipt()?.cursor;
        drop(a);
        stop(&dir, point)?;
        if point == "log-partial" {
            let check_torn = |result: Result<Authority>| {
                let error = result.err().unwrap();
                assert!(
                    error
                        .to_string()
                        .starts_with("incomplete final transaction"),
                    "{error:#}"
                );
            };
            check_torn(Authority::inspect(&dir));
            check_torn(Authority::repair_tail(&dir, &final_head));
            fs::write(dir.with_extension("witness"), serde_json::to_vec(&before)?)?;
            stop(&dir, "log-tail-preserved")?;
            check_torn(Authority::inspect(&dir));
            stop(&dir, "log-tail-truncated")?;
            Authority::open(&dir, &before)?;
            assert!(fs::read_dir(&dir)?.flatten().any(|f| {
                f.file_name()
                    .to_string_lossy()
                    .starts_with("authority.torn.")
            }));
        }
        let mut a = Authority::resume(&dir, &before)?;
        assert_eq!((a.head().version, a.floor()), (version, floor), "{point}");
        assert_eq!(a.events().len(), version as usize);
        assert_eq!(a.submit(first)?, receipts);
        if floor == 0 {
            let base = a.cursor(0)?.clone();
            assert!(matches!(a.read(&base,100)?,Page::Delta(rows) if rows.len()==version as usize));
        }
        a.submit(next.clone())?;
        assert_eq!(a.head(), &final_head);
        a.compact()?;
        drop(a);
        let mut reopened = Authority::open(&dir, &final_head)?;
        reopened.submit(next)?;
        assert_eq!(reopened.events().len(), 4);
        assert_eq!(reopened.head(), &final_head);
    }
    Ok(())
}

#[test]
fn settled_markdown_history_keeps_its_order_and_cannot_be_silently_replaced() -> Result<()> {
    use mcbtodo_domain::{WorkUnitCompleted, WorkUnitStatus};
    use mcbtodo_storage_sqlite::completion_journal::CompletionJournal;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("vault");
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/projection-vault");
    for file in [
        ".mcbtodo-vault.json",
        "projects/demo/project.md",
        "projects/demo/tasks/template.md",
        "projects/demo/tasks/occurrence.md",
        "projects/demo/units/read-spec.md",
        "projects/demo/units/implement.md",
        "calendar/planning.md",
        "inbox/capture.md",
        "reminders/review.md",
    ] {
        let to = root.join(file);
        fs::create_dir_all(to.parent().unwrap())?;
        fs::copy(source.join(file), to)?;
    }
    let original = crate::Vault::load(&root, chrono_tz::UTC)?;
    let unit = &original
        .work_unit(Id::parse_str("30000000-0000-4000-8000-000000000001")?)
        .unwrap()
        .data;
    let write = |n: u128, commit: bool| -> Result<()> {
        let j = CompletionJournal::open(&root, true)?.unwrap();
        j.prepare(
            &WorkUnitCompleted {
                event_id: Id::from_u128(n),
                work_unit_id: unit.id,
                project_id: unit.project_id,
                parent_task_id: unit.parent_task_id,
                occurred_at: "2026-12-18T00:00:00Z".parse()?,
                previous_status: WorkUnitStatus::Todo,
                evidence: vec![],
            },
            &"a".repeat(64),
            &"b".repeat(64),
            None,
            false,
        )?;
        if commit {
            j.commit()?;
        }
        Ok(())
    };
    write(22, true)?;
    write(7, false)?;
    let dir = tmp.path().join("db");
    assert!(Authority::import(&root, &dir, Engine::Sqlite, Mode::Open).is_err());
    assert!(!dir.exists());
    CompletionJournal::open(&root, false)?.unwrap().commit()?;
    let mut a = Authority::import(&root, &dir, Engine::Sqlite, Mode::Open)?;
    assert_eq!(a.documents().len(), 8);
    let expected = [Id::from_u128(22), Id::from_u128(7)];
    assert!(a.ordered_events().map(|e| e.id).eq(expected));
    let c = a.head().clone();
    assert!(a.preview_external(&root, &c, Id::new_v4())?.is_none());
    let snapshot = a.snapshot(chrono_tz::UTC)?;
    assert_eq!(snapshot.revision(unit.id), original.revision(unit.id));
    let dest = tmp.path().join("copy");
    let restored = a.restore_into(&dest, Engine::Log, Mode::Open)?;
    let next = restored.head().clone();
    drop(restored);
    assert!(
        Authority::open(&dest, &next)?
            .ordered_events()
            .map(|e| e.id)
            .eq(expected)
    );
    write(31, true)?;
    assert!(a.preview_external(&root, &c, Id::new_v4()).is_err());
    assert_eq!(a.head(), &c);
    Ok(())
}

#[test]
fn independent_witness_rejects_whole_store_rollback_and_branches() -> Result<()> {
    for engine in BOTH {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("original");
        let copy = tmp.path().join("backup");
        let mut owner = initial(&path, engine, Mode::Managed)?;
        owner.checkpoint()?;
        let genesis = owner.head().clone();
        drop(owner);
        fs::DirBuilder::new().create(&copy)?;
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o700))?;
        for file in fs::read_dir(&path)? {
            let file = file?;
            fs::copy(file.path(), copy.join(file.file_name()))?;
        }
        let mut a = Authority::open(&path, &genesis)?;
        a.submit(pair(&genesis)?)?;
        let witness = a.head().clone();
        drop(a);
        assert_eq!(Authority::inspect(&copy)?.head(), &genesis);
        assert_eq!(
            Authority::resume(&copy, &witness)
                .err()
                .unwrap()
                .to_string(),
            "cursor ahead of head"
        );
        let mut fork = Authority::open(&copy, &genesis)?;
        let mut requests = pair(&genesis)?;
        requests[1].events[0].payload.push('!');
        fork.submit(requests)?;
        assert_eq!(fork.head().version, witness.version);
        assert!(fork.read(&witness, 1).is_err());
        drop(fork);
        assert_eq!(
            Authority::resume(&copy, &witness)
                .err()
                .unwrap()
                .to_string(),
            "different workspace, epoch or version digest"
        );
    }
    Ok(())
}

fn assert_owner_busy(path: &Path) {
    let error = Authority::inspect(path).err().unwrap();
    assert!(
        matches!(
            error.downcast_ref::<fs::TryLockError>(),
            Some(fs::TryLockError::WouldBlock)
        ),
        "{error:#}"
    );
}

#[test]
fn owner_release_is_independent_of_duplicated_directory_fd() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("store");
    let owner = initial(&path, Engine::Sqlite, Mode::Managed)?;
    let duplicate = rustix::io::dup(&owner._lock)?;
    let witness = owner.head().clone();
    assert_owner_busy(&path);
    drop(owner);
    let next = Authority::open(&path, &witness)?;
    drop(duplicate);
    assert_owner_busy(&path);
    drop(next);
    Ok(())
}

#[test]
fn competing_process_observes_owner_lifetime() -> Result<()> {
    const CHILD: &str = "MCB_AUTHORITY_LOCK_PROBE";
    if let Some(path) = std::env::var_os(CHILD) {
        let path = Path::new(&path);
        if std::env::var_os("MCB_EXPECT_BUSY").is_some() {
            assert_owner_busy(path);
        } else {
            // The child still holds a duplicate of the old lock on stdin.
            use std::os::unix::fs::MetadataExt;
            let stdin = rustix::fs::fstat(std::io::stdin())?;
            assert_eq!(stdin.st_ino, fs::metadata(path)?.ino());
            Authority::inspect(path)?;
        }
        std::process::exit(73);
    }
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("store");
    let owner = initial(&path, Engine::Sqlite, Mode::Managed)?;
    // Passing the same open file description explicitly avoids a timing
    // dependency on the very short interval between fork and exec.
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args([
            "--exact",
            "authority::tests::competing_process_observes_owner_lifetime",
        ])
        .env(CHILD, &path)
        .stdin(rustix::io::dup(&owner._lock)?);
    let blocked = command.env("MCB_EXPECT_BUSY", "1").output()?;
    assert_eq!(blocked.status.code(), Some(73), "{blocked:?}");
    drop(owner);
    let released = command.env_remove("MCB_EXPECT_BUSY").output()?;
    assert_eq!(released.status.code(), Some(73), "{released:?}");
    Ok(())
}
