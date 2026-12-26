use super::*;

fn remote() -> Binding {
    Binding {
        vault: id(100),
        epoch: id(101),
        kind: TargetKind::Resource,
        pin: None,
    }
}

fn cite(key: u128, source: Id, target: Id, binding: Binding) -> Action {
    Cite {
        id: id(key),
        item: source,
        target,
        binding,
    }
}

#[test]
fn the_wire_requires_an_explicit_pin_choice_and_cannot_qualify_prerequisites() {
    let mut binding = serde_json::to_value(remote()).unwrap();
    assert_eq!(binding.get("pin"), Some(&serde_json::Value::Null));
    assert_eq!(
        serde_json::from_value::<Binding>(binding.clone()).unwrap(),
        remote()
    );
    binding.as_object_mut().unwrap().remove("pin");
    assert!(serde_json::from_value::<Binding>(binding).is_err());

    let mut dependency = serde_json::to_value(edge(2, 3, true)).unwrap();
    dependency["binding"] = serde_json::to_value(remote()).unwrap();
    assert!(serde_json::from_value::<Action>(dependency).is_err());
    let internal = ReplaceCitation {
        id: id(3),
        replacement: id(4),
        target: id(42),
        binding: remote(),
    };
    assert!(serde_json::from_value::<Action>(serde_json::to_value(internal).unwrap()).is_err());
}

#[test]
fn remote_uuid_is_not_a_local_endpoint_or_a_prerequisite() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![scope(5, ROOT), add(2, &[])])?;
    let local = f.edit(vec![add(3, &[])])?;
    let receipt = f.edit(vec![
        cite(
            6,
            id(2),
            id(3),
            Binding {
                kind: TargetKind::WorkItem,
                ..remote()
            },
        ),
        cite(
            7,
            id(5),
            id(5),
            Binding {
                kind: TargetKind::Scope,
                ..remote()
            },
        ),
        cite(8, ROOT, id(900), remote()),
    ])?;
    assert_eq!(receipt.created, [id(6), id(7), id(8)]);
    assert_eq!(f.state.resources().count(), 0);
    assert_eq!(f.state.scope_notes(ROOT).count(), 0);
    assert!(f.state.ready(id(2)));
    assert_eq!(f.state.facts.relations[&id(7)].home, id(5));
    f.undo(&local)?;
    assert!(f.state.item(id(3)).is_none());
    f.edit(vec![Move {
        id: id(2),
        home: id(5),
    }])?;
    let moved = &f.state.facts.relations[&id(6)];
    assert_eq!((moved.rev, moved.home, moved.target), (2, id(5), id(3)));
    assert_eq!(moved.binding.as_ref().unwrap().kind, TargetKind::WorkItem);
    check_derived_state(&f)
}

#[test]
fn moving_a_source_cannot_silently_publish_or_reactivate_a_collection() -> Valid<()> {
    let mut f = Fixture::new();
    let child = id(5);
    let item = id(3);
    let work = id(2);
    let collect = |scope| Collect { scope, item };
    let remove = |scope| Remove { scope, item };
    let movement = Move {
        id: work,
        home: child,
    };
    f.edit(vec![
        scope(5, ROOT),
        add(2, &[]),
        cite(3, work, id(42), remote()),
        collect(ROOT),
    ])?;
    assert!(f.edit(vec![movement.clone()]).is_err());
    f.edit(vec![remove(ROOT), collect(child)])?;
    assert!(f.edit(vec![movement.clone()]).is_err());
    f.edit(vec![remove(child)])?;
    assert!(f.edit(vec![movement.clone(), collect(child)]).is_err());
    f.edit(vec![collect(ROOT)])?;
    f.edit(vec![movement, remove(ROOT)])?;
    assert!(!f.state.collects(ROOT, item));
    assert!(!f.state.collects(child, item));
    assert_eq!(f.state.facts.relations[&item].home, child);
    f.edit(vec![collect(child)])?;
    assert!(f.state.collects(child, item));
    check_derived_state(&f)
}

#[test]
fn invalid_and_duplicate_bindings_fail_without_replacing_a_live_edge() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[]), cite(3, id(2), id(42), remote())])?;
    let before = f.state.snapshot(f.head.clone());
    for invalid in [
        cite(0, ROOT, id(42), remote()),
        cite(2, ROOT, id(42), remote()),
        cite(4, id(3), id(42), remote()),
        cite(4, ROOT, Id::nil(), remote()),
        cite(
            4,
            ROOT,
            id(42),
            Binding {
                vault: ROOT,
                ..remote()
            },
        ),
        cite(
            4,
            ROOT,
            id(42),
            Binding {
                vault: Id::nil(),
                ..remote()
            },
        ),
        cite(
            4,
            ROOT,
            id(42),
            Binding {
                epoch: Id::nil(),
                ..remote()
            },
        ),
        cite(
            4,
            ROOT,
            id(42),
            Binding {
                pin: Some("a".repeat(63)),
                ..remote()
            },
        ),
        cite(
            4,
            ROOT,
            id(42),
            Binding {
                pin: Some("A".repeat(64)),
                ..remote()
            },
        ),
        cite(
            4,
            ROOT,
            id(42),
            Binding {
                pin: Some("g".repeat(64)),
                ..remote()
            },
        ),
        cite(
            4,
            id(2),
            id(42),
            Binding {
                pin: Some("ef".repeat(32)),
                ..remote()
            },
        ),
    ] {
        assert!(f.edit(vec![invalid]).is_err());
        assert_eq!(f.state.snapshot(f.head.clone()), before);
    }
    f.edit(vec![Collect {
        scope: ROOT,
        item: id(3),
    }])?;
    assert!(f.edit(vec![Unlink { id: id(3) }]).is_err());
    f.edit(vec![Remove {
        scope: ROOT,
        item: id(3),
    }])?;
    let replace = |old, replacement| ReplaceCitation {
        id: old,
        replacement,
        target: id(42),
        binding: Binding {
            pin: Some("ef".repeat(32)),
            ..remote()
        },
    };
    assert!(f.edit(vec![replace(id(3), id(2))]).is_err());
    assert!(f.edit(vec![replace(id(3), id(3))]).is_err());
    let result = f.edit(vec![replace(id(3), id(4))])?;
    assert_eq!(result.created, [id(4)]);
    assert!(!f.state.facts.relations.contains_key(&id(3)));
    assert_eq!(f.state.facts.relations[&id(4)].source, id(2));
    assert!(f.edit(vec![add(3, &[])]).is_err());
    f.edit(vec![Unlink { id: id(4) }])?;
    assert!(f.edit(vec![cite(4, ROOT, id(42), remote())]).is_err());
    Ok(())
}

#[test]
fn attribution_must_prove_management_and_select_the_source_home() -> Valid<()> {
    let mut f = Fixture::new();
    let user = id(12);
    f.state.facts.apply(&Change::User(User {
        id: user,
        name: "local".into(),
    }));
    f.state = f.state.facts.into_state(ROOT)?;
    f.edit(vec![scope(5, ROOT)])?;
    let request = Request {
        request_id: Id::new_v4(),
        base: f.head.clone(),
        actions: vec![cite(7, id(5), id(2), remote())],
    };
    let plan = |actor: &Attribution| {
        f.state
            .plan_as(&request, &BTreeMap::new(), None, 123, Some(actor))
    };
    let mut actor = Attribution {
        user,
        scope: id(5),
        grant: None,
        session: None,
        input: "test".into(),
    };
    assert!(plan(&actor).is_err());
    actor.grant = Some(f.state.management_grant(user).unwrap().id);
    assert!(plan(&actor).is_ok());
    actor.scope = ROOT;
    assert!(plan(&actor).is_err());
    Ok(())
}

#[test]
fn replay_does_not_allow_retargeting_or_a_mismatched_removal() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![cite(3, ROOT, id(42), remote())])?;
    let mut facts = f.state.facts;
    let original = facts.relations[&id(3)].clone();
    let mut altered = original.clone();
    altered.binding.as_mut().unwrap().epoch = id(209);
    assert!(
        facts
            .replay_relation(&Change::RemovedRelation(altered.clone()), ROOT)
            .is_err()
    );
    altered.home = id(2);
    altered.rev += 1;
    assert!(
        facts
            .replay_relation(&Change::Relation(altered), ROOT)
            .is_err()
    );
    facts.replay_relation(&Change::RemovedRelation(original.clone()), ROOT)?;
    assert!(
        facts
            .replay_relation(&Change::Relation(original), ROOT)
            .is_err()
    );
    Ok(())
}

#[test]
fn rebuilding_rejects_unqualified_citations_and_qualified_local_dependencies() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![
        add(2, &[]),
        add(3, &[2]),
        cite(4, ROOT, id(2), remote()),
    ])?;
    let mut facts = f.state.facts.clone();
    facts.relations.get_mut(&id(4)).unwrap().binding = None;
    assert!(facts.into_state(ROOT).is_err());
    let mut facts = f.state.facts;
    let local = facts
        .relations
        .values_mut()
        .find(|r| r.kind == RelationKind::Requires)
        .unwrap();
    assert!(
        serde_json::to_value(&*local)
            .unwrap()
            .get("binding")
            .is_none()
    );
    local.binding = Some(remote());
    assert!(facts.into_state(ROOT).is_err());
    Ok(())
}
