//! Original synthetic decisions from Phase 4 (0848c08) and Vault (a9a46a0).
//! Each file begins with [contract, cursor, seal] from the old backup. Every
//! subsequent line is [request_hash, result, payload] ordered by receipt
//! position, including [] for a no-op. Preserve the old hashes verbatim.
//! Rebuild the typed rows here instead of shipping database images.
use super::*;
use mcbtodo_domain::planning::PlanStatus;

const PHASE: &str = include_str!("phase4.jsonl");
const VAULT: &str = include_str!("vault.jsonl");

struct Preview {
    source: String,
    head: Cursor,
    seal: String,
    decisions: Vec<(String, Receipt, Vec<Change>)>,
}

impl Preview {
    fn read(fixture: &str) -> Result<Self> {
        let mut lines = fixture.lines();
        let (source, head, seal) = serde_json::from_str(lines.next().unwrap())?;
        let decisions = lines
            .map(|line| {
                let record = serde_json::from_str(line)?;
                assert_eq!(serde_json::to_string(&record)?, line);
                Ok(record)
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            source,
            head,
            seal,
            decisions,
        })
    }

    fn stage(&self, control: &Path, owner: &OwnerLock, backup: bool) -> Result<()> {
        let path = control.join("workspace.sqlite3");
        private_options().write(true).create_new(true).open(&path)?;
        let mut db = Connection::open(&path)?;
        db.pragma_update(None, "journal_mode", if backup { "DELETE" } else { "WAL" })?;
        let tx = db.transaction()?;
        install(&tx)?;
        if self.source == LOCAL_RELATIONS_SOURCE {
            tx.execute_batch("DROP TABLE citations")?;
        }
        let mut parent = "";
        for (hash, receipt, changes) in &self.decisions {
            for change in changes {
                rows::write(&tx, change)?;
            }
            if receipt.request_id.is_nil() {
                let user = receipt.created[1];
                rows::write(&tx, &Change::Grant(access::bootstrap(self.head.root, user)))?;
                tx.execute("INSERT INTO local_binding VALUES(1,?1)", [user.as_bytes()])?;
            }
            Decision {
                payload: encode_changes(changes, CHANGE_BATCH_BYTES)?,
                result: serde_json::to_vec(receipt)?,
                seal: String::new(),
            }
            .append(&tx, parent, hash, receipt)?;
            parent = &receipt.cursor.digest;
        }
        tx.execute(
            "INSERT INTO vault VALUES(1,?1,?2,?3,?4,?5,?6)",
            params![
                self.head.root.as_bytes(),
                self.head.epoch.as_bytes(),
                self.source,
                i64::try_from(self.head.seq)?,
                self.head.digest,
                self.seal
            ],
        )?;
        tx.commit()?;
        assert!(inspect(&db).is_err());
        db.close().map_err(|(_, e)| e)?;
        if !backup {
            Confirmation::install(control, owner, self.decisions.len() as u64, &self.seal)?;
        }
        Ok(())
    }

    fn convert(&self, control: &Path, backup: bool) -> Result<Recovered> {
        let owner = OwnerLock::acquire(control)?;
        self.stage(control, &owner, backup)?;
        if backup {
            let (head, seal) =
                Store::upgrade_backup(control, &owner, &self.source, &self.head, &self.seal)?;
            assert_ne!(head.digest, self.head.digest);
            assert_ne!(seal, self.seal);
        } else {
            assert_eq!(
                Store::upgrade_copy(control, &owner, None, &self.source)?,
                self.head
            );
        }
        let opened = Store::open(control, owner)?;
        let mut after = self.head.clone();
        after.digest.clone_from(&opened.store.head().digest);
        assert_eq!(opened.store.head(), &after);
        assert_ne!(after.digest, self.head.digest);
        for (hash, old, changes) in &self.decisions {
            // Genesis uses the reserved nil identity, which the public receipt API rejects.
            let (intent, result): (String, Vec<u8>) = opened.store.db.query_row(
                "SELECT request_hash,result FROM receipts WHERE request_id=?1",
                [old.request_id.as_bytes()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            let mut receipt: Receipt = serde_json::from_slice(&result)?;
            assert_eq!(intent, *hash);
            assert_ne!(receipt.cursor.digest, old.cursor.digest);
            receipt.cursor.digest.clone_from(&old.cursor.digest);
            assert_eq!(&receipt, old);
            if receipt.commit.is_some() {
                let payload: Vec<u8> = opened.store.db.query_row(
                    "SELECT payload FROM changes WHERE seq=?1",
                    [i64::try_from(receipt.cursor.seq)?],
                    |r| r.get(0),
                )?;
                assert_eq!(payload, serde_json::to_vec(changes)?);
            }
        }
        assert_eq!(opened.revisions.len(), 2);
        Ok(opened)
    }
}

#[test]
fn phase_history_keeps_every_interval_and_approval_after_shrinking_to_one() -> Result<()> {
    let preview = Preview::read(PHASE)?;
    assert_eq!(preview.source, LOCAL_RELATIONS_SOURCE);
    for backup in [false, true] {
        let dir = empty_control()?;
        let r = preview.convert(dir.path(), backup)?;
        let id = Id::from_u128(1);
        let item = r.state.item(id).unwrap();
        assert_eq!(item.blocks().count(), 1);
        let (_, shrink) = r.store.receipt(Id::from_u128(1009))?.unwrap();
        let Some(access::Effect::Direct {
            previous: Previous::Segments(before),
            ..
        }) = shrink.effect
        else {
            panic!("missing segment inverse");
        };
        assert_eq!(before.len(), 2);
        assert_eq!(Some(before[0]), item.block);
        let applied = r.state.proposal(Id::from_u128(13)).unwrap();
        assert_eq!(applied.plan.status, PlanStatus::Applied);
        assert_eq!(
            applied.plan.basis.as_deref(),
            r.state.note_basis(preview.head.root).as_ref()
        );
        assert_eq!(applied.undo, [Action::Segments { id, blocks: before }]);
        r.state.preview_undo(r.store.head(), applied)?;
    }
    Ok(())
}

#[test]
fn vault_history_keeps_the_external_version_and_revoked_citation_grant() -> Result<()> {
    let preview = Preview::read(VAULT)?;
    assert_eq!(preview.source, CITATIONS_SOURCE);
    for backup in [false, true] {
        let dir = empty_control()?;
        let r = preview.convert(dir.path(), backup)?;
        let grant = r.state.grant(Id::from_u128(6)).unwrap();
        assert!(grant.revoked && grant.rights.contains(&access::Right::Citations));
        let citation = r
            .state
            .relations()
            .find(|row| row.kind == RelationKind::Cites)
            .unwrap();
        assert!(r.state.collects(preview.head.root, citation.id));
        let binding = citation.binding.as_ref().unwrap();
        assert_eq!(binding.vault, Id::from_u128(9));
        assert_eq!(binding.epoch, Id::from_u128(10));
        assert_eq!(binding.pin.as_ref().unwrap(), &"a".repeat(64));
    }
    Ok(())
}

#[test]
fn imports_reject_unknown_and_cross_branch_payloads_even_when_the_head_is_single() -> Result<()> {
    let phase = Preview::read(PHASE)?;
    let vault = Preview::read(VAULT)?;
    for (history, source, keys) in [
        (&phase, CITATIONS_SOURCE, &[1006, 1009, 1012, 1013][..]),
        (&vault, LOCAL_RELATIONS_SOURCE, &[1007, 1008][..]),
        (&vault, PRIVATE_CITATIONS_SOURCE, &[1007][..]),
    ] {
        for key in keys {
            let (_, receipt, changes) = history
                .decisions
                .iter()
                .find(|(_, receipt, _)| receipt.request_id == Id::from_u128(*key))
                .unwrap();
            assert!(check_source_features(source, receipt, changes).is_err());
        }
    }
    let dir = empty_control()?;
    let control = dir.path();
    let owner = OwnerLock::acquire(control)?;
    vault.stage(control, &owner, false)?;
    let unknown = format!("{}0000", &CITATIONS_SOURCE[..60]);
    for source in [
        &unknown[..],
        PRIVATE_CITATIONS_SOURCE,
        LOCAL_RELATIONS_SOURCE,
    ] {
        assert!(Store::upgrade_copy(control, &owner, None, source).is_err());
        let db = Connection::open(control.join("workspace.sqlite3"))?;
        assert_eq!(
            inspect_head(&db, CITATIONS_SOURCE)?,
            (vault.head.clone(), vault.seal.clone())
        );
    }
    assert!(!supports_backup_upgrade(&unknown));
    assert!(!supports_backup_upgrade(UPGRADE_SOURCE));
    assert!(!supports_backup_upgrade(contract()));
    Ok(())
}
