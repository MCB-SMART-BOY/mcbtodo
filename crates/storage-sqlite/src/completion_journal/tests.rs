use super::*;

#[test]
fn orphan_sidecars_never_create_a_completion_database() -> Result<()> {
    for kind in ["wal", "shm", "journal"] {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let side = root.join(format!("{DATABASE}-{kind}"));
        fs::write(&side, b"preserve for recovery")?;
        assert!(CompletionJournal::open(&root, true).is_err(), "{kind}");
        assert!(!root.join(DATABASE).try_exists()?, "{kind}");
        assert!(CompletionJournal::open(&root, false).is_err(), "{kind}");
        assert!(CompletionJournal::open_for_recovery(&root).is_err());
        assert_eq!(fs::read(&side)?, b"preserve for recovery");
        assert_eq!(fs::read_dir(&root)?.count(), 1);
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn rejected_sqlite_open_leaves_no_completion_shell() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let alias = root.join("alias");
    std::os::unix::fs::symlink(&root, &alias)?;
    // File creation succeeds through the alias but SQLITE_OPEN_NOFOLLOW rejects it.
    assert!(CompletionJournal::open(&alias, true).is_err());
    assert!(!root.join(DATABASE).try_exists()?);
    assert!(CompletionJournal::open(&root, false)?.is_none());
    let ledger = CompletionJournal::open(&root, true)?.unwrap().ledger_id()?;
    let saved = fs::read(root.join(DATABASE))?;
    assert!(CompletionJournal::open(&alias, true).is_err());
    assert_eq!(fs::read(root.join(DATABASE))?, saved);
    assert_eq!(
        CompletionJournal::open_for_recovery(&root)?.ledger_id()?,
        ledger
    );
    Ok(())
}

#[test]
fn completion_preview_commits_only_on_the_disposable_copy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let path = root.join(DATABASE);
    let journal = CompletionJournal::open(&root, true)?.unwrap();
    journal.0.execute_batch("DROP TABLE completion_ledger")?;
    drop(journal);
    let rollback = root.join(format!("{DATABASE}-journal"));
    let before = (fs::read(&path)?, fs::read(&rollback)?);
    let report = CompletionJournal::upgrade(&root, false, |_| unreachable!())?;
    assert!(report.requires_upgrade && !report.applied);
    assert_eq!((fs::read(&path)?, fs::read(&rollback)?), before);
    assert!(CompletionJournal::open_for_recovery(&root).is_err());
    assert!(CompletionJournal::upgrade(&root, true, |_| unreachable!())?.applied);
    CompletionJournal::open_for_recovery(&root)?;
    Ok(())
}

#[test]
fn upgrading_a_native_v2_database_preserves_its_cursor_and_unknown_origin() -> Result<()> {
    // Create the old six-column table directly. Removing columns from a current
    // database would leave a ledger, which did not exist at the time.
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let path = root.join(DATABASE);
    let old = Connection::open(&path)?;
    old.execute_batch(
        "CREATE TABLE work_unit_completions (
            sequence INTEGER PRIMARY KEY,
            event TEXT NOT NULL,
            before_digest TEXT NOT NULL,
            after_digest TEXT NOT NULL,
            pending INTEGER NOT NULL CHECK (pending IN (0, 1)),
            origin_device_id TEXT
         ) STRICT;
         CREATE UNIQUE INDEX one_pending_completion
             ON work_unit_completions(pending) WHERE pending = 1;
         PRAGMA user_version = 2;",
    )?;
    old.pragma_update(None, "application_id", APPLICATION_ID)?;
    let before = "a".repeat(64);
    let after = "b".repeat(64);
    let device = Id::from_u128(12);
    let event = |id| WorkUnitCompleted {
        event_id: Id::from_u128(id),
        project_id: Id::from_u128(1),
        parent_task_id: Id::from_u128(2),
        work_unit_id: Id::from_u128(id + 10),
        occurred_at: chrono::DateTime::UNIX_EPOCH,
        previous_status: mcbtodo_domain::WorkUnitStatus::Todo,
        evidence: Vec::new(),
    };
    for (seq, pending, origin) in [(7, false, Some(device.to_string())), (9, true, None)] {
        old.execute(
            "INSERT INTO work_unit_completions VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                seq,
                serde_json::to_string(&event(seq as u128))?,
                before,
                after,
                pending,
                origin
            ],
        )?;
    }
    drop(old);
    let original = fs::read(&path)?;
    let validate = |p: PendingCompletion| {
        assert_eq!(p.event, event(9));
        assert_eq!(p.before, before);
        assert_eq!(p.after, after);
        Ok(())
    };
    let preview = CompletionJournal::upgrade(&root, false, validate)?;
    assert_eq!((preview.source_version, preview.target_version), (2, 3));
    assert!(preview.requires_upgrade && !preview.applied);
    assert_eq!(fs::read(&path)?, original);
    assert!(
        CompletionJournal::upgrade(&root, true, |_| anyhow::bail!("changed document")).is_err()
    );
    assert_eq!(fs::read(&path)?, original);

    assert!(CompletionJournal::upgrade(&root, true, validate)?.applied);
    let journal = CompletionJournal::open_for_recovery(&root)?;
    let ledger = journal.ledger_id()?;
    assert_eq!(journal.watermark()?, 7);
    let rows = journal.page(0, true)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].sequence, 7);
    assert_eq!(rows[0].event, event(7));
    assert_eq!(rows[0].observed_revision, before);
    assert_eq!(rows[0].origin_device_id, Some(device));
    journal.commit()?;
    drop(journal);

    assert!(!CompletionJournal::upgrade(&root, true, |_| unreachable!())?.applied);
    let reopened = CompletionJournal::open_for_recovery(&root)?;
    assert_eq!(reopened.ledger_id()?, ledger);
    assert_eq!(reopened.watermark()?, 9);
    let tail = reopened.page(7, true)?;
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0].sequence, 9);
    assert_eq!(tail[0].event, event(9));
    assert_eq!(tail[0].origin_device_id, None);
    assert!(reopened.page(9, false)?.is_empty());
    Ok(())
}
