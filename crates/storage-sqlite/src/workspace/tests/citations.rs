use super::*;

fn binding(kind: TargetKind) -> Binding {
    Binding {
        vault: Id::from_u128(101),
        epoch: Id::from_u128(102),
        kind,
        pin: None,
    }
}

fn cite(id: Id) -> Action {
    Action::Cite {
        id,
        item: WORK,
        target: Id::from_u128(103),
        binding: binding(TargetKind::Resource),
    }
}

#[test]
fn citations_replay_moves_replacement_and_removal_without_remote_rows() -> Result<()> {
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let before = r.store.head().clone();
    let [old, new, scope, other] = [1, 2, 3, 4].map(Id::from_u128);
    accept_batch(
        &mut r,
        vec![
            cite(old),
            Action::Scope {
                id: scope,
                home: before.root,
                name: "review".into(),
                project: None,
            },
            Action::Cite {
                id: other,
                item: scope,
                target: scope,
                binding: binding(TargetKind::Scope),
            },
        ],
        REQUEST,
        None,
    )?;
    accept(
        &mut r,
        Action::Move {
            id: WORK,
            home: scope,
        },
        Id::new_v4(),
    )?;
    let moved = r.state.relations().find(|r| r.id == old).unwrap().clone();
    assert_eq!((moved.rev, moved.home), (2, scope));
    let pin = Some(digest(b"source version"));
    let replace = accept(
        &mut r,
        Action::ReplaceCitation {
            id: old,
            replacement: new,
            target: moved.target,
            binding: Binding {
                pin,
                ..binding(TargetKind::Resource)
            },
        },
        Id::new_v4(),
    )?;
    let expected = r.state.snapshot(r.store.head().clone());
    assert!(expected.resources.is_empty());
    drop(r);
    let mut r = open(tmp.path())?;
    assert_eq!(r.state.snapshot(r.store.head().clone()), expected);
    assert_eq!(r.store.receipt(replace.request_id)?.unwrap().1, replace);
    let page = r.store.changes_since(&before, 3)?.unwrap();
    assert_eq!(page.len(), 3);
    assert!(
        matches!(&page[2].1[..], [Change::RemovedRelation(prior), Change::Relation(next)]
        if prior == &moved && next.id == new && next.binding.as_ref().unwrap().pin.is_some())
    );
    accept(&mut r, Action::Unlink { id: new }, Id::new_v4())?;
    drop(r);
    let r = open(tmp.path())?;
    assert_eq!(
        r.state.relations().map(|r| r.id).collect::<Vec<_>>(),
        [other]
    );
    assert!(r.revisions.is_empty());
    Ok(())
}

#[test]
fn citation_corruption_cannot_disappear_behind_a_good_foreign_key_check() -> Result<()> {
    for mutation in [
        "UPDATE citations SET target=randomblob(16)",
        "UPDATE citations SET epoch=randomblob(16)",
        "UPDATE citations SET vault=randomblob(16)",
        "UPDATE citations SET target_kind='work_item'",
        "UPDATE citations SET pin=lower(hex(randomblob(32)))",
        "DELETE FROM citations",
        "DROP TABLE citations",
    ] {
        let tmp = seeded()?;
        let mut r = open(tmp.path())?;
        accept(&mut r, cite(Id::new_v4()), REQUEST)?;
        r.store.db.execute_batch(mutation)?;
        drop(r);
        assert!(open(tmp.path()).is_err(), "accepted {mutation}");
    }
    Ok(())
}

#[test]
fn failed_replacement_leaves_no_partial_decision() -> Result<()> {
    let tmp = seeded()?;
    let mut r = open(tmp.path())?;
    let id = Id::new_v4();
    accept(&mut r, cite(id), REQUEST)?;
    let before = r.state.snapshot(r.store.head().clone());
    r.store.db.execute_batch("CREATE TEMP TRIGGER interrupt BEFORE INSERT ON citations BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;")?;
    let key = Id::new_v4();
    let change = Action::ReplaceCitation {
        id,
        replacement: Id::new_v4(),
        target: Id::from_u128(110),
        binding: binding(TargetKind::WorkItem),
    };
    let failure = accept(&mut r, change.clone(), key).unwrap_err();
    assert!(format!("{failure:#}").contains("simulated failure"));
    drop(r);
    let mut r = open(tmp.path())?;
    assert_eq!(r.state.snapshot(r.store.head().clone()), before);
    assert!(r.store.receipt(key)?.is_none());
    accept(&mut r, change, key)?;
    drop(r);
    let r = open(tmp.path())?;
    assert_eq!(r.state.relations().count(), 1);
    assert_eq!(
        r.state.relations().next().unwrap().target,
        Id::from_u128(110)
    );
    Ok(())
}
