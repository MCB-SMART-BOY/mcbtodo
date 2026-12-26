use super::*;
use access::{Right, RosterEdit, Subject};

const FOUNDER: Id = id(2);
const USERS: [Id; 3] = [id(3), id(4), id(5)];
const TICKETS: [Id; 3] = [id(6), id(7), id(8)];

#[test]
fn every_rights_subset_matches_the_root_and_scope_allowlists() {
    use Right::*;
    // Construct the allowed bundles from the published operations, independently
    // of the order and classification used by Right::valid_set.
    let mut allowed = BTreeSet::from([BTreeSet::from([Read])]);
    for extra in [Notes, Draft, Decide, Write, Delegate, Tool, Citations] {
        for mut bundle in allowed.clone() {
            bundle.insert(extra);
            allowed.insert(bundle);
        }
    }
    for root in [false, true] {
        if root {
            allowed.extend([BTreeSet::from([Manage]), BTreeSet::from([Manage, Delegate])]);
        }
        let mut accepted = BTreeSet::new();
        for mask in 0..1 << Right::ALL.len() {
            let rights = Right::ALL
                .into_iter()
                .enumerate()
                .filter_map(|(i, right)| (mask & (1 << i) != 0).then_some(right))
                .collect();
            if Right::valid_set(&rights, root) {
                accepted.insert(rights);
            }
        }
        assert_eq!(accepted, allowed, "root={root}");
    }
}

fn grant(n: u128, issuer: Id, subject: Subject, parent: Option<Id>) -> Grant {
    Grant {
        id: id(n),
        issuer,
        subject,
        scope: ROOT,
        rights: [Right::Manage, Right::Delegate].into(),
        parent,
        revoked: false,
    }
}

fn roster(remove: Option<Id>, add: Option<Id>) -> Change {
    Change::Roster(RosterEdit {
        team: ROOT,
        remove,
        add,
        session: None,
    })
}

fn revoke(mut g: Grant) -> Change {
    g.revoked = true;
    Change::Grant(g)
}

/// The team gives Alice a path. Alice delegates to Bob, Bob to Carol.
/// Each may also have an independent grant and a live management ticket.
/// Compare admission, the planned SQLite effects and the replayed graph
/// against the expected surviving users for every combination.
#[test]
fn management_paths_require_both_coverage_and_a_usable_credential() -> Valid<()> {
    let [alice, bob, carol] = USERS;
    let team = grant(10, FOUNDER, Subject::Team(ROOT), None);
    let middle = grant(11, alice, Subject::User(bob), Some(team.id));
    let leaf = grant(12, bob, Subject::User(carol), Some(middle.id));
    let mut base = Fixture::new().state.facts;
    for user in [FOUNDER, alice, bob, carol] {
        base.apply(&Change::User(User {
            id: user,
            name: user.to_string(),
        }));
    }
    base.apply(&roster(None, Some(alice)));
    for g in [&team, &middle, &leaf] {
        base.apply(&Change::Grant(g.clone()));
    }
    let cuts = [
        (revoke(team), 0),
        (revoke(middle), 0b001),
        (revoke(leaf), 0b011),
        (roster(Some(alice), None), 0),
        (roster(Some(alice), Some(bob)), 0b010),
        (roster(Some(alice), Some(carol)), 0b100),
    ];
    let head = Fixture::new().head;
    for independent in 0..8 {
        for tickets in 1u8..8 {
            let mut before = base.clone();
            for (i, user) in USERS.into_iter().enumerate() {
                if independent & (1 << i) != 0 {
                    before.apply(&Change::Grant(grant(
                        20 + i as u128,
                        FOUNDER,
                        Subject::User(user),
                        None,
                    )));
                }
                before.apply(&Change::Session(Session {
                    id: TICKETS[i],
                    user,
                    scope: ROOT,
                    closed: false,
                    management: tickets & (1 << i) != 0,
                    verifier: "ab".repeat(32),
                }));
            }
            before.apply(&revoke(access::bootstrap(ROOT, FOUNDER)));
            let caller = tickets.trailing_zeros() as usize;
            let actor = Attribution {
                user: USERS[caller],
                session: Some(TICKETS[caller]),
                scope: ROOT,
                grant: Some(before.management_grant(USERS[caller]).unwrap().id),
                input: "test".into(),
            };
            for (cut, survivors) in &cuts {
                let mut state = before.clone().into_state(ROOT)?;
                let req = Request {
                    request_id: Id::new_v4(),
                    base: head.clone(),
                    actions: vec![Access {
                        change: Box::new(cut.clone()),
                    }],
                };
                let candidate = state.plan_as(&req, &BTreeMap::new(), None, 0, Some(&actor));
                let expected = independent | survivors;
                assert_eq!(
                    candidate.is_ok(),
                    expected & tickets != 0,
                    "{cut:?}, {tickets:b}, {independent:b}"
                );
                if let Ok(mut plan) = candidate {
                    let mut replay = before.clone();
                    plan.attribute(actor.clone());
                    replay.replay_access(cut, plan.receipt())?;
                    let retired = plan.retired_sessions().to_vec();
                    state.apply(plan);
                    for (i, user) in USERS.into_iter().enumerate() {
                        let lost = expected & (1 << i) == 0;
                        let closed = tickets & (1 << i) != 0 && lost;
                        assert_eq!(state.is_manager(user), !lost);
                        assert_eq!(retired.contains(&TICKETS[i]), closed);
                        assert_eq!(state.session(TICKETS[i]).unwrap().closed, closed);
                    }
                    let rebuilt = replay.into_state(ROOT)?;
                    assert_eq!(state.snapshot(head.clone()), rebuilt.snapshot(head.clone()));
                    assert_eq!(state.by_subject, rebuilt.by_subject);
                    assert_eq!(state.teams, rebuilt.teams);
                }
            }
        }
    }
    Ok(())
}

#[test]
fn repeated_team_exits_prune_only_the_delegations_from_that_membership() -> Valid<()> {
    let Fixture { state, mut head } = Fixture::new();
    let mut facts = state.facts;
    let reader = Subject::User(USERS[0]);
    for user in [FOUNDER, USERS[0]] {
        facts.apply(&Change::User(User {
            id: user,
            name: user.to_string(),
        }));
    }
    let ordinary = |n, subject, parent| Grant {
        rights: [Right::Read, Right::Delegate].into(),
        ..grant(n, FOUNDER, subject, parent)
    };
    let team = ordinary(10, Subject::Team(ROOT), None);
    let personal = ordinary(11, reader, None);
    facts.apply(&Change::Grant(team.clone()));
    facts.apply(&Change::Grant(personal.clone()));
    let mut state = facts.into_state(ROOT)?;
    let manager = access::bootstrap(ROOT, FOUNDER).id;
    for n in 100..200 {
        let child = ordinary(n, reader, Some(team.id));
        for (change, via, revoked) in [
            (roster(None, Some(FOUNDER)), manager, None),
            (Change::Grant(child.clone()), team.id, None),
            (roster(Some(FOUNDER), None), manager, Some(child.id)),
        ] {
            let actor = Attribution {
                user: FOUNDER,
                session: None,
                scope: ROOT,
                grant: Some(via),
                input: "test".into(),
            };
            let req = Request {
                request_id: Id::new_v4(),
                base: head,
                actions: vec![Access {
                    change: Box::new(change),
                }],
            };
            let plan = state.plan_as(&req, &BTreeMap::new(), None, 0, Some(&actor))?;
            assert_eq!(plan.retired_grants(), revoked.as_slice());
            head = state.apply(plan).cursor;
        }
        assert!(state.grant(child.id).unwrap().revoked);
        let rebuilt = state.facts.clone().into_state(ROOT)?;
        assert_eq!(state.by_subject, rebuilt.by_subject);
        assert_eq!(state.teams, rebuilt.teams);
        assert_eq!(state.by_subject[&(reader, ROOT)], [personal.id].into());
    }
    // A restore retires only the two remaining ordinary grants, once.
    let restore = state.restore_plan(&head, None)?;
    assert_eq!(restore.retired_grants(), &[team.id, personal.id]);
    let mut replay = state.facts.clone();
    replay.apply(&restore.changes()[0]);
    head = state.apply(restore).cursor;
    let rebuilt = replay.into_state(ROOT)?;
    assert_eq!(state.by_subject, rebuilt.by_subject);
    assert_eq!(state.snapshot(head.clone()), rebuilt.snapshot(head.clone()));
    assert!(state.restore_plan(&head, None)?.retired_grants().is_empty());
    Ok(())
}
