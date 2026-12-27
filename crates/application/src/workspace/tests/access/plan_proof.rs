use super::*;
use chrono::{Duration, TimeZone, Utc};
use mcbtodo_domain::{
    planning::{DayPlan, PlanChoice, PlanStatus},
    time::DateTimeSpan,
    workspace::{Snapshot, access::Effect},
};

const X: Id = Id::from_u128(4);
const Y: Id = Id::from_u128(5);
const PRIVATE_TITLE: &str = "Private appointment";

fn slot(hour: u32) -> TimeBlock {
    let start = Utc.with_ymd_and_hms(2026, 12, 19, hour, 0, 0).unwrap();
    TimeBlock {
        start,
        end: start + Duration::hours(1),
    }
}

fn schedule(id: Id, hour: u32) -> Action {
    Action::Schedule {
        id,
        block: Some(slot(hour)),
    }
}

fn book(id: Id, start: &str, end: &str, replace: Option<DateTimeSpan>) -> Edit {
    Edit::Schedule {
        target: id.to_string(),
        revision: None,
        start: format!("2026-12-19T{start}"),
        end: end.into(),
        replace,
        preview: false,
    }
}

// Independent reference for this fixture: all items are active, on one UTC
// day, with no deadlines. Apply both intended edits to the owner's full set
// before scanning it. Neither the returned plan nor any index is an input.
fn final_items(base: &Snapshot) -> Vec<WorkItem> {
    let mut items = base.items.clone();
    for (id, prior, hour) in [(A, None, 9), (C, Some(slot(9)), 10)] {
        let item = items.iter_mut().find(|w| w.id == id).unwrap();
        assert_eq!(item.block, prior);
        item.block = Some(slot(hour));
        item.rev += 1;
    }
    items
}

fn notices(base: &Snapshot) -> Vec<mcbtodo_domain::planning::PlanConflict> {
    let items = final_items(base);
    let mut lines = Vec::new();
    for target in items.iter().filter(|w| matches!(w.id, A | C)) {
        let a = target.block.unwrap();
        for other in &items {
            let Some(b) = other.block else { continue };
            if target.id == other.id || a.start.max(b.start) >= a.end.min(b.end) {
                continue;
            }
            let detail = if other.home == base.cursor.root {
                format!(
                    "{} ({}) {}–{} +00:00",
                    other.title,
                    other.id,
                    b.start.format("%F %H:%M"),
                    b.end.format("%H:%M")
                )
            } else {
                "其他范围已占用".into()
            };
            lines.push(mcbtodo_domain::planning::PlanConflict {
                row: None,
                work: Some(target.id),
                hidden: other.home != base.cursor.root,
                detail,
            });
        }
    }
    lines
}

struct Desk {
    app: Resident,
    _dir: TempDir,
    user: Id,
    ticket: Id,
    original: Id,
}

impl Desk {
    fn new() -> Result<Self> {
        let (dir, mut app) = setup(16)?;
        let home = Id::new_v4();
        let mut actions = vec![
            Action::Scope {
                id: home,
                home: app.workspace.head().root,
                name: "Other".into(),
                project: None,
            },
            schedule(C, 9),
        ];
        actions.extend([X, Y].map(|id| Action::Add {
            id,
            home,
            title: PRIVATE_TITLE.into(),
            requires: vec![],
        }));
        submit(&mut app, actions)?;
        let (user, ticket) = user(&mut app, "planner")?;
        // Revoking Decide must leave enough access to inspect the same proof.
        grant(&mut app, user, &[Right::Read, Right::Draft])?;
        let original = grant(&mut app, user, &[Right::Read, Right::Decide])?;
        Ok(Self {
            app,
            _dir: dir,
            user,
            ticket,
            original,
        })
    }

    fn peer(&mut self, command: Command) -> Result<Reply> {
        let reply = self.app.handle_as(named(self.ticket), command);
        let text = match &reply {
            Ok(r) => serde_json::to_string(r)?,
            Err(e) => format!("{e:#}"),
        };
        assert!(!text.contains(PRIVATE_TITLE));
        for id in [X, Y] {
            assert!(!text.contains(&id.to_string()));
        }
        reply
    }

    fn rights(&mut self, decide: bool) -> Result<()> {
        let Reply::Identity(me) = self.peer(Command::Whoami)? else {
            panic!("expected identity")
        };
        assert!(!me.user.owner);
        assert_eq!((me.user.id, me.session), (self.user, Some(self.ticket)));
        assert_eq!(&me.cursor, self.app.workspace.head());
        assert_eq!(me.scope, me.cursor.root);
        let mut expected = BTreeSet::from([Right::Read, Right::Draft]);
        if decide {
            expected.insert(Right::Decide);
        }
        assert_eq!(me.rights, expected);
        Ok(())
    }

    fn call(&mut self, request: PlanRequest) -> Result<DayPlan> {
        let Reply::Plan(PlanResponse::Plan(p)) = self.peer(plan(request))? else {
            panic!("expected plan")
        };
        Ok(*p)
    }

    fn draft(&mut self) -> Result<DayPlan> {
        let before = self.app.workspace.snapshot()?;
        let old = slot(9);
        let replace = DateTimeSpan::from_utc(old.start, old.end, UTC)?;
        let p = self.call(PlanRequest::Draft {
            source: "shell".into(),
            edits: vec![
                book(A, "09:00", "10:00", None),
                book(C, "10:00", "11:00", Some(replace)),
            ],
        })?;
        assert_eq!(before.items, self.app.workspace.snapshot()?.items);
        assert_eq!(p, self.show(p.id)?);
        Ok(p)
    }

    fn show(&mut self, id: Id) -> Result<DayPlan> {
        let base = self.app.workspace.snapshot()?;
        let p = self.call(PlanRequest::Show { id })?;
        assert_eq!(base, self.app.workspace.snapshot()?);
        assert_eq!((p.id, p.status), (id, PlanStatus::Draft));
        let selected = p.rows.iter().filter(|r| r.selected).map(|r| r.id);
        assert!(selected.eq([A, C]));
        assert!(p.issues.is_empty(), "{:?}", p.issues);
        assert_eq!(p.conflicts, notices(&base));
        Ok(p)
    }

    fn reject(
        &mut self,
        p: &DayPlan,
        code: FailureCode,
        reason: Option<FailureReason>,
    ) -> Result<()> {
        let base = self.app.workspace.snapshot()?;
        let error = self.call(apply(p)).unwrap_err();
        assert_eq!(error.downcast_ref::<FailureCode>(), Some(&code));
        assert_eq!(error.downcast_ref::<FailureReason>().copied(), reason);
        assert_eq!(base, self.app.workspace.snapshot()?);
        assert!(self.app.workspace.audit(base.cursor.seq, 1)?.is_empty());
        Ok(())
    }

    fn stale(&mut self, p: &DayPlan) -> Result<()> {
        self.rights(true)?;
        self.reject(
            p,
            FailureCode::Conflict,
            Some(FailureReason::StalePlanProof),
        )
    }

    fn accept(&mut self, p: &DayPlan, via: Id) -> Result<()> {
        self.rights(true)?;
        let before = self.app.workspace.snapshot()?;
        let expected = final_items(&before);
        let result = self.call(apply(p))?;
        assert_eq!((result.id, result.status), (p.id, PlanStatus::Applied));
        let after = self.app.workspace.snapshot()?;
        assert_eq!(after.cursor.seq, before.cursor.seq + 1);
        assert_eq!(after.items, expected);
        let [record] = after.proposals.as_slice() else {
            panic!("expected one saved decision")
        };
        assert_eq!(record.seq, after.cursor.seq);
        assert_eq!(
            (record.plan.id, record.plan.status),
            (p.id, PlanStatus::Applied)
        );
        assert_eq!(record.approved.as_ref(), Some(&p.proof));
        let receipts = self.app.workspace.audit(before.cursor.seq, 2)?;
        let [r] = receipts.as_slice() else {
            panic!("expected one commit")
        };
        assert_eq!(r.cursor, after.cursor);
        assert_eq!(
            r.effect,
            Some(Effect::Plan {
                id: p.id,
                status: PlanStatus::Applied
            })
        );
        let actor = r.actor.as_ref().unwrap();
        assert_eq!(actor.user, self.user);
        assert_eq!((actor.session, actor.grant), (Some(self.ticket), Some(via)));

        let date = slot(9).start.date_naive();
        let Reply::View(view) = self.peer(Command::Query {
            query: Query::Calendar { through: date },
            timezone: "UTC".into(),
            date: Some(date),
            limit: None,
        })?
        else {
            panic!("expected calendar")
        };
        assert_eq!(view.cursor, after.cursor);
        let mut visible: Vec<_> = expected
            .into_iter()
            .filter(|w| w.home == after.cursor.root && w.block.is_some())
            .collect();
        visible.sort_by_key(|w| (w.block.unwrap().start, w.id));
        assert_eq!(
            view.rows.into_iter().map(|r| r.item).collect::<Vec<_>>(),
            visible
        );
        Ok(())
    }
}

fn apply(p: &DayPlan) -> PlanRequest {
    PlanRequest::Apply {
        id: p.id,
        proof: p.proof.clone(),
    }
}

#[test]
fn same_slot_hidden_replacement_changes_only_the_proof() -> Result<()> {
    let mut d = Desk::new()?;
    submit(&mut d.app, vec![schedule(X, 9)])?;
    let old = d.draft()?;
    assert_eq!(
        old.conflicts,
        [mcbtodo_domain::planning::PlanConflict {
            row: None,
            work: Some(A),
            hidden: true,
            detail: "其他范围已占用".into()
        }]
    );
    let x = d.app.workspace.current()?.item(X).unwrap().clone();
    submit(
        &mut d.app,
        vec![Action::Schedule { id: X, block: None }, schedule(Y, 9)],
    )?;
    let state = d.app.workspace.current()?;
    assert_eq!(state.item(X).unwrap().block, None);
    assert_eq!(state.item(Y), Some(&WorkItem { id: Y, ..x }));
    let now = d.show(old.id)?;
    assert_ne!(old.proof, now.proof);
    d.stale(&old)?;
    assert_eq!(
        DayPlan {
            basis: None,
            proof: now.proof.clone(),
            ..old
        },
        now
    );
    d.accept(&now, d.original)
}

#[test]
fn transient_conflict_rejects_then_allows_the_original_proof() -> Result<()> {
    let mut d = Desk::new()?;
    let old = d.draft()?;
    assert!(old.conflicts.is_empty());
    let occupied = submit(&mut d.app, vec![schedule(X, 9)])?;
    let during = d.show(old.id)?;
    assert_eq!(
        during.conflicts,
        [mcbtodo_domain::planning::PlanConflict {
            row: None,
            work: Some(A),
            hidden: true,
            detail: "其他范围已占用".into()
        }]
    );
    assert_ne!(old.proof, during.proof);
    d.stale(&old)?;
    let clear = submit(&mut d.app, vec![Action::Schedule { id: X, block: None }])?;
    assert_eq!(clear.cursor.seq, occupied.cursor.seq + 1);
    assert_eq!(d.show(old.id)?, old);
    d.accept(&old, d.original)
}

#[test]
fn unselected_row_and_outside_item_differ_on_rename_not_new_overlap() -> Result<()> {
    for unselected in [false, true] {
        for overlap in [false, true] {
            let mut d = Desk::new()?;
            let mut old = d.draft()?;
            if unselected {
                let before = d.app.workspace.snapshot()?;
                let mut rows = old.choices();
                // B's proposed slot would conflict with C if it were selected.
                rows.push(PlanChoice {
                    selected: false,
                    edit: book(B, "10:00", "11:00", None),
                });
                old = d.call(PlanRequest::Revise {
                    id: old.id,
                    proof: old.proof,
                    rows,
                })?;
                assert_eq!(before.items, d.app.workspace.snapshot()?.items);
                assert_eq!(old, d.show(old.id)?);
                assert_eq!(old.rows[2].id, B);
                assert!(!old.rows[2].selected);
            }
            let change = if overlap {
                schedule(B, 9)
            } else {
                rename(B, "Revised")
            };
            submit(&mut d.app, vec![change])?;
            let now = d.show(old.id)?;
            assert_eq!(now.conflicts.len(), usize::from(overlap));
            if unselected || overlap {
                assert_ne!(now.proof, old.proof);
                d.stale(&old)?;
                d.accept(&now, d.original)?;
            } else {
                assert_eq!(now, old);
                d.accept(&old, d.original)?;
            }
        }
    }
    Ok(())
}

#[test]
fn current_decide_grant_can_change_with_or_without_a_gap() -> Result<()> {
    use Effect::{Granted, Revoked};
    enum Path {
        Original,
        Overlap,
        Gap,
    }
    for path in [Path::Original, Path::Overlap, Path::Gap] {
        let mut d = Desk::new()?;
        let old = d.draft()?;
        d.rights(true)?;
        let base = d.app.workspace.head().seq;
        let a = d.original;
        let revoke = Command::Admin(Admin::Revoke { id: a });
        let issue = |d: &mut Desk| grant(&mut d.app, d.user, &[Right::Read, Right::Decide]);
        let (via, history) = match path {
            Path::Original => (a, vec![]),
            Path::Overlap => {
                let b = issue(&mut d)?;
                d.rights(true)?;
                d.app.handle(revoke)?;
                (b, vec![Granted(b), Revoked(a)])
            }
            Path::Gap => {
                d.app.handle(revoke)?;
                d.rights(false)?;
                assert_eq!(d.show(old.id)?, old);
                d.reject(&old, FailureCode::PermissionDenied, None)?;
                let b = issue(&mut d)?;
                (b, vec![Revoked(a), Granted(b)])
            }
        };
        let log = d.app.workspace.audit(base, 3)?;
        assert_eq!(
            log.into_iter()
                .map(|r| r.effect.unwrap())
                .collect::<Vec<_>>(),
            history
        );
        assert_eq!(d.show(old.id)?, old);
        d.accept(&old, via)?;
    }
    Ok(())
}

#[test]
fn missed_calendar_publication_rebuilds_before_deciding() -> Result<()> {
    let mut d = Desk::new()?;
    let old = d.draft()?;
    let before = d.app.status()?.calendar.unwrap();
    assert_eq!(&before.cursor, d.app.workspace.head());
    assert_eq!(before.rebuilds, 1);
    // Only this initialized reader misses the first real commit. The next
    // publication starts after its cursor; the replay window stays intact.
    let paused = std::mem::take(&mut d.app.calendar);
    let missed = submit(&mut d.app, vec![schedule(X, 10)])?;
    d.app.calendar = paused;
    let last = submit(&mut d.app, vec![schedule(B, 9)])?;
    assert_eq!(missed.cursor.seq, before.cursor.seq + 1);
    assert_eq!(last.cursor.seq, missed.cursor.seq + 1);
    assert_eq!(d.app.status()?.calendar.unwrap(), before);
    d.stale(&old)?;
    let after = d.app.status()?.calendar.unwrap();
    assert_eq!(after.cursor, last.cursor);
    assert_eq!(after.rebuilds, before.rebuilds + 1);
    assert_eq!(
        after.refreshed_items - before.refreshed_items,
        d.app.workspace.current()?.items().count() as u64
    );
    let now = d.show(old.id)?;
    assert_ne!(now.proof, old.proof);
    assert_eq!(now.conflicts.len(), 2);
    d.accept(&now, d.original)
}
mod segments;

#[test]
fn approval_ignores_rendered_labels_but_binds_intent_and_blockers() -> Result<()> {
    use mcbtodo_domain::planning::{PlanIssue, PlanIssueReason};
    let mut d = Desk::new()?;
    submit(&mut d.app, vec![schedule(X, 9)])?;
    let mut p = d.draft()?;
    let bytes = |plan: &DayPlan| serde_json::to_vec(&plan.approval()).unwrap();
    let original = bytes(&p);
    p.proof.clear();
    p.rows[0].title = "translated".into();
    p.rows[0].before = "before".into();
    p.rows[0].after = "after".into();
    p.conflicts[0].detail = "occupied".into();
    assert_eq!(bytes(&p), original);
    p.rows[0].selected = false;
    assert_ne!(bytes(&p), original);
    p.rows[0].selected = true;
    let future: PlanIssue = serde_json::from_str(r#"{"row":1,"reason":"new_rule"}"#)?;
    assert_eq!(future, PlanIssueReason::Unknown.at(1));
    p.issues.push(future);
    assert_ne!(bytes(&p), original);
    Ok(())
}
