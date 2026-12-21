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
