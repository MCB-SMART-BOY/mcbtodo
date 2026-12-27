use super::*;

fn times(id: Id, hours: &[u32]) -> Action {
    Action::Segments {
        id,
        blocks: hours.iter().copied().map(slot).collect(),
    }
}

fn span(hour: u32) -> DateTimeSpan {
    let b = slot(hour);
    DateTimeSpan::from_utc(b.start, b.end, UTC).unwrap()
}

fn proposal(edits: Vec<Edit>) -> PlanRequest {
    PlanRequest::Draft {
        source: "calendar".into(),
        edits,
    }
}

#[test]
fn every_overlapping_interval_expires_the_prior_review_including_private_items() -> Result<()> {
    for other in [B, X] {
        let mut d = Desk::new()?;
        submit(&mut d.app, vec![times(other, &[9]), times(C, &[])])?;
        let old = d.call(proposal(vec![book(A, "09:00", "12:00", None)]))?;
        assert_eq!(old.conflicts.len(), 1);
        let show = || PlanRequest::Show { id: old.id };
        submit(&mut d.app, vec![times(other, &[9, 12])])?;
        assert_eq!(old, d.call(show())?, "touching endpoints must not overlap");
        submit(&mut d.app, vec![times(other, &[9, 10, 12])])?;
        let added = d.call(show())?;
        assert_ne!(old.proof, added.proof);
        if other == B {
            assert_eq!(added.conflicts.len(), 2);
            assert!(added.conflicts[1].detail.contains("10:00–11:00"));
        } else {
            assert_eq!(
                added.conflicts, old.conflicts,
                "a hidden peer remains opaque"
            );
        }
        d.stale(&old)?;
        submit(&mut d.app, vec![times(other, &[9, 11, 12])])?;
        let moved = d.call(show())?;
        assert_ne!(added.proof, moved.proof);
        d.stale(&added)?;
        submit(&mut d.app, vec![times(other, &[9, 12])])?;
        d.stale(&moved)?;
        assert_eq!(old, d.call(show())?);
        d.call(apply(&old))?;
    }
    Ok(())
}

#[test]
fn several_replacements_use_original_slots_and_commit_and_undo_one_revision() -> Result<()> {
    let mut d = Desk::new()?;
    submit(
        &mut d.app,
        vec![times(A, &[9, 10, 15]), times(B, &[10, 11]), times(C, &[])],
    )?;
    let before = d.app.workspace.current()?.item(A).unwrap().rev;
    let p = d.call(proposal(vec![
        book(A, "10:00", "11:00", Some(span(9))),
        book(A, "11:00", "12:00", Some(span(10))),
        book(A, "16:00", "17:00", Some(span(15))),
    ]))?;
    assert!(p.issues.is_empty(), "{:?}", p.issues);
    assert_eq!(p.conflicts.len(), 2);
    assert_eq!(
        (p.conflicts[0].work, p.conflicts[0].row),
        (Some(A), Some(1))
    );
    assert_eq!(
        (p.conflicts[1].work, p.conflicts[1].row),
        (Some(A), Some(2))
    );
    assert!(p.rows[1].before.contains("10:00–11:00"));
    let mut rows = p.choices();
    rows[1].selected = false;
    let partial = d.call(PlanRequest::Revise {
        id: p.id,
        proof: p.proof.clone(),
        rows,
    })?;
    assert!(!partial.issues.is_empty());
    assert!(d.call(apply(&partial)).is_err());
    let rev = d.call(PlanRequest::Revise {
        id: p.id,
        proof: partial.proof,
        rows: p.choices(),
    })?;
    let applied = d.call(apply(&rev))?;
    let item = d.app.workspace.current()?.item(A).unwrap();
    assert_eq!(item.rev, before + 1);
    assert!(item.blocks().eq([slot(10), slot(11), slot(16)]));
    d.call(PlanRequest::Undo {
        id: p.id,
        proof: applied.proof,
    })?;
    let item = d.app.workspace.current()?.item(A).unwrap();
    assert_eq!(item.rev, before + 2);
    assert!(item.blocks().eq([slot(9), slot(10), slot(15)]));
    Ok(())
}

#[test]
fn edit_one_exact_segment_preserves_siblings_and_an_old_proof_cannot_remove_its_replacement()
-> Result<()> {
    let mut d = Desk::new()?;
    submit(&mut d.app, vec![times(A, &[9, 12, 17])])?;
    let remove = d.call(proposal(vec![Edit::Unschedule {
        target: A.to_string(),
        revision: None,
        remove: span(12),
    }]))?;
    assert!(remove.issues.is_empty());
    let rejected = d.call(proposal(vec![book(A, "17:00", "18:00", Some(span(12)))]))?;
    assert!(!rejected.issues.is_empty());
    let moved = d.call(proposal(vec![book(A, "14:00", "15:00", Some(span(12)))]))?;
    d.call(apply(&moved))?;
    d.stale(&remove)?;
    let latest = d.call(PlanRequest::Show { id: remove.id })?;
    assert!(!latest.issues.is_empty());
    assert!(d.call(apply(&latest)).is_err());
    let remove = d.call(proposal(vec![Edit::Unschedule {
        target: A.to_string(),
        revision: None,
        remove: span(14),
    }]))?;
    let applied = d.call(apply(&remove))?;
    assert!(
        d.app
            .workspace
            .current()?
            .item(A)
            .unwrap()
            .blocks()
            .eq([slot(9), slot(17)])
    );
    d.call(PlanRequest::Undo {
        id: remove.id,
        proof: applied.proof,
    })?;
    assert!(
        d.app
            .workspace
            .current()?
            .item(A)
            .unwrap()
            .blocks()
            .eq([slot(9), slot(14), slot(17)])
    );
    Ok(())
}

#[test]
fn direct_single_slot_writes_cannot_guess_among_many_or_mask_a_prior_receipt() -> Result<()> {
    let mut d = Desk::new()?;
    let first = request(&d.app, vec![schedule(A, 9)]);
    let saved = d.app.handle(Command::Work(first.clone()))?;
    submit(&mut d.app, vec![times(A, &[9, 12])])?;
    let base = d.app.workspace.snapshot()?;
    let edit = request(&d.app, vec![schedule(A, 15)]);
    for op in [
        Command::Work(edit.clone()),
        Command::Apply(edit.clone()),
        Command::Daily {
            request: edit.clone(),
            timezone: "UTC".into(),
            preview: true,
            confirm: None,
        },
        Command::Daily {
            request: edit.clone(),
            timezone: "UTC".into(),
            preview: false,
            confirm: None,
        },
    ] {
        assert!(d.app.handle(op).is_err());
        assert_eq!(base, d.app.workspace.snapshot()?);
    }
    assert_eq!(
        serde_json::to_value(&saved)?,
        serde_json::to_value(d.app.handle(Command::Work(first))?)?
    );
    submit(&mut d.app, vec![times(A, &[15, 12])])?;
    assert!(
        d.app
            .workspace
            .current()?
            .item(A)
            .unwrap()
            .blocks()
            .eq([slot(15), slot(12)])
    );
    Ok(())
}

#[test]
fn dense_calendar_second_segment_past_notice_limit_still_invalidates_approval() -> Result<()> {
    let mut d = Desk::new()?;
    let home = d.app.workspace.head().root;
    let mut seed = vec![times(C, &[])];
    for n in 0..66 {
        let id = Id::from_u128(200 + n);
        seed.push(Action::Add {
            id,
            home,
            title: format!("Peer {n}"),
            requires: vec![],
        });
        seed.push(times(id, &[9]));
    }
    submit(&mut d.app, seed)?;
    let original = d.call(proposal(vec![book(A, "09:00", "11:00", None)]))?;
    assert_eq!(original.conflicts.len(), 64);
    let omitted = Id::from_u128(265);
    submit(&mut d.app, vec![times(omitted, &[9, 10])])?;
    let after = d.call(PlanRequest::Show { id: original.id })?;
    assert_eq!(after.conflicts, original.conflicts);
    assert_ne!(after.proof, original.proof);
    d.stale(&original)?;
    d.call(apply(&after))?;
    Ok(())
}

#[test]
fn second_contact_on_undo_requires_refresh_and_replay_retains_exact_originals() -> Result<()> {
    let mut d = Desk::new()?;
    let span = TimeBlock {
        start: slot(9).start,
        end: slot(10).end,
    };
    submit(
        &mut d.app,
        vec![
            Action::Segments {
                id: A,
                blocks: vec![slot(15), span],
            },
            times(B, &[9]),
            times(C, &[]),
        ],
    )?;
    let draft = d.call(proposal(vec![book(
        A,
        "12:00",
        "14:00",
        Some(DateTimeSpan::from_utc(span.start, span.end, UTC)?),
    )]))?;
    let approved = d.call(apply(&draft))?;
    assert_eq!(approved.conflicts.len(), 1);
    submit(&mut d.app, vec![times(B, &[9, 10])])?;
    let undo = |proof: String| PlanRequest::Undo {
        id: draft.id,
        proof,
    };
    let before = d.app.workspace.snapshot()?;
    assert!(d.call(undo(approved.proof)).is_err());
    assert_eq!(d.app.workspace.snapshot()?, before);
    let refreshed = d.call(PlanRequest::Show { id: draft.id })?;
    assert_eq!(refreshed.conflicts.len(), 2);
    let undone = d.call(undo(refreshed.proof.clone()))?;
    let seq = d.app.workspace.head().seq;
    assert_eq!(d.call(undo(refreshed.proof))?, undone);
    assert_eq!(seq, d.app.workspace.head().seq);
    assert!(
        d.app
            .workspace
            .current()?
            .item(A)
            .unwrap()
            .blocks()
            .eq([slot(15), span])
    );
    Ok(())
}

#[test]
fn decision_dates_are_unambiguous_outside_the_authors_zone() -> Result<()> {
    let mut d = Desk::new()?;
    submit(&mut d.app, vec![times(A, &[9, 12])])?;
    let Reply::Plan(PlanResponse::Plan(draft)) = d.peer(Command::Plan {
        timezone: "Asia/Shanghai".into(),
        request: proposal(vec![book(A, "22:00", "23:00", Some(span(12)))]),
    })?
    else {
        panic!()
    };
    let approved = d.call(apply(&draft))?;
    let undone = d.call(PlanRequest::Undo {
        id: draft.id,
        proof: approved.proof.clone(),
    })?;
    for p in [approved, undone] {
        let Edit::Schedule { start, end, .. } = &p.rows[0].edit else {
            panic!()
        };
        assert_eq!(start, "2026-12-19T14:00:00+00:00");
        assert_eq!(end, "2026-12-19T15:00:00+00:00");
    }
    Ok(())
}
