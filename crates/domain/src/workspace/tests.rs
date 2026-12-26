use super::*;
use Action::*;

mod citations;
mod management;

const ROOT: Id = id(1);
const fn id(n: u128) -> Id {
    Id::from_u128(n)
}

fn add(n: u128, deps: &[u128]) -> Action {
    Add {
        id: id(n),
        home: ROOT,
        title: format!("item {n}"),
        requires: deps.iter().copied().map(id).collect(),
    }
}

fn scope(n: u128, home: Id) -> Action {
    Action::Scope {
        id: id(n),
        home,
        name: format!("scope {n}"),
        project: None,
    }
}

struct Fixture {
    state: State,
    head: Cursor,
}

impl Fixture {
    fn new() -> Self {
        let mut facts = Facts::default();
        facts.apply(&Change::Scope(Facts::root(ROOT, "root").unwrap()));
        Self {
            state: facts.into_state(ROOT).unwrap(),
            head: Cursor {
                root: ROOT,
                epoch: Id::new_v4(),
                seq: 0,
                digest: "00".repeat(32),
            },
        }
    }

    fn submit(&mut self, actions: Vec<Action>, undo: Option<&Receipt>) -> Valid<Receipt> {
        let req = Request {
            request_id: Id::new_v4(),
            base: self.head.clone(),
            actions,
        };
        // All Put actions below use the same content.
        let hashes = BTreeMap::from([(id(10), "ab".repeat(32))]);
        let plan = self.state.plan(&req, &hashes, undo, 123)?;
        self.head = plan.receipt.cursor.clone();
        Ok(self.state.apply(plan))
    }

    fn edit(&mut self, actions: Vec<Action>) -> Valid<Receipt> {
        self.submit(actions, None)
    }

    fn done(&mut self, items: &[u128]) -> Valid<Receipt> {
        self.edit(vec![Done {
            items: items.iter().copied().map(id).collect(),
        }])
    }

    fn undo(&mut self, receipt: &Receipt) -> Valid<Receipt> {
        self.submit(
            vec![Undo {
                commit: receipt.commit.unwrap(),
            }],
            Some(receipt),
        )
    }
}

#[test]
fn replay_keeps_legacy_unfinished_inbox_work_recoverable() -> Valid<()> {
    for pending_review in [false, true] {
        let mut f = Fixture::new();
        f.state.facts.apply(&Change::User(User {
            id: id(3),
            name: "owner".into(),
        }));
        f.state = f.state.facts.into_state(ROOT)?;
        let (item, run, at) = (id(2), id(4), DateTime::<Utc>::UNIX_EPOCH);
        f.edit(vec![add(2, &[])])?;
        f.edit(vec![Assign {
            id: item,
            assignment: Assignment {
                executor: Some(Performer::Me),
                ..Default::default()
            },
        }])?;
        f.edit(vec![Action::Run {
            update: RunUpdate::Start {
                item,
                run,
                executor: Performer::Me,
                at,
            },
        }])?;
        if pending_review {
            f.edit(vec![Action::Run {
                update: RunUpdate::Finish {
                    item,
                    run,
                    at,
                    success: true,
                    result: "draft".into(),
                },
            }])?;
        }
        // Replay a previously accepted change instead of validating a fresh edit.
        let mut legacy = f.state.item(item).unwrap().clone();
        legacy.inbox = true;
        legacy.rev += 1;
        f.state.facts.apply(&Change::Item(legacy.clone()));
        f.state = f.state.facts.into_state(ROOT)?;
        f.edit(vec![scope(5, ROOT)])?;
        let filed = f.edit(vec![Inbox {
            id: item,
            present: false,
        }])?;
        assert!(f.undo(&filed).is_err());
        let current = f.state.item(item).unwrap();
        assert!(!current.inbox);
        assert_eq!(current.execution, legacy.execution);
    }
    Ok(())
}

#[test]
fn removing_an_absent_membership_still_requires_two_known_endpoints() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[])])?;
    let base = f.head.clone();
    for (scope, item) in [(id(99), id(2)), (id(2), ROOT), (ROOT, id(99))] {
        assert!(f.edit(vec![Remove { scope, item }]).is_err());
    }
    assert!(
        f.edit(vec![
            Collect {
                scope: ROOT,
                item: id(99)
            },
            Remove {
                scope: ROOT,
                item: id(99)
            },
        ])
        .is_err()
    );
    assert_eq!(
        f.edit(vec![Remove {
            scope: ROOT,
            item: id(2)
        }])?
        .commit,
        None
    );
    assert_eq!(f.head, base);
    Ok(())
}

#[test]
fn only_net_membership_changes_advance_the_owning_scope_once() -> Valid<()> {
    let mut f = Fixture::new();
    let (a, b) = (id(2), id(3));
    let collect = Collect { scope: a, item: b };
    let remove = Remove { scope: a, item: b };
    f.edit(vec![
        collect.clone(),
        scope(2, ROOT),
        scope(3, ROOT),
        Collect { scope: b, item: a },
        Collect { scope: a, item: a },
    ])?;
    assert_eq!(f.state.facts.members.len(), 3);
    assert_eq!(f.state.facts.scopes[&a].rev, 1);
    let unchanged = f.edit(vec![remove.clone(), collect.clone(), collect])?;
    assert_eq!(unchanged.commit, None);
    f.edit(vec![
        remove,
        Remove { scope: a, item: a },
        Move { id: a, home: b },
    ])?;
    assert_eq!(f.state.facts.scopes[&a].rev, 2);
    assert_eq!(f.state.facts.scopes[&b].rev, 1);
    assert_eq!(
        f.state.facts.members,
        BTreeSet::from([Member { scope: b, item: a }])
    );
    Ok(())
}

#[test]
fn invalid_graphs_are_rejected_as_a_whole_and_moves_check_the_final_tree() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![scope(2, ROOT), scope(3, id(2))])?;
    let before = f.state.snapshot(f.head.clone());
    for invalid in [
        vec![add(4, &[5, 5]), add(5, &[])],
        vec![add(4, &[5]), add(5, &[4])],
        vec![add(4, &[4])],
        vec![add(4, &[99])],
        vec![add(4, &[2])],
        vec![add(4, &[]), scope(4, ROOT)],
        vec![Move {
            id: ROOT,
            home: id(3),
        }],
        vec![Move {
            id: id(2),
            home: id(3),
        }],
        vec![add(4, &[]), Done { items: vec![id(4)] }],
    ] {
        assert!(f.edit(invalid).is_err());
        assert_eq!(f.state.snapshot(f.head.clone()), before);
    }
    f.edit(vec![
        Move {
            id: id(2),
            home: id(3),
        },
        Move {
            id: id(3),
            home: ROOT,
        },
    ])?;
    assert_eq!(f.state.facts.scopes[&id(2)].home, Some(id(3)));
    Ok(())
}

#[test]
fn moves_preserve_bindings_and_content_while_relation_homes_follow_the_source() -> Valid<()> {
    let mut f = Fixture::new();
    let doc = id(10);
    let put = |home, media: &str| Put {
        id: doc,
        home,
        media: media.into(),
        text: "说明".into(),
    };
    let link = |n, item| Link {
        id: id(n),
        item,
        resource: doc,
    };
    f.edit(vec![
        link(6, id(3)),
        link(7, id(4)),
        put(ROOT, "text/plain"),
        add(3, &[2]),
        add(2, &[]),
        scope(4, ROOT),
    ])?;
    let original = f.state.resource(doc).unwrap().clone();
    assert_eq!(original.len, 6);
    let bindings = f.state.facts.relations.clone();
    assert!(f.edit(vec![link(8, id(3))]).is_err());
    assert!(f.edit(vec![put(id(4), "text/plain")]).is_err());
    f.edit(vec![
        Move {
            id: doc,
            home: id(4),
        },
        Move {
            id: id(2),
            home: id(4),
        },
    ])?;
    assert_eq!(f.state.facts.relations, bindings);
    f.edit(vec![Move {
        id: id(3),
        home: id(4),
    }])?;
    for (key, mut prior) in bindings {
        if prior.source == id(3) {
            prior.home = id(4);
            prior.rev += 1;
        }
        assert_eq!(f.state.facts.relations[&key], prior);
    }
    assert_eq!(f.edit(vec![put(id(4), "text/plain")])?.commit, None);
    assert_eq!(f.state.resource(doc).unwrap().revision, original.revision);
    f.edit(vec![put(id(4), "text/markdown")])?;
    let latest = f.state.resource(doc).unwrap();
    assert_ne!(latest.revision, original.revision);
    assert_eq!(latest.rev, 3);
    Ok(())
}

#[test]
fn batch_completion_orders_new_events_by_the_whole_graph() -> Valid<()> {
    for inputs in [[2, 3], [3, 2]] {
        let mut f = Fixture::new();
        f.edit(vec![add(2, &[4]), add(3, &[]), add(4, &[])])?;
        let before = f.head.clone();
        assert!(f.done(&inputs).is_err());
        assert!(f.done(&[3, 99]).is_err());
        assert_eq!(f.head, before);
        f.done(&[4])?;
        let receipt = f.done(&inputs)?;
        assert_eq!(receipt.completed, [3, 2].map(id));
        assert_eq!(
            receipt.events.iter().map(|e| e.item).collect::<Vec<_>>(),
            receipt.completed
        );
        assert!(f.done(&inputs)?.events.is_empty());
        assert_eq!(f.state.facts.events.len(), 3);
    }
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[4]), add(3, &[]), add(4, &[])])?;
    assert_eq!(f.done(&[2, 3, 4])?.completed, [3, 4, 2].map(id));
    Ok(())
}

#[test]
fn completion_emits_one_event_per_transition_and_only_final_unlocks() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![
        add(2, &[3, 4]),
        add(3, &[8]),
        add(4, &[8]),
        add(5, &[2, 3]),
        add(6, &[2, 7]),
        add(7, &[]),
        add(8, &[]),
        add(9, &[3, 4]),
    ])?;
    assert!(f.done(&[8, 3, 2]).is_err());
    let receipt = f.done(&[2, 4, 8, 3, 4])?;
    assert_eq!(receipt.completed, [8, 3, 4, 2].map(id));
    assert_eq!(receipt.unlocked, [5, 9].map(id));
    assert_eq!(receipt.events.len(), 4);
    for (n, e) in receipt.events.iter().enumerate() {
        assert_eq!(
            (e.item, e.seq, e.ordinal, e.rev, e.home),
            (receipt.completed[n], 2, n, 2, ROOT)
        );
    }
    let unchanged = f.done(&[8, 2])?;
    assert_eq!(unchanged.commit, None);
    assert!(unchanged.events.is_empty() && unchanged.unlocked.is_empty());
    let undo = f.undo(&receipt)?;
    assert_eq!(undo.reopened, [2, 4, 3, 8].map(id));
    assert_eq!(f.state.facts.events.len(), 8);
    assert!(f.undo(&receipt).is_err());
    Ok(())
}

#[test]
fn undo_refuses_an_incomplete_or_foreign_receipt_and_a_changed_after_image() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[]), add(3, &[2]), scope(4, ROOT)])?;
    let both = f.done(&[2, 3])?;
    let mut foreign = both.clone();
    foreign.cursor.epoch = Id::new_v4();
    assert!(f.undo(&foreign).is_err());
    let mut incomplete = both.clone();
    incomplete.events.remove(0);
    assert!(f.undo(&incomplete).is_err());
    f.edit(vec![Move {
        id: id(2),
        home: id(4),
    }])?;
    assert!(f.undo(&both).is_err());
    assert!(f.state.done(id(3)));
    Ok(())
}

#[test]
fn undo_restores_each_prior_status_and_records_the_inverse_transition() -> Valid<()> {
    use WorkItemStatus::*;
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[]), add(3, &[2]), add(4, &[3])])?;
    let prior = [Todo, InProgress, WaitingReview];
    for (key, before) in [2, 3, 4].map(id).into_iter().zip(prior) {
        f.state.facts.items.get_mut(&key).unwrap().status = before;
    }
    let done = f.done(&[4, 2, 3])?;
    let mut forged = done.clone();
    forged.events[2].before_status = Todo;
    assert!(f.undo(&forged).is_err());
    let undo = f.undo(&done)?;
    assert_eq!(undo.reopened, [4, 3, 2].map(id));
    for (i, before) in prior.into_iter().enumerate() {
        let event = &done.events[i];
        let inverse = &undo.events[2 - i];
        assert_eq!((event.before_status, event.status), (before, Completed));
        assert_eq!((inverse.before_status, inverse.status), (Completed, before));
        assert_eq!((inverse.item, inverse.rev), (event.item, event.rev + 1));
        assert_eq!(f.state.facts.items[&event.item].status, before);
    }
    Ok(())
}

#[test]
fn undo_requires_reopening_completed_successors_first() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[]), add(3, &[2])])?;
    let first = f.done(&[2])?;
    let second = f.done(&[3])?;
    assert!(f.undo(&first).is_err());
    f.undo(&second)?;
    f.undo(&first)?;
    assert_eq!(f.state.facts.events.len(), 4);
    Ok(())
}

#[test]
fn inactive_work_is_neither_a_completion_target_nor_an_unlock() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![
        add(2, &[]),
        add(3, &[2]),
        add(4, &[2]),
        add(5, &[2]),
        add(6, &[2]),
    ])?;
    use WorkItemStatus::*;
    for (n, status) in [
        (3, Cancelled),
        (4, Archived),
        (5, WaitingReview),
        (6, InProgress),
    ] {
        f.state.facts.items.get_mut(&id(n)).unwrap().status = status;
    }
    assert_eq!(f.done(&[2])?.unlocked, [id(6)]);
    assert!(f.done(&[3]).is_err());
    assert!(f.done(&[4]).is_err());
    assert_eq!(f.done(&[5])?.completed, [id(5)]);
    Ok(())
}

fn edge(source: u128, target: u128, present: bool) -> Action {
    Require {
        id: id(source),
        prerequisite: id(target),
        present,
    }
}

#[test]
fn edits_replace_only_one_item_and_update_once_per_net_change() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[]), add(3, &[2])])?;
    let work = id(2);
    let old = f.state.item(work).unwrap().clone();
    let date = "2026-12-18".parse().unwrap();
    let block = TimeBlock {
        start: "2026-12-17T23:45:00-08:00".parse().unwrap(),
        end: "2026-12-18T00:30:00-08:00".parse().unwrap(),
    };
    let due = |due| Due { id: work, due };
    let schedule = |block| Schedule { id: work, block };
    let req = Request {
        base: f.head.clone(),
        request_id: Id::new_v4(),
        actions: vec![
            due(Some(date)),
            schedule(Some(block)),
            Edit {
                id: work,
                title: "edited".into(),
            },
        ],
    };
    let plan = f.state.plan(&req, &BTreeMap::new(), None, 123)?;
    assert!(plan.graph.is_none());
    assert_eq!(f.state.item(work).unwrap(), &old);
    let (receipt, changes, replaced) = f.state.apply_committed(plan);
    assert_eq!(replaced, [old]);
    let row = f.state.item(work).unwrap();
    assert_eq!(changes, [Change::Item(row.clone())]);
    assert_eq!(row.title, "edited");
    assert_eq!((row.due, row.block, row.rev), (Some(date), Some(block), 2));
    f.head = receipt.cursor;
    assert_eq!(f.edit(vec![due(None), due(Some(date))])?.commit, None);
    assert!(
        f.edit(vec![
            due(None),
            schedule(Some(TimeBlock {
                start: block.end,
                ..block
            }))
        ])
        .is_err()
    );
    assert!(
        f.edit(vec![schedule(Some(TimeBlock {
            end: block.start + chrono::Duration::days(367),
            ..block
        }))])
        .is_err()
    );
    assert_eq!(f.state.item(work).unwrap().due, Some(date));
    f.edit(vec![due(None), schedule(None)])?;
    let row = f.state.item(work).unwrap();
    assert_eq!((row.due, row.block, row.rev), (None, None, 3));
    f.done(&[2])?;
    assert!(f.edit(vec![schedule(Some(block))]).is_err());
    Ok(())
}

#[test]
fn clearing_a_schedule_or_due_date_requires_explicit_null() {
    for op in ["schedule", "due"] {
        let mut body = serde_json::json!({"op":op,"id":id(2)});
        assert!(serde_json::from_value::<Action>(body.clone()).is_err());
        body[if op == "schedule" { "block" } else { "due" }] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Action>(body).is_ok());
    }
}

#[test]
fn new_inbox_undo_never_withdraws_an_unrelated_item() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(3, &[])])?;
    let moved = f.edit(vec![
        add(2, &[]),
        Inbox {
            id: id(3),
            present: true,
        },
    ])?;
    assert!(moved.effect.is_none());
    assert!(f.undo(&moved).is_err());
    let captured = f.edit(vec![
        add(4, &[]),
        Inbox {
            id: id(4),
            present: true,
        },
    ])?;
    f.undo(&captured)?;
    assert!(f.state.item(id(4)).is_none());
    assert!(f.state.item(id(3)).unwrap().inbox);
    Ok(())
}

#[test]
fn triage_is_atomic_and_an_inbox_item_can_never_block_another_item() -> Valid<()> {
    let mut f = Fixture::new();
    let inbox = |present| Inbox { id: id(2), present };
    let due = Due {
        id: id(2),
        due: Some("2026-12-19".parse().unwrap()),
    };
    f.edit(vec![add(2, &[]), inbox(true)])?;
    f.edit(vec![add(3, &[])])?;
    let before = f.head.clone();
    assert!(f.done(&[2]).is_err());
    assert!(f.edit(vec![due.clone()]).is_err());
    assert!(f.edit(vec![add(4, &[2])]).is_err());
    assert!(f.edit(vec![edge(3, 2, true)]).is_err());
    assert!(f.edit(vec![edge(2, 3, true)]).is_err());
    assert_eq!(f.head, before);
    f.edit(vec![due.clone(), inbox(false), edge(3, 2, true)])?;
    assert_eq!(f.state.dependents(id(2)).collect::<Vec<_>>(), [id(3)]);
    assert!(
        f.edit(vec![
            Due {
                id: id(2),
                due: None
            },
            inbox(true)
        ])
        .is_err()
    );
    f.edit(vec![
        Due {
            id: id(2),
            due: None,
        },
        inbox(true),
        edge(3, 2, false),
    ])?;
    assert!(f.state.item(id(2)).unwrap().inbox);
    assert_eq!(f.state.prerequisites(id(3)).count(), 0);
    Ok(())
}

#[test]
fn exact_dependency_deltas_preserve_identity_until_detach_and_reject_invalid_graphs() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[]), add(3, &[]), add(4, &[])])?;
    f.edit(vec![edge(2, 3, true), edge(3, 4, true)])?;
    let snapshot = f.state.snapshot(f.head.clone());
    assert_eq!(f.state.dag.order(), &[id(4), id(3), id(2)]);
    let original = f.state.requirements[&(id(2), id(3))];
    assert_eq!(
        f.edit(vec![
            edge(2, 3, false),
            edge(2, 3, true),
            edge(4, 2, true),
            edge(4, 2, false)
        ])?
        .commit,
        None
    );
    for invalid in [edge(4, 2, true), edge(4, 44, false), edge(4, 4, true)] {
        assert!(f.edit(vec![invalid]).is_err());
    }
    assert_eq!(f.state.snapshot(f.head.clone()), snapshot);
    f.edit(vec![Collect {
        scope: ROOT,
        item: original,
    }])?;
    assert!(f.edit(vec![edge(2, 3, false)]).is_err());
    f.edit(vec![
        Remove {
            scope: ROOT,
            item: original,
        },
        edge(2, 3, false),
    ])?;
    assert!(!f.state.facts.relations.contains_key(&original));
    assert!(
        f.edit(vec![Add {
            id: original,
            home: ROOT,
            title: "stale id".into(),
            requires: vec![]
        }])
        .is_err()
    );
    f.edit(vec![edge(2, 3, true)])?;
    assert_ne!(f.state.requirements[&(id(2), id(3))], original);
    f.edit(vec![edge(2, 3, false), edge(4, 2, true)])?;
    assert_eq!(f.state.dag.order(), &[id(2), id(4), id(3)]);
    assert_eq!(f.done(&[3, 4, 2])?.completed, [id(2), id(4), id(3)]);
    Ok(())
}

#[test]
fn reopen_preserves_completed_dependency_closure_and_reverses_graph_order() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[]), add(3, &[2]), add(4, &[])])?;
    let completed = f.done(&[2, 3])?;
    assert!(f.edit(vec![edge(3, 4, true)]).is_err());
    assert!(f.edit(vec![Reopen { items: vec![id(2)] }]).is_err());
    let both = Reopen {
        items: vec![id(2), id(3), id(2)],
    };
    let receipt = f.edit(vec![both.clone()])?;
    assert_eq!(receipt.reopened, [id(3), id(2)]);
    assert_eq!(receipt.events.len(), 2);
    assert_eq!(f.edit(vec![both])?.commit, None);
    assert!(f.undo(&completed).is_err());
    assert_eq!(f.done(&[2])?.unlocked, [id(3)]);
    Ok(())
}

fn check_derived_state(f: &Fixture) -> Valid<()> {
    let rebuilt = f.state.facts.clone().into_state(ROOT)?;
    assert_eq!(f.state.blocked, rebuilt.blocked);
    assert_eq!(f.state.requirements, rebuilt.requirements);
    assert_eq!(f.state.collected, rebuilt.collected);
    assert_eq!(f.state.dag.order(), rebuilt.dag.order());
    assert_eq!(
        f.state.dag.edges().collect::<Vec<_>>(),
        rebuilt.dag.edges().collect::<Vec<_>>()
    );
    for item in f.state.items() {
        assert_eq!(
            f.state.ready(item.id),
            !item.inbox
                && matches!(
                    item.status,
                    WorkItemStatus::Todo | WorkItemStatus::InProgress
                )
                && f.state.prerequisites(item.id).all(|id| f.state.done(id))
        );
    }
    Ok(())
}

#[test]
fn sparse_blockers_track_partial_completion_and_coalesce_reblocking() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![
        add(2, &[]),
        add(3, &[]),
        add(4, &[]),
        add(5, &[2, 3]),
        add(6, &[2, 3, 4]),
    ])?;
    f.edit(vec![add(7, &[2, 3])])?;
    check_derived_state(&f)?;
    let complete = f.done(&[3, 2])?;
    assert_eq!(complete.unlocked, [id(5), id(7)]);
    assert_eq!(f.state.blocked, BTreeMap::from([(id(6), 1)]));
    check_derived_state(&f)?;
    let req = Request {
        request_id: Id::new_v4(),
        base: f.head.clone(),
        actions: vec![Undo {
            commit: complete.commit.unwrap(),
        }],
    };
    let mut plan = f.state.plan(&req, &BTreeMap::new(), Some(&complete), 123)?;
    assert_eq!(plan.take_reblocked(), [id(5), id(7)]);
    assert!(plan.take_reblocked().is_empty());
    assert!(f.state.ready(id(5)));
    f.head = f.state.apply(plan).cursor;
    check_derived_state(&f)?;
    assert_eq!(f.state.blocked[&id(6)], 3);
    f.edit(vec![
        edge(6, 3, false),
        edge(5, 4, true),
        Edit {
            id: id(5),
            title: "updated".into(),
        },
    ])?;
    check_derived_state(&f)?;
    assert!(f.done(&[2, 5]).is_err());
    check_derived_state(&f)?;
    f.done(&[2, 4])?;
    f.edit(vec![edge(6, 3, true), edge(6, 4, false)])?;
    check_derived_state(&f)?;
    assert_eq!(f.done(&[3])?.unlocked, [id(5), id(6), id(7)]);
    f.edit(vec![
        scope(8, ROOT),
        Move {
            id: id(7),
            home: id(8),
        },
    ])?;
    assert_eq!(f.state.facts.events.len(), 7);
    f.edit(vec![Reopen {
        items: vec![id(2), id(3)],
    }])?;
    check_derived_state(&f)?;
    assert!(!f.state.ready(id(99)));
    Ok(())
}

#[test]
fn large_join_and_fan_out_match_rebuild_in_both_completion_orders() -> Valid<()> {
    let work: Vec<_> = (2..=257).collect();
    for reverse in [false, true] {
        let mut f = Fixture::new();
        let mut actions: Vec<_> = work.iter().map(|&key| add(key, &[])).collect();
        actions.push(add(258, &work));
        actions.extend((259..=514).map(|key| add(key, &[258])));
        f.edit(actions)?;
        let mut ordered = work.clone();
        if reverse {
            ordered.reverse();
        }
        for (idx, &key) in ordered.iter().enumerate() {
            let result = f.done(&[key])?;
            let last = idx + 1 == ordered.len();
            assert_eq!(f.state.ready(id(258)), last);
            if last {
                assert_eq!(result.unlocked, [id(258)]);
            } else {
                assert!(result.unlocked.is_empty());
                assert_eq!(f.state.blocked[&id(258)], ordered.len() - idx - 1);
            }
        }
        let result = f.done(&[258])?;
        assert_eq!(result.unlocked, (259..=514).map(id).collect::<Vec<_>>());
        check_derived_state(&f)?;
        f.undo(&result)?;
        check_derived_state(&f)?;
        f.edit(vec![Reopen {
            items: work.iter().copied().map(id).collect(),
        }])?;
        assert_eq!(f.state.blocked[&id(258)], work.len());
        check_derived_state(&f)?;
    }
    Ok(())
}

mod creations {
    use super::*;
    use crate::{
        Edit as Intent,
        planning::{
            DayPlan, PlanRow,
            PlanStatus::{Applied, Draft, Undone},
        },
    };

    fn decision(p: Proposal) -> Action {
        RecordPlan {
            record: Box::new(p),
        }
    }

    fn draft() -> Proposal {
        let create = |n, key: &str, requires: Vec<String>| PlanRow {
            id: id(n),
            title: String::new(),
            selected: n != 4,
            edit: Intent::Create {
                key: key.into(),
                title: format!("item {n}"),
                requires,
            },
            before: String::new(),
            after: String::new(),
        };
        Proposal {
            scope: ROOT,
            seq: 1,
            timezone: "UTC".into(),
            plan: DayPlan {
                basis: None,
                id: id(20),
                source: "review".into(),
                status: Draft,
                proof: String::new(),
                rows: vec![
                    create(2, "publish", vec!["@draft".into()]),
                    create(3, "draft", vec![]),
                    create(4, "skip", vec![]),
                ],
                conflicts: vec![],
                issues: vec![],
            },
            undo: vec![],
            revisions: BTreeMap::new(),
            edges: vec![],
            approved: None,
        }
    }

    fn approve(f: &mut Fixture) -> Valid<Proposal> {
        let mut p = draft();
        f.edit(vec![decision(p.clone())])?;
        assert_eq!(f.state.items().count(), 0);
        p.plan.status = Applied;
        p.seq += 1;
        for invalid in [
            vec![add(2, &[]), add(3, &[])],
            vec![add(2, &[3]), add(3, &[]), add(4, &[])],
            vec![add(3, &[])],
        ] {
            assert!(
                f.edit([invalid, vec![decision(p.clone())]].concat())
                    .is_err()
            );
            assert_eq!(f.state.items().count(), 0);
        }
        let receipt = f.edit(vec![add(2, &[3]), add(3, &[]), decision(p)])?;
        assert_eq!(receipt.created, [id(2), id(3)]);
        assert!(f.state.item(id(4)).is_none());
        let after = f.state.proposal(id(20)).unwrap().clone();
        assert_eq!(after.plan.status, Applied);
        assert_eq!(after.revisions, BTreeMap::from([(id(2), 1), (id(3), 1)]));
        let edge = f.state.requirement(id(2), id(3)).unwrap();
        assert_eq!(after.edges, [(id(2), id(3), Some(edge))]);
        Ok(after)
    }

    #[test]
    fn only_the_selected_fresh_creations_can_be_withdrawn() -> Valid<()> {
        let mut f = Fixture::new();
        let mut p = approve(&mut f)?;
        f.state.preview_undo(&f.head, &p)?;
        let edge = f.state.requirement(id(2), id(3)).unwrap();
        p.plan.status = Undone;
        p.seq += 1;
        f.edit(vec![decision(p.clone())])?;
        assert_eq!(f.state.items().count(), 0);
        assert_eq!(f.state.proposal(id(20)).unwrap().plan.status, Undone);
        assert!(f.state.requirement(id(2), id(3)).is_none());
        for old in [id(2), id(3), edge] {
            assert!(f.edit(vec![add(old.as_u128(), &[])]).is_err());
        }
        assert!(f.edit(vec![decision(p)]).is_err());
        f.edit(vec![add(4, &[])])?;
        Ok(())
    }

    #[test]
    fn missing_prerequisite_revision_blocks_new_undo_but_not_replay() -> Valid<()> {
        let mut f = Fixture::new();
        f.edit(vec![add(3, &[])])?;
        let mut p = draft();
        p.seq = f.head.seq + 1;
        p.plan.rows.truncate(1);
        let Intent::Create { requires, .. } = &mut p.plan.rows[0].edit else {
            unreachable!()
        };
        requires[0] = id(3).to_string();
        f.edit(vec![decision(p.clone())])?;
        p.plan.status = Applied;
        p.seq += 1;
        f.edit(vec![add(2, &[3]), decision(p)])?;

        // Earlier approvals recorded the new work but not its existing prerequisite.
        let mut legacy = f.state.proposal(id(20)).unwrap().clone();
        assert_eq!(legacy.revisions.remove(&id(3)), Some(1));
        let mut undone = legacy.clone();
        undone.plan.status = Undone;
        undone.seq += 1;
        let request = Request {
            request_id: Id::new_v4(),
            base: f.head.clone(),
            actions: vec![decision(undone)],
        };
        let withdrawal = f.state.plan(&request, &BTreeMap::new(), None, 123)?;
        f.state
            .facts
            .apply(&Change::Proposal(Box::new(legacy.clone())));
        assert!(f.state.preview_undo(&f.head, &legacy).is_err());
        assert!(f.edit(request.actions).is_err());

        let mut facts = f.state.facts;
        facts.check_withdrawals(&withdrawal.changes, &withdrawal.receipt)?;
        for change in &withdrawal.changes {
            facts.apply(change);
        }
        let restored = facts.into_state(ROOT)?;
        assert_eq!(restored.proposal(id(20)).unwrap().plan.status, Undone);
        assert!(restored.item(id(2)).is_none());
        assert!(restored.item(id(3)).is_some());
        Ok(())
    }

    #[test]
    fn references_and_use_block_the_entire_inverse_in_preview_and_commit() -> Valid<()> {
        for kind in [
            "edit",
            "done",
            "member",
            "edge_member",
            "successor",
            "other_requires",
            "replaced",
            "link",
        ] {
            let mut f = Fixture::new();
            let mut p = approve(&mut f)?;
            let edge = f.state.requirement(id(2), id(3)).unwrap();
            let dep = |present| Require {
                id: id(2),
                prerequisite: id(3),
                present,
            };
            match kind {
                "edit" => {
                    f.edit(vec![Edit {
                        id: id(2),
                        title: "modified".into(),
                    }])?;
                }
                "done" => {
                    f.done(&[3])?;
                }
                "member" | "edge_member" => {
                    f.edit(vec![Collect {
                        scope: ROOT,
                        item: if kind == "member" { id(2) } else { edge },
                    }])?;
                }
                "successor" => {
                    f.edit(vec![add(5, &[3])])?;
                }
                "other_requires" => {
                    f.edit(vec![
                        add(5, &[]),
                        Require {
                            id: id(2),
                            prerequisite: id(5),
                            present: true,
                        },
                    ])?;
                }
                "replaced" => {
                    f.edit(vec![dep(false)])?;
                    f.edit(vec![dep(true)])?;
                }
                "link" => {
                    f.edit(vec![
                        Put {
                            id: id(10),
                            home: ROOT,
                            media: "text/plain".into(),
                            text: "note".into(),
                        },
                        Link {
                            id: id(11),
                            item: id(2),
                            resource: id(10),
                        },
                    ])?;
                }
                _ => unreachable!(),
            }
            let start = f.state.snapshot(f.head.clone());
            assert!(f.state.preview_undo(&f.head, &p).is_err(), "{kind}");
            p.plan.status = Undone;
            p.seq = f.head.seq + 1;
            assert!(f.edit(vec![decision(p)]).is_err(), "{kind}");
            assert_eq!(f.state.snapshot(f.head.clone()), start);
        }
        Ok(())
    }
}

#[test]
fn segments_share_work_dependencies_revision_and_undo() -> Valid<()> {
    let mut f = Fixture::new();
    f.edit(vec![add(2, &[]), add(3, &[2])])?;
    let first = TimeBlock {
        start: "2026-12-17T23:45:00-08:00".parse().unwrap(),
        end: "2026-12-18T00:30:00-08:00".parse().unwrap(),
    };
    let second = TimeBlock {
        start: first.end,
        end: first.end + chrono::Duration::hours(2),
    };
    let set = |blocks: Vec<TimeBlock>| {
        serde_json::from_value::<Action>(serde_json::json!({
            "op": "segments", "id": id(2), "blocks": blocks
        }))
        .unwrap()
    };
    let receipt = f.edit(vec![set(vec![first, second])])?;
    let row = f.state.item(id(2)).unwrap();
    assert_eq!((row.block, row.rev), (Some(first), 2));
    assert_eq!(
        serde_json::to_value(row).unwrap()["extra_blocks"],
        serde_json::json!([second])
    );
    assert!(f.edit(vec![set(vec![first, first])]).is_err());
    assert!(
        f.edit(vec![set(vec![
            first,
            TimeBlock {
                start: first.start,
                ..second
            }
        ])])
        .is_err()
    );
    assert!(
        f.edit(vec![Schedule {
            id: id(2),
            block: None
        }])
        .is_err()
    );
    f.undo(&receipt)?;
    let restored = serde_json::to_value(f.state.item(id(2)).unwrap()).unwrap();
    assert!(restored.get("extra_blocks").is_none());
    assert!(restored["block"].is_null());
    f.edit(vec![set(vec![first, second])])?;
    assert_eq!(
        f.state.item(id(2)).unwrap().planned_at(first.end),
        Some(second)
    );
    let moved = f.edit(vec![set(vec![second])])?;
    f.undo(&moved)?;
    assert_eq!(f.done(&[2])?.unlocked, [id(3)]);
    assert!(f.edit(vec![set(vec![])]).is_err());
    Ok(())
}
