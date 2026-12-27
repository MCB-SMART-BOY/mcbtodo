use super::*;
use chrono::NaiveDate;
use chrono_tz::{Asia::Shanghai, UTC};
use mcbtodo_domain::workspace::{Action, TimeBlock};
use tempfile::TempDir;

#[test]
fn calendar_delta_updates_both_endpoints_and_partial_unlocks() -> Result<()> {
    let (_dir, mut s) = setup(8)?;
    let day: NaiveDate = "2026-12-18".parse()?;
    let scope = Some(s.workspace.head().root);
    let before = s.board_projection(scope, UTC, Some(day), None, true)?.view;
    let send = before.rows.iter().find(|r| r.item.id == C).unwrap();
    assert_eq!(send.blocked_by.len(), 2);
    submit(&mut s, vec![Action::Done { items: vec![A] }])?;
    let patch = s.board_projection(scope, UTC, Some(day), Some((before.cursor, day)), true)?;
    assert!(!patch.reset);
    assert_eq!(patch.view.rows.len(), 2);
    let send = patch.view.rows.iter().find(|r| r.item.id == C).unwrap();
    assert_eq!(send.blocked_by, vec![B]);
    assert!(!send.ready);
    assert!(
        patch
            .view
            .rows
            .iter()
            .any(|r| r.item.id == A && !r.item.status.is_active())
    );
    submit(
        &mut s,
        vec![Action::Require {
            id: C,
            prerequisite: B,
            present: false,
        }],
    )?;
    let update = s.board_projection(scope, UTC, Some(day), Some((patch.view.cursor, day)), true)?;
    let expected = s.board_projection(scope, UTC, Some(day), None, true)?;
    assert_eq!(update.view.rows.len(), 2);
    for row in &update.view.rows {
        assert_eq!(
            Some(row),
            expected.view.rows.iter().find(|r| r.item.id == row.item.id)
        );
    }
    assert!(
        update
            .view
            .rows
            .iter()
            .any(|r| r.item.id == B && r.dependents.is_empty())
    );
    assert!(update.view.rows.iter().any(|r| r.item.id == C && r.ready));
    // The lightweight daily response still excludes completed work.
    assert!(
        s.board_in(scope, UTC, Some(day), None)?
            .view
            .rows
            .iter()
            .all(|r| r.item.id != A)
    );
    Ok(())
}

#[test]
fn calendar_limits_use_first_hit_inside_the_window() -> Result<()> {
    let (_dir, mut s) = setup(8)?;
    let day: NaiveDate = "2026-12-20".parse()?;
    submit(
        &mut s,
        vec![
            Action::Due {
                id: A,
                due: Some(day.pred_opt().unwrap()),
            },
            Action::Schedule {
                id: A,
                block: Some(TimeBlock {
                    start: "2026-12-25T10:00:00Z".parse()?,
                    end: "2026-12-25T11:00:00Z".parse()?,
                }),
            },
            Action::Due {
                id: B,
                due: Some(day),
            },
        ],
    )?;
    let calendar = Query::Calendar {
        through: "2026-12-26".parse()?,
    };
    assert_eq!(
        s.query(calendar, UTC, Some(day), Some(1))?.rows[0].item.id,
        B
    );
    Ok(())
}

#[cfg(feature = "meros-graph")]
#[test]
fn byte_pressure_keeps_whole_commits_and_accounts_for_evictions() -> Result<()> {
    let (_dir, s) = setup(8)?;
    let mut head = s.workspace.head().clone();
    let base = head.clone();
    let mut window = Window::new(base.seq, 2);
    let budget = mcbtodo_domain::workspace::CHANGE_PAGE_BYTES;
    let mut cursors = vec![base];
    for bytes in [budget - 1, 1, 2, budget] {
        let prev = head.clone();
        head.seq += 1;
        head.digest = head.seq.to_string();
        window.publish(Patch {
            departures: vec![],
            visibility: vec![],
            base: prev,
            batch: Batch {
                cursor: head.clone(),
                changes: vec![],
            },
            bytes,
        });
        cursors.push(head.clone());
        if cursors.len() == 4 {
            assert_eq!(window.bytes, 3);
            assert_eq!(window.since(&cursors[1], &head).unwrap().len(), 2);
        }
    }
    assert_eq!(window.bytes, budget);
    assert!(window.since(&cursors[2], &head).is_none());
    assert_eq!(window.since(&cursors[3], &head).unwrap().len(), 1);
    Ok(())
}

const A: Id = Id::from_u128(1);
const B: Id = Id::from_u128(2);
const C: Id = Id::from_u128(3);

fn request(service: &Resident, actions: Vec<Action>) -> Request {
    Request {
        request_id: Id::new_v4(),
        base: service.workspace.head().clone(),
        actions,
    }
}
fn submit(service: &mut Resident, actions: Vec<Action>) -> Result<Receipt> {
    service.submit(&request(service, actions))
}
fn setup(capacity: usize) -> Result<(TempDir, Resident)> {
    let dir = tempfile::tempdir()?;
    let mut service = Resident::new(Workspace::create(dir.path(), "Release")?, capacity)?;
    let home = service.workspace.head().root;
    let actions = [(A, "Draft"), (B, "Review"), (C, "Send")]
        .into_iter()
        .map(|(id, title)| Action::Add {
            id,
            home,
            title: title.into(),
            requires: if id == C { vec![A, B] } else { vec![] },
        })
        .collect();
    submit(&mut service, actions)?;
    Ok((dir, service))
}

#[test]
fn resident_backup_is_a_stable_cut_while_the_local_owner_keeps_working() -> Result<()> {
    let (root, mut owner) = setup(8)?;
    let private = tempfile::tempdir()?;
    let first = private.path().join("first");
    let second = private.path().join("second");
    let before = owner.status()?;
    assert!(owner.backup(&root.path().join("inside")).is_err());
    assert!(!root.path().join("inside").try_exists()?);
    owner.backup(&first)?;
    assert_eq!(owner.status()?, before);
    let receipt = submit(&mut owner, vec![Action::Done { items: vec![A] }])?;
    assert!(owner.backup(&first).is_err());
    owner.backup(&second)?;
    assert_eq!(Workspace::verify_backup(&first)?.cursor, before.head);
    assert_eq!(Workspace::verify_backup(&second)?.cursor, receipt.cursor);

    for (archive, name, included) in [(&first, "old", false), (&second, "new", true)] {
        let destination = private.path().join(name);
        let restored = Workspace::restore(archive, &destination)?;
        assert_eq!(restored.head.root, before.head.root);
        assert_ne!(restored.head.epoch, before.head.epoch);
        let copy = Workspace::open(&destination)?;
        assert_eq!(
            copy.receipt(receipt.request_id)?,
            included.then(|| receipt.clone())
        );
    }
    assert_eq!(owner.status()?.head, receipt.cursor);
    Ok(())
}

#[test]
fn daily_preview_and_confirmation_cover_creation_and_dependency_changes() -> Result<()> {
    let (_dir, mut service) = setup(8)?;
    let home = service.workspace.head().root;
    let item = Id::new_v4();
    for (actions, expected, changed) in [
        (
            vec![Action::Add {
                id: item,
                home,
                title: "Publish".into(),
                requires: vec![A],
            }],
            vec![
                format!("{item} requires {A}"),
                format!("Publish ({item}): create"),
            ],
            true,
        ),
        (
            vec![Action::Require {
                id: item,
                prerequisite: A,
                present: false,
            }],
            vec![format!("{item} no longer requires {A}")],
            true,
        ),
        (
            vec![Action::Require {
                id: item,
                prerequisite: B,
                present: true,
            }],
            vec![format!("{item} requires {B}")],
            true,
        ),
        (
            vec![Action::Require {
                id: item,
                prerequisite: B,
                present: true,
            }],
            vec![format!("{item} requires {B} (unchanged)")],
            false,
        ),
    ] {
        let req = request(&service, actions);
        let command = |preview, confirm| Command::Scoped {
            scope: home,
            operation: Box::new(Command::Daily {
                request: req.clone(),
                timezone: "UTC".into(),
                preview,
                confirm,
            }),
        };
        let Reply::Review(review) = service.handle(command(true, None))? else {
            panic!("expected preview")
        };
        assert_eq!(review.changes, expected);
        assert_eq!(service.workspace.head(), &req.base);
        let Reply::Receipt(receipt) = service.handle(command(false, Some(review.proof)))? else {
            panic!("expected receipt")
        };
        assert_eq!(receipt.request_id, req.request_id);
        assert_eq!(receipt.commit.is_some(), changed);
        assert_eq!(receipt.cursor.seq, req.base.seq + u64::from(changed));
    }
    Ok(())
}

#[test]
fn direct_edits_can_only_undo_the_same_unchanged_revision() -> Result<()> {
    let (dir, mut s) = setup(8)?;
    let change = submit(
        &mut s,
        vec![Action::Edit {
            id: A,
            title: "Edited".into(),
        }],
    )?;
    let undo = Action::Undo {
        commit: change.commit.unwrap(),
    };
    drop(s);
    let mut s = Resident::new(Workspace::open(dir.path())?, 8)?;
    submit(&mut s, vec![undo.clone()])?;
    assert_eq!(s.workspace.current()?.item(A).unwrap().title, "Draft");
    assert!(submit(&mut s, vec![undo]).is_err());
    let add = |s: &mut Resident, id| {
        let home = s.workspace.head().root;
        submit(
            s,
            vec![Action::Add {
                id,
                home,
                title: "Temporary".into(),
                requires: vec![A],
            }],
        )
    };
    let id = Id::new_v4();
    let created = add(&mut s, id)?;
    submit(
        &mut s,
        vec![Action::Undo {
            commit: created.commit.unwrap(),
        }],
    )?;
    assert!(s.workspace.current()?.item(id).is_none());
    let used = Id::new_v4();
    let created = add(&mut s, used)?;
    submit(
        &mut s,
        vec![Action::Require {
            id: C,
            prerequisite: used,
            present: true,
        }],
    )?;
    assert!(
        submit(
            &mut s,
            vec![Action::Undo {
                commit: created.commit.unwrap()
            }]
        )
        .is_err()
    );
    drop(s);
    let s = Resident::new(Workspace::open(dir.path())?, 8)?;
    assert!(s.workspace.current()?.item(id).is_none());
    assert!(s.workspace.current()?.item(used).is_some());
    Ok(())
}
fn next(service: &mut Resident) -> Result<Vec<Id>> {
    Ok(service
        .query(Query::Next, UTC, None, None)?
        .rows
        .into_iter()
        .map(|r| r.item.id)
        .collect())
}
fn rename(id: Id, title: &str) -> Action {
    Action::Edit {
        id,
        title: title.into(),
    }
}

#[test]
fn batch_unlock_reblock_edge_removal_and_cancellation_match_clean_state() -> Result<()> {
    let (dir, mut service) = setup(16)?;
    assert_eq!(next(&mut service)?, [A, B]);
    let initial = service.workspace.head().clone();
    let done = request(
        &service,
        vec![Action::Done {
            items: vec![B, A, B],
        }],
    );
    let receipt = service.submit(&done)?;
    assert_eq!(receipt.unlocked, [C]);
    assert_eq!(next(&mut service)?, [C]);
    let query = Query::Why {
        targets: vec!["Send".into()],
    };
    assert!(service.query(query.clone(), UTC, None, None)?.rows[0].ready);
    submit(
        &mut service,
        vec![Action::Undo {
            commit: receipt.commit.unwrap(),
        }],
    )?;
    assert_eq!(next(&mut service)?, [A, B]);
    assert_eq!(service.submit(&done)?, receipt);
    let no_op = submit(&mut service, vec![rename(A, "X"), rename(A, "Draft")])?;
    assert_eq!(no_op.commit, None);
    assert_eq!(service.status()?.published, 3);
    let remove = |prerequisite| Action::Require {
        id: C,
        prerequisite,
        present: false,
    };
    submit(&mut service, vec![remove(A)])?;
    let why = service.query(query.clone(), UTC, None, None)?;
    assert_eq!(why.rows[0].blocked_by, [B]);
    assert!(why.rows[0].dependents.is_empty());
    submit(&mut service, vec![remove(B), rename(C, "ABC")])?;
    assert_eq!(next(&mut service)?, [C, A, B]);
    assert!(service.query(query, UTC, None, None).is_err());
    let page = service.changes(initial.clone(), 32)?;
    assert_eq!(page.batches.len(), 4);
    assert!(
        page.batches[2].changes.iter().any(
            |change| matches!(change,Change::RemovedRelation(r) if r.source==C && r.target==A)
        )
    );
    let expected = service.query(
        Query::Workbench,
        Shanghai,
        Some("2026-12-20".parse()?),
        None,
    )?;
    drop(service);
    let mut new = Resident::new(Workspace::open(dir.path())?, 16)?;
    assert_eq!(new.changes(initial, 32)?, page);
    assert_eq!(
        new.query(Query::Workbench, Shanghai, Some(expected.date), None)?,
        expected
    );
    assert_eq!(next(&mut new)?, [C, A, B]);
    Ok(())
}

#[test]
fn civil_boundaries_timezone_changes_and_sort_keys_are_not_commits() -> Result<()> {
    let (_dir, mut s) = setup(8)?;
    let day: NaiveDate = "2026-12-19".parse()?;
    let tomorrow = day.succ_opt().unwrap();
    let block = |id, end: &str| -> Result<Action> {
        Ok(Action::Schedule {
            id,
            block: Some(TimeBlock {
                start: "2026-12-19T15:30:00Z".parse()?,
                end: end.parse()?,
            }),
        })
    };
    assert_eq!(next(&mut s)?, [A, B]);
    submit(
        &mut s,
        vec![
            Action::Due {
                id: B,
                due: Some(day),
            },
            block(A, "2026-12-19T16:00:00Z")?,
            block(B, "2026-12-19T16:00:00.000000001Z")?,
        ],
    )?;
    assert_eq!(next(&mut s)?, [B, A]);
    let today = s.query(Query::Today, Shanghai, Some(day), None)?;
    assert_eq!(today.rows.len(), 2);
    let status = s.status()?;
    let review = s.query(Query::Review, Shanghai, Some(tomorrow), None)?;
    assert!(review.rows[0].overdue && !review.rows[0].unscheduled && !review.rows[0].yesterday);
    assert!(review.rows[1].yesterday && review.rows[1].unscheduled);
    assert_eq!(
        s.query(Query::Today, Shanghai, Some(tomorrow), None)?.rows[0]
            .item
            .id,
        B
    );
    assert!(
        s.query(Query::Today, UTC, Some(tomorrow), None)?
            .rows
            .is_empty()
    );
    assert_eq!(s.status()?, status);
    let ny = chrono_tz::America::New_York;
    let dst = "2026-11-01".parse()?;
    submit(
        &mut s,
        vec![Action::Schedule {
            id: A,
            block: Some(TimeBlock {
                start: "2026-11-01T05:30:00Z".parse()?,
                end: "2026-11-01T06:30:00Z".parse()?,
            }),
        }],
    )?;
    assert_eq!(s.query(Query::Today, ny, Some(dst), None)?.rows.len(), 1);
    Ok(())
}

#[cfg(feature = "meros-graph")]
#[test]
fn catch_up_coalesces_keys_but_audit_pages_keep_every_commit_and_exact_bases() -> Result<()> {
    let (_dir, mut s) = setup(3)?;
    let resolve = |s: &mut Resident, name: &str| {
        s.handle(Command::Resolve {
            targets: vec![name.to_owned()],
        })
    };
    resolve(&mut s, "Draft")?;
    let today = s.query(Query::Today, UTC, None, None)?;
    assert!(s.status()?.readiness.is_none());
    next(&mut s)?;
    let status = s.status()?;
    let base = today.cursor;
    for n in 0..3 {
        submit(&mut s, vec![rename(A, &format!("edit {n}"))])?;
    }
    let head = s.workspace.head().clone();
    resolve(&mut s, "edit 2")?;
    let new = s.status()?;
    assert_eq!(new.calendar.as_ref().unwrap().cursor, head);
    assert_eq!(
        new.calendar.unwrap().refreshed_items,
        status.calendar.unwrap().refreshed_items
    );
    assert_eq!(new.titles.unwrap().refreshed_items, 4);
    assert_eq!(new.readiness.unwrap().cursor, base);
    let p = s.changes(base.clone(), 2)?;
    assert_eq!(p.batches.len(), 2);
    assert_eq!(p, s.changes(base.clone(), 2)?);
    assert_eq!(
        s.changes(p.batches[1].cursor.clone(), 2)?.batches[0].cursor,
        head
    );
    for mut wrong in [head.clone(), base.clone()] {
        wrong.digest = "bad".into();
        assert!(s.changes(wrong.clone(), 1).is_err());
        wrong.epoch = Id::new_v4();
        assert!(s.changes(wrong, 1).is_err());
    }
    submit(&mut s, vec![rename(A, "Review")])?;
    assert!(resolve(&mut s, "Review").is_err());
    assert_eq!(next(&mut s)?, [A, B]);
    assert_eq!(s.status()?.readiness.unwrap().rebuilds, 1);
    let disk = s.changes(base, 2)?;
    assert_eq!(disk.batches, p.batches);
    assert_eq!(s.status()?.journal_pages, 1);
    Ok(())
}

#[cfg(feature = "meros-graph")]
#[test]
fn partial_consumer_failure_does_not_reject_or_repeat_business_commit() -> Result<()> {
    let (_dir, mut s) = setup(4)?;
    let resolve = |s: &mut Resident| {
        s.handle(Command::Resolve {
            targets: vec!["Review".into()],
        })
    };
    resolve(&mut s)?;
    assert_eq!(next(&mut s)?, [A, B]);
    // Corrupt only the derived posting. Refresh A, then fail on B.
    s.titles.forget_title("Review");
    let req = request(&s, vec![rename(A, "Revised"), rename(B, "Check")]);
    let committed = s.submit(&req)?;
    let lookup = || Command::Resolve {
        targets: vec!["Check".into()],
    };
    assert!(
        s.handle(lookup())
            .unwrap_err()
            .to_string()
            .contains("missing title index")
    );
    assert!(s.status()?.titles.is_none());
    assert_eq!(next(&mut s)?, [B, A]);
    assert_eq!(s.status()?.readiness.unwrap().rebuilds, 1);
    let Reply::Resolved { cursor, items } = s.handle(lookup())? else {
        panic!()
    };
    assert_eq!(cursor, committed.cursor);
    assert_eq!(items[0].id, B);
    assert!(resolve(&mut s).is_err());
    assert_eq!(s.submit(&req)?, committed);
    assert_eq!(s.status()?.published, 2);
    assert_eq!(s.changes(req.base, 8)?.batches.len(), 1);
    Ok(())
}

#[test]
fn pending_budget_counts_unique_keys_and_overflow_rebuilds() -> Result<()> {
    let (_dir, mut s) = setup(2)?;
    next(&mut s)?;
    let state = s.workspace.current()?;
    let base = s.workspace.head();
    let mut head = base.clone();
    head.seq += 1;
    head.digest = "a".repeat(64);
    let n = indexes::MAX_PENDING + 1;
    s.readiness.track(base, &head, vec![A; n]);
    s.readiness.catch_up(state, &head)?;
    assert_eq!(s.readiness.progress.as_ref().unwrap().refreshed_items, 4);
    let later = Cursor {
        seq: head.seq + 1,
        digest: "b".repeat(64),
        ..head.clone()
    };
    s.readiness.track(
        &head,
        &later,
        (1..=n).map(|i| Id::from_u128(i as u128)).collect(),
    );
    s.readiness.catch_up(state, &later)?;
    assert_eq!(s.readiness.progress.unwrap().rebuilds, 2);
    Ok(())
}

#[test]
fn missing_publication_rebuilds_only_the_lagging_subscriber() -> Result<()> {
    let (_dir, mut s) = setup(2)?;
    next(&mut s)?;
    s.query(Query::Today, UTC, None, None)?;
    submit(&mut s, vec![rename(A, "ZZ")])?;
    // Drop a dirty notification, then receive a contiguous later commit.
    let mut alien = s.workspace.head().clone();
    alien.digest = "foreign".into();
    s.readiness.track(&alien, s.workspace.head(), vec![C]);
    submit(&mut s, vec![rename(B, "AB")])?;
    assert_eq!(next(&mut s)?, [B, A]);
    let status = s.status()?;
    assert_eq!(status.readiness.unwrap().rebuilds, 2);
    assert_eq!(status.calendar.unwrap().rebuilds, 1);
    Ok(())
}

#[test]
fn missing_window_never_means_empty_delta_or_implicit_reset() -> Result<()> {
    let (_dir, mut s) = setup(0)?;
    let first = s.workspace.head().clone();
    next(&mut s)?;
    let commit = submit(&mut s, vec![Action::Done { items: vec![A, B] }])?;
    assert_eq!(next(&mut s)?, [C]);
    let page = s.changes(first.clone(), 1)?;
    assert_eq!(page.batches[0].cursor, commit.cursor);
    assert_eq!(s.status()?.readiness.unwrap().rebuilds, 1);
    let mut alien = first;
    alien.root = Id::new_v4();
    assert!(s.changes(alien, 1).is_err());
    assert!(s.changes(commit.cursor, 1)?.batches.is_empty());
    Ok(())
}

mod scoped_plans {
    use super::*;
    use mcbtodo_domain::{Edit, planning::*};

    fn review(s: &mut Resident, scope: Id, request: PlanRequest) -> Result<DayPlan> {
        let PlanResponse::Plan(p) = s.planning_in(Some(scope), UTC, request)? else {
            panic!("expected plan")
        };
        Ok(*p)
    }

    fn draft(edits: Vec<Edit>) -> PlanRequest {
        PlanRequest::Draft {
            source: "studio".into(),
            edits,
        }
    }

    fn apply(p: &DayPlan) -> PlanRequest {
        PlanRequest::Apply {
            id: p.id,
            proof: p.proof.clone(),
        }
    }

    fn group(home: Id, id: Id) -> Action {
        Action::Scope {
            id,
            home,
            name: "Studio".into(),
            project: None,
        }
    }

    fn create(key: &str, requires: &[&str]) -> Edit {
        Edit::Create {
            key: key.into(),
            title: key.into(),
            requires: requires.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn undo(p: &DayPlan) -> PlanRequest {
        PlanRequest::Undo {
            id: p.id,
            proof: p.proof.clone(),
        }
    }

    #[test]
    fn partial_creation_graph_survives_restart_and_disappears_from_every_view_on_undo() -> Result<()>
    {
        let (dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let p = review(
            &mut s,
            root,
            draft(vec![
                create("test", &["@map", "@translate"]),
                create("map", &["@read"]),
                create("translate", &["@read"]),
                create("read", &[]),
                create("later", &[]),
            ]),
        )?;
        let ids: Vec<_> = p.rows.iter().map(|r| r.id).collect();
        assert_eq!(next(&mut s)?, [A, B]);
        assert!(p.issues.is_empty());
        let mut rows = p.choices();
        rows[3].selected = false;
        let invalid = review(
            &mut s,
            root,
            PlanRequest::Revise {
                id: p.id,
                proof: p.proof.clone(),
                rows: rows.clone(),
            },
        )?;
        assert!(invalid.issues.iter().any(|e| e.reason
            == mcbtodo_domain::planning::PlanIssueReason::PrerequisiteUnselected
            && e.row.is_some()));
        assert!(review(&mut s, root, apply(&invalid)).is_err());
        assert!(review(&mut s, root, apply(&p)).is_err());
        rows[3].selected = true;
        rows[4].selected = false;
        let Edit::Create { title, .. } = &mut rows[3].edit else {
            unreachable!()
        };
        *title = "Sv39".into();
        let valid = review(
            &mut s,
            root,
            PlanRequest::Revise {
                id: p.id,
                proof: invalid.proof,
                rows,
            },
        )?;
        assert_eq!(valid.rows[3].id, ids[3]);
        let before = s.workspace.head().clone();
        let applied = review(&mut s, root, apply(&valid))?;
        assert_eq!(applied.status, PlanStatus::Applied);
        assert_eq!(s.workspace.head().seq, before.seq + 1);
        assert_eq!(review(&mut s, root, apply(&valid))?, applied);
        assert!(s.workspace.current()?.item(ids[4]).is_none());
        drop(s);
        let mut s = Resident::new(Workspace::open(dir.path())?, 16)?;
        let why = Query::Why {
            targets: vec!["test".into()],
        };
        let blockers = s.query(why.clone(), UTC, None, None)?.rows[0]
            .blocked_by
            .clone();
        assert_eq!(
            BTreeSet::from_iter(blockers),
            BTreeSet::from([ids[1], ids[2]])
        );
        assert_eq!(next(&mut s)?, [A, B, ids[3]]);
        let board = s.board(UTC, None, None)?.view;
        let withdrawn = review(&mut s, root, undo(&applied))?;
        assert_eq!(withdrawn.status, PlanStatus::Undone);
        assert_eq!(review(&mut s, root, undo(&applied))?, withdrawn);
        let delta = s.board(UTC, None, Some((board.cursor, board.date)))?;
        if !delta.reset {
            assert_eq!(
                BTreeSet::from_iter(delta.removed),
                BTreeSet::from_iter(ids[..4].iter().copied())
            );
        }
        assert_eq!(next(&mut s)?, [A, B]);
        assert!(s.query(why, UTC, None, None).is_err());
        assert_eq!(s.board(UTC, None, None)?.view.rows.len(), 3);
        drop(s);
        let mut s = Resident::new(Workspace::open(dir.path())?, 16)?;
        assert_eq!(
            review(&mut s, root, PlanRequest::Show { id: p.id })?,
            withdrawn
        );
        assert_eq!(next(&mut s)?, [A, B]);
        Ok(())
    }

    #[test]
    fn unapproved_draft_cannot_lock_a_creation_or_resurrect_its_withdrawn_prerequisite()
    -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let a = review(&mut s, root, draft(vec![create("idea", &[])]))?;
        let a = review(&mut s, root, apply(&a))?;
        let b = review(
            &mut s,
            root,
            draft(vec![create("later", &[&a.rows[0].id.to_string()])]),
        )?;
        review(&mut s, root, undo(&a))?;
        let latest = review(&mut s, root, PlanRequest::Show { id: b.id })?;
        assert!(!latest.issues.is_empty());
        assert!(review(&mut s, root, apply(&b)).is_err());
        assert!(review(&mut s, root, apply(&latest)).is_err());
        assert!(s.workspace.current()?.item(b.rows[0].id).is_none());
        Ok(())
    }

    #[test]
    fn creation_rejects_cycles_stale_inputs_and_withdrawal_after_use() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let cycle = review(
            &mut s,
            root,
            draft(vec![create("a", &["@b"]), create("b", &["@a"])]),
        )?;
        assert!(!cycle.issues.is_empty());
        assert!(review(&mut s, root, apply(&cycle)).is_err());
        let proposed = review(
            &mut s,
            root,
            draft(vec![create("child", &[&A.to_string()])]),
        )?;
        submit(&mut s, vec![Action::Done { items: vec![A] }])?;
        assert!(review(&mut s, root, apply(&proposed)).is_err());
        let p = review(&mut s, root, PlanRequest::Show { id: proposed.id })?;
        assert!(p.rows[0].after.contains("就绪"));
        let applied = review(&mut s, root, apply(&p))?;
        let child = applied.rows[0].id;
        submit(
            &mut s,
            vec![Action::Require {
                id: B,
                prerequisite: child,
                present: true,
            }],
        )?;
        let blocked = review(&mut s, root, PlanRequest::Show { id: p.id })?;
        assert!(!blocked.issues.is_empty());
        assert!(review(&mut s, root, undo(&blocked)).is_err());
        assert_eq!(
            submit(&mut s, vec![Action::Done { items: vec![child] }])?.unlocked,
            [B]
        );
        Ok(())
    }

    fn slot() -> Result<TimeBlock> {
        Ok(TimeBlock {
            start: "2026-12-19T09:00:00Z".parse()?,
            end: "2026-12-19T10:00:00Z".parse()?,
        })
    }

    #[test]
    fn dense_calendar_bounds_advice_but_keeps_every_change_and_review_guard() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let block = slot()?;
        for i in 0..70 {
            let id = Id::from_u128(i + 100);
            submit(
                &mut s,
                vec![
                    Action::Add {
                        id,
                        home: root,
                        title: format!("Meeting {i}"),
                        requires: vec![],
                    },
                    Action::Schedule {
                        id,
                        block: Some(block),
                    },
                ],
            )?;
        }
        let req = request(
            &s,
            vec![Action::Schedule {
                id: A,
                block: Some(block),
            }],
        );
        let daily = |preview| Command::Daily {
            request: req.clone(),
            timezone: "UTC".into(),
            preview,
            confirm: None,
        };
        let Reply::Review(reviewed) = s.handle(daily(true))? else {
            panic!("explicit preview should still show parallel work");
        };
        assert_eq!(reviewed.conflicts.len(), 64);
        assert!(reviewed.conflicts.last().unwrap().contains("省略"));
        assert!(matches!(s.handle(daily(false))?, Reply::Receipt(_)));
        let schedule = |id: Id| Edit::Schedule {
            target: id.to_string(),
            revision: None,
            start: block.start.to_rfc3339(),
            end: block.end.to_rfc3339(),
            replace: None,
            preview: false,
        };
        let plan = review(&mut s, root, draft(vec![schedule(B), schedule(C)]))?;
        assert!(plan.issues.is_empty(), "{:?}", plan.issues);
        assert_eq!(plan.conflicts.len(), 64);
        assert_eq!(plan.rows.len(), 2);
        assert!(s.workspace.current()?.item(B).unwrap().block.is_none());
        // Change only a slot omitted from the notice list. The existing
        // review must expire despite identical visible advice.
        submit(
            &mut s,
            vec![Action::Schedule {
                id: Id::from_u128(169),
                block: None,
            }],
        )?;
        assert!(review(&mut s, root, apply(&plan)).is_err());
        let refreshed = review(&mut s, root, PlanRequest::Show { id: plan.id })?;
        assert_eq!(refreshed.conflicts, plan.conflicts);
        assert_ne!(refreshed.proof, plan.proof);
        review(&mut s, root, apply(&refreshed))?;
        for id in [B, C] {
            assert_eq!(s.workspace.current()?.item(id).unwrap().block, Some(block));
        }
        Ok(())
    }

    #[test]
    fn batch_moves_check_only_the_selected_final_intervals() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let first = slot()?;
        let hour = chrono::Duration::hours(1);
        let second = TimeBlock {
            start: first.end,
            end: first.end + hour,
        };
        submit(
            &mut s,
            vec![
                Action::Schedule {
                    id: A,
                    block: Some(first),
                },
                Action::Schedule {
                    id: B,
                    block: Some(second),
                },
            ],
        )?;
        let schedule =
            |id: Id, original: TimeBlock, start: chrono::DateTime<chrono::Utc>| -> Result<Edit> {
                Ok(Edit::Schedule {
                    target: id.to_string(),
                    revision: None,
                    start: start.to_rfc3339(),
                    end: (start + hour).to_rfc3339(),
                    replace: Some(mcbtodo_domain::time::DateTimeSpan::from_utc(
                        original.start,
                        original.end,
                        UTC,
                    )?),
                    preview: false,
                })
            };
        // Swap adjacent hours. Both original slots are vacated by this batch.
        let swap = review(
            &mut s,
            root,
            draft(vec![
                schedule(A, first, second.start)?,
                schedule(B, second, first.start)?,
            ]),
        )?;
        assert!(swap.issues.is_empty() && swap.conflicts.is_empty());
        let mut rows = swap.choices();
        rows[1].selected = false;
        let partial = review(
            &mut s,
            root,
            PlanRequest::Revise {
                id: swap.id,
                proof: swap.proof,
                rows,
            },
        )?;
        assert!(partial.issues.is_empty());
        assert_eq!(partial.conflicts.len(), 1);
        assert!(partial.conflicts[0].detail.contains("Review"));

        // Tomorrow was empty. Two overlapping new slots still form one pair.
        let tomorrow = first.start + chrono::Duration::days(1);
        let overlap = review(
            &mut s,
            root,
            draft(vec![
                schedule(A, first, tomorrow)?,
                schedule(B, second, tomorrow + chrono::Duration::minutes(30))?,
            ]),
        )?;
        assert!(overlap.issues.is_empty());
        assert_eq!(overlap.conflicts.len(), 1);
        Ok(())
    }

    #[test]
    fn slot_conflict_rechecks_the_selected_calendar_and_preserves_later_edits() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let scope = Id::new_v4();
        submit(
            &mut s,
            vec![group(root, scope), Action::Collect { scope, item: A }],
        )?;
        let p = review(
            &mut s,
            scope,
            draft(vec![Edit::Schedule {
                target: "Draft".into(),
                revision: None,
                start: "2026-12-19T09:00".into(),
                end: "10:00".into(),
                replace: None,
                preview: false,
            }]),
        )?;
        assert!(p.conflicts.is_empty());
        submit(
            &mut s,
            vec![Action::Schedule {
                id: B,
                block: Some(slot()?),
            }],
        )?;
        assert!(review(&mut s, scope, apply(&p)).is_err());
        let p = review(&mut s, scope, PlanRequest::Show { id: p.id })?;
        assert_eq!(p.conflicts.len(), 1);
        assert!(!p.conflicts[0].detail.contains("Review"));
        assert!(!p.conflicts[0].detail.contains(&B.to_string()));
        let p = review(&mut s, scope, apply(&p))?;
        assert_eq!(p.status, PlanStatus::Applied);
        submit(&mut s, vec![rename(A, "Later")])?;
        let stale = review(&mut s, scope, PlanRequest::Show { id: p.id })?;
        assert!(!stale.issues.is_empty());
        assert!(
            review(
                &mut s,
                scope,
                PlanRequest::Undo {
                    id: p.id,
                    proof: stale.proof
                }
            )
            .is_err()
        );
        assert_eq!(s.workspace.current()?.item(A).unwrap().block, Some(slot()?));
        Ok(())
    }

    fn dependency(target: Id, prerequisite: Id, add: bool) -> Edit {
        Edit::Dependency {
            target: target.to_string(),
            prerequisite: prerequisite.to_string(),
            revision: None,
            add,
        }
    }

    #[test]
    fn dependency_decisions_track_both_revisions_even_when_titles_are_restored() -> Result<()> {
        for (edit, changed) in [
            (dependency(A, B, true), A),
            (dependency(A, B, true), B),
            (dependency(C, B, false), C),
            (dependency(C, B, false), B),
            (create("child", &[&B.to_string()]), B),
        ] {
            let (dir, mut s) = setup(8)?;
            let root = s.workspace.head().root;
            let title = s.workspace.current()?.item(changed).unwrap().title.clone();
            let add = !matches!(edit, Edit::Dependency { add: false, .. });
            let original = review(&mut s, root, draft(vec![edit]))?;
            let item = original.rows[0].id;
            let show = || PlanRequest::Show { id: original.id };
            let edit_and_restore = |s: &mut Resident| -> Result<DayPlan> {
                submit(s, vec![rename(changed, "Revised")])?;
                let renamed = review(s, root, show())?;
                submit(s, vec![rename(changed, &title)])?;
                Ok(renamed)
            };
            let reject = |s: &mut Resident, request| {
                let error = review(s, root, request).unwrap_err();
                assert_eq!(
                    error.downcast_ref::<FailureCode>(),
                    Some(&FailureCode::Conflict)
                );
            };

            edit_and_restore(&mut s)?;
            let head = s.workspace.head().clone();
            reject(&mut s, apply(&original));
            assert_eq!(*s.workspace.head(), head);
            let fresh = review(&mut s, root, show())?;
            assert_ne!(original.proof, fresh.proof);

            let applied = review(&mut s, root, apply(&fresh))?;
            assert!(applied.issues.is_empty(), "{:?}", applied.issues);
            let edge = s.workspace.current()?.requirement(item, B);
            assert_eq!(edge.is_some(), add);
            let renamed = edit_and_restore(&mut s)?;
            let head = s.workspace.head().clone();
            let blocked = review(&mut s, root, show())?;
            assert_ne!(
                applied.proof, blocked.proof,
                "dependency {item} → {B}, changed {changed}"
            );
            assert!(!renamed.issues.is_empty() && !blocked.issues.is_empty());
            assert_ne!(renamed.proof, blocked.proof);
            for reopen in [false, true] {
                if reopen {
                    drop(s);
                    s = Resident::new(Workspace::open(dir.path())?, 8)?;
                }
                assert_eq!(review(&mut s, root, show())?, blocked);
                assert_eq!(review(&mut s, root, apply(&fresh))?, blocked);
                reject(&mut s, undo(&applied));
                reject(&mut s, undo(&blocked));
                assert_eq!(s.workspace.current()?.requirement(item, B), edge);
                assert_eq!(*s.workspace.head(), head);
            }
        }
        Ok(())
    }

    #[test]
    fn undo_checks_selected_dependencies_after_all_approved_edits() -> Result<()> {
        let (dir, mut s) = setup(8)?;
        let root = s.workspace.head().root;
        let edits = vec![
            dependency(A, B, true),
            Edit::Rename {
                target: B.to_string(),
                revision: None,
                title: "Approved".into(),
            },
            dependency(C, B, false),
        ];
        let plan = review(&mut s, root, draft(edits))?;
        let mut rows = plan.choices();
        rows[2].selected = false;
        let selected = review(
            &mut s,
            root,
            PlanRequest::Revise {
                id: plan.id,
                proof: plan.proof,
                rows,
            },
        )?;
        let applied = review(&mut s, root, apply(&selected))?;
        assert!(applied.issues.is_empty());
        assert!(s.workspace.current()?.requirement(A, B).is_some());
        let untouched = s.workspace.current()?.requirement(C, B).unwrap();
        let unrelated = Action::Add {
            id: Id::new_v4(),
            home: root,
            title: "Unrelated".into(),
            requires: vec![],
        };
        submit(&mut s, vec![rename(C, "Unselected"), unrelated])?;
        assert_eq!(
            review(&mut s, root, PlanRequest::Show { id: plan.id })?,
            applied
        );
        let undone = review(&mut s, root, undo(&applied))?;
        let head = s.workspace.head().clone();
        drop(s);
        let mut s = Resident::new(Workspace::open(dir.path())?, 8)?;
        assert_eq!(review(&mut s, root, undo(&applied))?, undone);
        assert_eq!(*s.workspace.head(), head);
        let state = s.workspace.current()?;
        assert!(state.requirement(A, B).is_none());
        assert_eq!(state.requirement(C, B), Some(untouched));
        assert_eq!(state.item(B).unwrap().title, "Review");
        assert_eq!(state.item(C).unwrap().title, "Unselected");
        Ok(())
    }

    #[test]
    fn cycle_and_replaced_dependency_cannot_be_approved_or_reverted() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let needs = |id: Id| draft(vec![dependency(A, id, true)]);
        let cycle = review(&mut s, root, needs(C))?;
        assert!(!cycle.issues.is_empty());
        assert!(review(&mut s, root, apply(&cycle)).is_err());
        let draft = review(&mut s, root, needs(B))?;
        let p = review(&mut s, root, apply(&draft))?;
        let first = s.workspace.current()?.requirement(A, B).unwrap();
        for present in [false, true] {
            submit(
                &mut s,
                vec![Action::Require {
                    id: A,
                    prerequisite: B,
                    present,
                }],
            )?;
        }
        assert_ne!(s.workspace.current()?.requirement(A, B), Some(first));
        let p = review(&mut s, root, PlanRequest::Show { id: p.id })?;
        assert!(p.issues.iter().any(
            |issue| issue.reason == mcbtodo_domain::planning::PlanIssueReason::RevisionChanged
        ));
        assert!(
            review(
                &mut s,
                root,
                PlanRequest::Undo {
                    id: p.id,
                    proof: p.proof
                }
            )
            .is_err()
        );
        Ok(())
    }

    #[test]
    fn scoped_batch_resolves_new_edges_and_rejects_foreign_endpoints_atomically() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let scope = Id::new_v4();
        submit(&mut s, vec![group(root, scope)])?;
        let [x, y] = [Id::new_v4(), Id::new_v4()];
        let add = |id, deps| Action::Add {
            id,
            home: scope,
            title: "Draft".into(),
            requires: deps,
        };
        let scoped = |s: &Resident, actions| Command::Scoped {
            scope,
            operation: Box::new(Command::Work(request(s, actions))),
        };
        assert!(
            s.handle(scoped(&s, vec![add(x, vec![]), add(y, vec![A])]))
                .is_err()
        );
        assert!(s.workspace.current()?.item(x).is_none());
        s.handle(scoped(&s, vec![add(x, vec![]), add(y, vec![x])]))?;
        assert!(s.workspace.current()?.requirement(y, x).is_some());
        let title = || {
            draft(vec![Edit::Rename {
                target: "Draft".into(),
                revision: None,
                title: "After".into(),
            }])
        };
        assert!(review(&mut s, scope, title()).is_err());
        let p = review(&mut s, root, title())?;
        assert_eq!(p.rows[0].id, A);
        assert!(review(&mut s, scope, apply(&p)).is_err());
        Ok(())
    }

    #[cfg(feature = "meros-graph")]
    #[test]
    fn delayed_collection_drops_work_withdrawn_after_detaching() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let scope = Id::new_v4();
        submit(&mut s, vec![group(root, scope)])?;
        let draft = review(&mut s, root, draft(vec![create("shared", &[])]))?;
        let p = review(&mut s, root, apply(&draft))?;
        let item = p.rows[0].id;
        submit(&mut s, vec![Action::Collect { scope, item }])?;
        let old = s.board_in(Some(scope), UTC, None, None)?.view;
        assert_eq!(old.rows[0].item.id, item);
        submit(&mut s, vec![Action::Remove { scope, item }])?;
        review(&mut s, root, undo(&p))?;
        let delta = s.board_in(
            Some(scope),
            UTC,
            Some(old.date),
            Some((old.cursor, old.date)),
        )?;
        assert!(!delta.reset);
        assert_eq!(delta.removed, [item]);
        Ok(())
    }

    #[cfg(feature = "meros-graph")]
    #[test]
    fn plan_list_and_updates_hint_only_at_selected_work() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let date = "2026-12-21".parse()?;
        let due = |id: Id| Edit::Due {
            target: id.to_string(),
            revision: None,
            date: Some(date),
        };
        let p = review(&mut s, root, draft(vec![due(A), due(B)]))?;
        let cursor = s.workspace.head().clone();
        let mut rows = p.choices();
        rows[0].selected = false;
        let revised = review(
            &mut s,
            root,
            PlanRequest::Revise {
                id: p.id,
                proof: p.proof,
                rows,
            },
        )?;
        review(&mut s, root, apply(&revised))?;
        let delta = s.board_in(Some(root), UTC, Some(date), Some((cursor, date)))?;
        assert!(!delta.reset);
        let full = s.board_in(Some(root), UTC, Some(date), None)?;
        assert_eq!(delta.plans, full.plans);
        let plans = full.plans.unwrap();
        assert_eq!(
            plans[0].first_selected,
            Some(PlanHint {
                title: "Review".into(),
                due: Some(date)
            })
        );
        Ok(())
    }

    #[test]
    fn moving_a_target_keeps_the_open_plan_readable_and_removes_the_right_row() -> Result<()> {
        let (_dir, mut s) = setup(16)?;
        let root = s.workspace.head().root;
        let scope = Id::new_v4();
        submit(&mut s, vec![group(root, scope)])?;
        let p = review(
            &mut s,
            root,
            draft(vec![Edit::Rename {
                target: "Draft".into(),
                revision: None,
                title: "Root edit".into(),
            }]),
        )?;
        let date = "2026-12-19".parse()?;
        let cursor = s.workspace.head().clone();
        submit(&mut s, vec![Action::Move { id: A, home: scope }])?;
        submit(&mut s, vec![rename(A, "Confidential")])?;
        let delta = s.board_in(Some(root), UTC, Some(date), Some((cursor, date)))?;
        let incremental = cfg!(feature = "meros-graph");
        let removed: &[Id] = if incremental { &[A] } else { &[] };
        assert_eq!(delta.reset, !incremental);
        assert_eq!(delta.removed, removed);
        let why = s.query_in(
            Some(root),
            Query::Why {
                targets: vec![C.to_string()],
            },
            UTC,
            Some(date),
            None,
        )?;
        assert_eq!(why.rows[0].outside_blockers, Some(1));
        assert_eq!(why.rows[0].blocked_by, [B]);
        assert!(delta.view.rows.iter().all(|r| r.item.id != A));
        assert!(review(&mut s, root, apply(&p)).is_err());
        let old = review(&mut s, root, PlanRequest::Show { id: p.id })?;
        assert!(!old.issues.is_empty());
        assert_eq!(old.rows[0].title, "Draft");
        assert!(review(&mut s, root, apply(&old)).is_err());
        let cursor = s.workspace.head().clone();
        submit(&mut s, vec![rename(A, "Another")])?;
        let quiet = s.board_in(Some(root), UTC, Some(date), Some((cursor, date)))?;
        assert!(quiet.removed.is_empty());
        if incremental {
            assert!(quiet.view.rows.is_empty());
        } else {
            assert_eq!(quiet.view.rows, delta.view.rows);
        }
        submit(
            &mut s,
            vec![Action::Collect {
                scope: root,
                item: A,
            }],
        )?;
        let back = s.board_in(Some(root), UTC, Some(date), Some((quiet.view.cursor, date)))?;
        let mut rows = back.view.rows.iter();
        let restored = if incremental {
            rows.next()
        } else {
            rows.find(|row| row.item.id == A)
        }
        .unwrap();
        assert_eq!(restored.item.id, A);
        assert_eq!(restored.item.title, "Another");
        submit(
            &mut s,
            vec![Action::Remove {
                scope: root,
                item: A,
            }],
        )?;
        let gone = s.board_in(Some(root), UTC, Some(date), Some((back.view.cursor, date)))?;
        assert_eq!(gone.removed, removed);
        if !incremental {
            assert_eq!(gone.view.rows, delta.view.rows);
        }
        Ok(())
    }
}

mod access;
mod activity;
mod week;

#[test]
fn segments_secondary_calendar_index_visibility_confirmation_and_recovery() -> Result<()> {
    let (_dir, mut s) = setup(8)?;
    let home = s.workspace.head().root;
    let first = TimeBlock {
        start: "2026-12-17T16:00:00Z".parse()?,
        end: "2026-12-17T17:00:00Z".parse()?,
    };
    let second = TimeBlock {
        start: "2026-12-19T15:00:00Z".parse()?,
        end: "2026-12-19T17:00:00Z".parse()?,
    };
    let day = "2026-12-20".parse()?;
    submit(
        &mut s,
        vec![Action::Segments {
            id: A,
            blocks: vec![first, second],
        }],
    )?;
    let today = s.query(Query::Today, Shanghai, Some(day), None)?;
    assert_eq!(today.rows.len(), 1);
    assert_eq!(today.group_indices(Shanghai)[2], [0]);
    assert!(s.query(Query::Today, UTC, Some(day), None)?.rows.is_empty());
    let req = request(
        &s,
        vec![Action::Segments {
            id: B,
            blocks: vec![second],
        }],
    );
    assert!(
        s.daily(Some(Id::new_v4()), req.clone(), Shanghai, true, None)
            .is_err()
    );
    let daily = |request, preview, confirm| Command::Scoped {
        scope: home,
        operation: Box::new(Command::Daily {
            request,
            timezone: "Asia/Shanghai".into(),
            preview,
            confirm,
        }),
    };
    let Reply::Review(review) = s.handle(daily(req.clone(), true, None))? else {
        panic!("expected review")
    };
    assert_eq!(review.conflicts.len(), 1);
    assert!(review.conflicts[0].contains("Draft"));
    assert_eq!(s.workspace.head(), &req.base);
    let Reply::Receipt(result) = s.handle(daily(req, false, Some(review.proof)))? else {
        panic!("expected receipt")
    };
    let undo = request(
        &s,
        vec![Action::Undo {
            commit: result.commit.unwrap(),
        }],
    );
    assert!(matches!(
        s.handle(daily(undo, false, None))?,
        Reply::Receipt(_)
    ));
    let moved = TimeBlock {
        start: second.start + chrono::Duration::days(2),
        end: second.end + chrono::Duration::days(2),
    };
    submit(
        &mut s,
        vec![Action::Segments {
            id: A,
            blocks: vec![first, moved],
        }],
    )?;
    assert!(
        s.query(Query::Today, Shanghai, Some(day), None)?
            .rows
            .is_empty()
    );
    assert!(
        s.query(Query::Review, Shanghai, Some(day), None)?
            .rows
            .iter()
            .all(|r| r.item.id != A || !r.unscheduled)
    );
    Ok(())
}
