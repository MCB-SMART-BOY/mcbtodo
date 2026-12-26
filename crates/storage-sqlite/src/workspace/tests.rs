use super::*;
mod citations;

const PHASE: &str = "MCB_TEST_STOP_WORKSPACE";
const TARGET: &str = "MCB_TEST_WORKSPACE_PATH";
const WORK: Id = Id::from_u128(71);
const REQUEST: Id = Id::from_u128(720);

pub(super) fn stop(point: &str) {
    if std::env::var(PHASE).as_deref() == Ok(point) {
        // No destructors, rollback, controlled connection close or response.
        std::process::exit(73);
    }
}

fn accept(r: &mut Recovered, action: Action, key: Id) -> Result<Receipt> {
    accept_as(r, action, key, None)
}

pub(super) fn accept_admin(r: &mut Recovered, change: Change, key: Id) -> Result<Receipt> {
    let user = r.state.local_user().unwrap().id;
    let actor = access::Attribution {
        user,
        session: None,
        grant: Some(r.state.management_grant(user).unwrap().id),
        scope: r.store.head().root,
        input: "cli".into(),
    };
    accept_as(
        r,
        Action::Access {
            change: Box::new(change),
        },
        key,
        Some(actor),
    )
}

fn accept_as(
    r: &mut Recovered,
    action: Action,
    key: Id,
    actor: Option<access::Attribution>,
) -> Result<Receipt> {
    accept_batch(r, vec![action], key, actor)
}

pub(super) fn accept_batch(
    r: &mut Recovered,
    actions: Vec<Action>,
    key: Id,
    actor: Option<access::Attribution>,
) -> Result<Receipt> {
    let request = Request {
        request_id: key,
        base: r.store.head().clone(),
        actions,
    };
    let mut plan = r
        .state
        .plan_as(&request, &BTreeMap::new(), None, 123, actor.as_ref())?;
    if let Some(actor) = actor {
        plan.attribute(actor);
    }
    let timings = r.store.commit(
        &request.base,
        &digest(&serde_json::to_vec(&request)?),
        &mut plan,
    )?;
    let expected_bytes = if plan.changes().is_empty() {
        0
    } else {
        serde_json::to_vec(plan.changes())?.len()
    };
    assert_eq!(timings.change_bytes, expected_bytes);
    Ok(r.state.apply(plan))
}

fn open(path: &Path) -> Result<Recovered> {
    Store::open(path, OwnerLock::acquire(path)?)
}

pub(super) struct Fixture {
    _sandbox: tempfile::TempDir,
    control: PathBuf,
}

impl Fixture {
    pub(super) fn path(&self) -> &Path {
        &self.control
    }
}

pub(super) fn empty_control() -> Result<Fixture> {
    // macOS often points TMPDIR through /var -> /private/var. As in
    // Workspace::create, provide a physical path to SQLITE_OPEN_NOFOLLOW.
    let sandbox = tempfile::tempdir()?;
    let control = sandbox.path().canonicalize()?.join("工作区 .mcb");
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(&control)?;
    }
    #[cfg(windows)]
    mcbtodo_platform::private_file::create_private_dir(&control)?;
    Ok(Fixture {
        _sandbox: sandbox,
        control,
    })
}

#[cfg(unix)]
#[test]
fn rejected_sqlite_open_leaves_no_workspace_shell() -> Result<()> {
    let dir = empty_control()?;
    let control = dir.path();
    let parent = control.parent().unwrap();
    let alias = parent.join("alias");
    std::os::unix::fs::symlink(parent, &alias)?;
    let owner = OwnerLock::acquire(control)?;
    let root = Facts::root(Id::new_v4(), "Workspace")?;
    let indirect = alias.join(control.file_name().unwrap());
    owner.check(&indirect)?;
    assert!(Store::create(&indirect, &owner, root.clone()).is_err());
    assert!(!control.join("workspace.sqlite3").try_exists()?);
    Store::create(control, &owner, root)?;
    drop(owner);
    open(control)?;
    Ok(())
}

#[test]
fn workspace_creation_does_not_pair_a_new_database_with_orphaned_files() -> Result<()> {
    for name in [
        "workspace.sqlite3-wal",
        "workspace.sqlite3-shm",
        "workspace.sqlite3-journal",
        "confirmed",
    ] {
        let dir = empty_control()?;
        let control = dir.path();
        let owner = OwnerLock::acquire(control)?;
        let file = control.join(name);
        fs::write(&file, b"recovery material")?;
        let root = Facts::root(Id::new_v4(), "Workspace")?;
        assert!(Store::create(control, &owner, root).is_err());
        assert_eq!(fs::read(&file)?, b"recovery material");
        assert!(!control.join("workspace.sqlite3").try_exists()?, "{name}");
    }
    Ok(())
}

#[test]
fn failed_initialization_does_not_publish_a_workspace_or_overwrite_an_existing_one() -> Result<()> {
    let dir = empty_control()?;
    let control = dir.path();
    let owner = OwnerLock::acquire(control)?;
    let root = Facts::root(Id::new_v4(), "Workspace")?;
    let mut invalid = root.clone();
    invalid.home = Some(Id::new_v4()); // deferred foreign key fails on COMMIT
    assert!(Store::create(control, &owner, invalid).is_err());
    for name in [
        "workspace.sqlite3",
        "workspace.sqlite3-wal",
        "workspace.sqlite3-shm",
        "confirmed",
    ] {
        assert!(!control.join(name).try_exists()?, "{name}");
    }
    Store::create(control, &owner, root.clone())?;
    let data = fs::read(control.join("workspace.sqlite3"))?;
    let confirmed = fs::read(control.join("confirmed"))?;
    assert!(Store::create(control, &owner, root).is_err());
    assert_eq!(fs::read(control.join("workspace.sqlite3"))?, data);
    assert_eq!(fs::read(control.join("confirmed"))?, confirmed);
    drop(owner);
    open(control)?;
    Ok(())
}

fn seeded() -> Result<Fixture> {
    let tmp = empty_control()?;
    let home = Id::new_v4();
    Store::create(
        tmp.path(),
        &OwnerLock::acquire(tmp.path())?,
        Facts::root(home, "Demo")?,
    )?;
    let mut r = open(tmp.path())?;
    accept(
        &mut r,
        Action::Add {
            id: WORK,
            home,
            title: "Test".into(),
            requires: vec![],
        },
        Id::new_v4(),
    )?;
    Ok(tmp)
}

#[test]
fn a_second_owner_or_an_aliased_file_cannot_receive_writes() -> Result<()> {
    let tmp = seeded()?;
    let active = open(tmp.path())?;
    assert!(open(tmp.path()).is_err());
    active.store.check()?;
    drop(active);
    for name in ["confirmed", "workspace.sqlite3"] {
        let alias = tmp.path().join("extra-link");
        fs::hard_link(tmp.path().join(name), &alias)?;
        assert!(open(tmp.path()).is_err());
        fs::remove_file(alias)?;
    }
    open(tmp.path())?.store.check()?;
    Ok(())
}

#[test]
fn closed_sessions_and_revoked_grants_keep_their_original_attribution() -> Result<()> {
    use access::{Attribution, Grant, Right, Session, User};
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let base = r.store.head().clone();
    let snapshot = r.state.snapshot(base.clone());
    let [owner] = snapshot.users.as_slice() else {
        anyhow::bail!("expected one genesis owner")
    };
    assert!(r.state.is_manager(owner.id));
    let user = User {
        id: Id::new_v4(),
        name: "Pat".into(),
    };
    let mut grant = Grant {
        id: Id::new_v4(),
        issuer: owner.id,
        subject: access::Subject::User(user.id),
        scope: base.root,
        rights: [Right::Read, Right::Write].into(),
        parent: None,
        revoked: false,
    };
    let mut session = Session {
        id: Id::new_v4(),
        user: user.id,
        scope: base.root,
        verifier: digest(b"fixture credential"),
        closed: false,
        management: false,
    };
    let admin = |r: &mut Recovered, change| accept_admin(r, change, Id::new_v4());
    admin(&mut r, Change::User(user.clone()))?;
    admin(&mut r, Change::Grant(grant.clone()))?;
    admin(&mut r, Change::Session(session.clone()))?;
    let actor = Attribution {
        user: user.id,
        scope: base.root,
        session: Some(session.id),
        grant: Some(grant.id),
        input: "script".into(),
    };
    let action = || Action::Done { items: vec![WORK] };
    let done = accept_as(&mut r, action(), REQUEST, Some(actor.clone()))?;
    let noop = accept_as(&mut r, action(), Id::new_v4(), Some(actor))?;
    assert!(noop.commit.is_none());
    session.closed = true;
    let close = admin(&mut r, Change::Session(session.clone()))?;
    grant.revoked = true;
    let revoke = admin(&mut r, Change::Grant(grant.clone()))?;
    drop(r);

    let mut r = open(tmp.path())?;
    let snapshot = r.state.snapshot(r.store.head().clone());
    assert_eq!(snapshot.sessions, [session]);
    assert_eq!(snapshot.grants.len(), 2);
    assert!(snapshot.grants.contains(&grant));
    assert!(
        snapshot
            .grants
            .contains(&access::bootstrap(base.root, owner.id))
    );
    assert_eq!(r.store.receipt(REQUEST)?.unwrap().1, done);
    assert_eq!(r.store.receipt(noop.request_id)?.unwrap().1, noop);
    assert_eq!(
        r.store.audit(done.cursor.seq - 1, 2)?,
        [done, close.clone()]
    );
    assert_eq!(r.store.audit(close.cursor.seq, usize::MAX)?, [revoke]);
    assert!(r.store.audit(u64::MAX, 1)?.is_empty());
    assert!(r.store.audit(0, 0).is_err());
    assert_eq!(
        r.store.audit(0, usize::MAX)?.len() as u64,
        snapshot.cursor.seq
    );
    let changes = r.store.changes_since(&base, usize::MAX)?.unwrap();
    assert_eq!(changes.len(), 6);
    for (table, mutation) in [
        ("sessions", "UPDATE sessions SET management=1"),
        ("sessions", "UPDATE sessions SET closed=0"),
        ("sessions", "UPDATE sessions SET verifier=zeroblob(32)"),
        ("grants", "UPDATE grants SET revoked=0"),
        ("grants", "UPDATE grants SET rights='[\"read\"]'"),
        (
            "users",
            "UPDATE users SET name='Shadow' WHERE id NOT IN (SELECT user FROM local_binding)",
        ),
        (
            "digest",
            "UPDATE receipts SET result=CAST(replace(CAST(result AS TEXT),'script','forged') AS BLOB) WHERE commit_id IS NOT NULL",
        ),
    ] {
        let tx = r.store.db.transaction()?;
        tx.execute(mutation, [])?;
        let error = history::recover(&tx, &mut OpenTimings::default())
            .err()
            .expect("accepted corruption");
        assert!(error.to_string().contains(table), "{mutation}: {error:#}");
        tx.rollback()?;
    }
    Ok(())
}

#[test]
fn auditing_two_commits_does_not_scan_intervening_no_ops() -> Result<()> {
    use rusqlite::StatementStatus::VmStep;
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let done = accept(&mut r, Action::Done { items: vec![WORK] }, REQUEST)?;
    let measure = || -> Result<i32> {
        r.store.db.prepare_cached(AUDIT_SQL)?.reset_status(VmStep);
        let page = r.store.audit(0, 2)?;
        assert_eq!(page.len(), 2);
        assert_eq!(page[1], done);
        Ok(r.store.db.prepare_cached(AUDIT_SQL)?.get_status(VmStep))
    };
    let before = measure()?;
    // Isolate the SQL stage. Synthetic no-op rows exist only inside this
    // rolled-back transaction, with the accepted commits left unmodified.
    let tx = r.store.db.unchecked_transaction()?;
    tx.execute_batch(
        "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<4096)
         INSERT INTO receipts(request_id,request_hash,seq,commit_id,result)
         SELECT randomblob(16),hex(randomblob(32)),1,NULL,zeroblob(128) FROM n",
    )?;
    let after = measure()?;
    tx.rollback()?;
    eprintln!("audit VM steps for 0 vs 4096 extra no-op receipts: {before} vs {after}");
    assert!(before > 0 && after <= before * 2);
    Ok(())
}

fn interrupt(path: &Path, test: &str, phase: &str) -> Result<()> {
    let process = std::process::Command::new(std::env::current_exe()?)
        .args([format!("workspace::tests::{test}"), "--exact".into()])
        .env(PHASE, phase)
        .env(TARGET, path)
        .output()?;
    assert_eq!(process.status.code(), Some(73), "{process:?}");
    Ok(())
}

#[test]
fn interrupted_revocation_invalidates_a_delegation_only_after_commit() -> Result<()> {
    use access::{Grant, Right, RosterEdit, Subject, User};
    const PARENT: Id = Id::from_u128(63);
    const CHILD: Id = Id::from_u128(64);
    let [pat, lee] = [61, 62].map(Id::from_u128);
    let roster = |team, remove, add| {
        Change::Roster(RosterEdit {
            team,
            remove,
            add,
            session: None,
        })
    };
    let cut = |grant: &Grant| match grant.subject {
        Subject::Team(team) => roster(team, Some(pat), None),
        Subject::User(_) => Change::Grant(Grant {
            revoked: true,
            ..grant.clone()
        }),
    };
    let access = |change| Action::Access {
        change: Box::new(change),
    };
    if let Some(path) = std::env::var_os(TARGET) {
        let mut r = open(Path::new(&path))?;
        let change = cut(r.state.grant(PARENT).unwrap());
        accept_admin(&mut r, change, REQUEST)?;
        anyhow::bail!("did not reach interruption point");
    }
    for (phase, team_exit) in [
        ("before", false),
        ("after", false),
        ("before", true),
        ("after", true),
    ] {
        let tmp = seeded()?;
        let mut r = open(tmp.path())?;
        let owner = r.state.local_user().unwrap().id;
        for (id, name) in [(pat, "Pat"), (lee, "Lee")] {
            let user = User {
                id,
                name: name.into(),
            };
            accept_admin(&mut r, Change::User(user), Id::new_v4())?;
        }
        let session = access::Session {
            id: Id::new_v4(),
            user: pat,
            scope: r.store.head().root,
            verifier: digest(b"issuer"),
            closed: false,
            management: false,
        };
        accept_admin(&mut r, Change::Session(session.clone()), Id::new_v4())?;
        let subject = if team_exit {
            accept_admin(&mut r, roster(session.scope, None, Some(pat)), Id::new_v4())?;
            Subject::Team(session.scope)
        } else {
            Subject::User(pat)
        };
        for (id, issuer, subject, parent) in [
            (PARENT, owner, subject, None),
            (CHILD, pat, Subject::User(lee), Some(PARENT)),
        ] {
            let grant = Grant {
                id,
                issuer,
                subject,
                parent,
                scope: r.store.head().root,
                rights: [Right::Read, Right::Delegate].into(),
                revoked: false,
            };
            if parent.is_some() {
                let actor = access::Attribution {
                    user: pat,
                    session: Some(session.id),
                    scope: grant.scope,
                    grant: parent,
                    input: "cli".into(),
                };
                accept_as(
                    &mut r,
                    access(Change::Grant(grant)),
                    Id::new_v4(),
                    Some(actor),
                )?;
            } else {
                accept_admin(&mut r, Change::Grant(grant), Id::new_v4())?;
            }
        }
        let base = r.store.head().clone();
        drop(r);
        interrupt(
            tmp.path(),
            "interrupted_revocation_invalidates_a_delegation_only_after_commit",
            phase,
        )?;
        let r = open(tmp.path())?;
        let committed = phase == "after";
        assert_eq!(r.store.receipt(REQUEST)?.is_some(), committed);
        let parent = r.state.grant(PARENT).unwrap();
        assert_eq!(parent.revoked, committed && !team_exit);
        if team_exit {
            assert_eq!(r.state.holds(pat, parent), !committed);
        }
        let child = r.state.grant(CHILD).unwrap();
        // Only leaving the team ends this membership interval permanently.
        assert_eq!(child.revoked, committed && team_exit);
        assert_eq!(r.state.active(child), !committed);
        let page = r.store.changes_since(&base, 1)?.unwrap();
        if committed {
            assert_eq!(page[0].1, [cut(parent)]);
        } else {
            assert!(page.is_empty());
        }
    }
    Ok(())
}

#[test]
fn interrupt_on_both_sides_of_commit() -> Result<()> {
    if let Some(path) = std::env::var_os(TARGET) {
        let mut r = open(Path::new(&path))?;
        accept(&mut r, Action::Done { items: vec![WORK] }, REQUEST)?;
        anyhow::bail!("did not reach interruption point");
    }
    for phase in ["before", "after", "written", "synced", "confirmed"] {
        let tmp = seeded()?;
        interrupt(tmp.path(), "interrupt_on_both_sides_of_commit", phase)?;
        let mut r = open(tmp.path())?;
        let committed = phase != "before";
        assert_eq!(r.store.head().seq, if committed { 2 } else { 1 });
        assert_eq!(
            r.state.snapshot(r.store.head().clone()).events.len(),
            usize::from(committed)
        );
        let original = r.store.receipt(REQUEST)?;
        assert_eq!(original.is_some(), committed);
        if !committed {
            accept(&mut r, Action::Done { items: vec![WORK] }, REQUEST)?;
        }
        drop(r);
        let r = open(tmp.path())?;
        let reply = r.store.receipt(REQUEST)?.unwrap().1;
        assert_eq!(reply.completed, [WORK]);
        assert_eq!(reply.events.len(), 1);
        assert_eq!(
            reply.events,
            r.state.snapshot(r.store.head().clone()).events
        );
        assert_eq!(reply.cursor.seq, 2);
    }
    Ok(())
}

#[test]
fn sqlite_ok_is_insufficient_after_loss_of_a_confirmed_tail() -> Result<()> {
    if let Some(path) = std::env::var_os(TARGET) {
        let mut r = open(Path::new(&path))?;
        let home = r.store.head().root;
        let action = if std::env::var_os("MCB_TEST_NOOP").is_some() {
            Action::Remove {
                scope: home,
                item: WORK,
            }
        } else {
            Action::Done { items: vec![WORK] }
        };
        accept(&mut r, action, REQUEST)?;
        anyhow::bail!("did not reach interruption point");
    }
    for noop in [false, true] {
        for loss in ["absent", "empty", "prefix"] {
            let tmp = seeded()?;
            let dir = tmp.path();
            let mut cmd = std::process::Command::new(std::env::current_exe()?);
            if noop {
                cmd.env("MCB_TEST_NOOP", "1");
            }
            let status = cmd
                .args([
                    "--exact",
                    "workspace::tests::sqlite_ok_is_insufficient_after_loss_of_a_confirmed_tail",
                ])
                .env(PHASE, "confirmed")
                .env(TARGET, dir)
                .output()?;
            assert_eq!(status.status.code(), Some(73));
            let wal = dir.join("workspace.sqlite3-wal");
            let witness = fs::read(dir.join("confirmed"))?;
            fs::remove_file(dir.join("workspace.sqlite3-shm"))?;
            if loss == "absent" {
                fs::remove_file(&wal)?;
            } else {
                let length = if loss == "prefix" {
                    wal.metadata()?.len() - 100
                } else {
                    0
                };
                OpenOptions::new().write(true).open(&wal)?.set_len(length)?;
            }
            // A normal tool can checkpoint a consistent older prefix.
            let db = Connection::open(dir.join("workspace.sqlite3"))?;
            assert_eq!(
                db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
                "ok"
            );
            assert_eq!(
                db.query_row("SELECT head_seq FROM vault", [], |r| r.get::<_, i64>(0))?,
                1
            );
            drop(db);
            for _ in 0..2 {
                let err = open(dir).err().expect("silently rolled back");
                assert!(
                    err.to_string().contains("confirmed decisions"),
                    "{loss}: {err:#}"
                );
                assert_eq!(fs::read(dir.join("confirmed"))?, witness);
            }
        }
    }
    Ok(())
}

#[test]
fn never_bootstrap_confirmation_from_an_untrusted_root() -> Result<()> {
    let tmp = seeded()?;
    let path = tmp.path().join("confirmed");
    fs::remove_file(&path)?;
    assert!(open(tmp.path()).is_err());
    assert!(!path.exists());
    fs::write(&path, b"short")?;
    assert!(open(tmp.path()).is_err());
    fs::write(&path, [b'0'; 64])?;
    assert!(open(tmp.path()).is_err());
    Ok(())
}

#[test]
fn reject_tampering_including_missing_no_op() -> Result<()> {
    for (sql, reason) in [
        ("UPDATE vault SET contract=''", "unknown workspace contract"),
        ("UPDATE vault SET head_hash=''", "decision chain"),
        (
            "UPDATE commits SET parent_hash='corrupt' WHERE seq=1",
            "non-contiguous",
        ),
        (
            "UPDATE changes SET payload=CAST(replace(CAST(payload AS TEXT),'Test','Fake') AS BLOB) WHERE seq=1",
            "digest mismatch",
        ),
        (
            "UPDATE receipts SET request_hash=lower(hex(randomblob(32))) WHERE seq=1 AND commit_id IS NOT NULL",
            "digest mismatch",
        ),
        (
            "DELETE FROM receipts WHERE commit_id IS NULL",
            "decision chain",
        ),
        ("UPDATE work_items SET title='Forged'", "work"),
        ("DELETE FROM local_binding", "local_binding"),
        (
            "INSERT INTO roster SELECT root,user FROM vault,local_binding",
            "roster",
        ),
        ("CREATE INDEX unauthorized ON members(item)", "schema"),
    ] {
        let tmp = seeded()?;
        let mut r = open(tmp.path())?;
        let root = r.store.head().root;
        let no_op = accept(
            &mut r,
            Action::Remove {
                scope: root,
                item: WORK,
            },
            REQUEST,
        )?;
        assert_eq!(no_op.commit, None);
        drop(r);
        let r = open(tmp.path())?;
        assert_eq!(r.store.receipt(REQUEST)?.unwrap().1, no_op);
        drop(r);
        let db = Connection::open(tmp.path().join("workspace.sqlite3"))?;
        db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        db.execute_batch(sql)?;
        drop(db);
        let error = open(tmp.path()).err().expect("accepted corruption");
        assert!(error.to_string().contains(reason), "{sql}: {error:#}");
    }
    Ok(())
}

#[test]
fn external_edits_stay_invalid_after_a_clean_checkpoint() -> Result<()> {
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let db = Connection::open(tmp.path().join("workspace.sqlite3"))?;
    db.execute("UPDATE work_items SET title='Untracked'", [])?;
    let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| row.get(0))?;
    assert_eq!(busy, 0);
    let err = accept(&mut r, Action::Done { items: vec![WORK] }, REQUEST).unwrap_err();
    assert!(err.to_string().contains("out-of-band"), "{err:#}");
    assert_eq!(
        db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))?,
        0
    );
    drop((r, db));
    assert!(open(tmp.path()).is_err());
    Ok(())
}

#[test]
fn external_writer_invalidates_live_base() -> Result<()> {
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let db = Connection::open(tmp.path().join("workspace.sqlite3"))?;
    db.execute("UPDATE work_items SET title='Untracked'", [])?;
    let e = accept(&mut r, Action::Done { items: vec![WORK] }, REQUEST).unwrap_err();
    assert!(e.to_string().contains("out-of-band"));
    assert!(r.store.receipt(REQUEST).is_err());
    assert!(r.store.audit(0, 1).is_err());
    assert_eq!(
        db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))?,
        0
    );
    Ok(())
}

#[test]
fn a_detached_wal_or_shm_must_never_receive_an_acknowledged_decision() -> Result<()> {
    for suffix in ["wal", "shm"] {
        let tmp = seeded()?;
        let mut owner = open(tmp.path())?;
        let path = tmp.path().join(format!("workspace.sqlite3-{suffix}"));
        let other = tmp.path().join("detached");
        #[cfg(unix)]
        fs::rename(&path, &other)?;
        #[cfg(windows)]
        if let Err(err) = fs::rename(&path, &other) {
            // SQLite on Windows opens live sidecars without FILE_SHARE_DELETE.
            // An OS-level refusal also leaves the original files pinned.
            assert!(matches!(err.raw_os_error(), Some(5 | 32)));
            owner.store.check()?;
            continue;
        }
        fs::write(&path, [])?;
        let result = accept(&mut owner, Action::Done { items: vec![WORK] }, REQUEST);
        fs::remove_file(&path)?;
        fs::rename(&other, &path)?;
        assert!(
            result.is_err(),
            "accepted a write to a detached SQLite {suffix}"
        );
        drop(owner);
        assert!(open(tmp.path())?.store.receipt(REQUEST)?.is_none());
    }
    Ok(())
}

#[test]
fn mismatched_plan_cannot_skip_a_sequence_number() -> Result<()> {
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let head = r.store.head().clone();
    let mut req = Request {
        base: head.clone(),
        request_id: REQUEST,
        actions: vec![Action::Done { items: vec![WORK] }],
    };
    req.base.seq += 10;
    let mut plan = r.state.plan(&req, &BTreeMap::new(), None, 0)?;
    let e = r
        .store
        .commit(&head, &digest(b"test"), &mut plan)
        .err()
        .unwrap();
    assert!(e.to_string().contains("plan cursor"));
    drop(r);
    assert_eq!(*open(tmp.path())?.store.head(), head);
    Ok(())
}

#[test]
fn cursor_pages_survive_restart_and_preserve_typed_edits_events_and_detached_identity() -> Result<()>
{
    use Action::*;
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let base = r.store.head().clone();
    let other = Id::new_v4();
    let block = TimeBlock {
        start: "2026-12-19T08:59:59.000000001+08:00".parse()?,
        end: "2026-12-19T08:59:59.000000002+08:00".parse()?,
    };
    let due = "2026-12-19".parse()?;
    let mut expected = Vec::new();
    let mut detached = None;
    for action in [
        Inbox {
            id: WORK,
            present: true,
        },
        Inbox {
            id: WORK,
            present: false,
        },
        Edit {
            id: WORK,
            title: "Draft".into(),
        },
        Due {
            id: WORK,
            due: Some(due),
        },
        Schedule {
            id: WORK,
            block: Some(block),
        },
        Add {
            id: other,
            home: base.root,
            title: "Review".into(),
            requires: vec![WORK],
        },
        Done {
            items: vec![other, WORK],
        },
        Done { items: vec![WORK] },
        Reopen {
            items: vec![other, WORK],
        },
        Require {
            id: other,
            prerequisite: WORK,
            present: false,
        },
    ] {
        let cursor = r.store.head().clone();
        let result = accept(&mut r, action, Id::new_v4())?;
        let page = r.store.changes_since(&cursor, 1)?.unwrap();
        if result.commit.is_none() {
            assert!(page.is_empty());
        } else {
            assert_eq!(page.len(), 1);
            assert_eq!(page[0].0, result.cursor);
            if let [Change::RemovedRelation(relation)] = page[0].1.as_slice() {
                detached = Some(relation.id);
                assert_eq!((relation.source, relation.target), (other, WORK));
                assert!(expected.iter().any(|(_, changes): &(Cursor, Vec<Change>)| {
                    changes.contains(&Change::Relation(relation.clone()))
                }));
            }
            expected.extend(page);
        }
    }
    let snapshot = r.state.snapshot(r.store.head().clone());
    assert_eq!(expected.len(), 9);
    drop(r);
    let mut r = open(tmp.path())?;
    assert_eq!(r.state.snapshot(r.store.head().clone()), snapshot);
    let item = r.state.item(WORK).unwrap();
    assert_eq!((item.due, item.block), (Some(due), Some(block)));
    assert_eq!(snapshot.events.len(), 4);
    assert_eq!(snapshot.relations.len(), 0);
    assert_eq!(r.store.changes_since(&base, usize::MAX)?.unwrap(), expected);
    let mut cursor = base.clone();
    let mut replay = Vec::new();
    while cursor != *r.store.head() {
        let page = r.store.changes_since(&cursor, 2)?.unwrap();
        assert!((1..=2).contains(&page.len()));
        cursor = page.last().unwrap().0.clone();
        replay.extend(page);
    }
    assert_eq!(replay, expected);
    assert!(r.store.changes_since(&cursor, 1)?.unwrap().is_empty());
    assert!(r.store.changes_since(&base, 0).is_err());
    for bad in [
        Cursor {
            root: Id::new_v4(),
            ..base.clone()
        },
        Cursor {
            epoch: Id::new_v4(),
            ..base.clone()
        },
        Cursor {
            seq: cursor.seq + 1,
            ..base.clone()
        },
        Cursor {
            digest: "00".repeat(32),
            ..base.clone()
        },
        Cursor {
            digest: "00".repeat(32),
            ..cursor
        },
    ] {
        assert!(r.store.changes_since(&bad, 2)?.is_none());
    }
    let result = accept(
        &mut r,
        Add {
            id: detached.unwrap(),
            home: base.root,
            title: "ambiguous".into(),
            requires: vec![],
        },
        Id::new_v4(),
    );
    assert!(result.is_err());
    Ok(())
}

#[test]
fn cursor_catch_up_distinguishes_invalid_anchors_from_broken_history() -> Result<()> {
    for mutation in [
        "UPDATE changes SET payload=x'5b5d' WHERE seq=2",
        "DELETE FROM changes WHERE seq=2",
        "DELETE FROM receipts WHERE seq=2",
        "UPDATE commits SET parent_hash='' WHERE seq=2",
        "UPDATE commits SET digest=lower(hex(randomblob(32))) WHERE seq=1",
        "UPDATE receipts SET request_hash=lower(hex(randomblob(32))) WHERE seq=2",
    ] {
        let tmp = seeded()?;
        let mut r = open(tmp.path())?;
        let base = r.store.head().clone();
        accept(&mut r, Action::Done { items: vec![WORK] }, REQUEST)?;
        // Write via the same connection to bypass data_version, isolating the
        // page reader's own checks from the independent ownership guard.
        r.store.db.execute_batch(mutation)?;
        assert!(r.store.changes_since(&base, 1).is_err(), "{mutation}");
        assert!(
            r.store.recent_changes(1, CHANGE_PAGE_BYTES).is_err(),
            "{mutation}"
        );
        drop(r);
        assert!(open(tmp.path()).is_err(), "{mutation}");
    }
    Ok(())
}

#[test]
fn change_byte_limits_accept_exact_fits_and_never_split_a_commit() -> Result<()> {
    let contract: serde_json::Value = serde_json::from_str(include_str!("contract.json"))?;
    assert_eq!(contract["limits"]["change_batch_bytes"], CHANGE_BATCH_BYTES);
    assert_eq!(contract["limits"]["change_page_bytes"], CHANGE_PAGE_BYTES);

    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let base = r.store.head().clone();
    let done = accept(&mut r, Action::Done { items: vec![WORK] }, Id::new_v4())?;
    let reopen = accept(&mut r, Action::Reopen { items: vec![WORK] }, Id::new_v4())?;
    let batches = r.store.changes_since(&base, 2)?.unwrap();
    let first = &batches[0].1;
    let second = &batches[1].1;
    assert_eq!(first.len(), 2);
    let bytes = serde_json::to_vec(first)?;
    let size = bytes.len();
    let total = size + serde_json::to_vec(second)?.len();
    assert_eq!(history::encode_changes(first, size)?, bytes);
    assert!(history::encode_changes(first, size - 1).is_err());
    let page = |cursor: &Cursor, limit| {
        history::changes_since(&r.store.db, cursor, &reopen.cursor, 2, limit)
    };
    assert!(page(&base, size - 1).is_err());
    assert_eq!(page(&base, size)?.unwrap(), batches[..1]);
    assert_eq!(page(&base, total - 1)?.unwrap(), batches[..1]);
    assert_eq!(page(&done.cursor, total - size)?.unwrap(), batches[1..]);
    assert_eq!(page(&base, total)?.unwrap(), batches);
    // The recent page is bounded from the other end, including receipts.
    let newest = total - size + serde_json::to_vec(&reopen)?.len();
    let both = newest + size + serde_json::to_vec(&done)?.len();
    assert!(r.store.recent_changes(2, newest - 1)?.is_empty());
    assert_eq!(r.store.recent_changes(2, newest)?, batches[1..]);
    assert_eq!(r.store.recent_changes(2, both - 1)?, batches[1..]);
    assert_eq!(r.store.recent_changes(2, both)?, batches);
    assert_eq!(r.store.recent_changes(1, both)?, batches[1..]);
    Ok(())
}

#[test]
fn recent_changes_begin_after_restore_even_when_reopened() -> Result<()> {
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let base = r.store.head().clone();
    let mut plan = r.state.restore_plan(&base, None)?;
    r.store.restore_epoch(&base, &mut plan)?;
    r.state.apply(plan);
    assert!(r.store.recent_changes(32, CHANGE_PAGE_BYTES)?.is_empty());
    let done = accept(&mut r, Action::Done { items: vec![WORK] }, REQUEST)?;
    drop(r);
    let r = open(tmp.path())?;
    let page = r.store.recent_changes(32, CHANGE_PAGE_BYTES)?;
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].0, done.cursor);
    Ok(())
}

#[test]
fn mixed_creation_and_undo_recover_the_proposal_graph_and_retired_ids() -> Result<()> {
    use mcbtodo_domain::{
        Edit,
        planning::{
            DayPlan, PlanRow,
            PlanStatus::{Applied, Draft, Undone},
        },
    };
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let scope = r.store.head().root;
    let plan_id = Id::new_v4();
    let draft = Id::new_v4();
    let publish = Id::new_v4();
    let row = |id, edit| PlanRow {
        id,
        title: String::new(),
        selected: true,
        edit,
        before: String::new(),
        after: String::new(),
    };
    let record = |p: Proposal| Action::RecordPlan {
        record: Box::new(p),
    };
    let rename = |title: &str| Action::Edit {
        id: WORK,
        title: title.into(),
    };
    let mut p = Proposal {
        scope,
        seq: r.store.head().seq + 1,
        timezone: "UTC".into(),
        plan: DayPlan {
            basis: None,
            id: plan_id,
            source: "review".into(),
            status: Draft,
            proof: String::new(),
            rows: vec![
                row(
                    publish,
                    Edit::Create {
                        key: "ship".into(),
                        title: "Ship".into(),
                        requires: vec!["@draft".into()],
                    },
                ),
                row(
                    WORK,
                    Edit::Rename {
                        target: WORK.to_string(),
                        revision: None,
                        title: "Review".into(),
                    },
                ),
                row(
                    draft,
                    Edit::Create {
                        key: "draft".into(),
                        title: "Draft".into(),
                        requires: vec![WORK.to_string()],
                    },
                ),
            ],
            conflicts: vec![],
            issues: vec![],
        },
        undo: vec![],
        revisions: BTreeMap::new(),
        edges: vec![],
        approved: None,
    };
    accept(&mut r, record(p.clone()), Id::new_v4())?;
    assert_eq!(r.state.items().count(), 1);
    p.plan.status = Applied;
    p.seq += 1;
    p.undo.push(rename("Test"));
    let add = |id, title: &str, requires| Action::Add {
        id,
        home: scope,
        title: title.into(),
        requires,
    };
    let created = accept_batch(
        &mut r,
        vec![
            add(publish, "Ship", vec![draft]),
            rename("Review"),
            add(draft, "Draft", vec![WORK]),
            record(p),
        ],
        Id::new_v4(),
        None,
    )?;
    let applied = r.state.proposal(plan_id).unwrap().clone();
    assert_eq!(applied.plan.status, Applied);
    assert_eq!(applied.edges.len(), 2);
    assert_eq!(applied.revisions[&WORK], 2);
    assert_eq!(r.state.item(WORK).unwrap().title, "Review");
    drop(r);
    let mut r = open(tmp.path())?;
    assert_eq!(r.state.proposal(plan_id), Some(&applied));
    r.state.preview_undo(r.store.head(), &applied)?;
    let mut inverse = applied.clone();
    inverse.plan.status = Undone;
    inverse.seq += 1;
    let mut actions = std::mem::take(&mut inverse.undo);
    actions.push(record(inverse));
    let undo = accept_batch(&mut r, actions, Id::new_v4(), None)?;
    let head = undo.cursor;
    let expected = r.state.snapshot(head.clone());
    assert_eq!(expected.proposals[0].plan.status, Undone);
    assert_eq!(expected.items.len(), 1);
    assert_eq!(expected.items[0].title, "Test");
    assert!(expected.relations.is_empty());
    drop(r);
    let mut r = open(tmp.path())?;
    assert_eq!(r.state.snapshot(r.store.head().clone()), expected);
    let page = r.store.changes_since(&created.cursor, 1)?.unwrap();
    assert_eq!(page[0].0, head);
    let removed: Vec<_> = page[0]
        .1
        .iter()
        .filter_map(|change| match change {
            Change::RemovedItem(w) => Some(w.id),
            Change::RemovedRelation(edge) => Some(edge.id),
            _ => None,
        })
        .collect();
    assert_eq!(removed.len(), 4);
    assert!(removed.contains(&draft) && removed.contains(&publish));
    for id in removed {
        assert!(accept(&mut r, add(id, "Reuse", vec![]), Id::new_v4()).is_err());
    }
    assert_eq!(r.store.head(), &head);
    assert_eq!(r.store.receipt(created.request_id)?.unwrap().1, created);
    Ok(())
}

#[test]
fn interrupted_handoff_retires_only_the_departing_manager_credentials() -> Result<()> {
    use access::{Grant, Right, Session, Subject, User};
    let [to, outgoing, incoming, ordinary] = [88, 89, 90, 91].map(Id::from_u128);
    if let Some(path) = std::env::var_os(TARGET) {
        let mut r = open(Path::new(&path))?;
        let from = r.state.local_user().unwrap().id;
        let mut grant = r.state.management_grant(from).unwrap().clone();
        grant.revoked = true;
        accept_admin(&mut r, Change::Grant(grant), REQUEST)?;
        anyhow::bail!("did not reach interruption point");
    }
    for phase in ["before", "after", "written", "synced", "confirmed"] {
        let tmp = seeded()?;
        let mut r = open(tmp.path())?;
        let from = r.state.local_user().unwrap().id;
        let scope = r.store.head().root;
        accept_admin(
            &mut r,
            Change::User(User {
                id: to,
                name: "next".into(),
            }),
            Id::new_v4(),
        )?;
        accept_admin(
            &mut r,
            Change::Grant(Grant {
                id: Id::new_v4(),
                issuer: from,
                scope,
                subject: Subject::User(to),
                rights: [Right::Manage].into(),
                parent: None,
                revoked: false,
            }),
            Id::new_v4(),
        )?;
        for (id, user, management) in [
            (outgoing, from, true),
            (incoming, to, true),
            (ordinary, from, false),
        ] {
            accept_admin(
                &mut r,
                Change::Session(Session {
                    id,
                    user,
                    scope,
                    management,
                    closed: false,
                    verifier: digest(id.as_bytes()),
                }),
                Id::new_v4(),
            )?;
        }
        drop(r);
        interrupt(
            tmp.path(),
            "interrupted_handoff_retires_only_the_departing_manager_credentials",
            phase,
        )?;
        let r = open(tmp.path())?;
        let committed = phase != "before";
        assert_eq!(r.store.receipt(REQUEST)?.is_some(), committed);
        assert_eq!(r.state.is_manager(from), !committed);
        assert!(r.state.is_manager(to));
        assert_eq!(
            r.state.local_user().map(|u| u.id),
            (!committed).then_some(from)
        );
        assert_eq!(r.state.session(outgoing).unwrap().closed, committed);
        assert!(!r.state.session(incoming).unwrap().closed);
        assert!(!r.state.session(ordinary).unwrap().closed);
        assert!(!r.state.session(ordinary).unwrap().management);
    }
    Ok(())
}

#[test]
fn segments_preserve_single_slot_history_across_restart_and_completion() -> Result<()> {
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let first = TimeBlock {
        start: "2026-12-19T08:59:59.000000001+08:00".parse()?,
        end: "2026-12-19T09:59:59.000000002+08:00".parse()?,
    };
    let second = TimeBlock {
        start: "2026-12-21T23:30:00+08:00".parse()?,
        end: "2026-12-22T01:30:00+08:00".parse()?,
    };
    accept(
        &mut r,
        Action::Schedule {
            id: WORK,
            block: Some(first),
        },
        REQUEST,
    )?;
    let old = r.store.head().clone();
    let original = r.state.item(WORK).unwrap().clone();
    assert!(
        serde_json::to_value(&original)?
            .get("extra_blocks")
            .is_none()
    );
    drop(r);
    let mut r = open(tmp.path())?;
    assert_eq!(r.state.item(WORK), Some(&original));
    let write = accept(
        &mut r,
        Action::Segments {
            id: WORK,
            blocks: vec![first, second],
        },
        Id::new_v4(),
    )?;
    accept(&mut r, Action::Done { items: vec![WORK] }, Id::new_v4())?;
    let before = r.state.snapshot(r.store.head().clone());
    drop(r);
    let r = open(tmp.path())?;
    assert_eq!(r.state.snapshot(r.store.head().clone()), before);
    assert_eq!(
        r.state.item(WORK).unwrap().blocks().collect::<Vec<_>>(),
        [first, second]
    );
    assert_eq!(
        r.store.receipt(write.request_id)?.map(|(_, r)| r),
        Some(write)
    );
    assert_eq!(r.store.changes_since(&old, 2)?.unwrap().len(), 2);
    Ok(())
}
