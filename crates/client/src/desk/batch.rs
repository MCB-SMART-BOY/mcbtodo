use super::*;
use chrono::{NaiveDateTime, TimeDelta, TimeZone};
use mcbtodo_domain::workspace::TimeBlock;

/// Preserve elapsed duration and reject ambiguous local times.
pub fn place_block(
    start: NaiveDateTime,
    previous: Option<TimeBlock>,
    zone: Tz,
) -> Option<TimeBlock> {
    let duration = previous.map_or(TimeDelta::hours(1), |b| b.end - b.start);
    // A dropped time has no offset. Never guess between repeated wall-clock
    // hours, or silently shorten a block when a civil day changes length.
    let start = zone.from_local_datetime(&start).single()?.to_utc();
    let end = start.checked_add_signed(duration)?;
    Some(TimeBlock { start, end })
}

pub fn shift_block(block: TimeBlock, days: i64, zone: Tz) -> Option<TimeBlock> {
    let at = block.start.with_timezone(&zone);
    let next = at
        .date_naive()
        .checked_add_signed(TimeDelta::try_days(days)?)?;
    place_block(next.and_time(at.time()), Some(block), zone)
}

#[derive(Clone, Copy)]
enum BatchTiming {
    Shift(i64),
    Consecutive(TimeBlock),
}

impl Desk {
    /// Text entry for callers with local clocks. Typed controls pass the
    /// validated first block to [Self::propose_slot_block] directly.
    pub fn propose_slots(&mut self, ids: &[Id], first: &str) -> Result<()> {
        ensure!(!ids.is_empty(), "请先选择工作");
        let (a, b) = on_date(first, self.view.date)?;
        let slot =
            mcbtodo_domain::edit::parse_block(&a, &b, self.zone).map_err(anyhow::Error::msg)?;
        self.propose_slot_block(
            ids,
            TimeBlock {
                start: slot.start_utc(),
                end: slot.end_utc(),
            },
        )
    }

    /// Draft equal elapsed durations in selection order, even over a clock change.
    pub fn propose_slot_block(&mut self, ids: &[Id], first: TimeBlock) -> Result<()> {
        ensure!(first.end > first.start, "结束应晚于开始");
        self.draft_times(ids, BatchTiming::Consecutive(first))
    }

    /// Shift *all* original intervals together. Each plan row names the exact
    /// source slot. The core validates and applies their final state atomically.
    pub fn propose_shift(&mut self, ids: &[Id], days: i64) -> Result<()> {
        ensure!(days != 0, "请选择不同的日期");
        self.draft_times(ids, BatchTiming::Shift(days))
    }

    fn time_edits(&self, ids: &[Id], timing: BatchTiming) -> Result<Vec<Edit>> {
        ensure!(!ids.is_empty(), "请先选择工作");
        ensure!(
            ids.len() <= MAX_PLAN_ROWS,
            "一次最多安排 {MAX_PLAN_ROWS} 个时段"
        );
        let mut edits = Vec::with_capacity(ids.len());
        let mut seen = std::collections::HashSet::new();
        for (position, id) in ids.iter().enumerate() {
            ensure!(seen.insert(*id), "不能重复安排同一工作");
            let work = &self
                .view
                .rows
                .iter()
                .find(|r| r.item.id == *id)
                .context("所选工作已变化，请重新选择")?
                .item;
            ensure!(work.status.is_active(), "{} 已结束，请重新选择", work.title);
            if matches!(timing, BatchTiming::Consecutive(_)) {
                ensure!(
                    work.extra_blocks.is_empty(),
                    "{} 有多段排期，请选择整体改期或逐段编辑",
                    work.title
                );
            }
            let mut destinations: Vec<TimeBlock> = Vec::new();
            for old in
                std::iter::once(work.block).chain(work.extra_blocks.iter().copied().map(Some))
            {
                ensure!(
                    edits.len() < MAX_PLAN_ROWS,
                    "一次最多安排 {MAX_PLAN_ROWS} 个时段，请减少所选工作"
                );
                let TimeBlock { start, end } = match timing {
                    BatchTiming::Shift(days) => {
                        let original = old.context("未定时的工作请先安排时间")?;
                        shift_block(original, days, self.zone).with_context(|| {
                            format!(
                                "{} 的目标时刻不存在或可能有两个偏移，请单独安排",
                                work.title
                            )
                        })?
                    }
                    BatchTiming::Consecutive(first) => {
                        let step = first.end - first.start;
                        let offset = step.checked_mul(position as i32).context("时间超出范围")?;
                        let start = first
                            .start
                            .checked_add_signed(offset)
                            .context("时间超出范围")?;
                        let end = start.checked_add_signed(step).context("时间超出范围")?;
                        TimeBlock { start, end }
                    }
                };
                ensure!(
                    destinations
                        .iter()
                        .all(|prior| end <= prior.start || start >= prior.end),
                    "{} 改期后同一工作的时段重叠，请逐段编辑",
                    work.title
                );
                destinations.push(TimeBlock { start, end });
                edits.push(Edit::Schedule {
                    target: id.to_string(),
                    revision: Some(self.view.cursor.digest.clone()),
                    start: start.with_timezone(&self.zone).to_rfc3339(),
                    end: end.with_timezone(&self.zone).to_rfc3339(),
                    replace: old
                        .map(|b| DateTimeSpan::from_utc(b.start, b.end, self.zone))
                        .transpose()?,
                    preview: false,
                });
            }
        }
        Ok(edits)
    }

    fn draft_times(&mut self, ids: &[Id], timing: BatchTiming) -> Result<()> {
        let edits = self.time_edits(ids, timing)?;
        let source = match timing {
            BatchTiming::Shift(_) => "整体改期",
            BatchTiming::Consecutive(_) => "连续排期",
        };
        self.cancel();
        self.change(PlanRequest::Draft {
            source: source.into(),
            edits,
        })?;
        self.drafting = false;
        Ok(())
    }

    // Toggle a work's whole schedule without coupling unrelated rows such as its deadline.
    pub(super) fn sync_segment_selection(
        &self,
        plan: &DayPlan,
        rows: &mut [PlanChoice],
        index: usize,
    ) {
        let target = &plan.rows[index];
        let time = |edit: &Edit| matches!(edit, Edit::Schedule { .. } | Edit::Unschedule { .. });
        let selected = rows[index].selected;
        if time(&target.edit) && selected != target.selected {
            for (prior, row) in plan.rows.iter().zip(rows) {
                if prior.id == target.id && time(&prior.edit) {
                    row.selected = selected;
                }
            }
        }
    }
}

impl Desk {
    /// Confirm just one expanded target from the weekly preview. A second
    /// target needs its own refreshed preview. Never apply a draft here.
    pub fn draft_week_deadlines(
        &mut self,
        seen: &mcbtodo_domain::workspace::Cursor,
        target: Id,
        changes: &[(Id, NaiveDate)],
    ) -> Result<()> {
        ensure!(
            !self.confirm && seen == &self.view.cursor,
            "请重新核对工作区版本"
        );
        ensure!(
            (1..=24).contains(&changes.len()),
            "每个范围一次可起草 1 至 24 项"
        );
        self.check_write_ready()?;
        let mut next = self.clone();
        next.enter_scope(target)?;
        ensure!(
            next.can_draft() && !next.confirm && next.view.cursor == *seen,
            "范围或权限已变化，请重新核对"
        );
        let mut ids = std::collections::BTreeSet::new();
        let mut edits = Vec::new();
        for &(id, date) in changes {
            ensure!(
                ids.insert(id)
                    && next.view.rows.iter().any(|r| r.item.id == id
                        && r.item.status.is_active()
                        && !r.item.inbox
                        && r.item.due != Some(date)),
                "工作不可起草、重复或没有变化"
            );
            edits.push(Edit::Due {
                target: id.to_string(),
                revision: Some(seen.digest.clone()),
                date: Some(date),
            });
        }
        next.change(PlanRequest::Draft {
            source: "我的一周".into(),
            edits,
        })?;
        *self = next;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_domain::workspace::Cursor;

    #[test]
    fn invalid_slot_or_stale_selection_never_cancels_the_review() -> Result<()> {
        let mut desk = Desk::from_view(
            "socket".into(),
            "vault".into(),
            chrono_tz::UTC,
            None,
            View {
                cursor: Cursor {
                    root: Id::new_v4(),
                    epoch: Id::new_v4(),
                    seq: 1,
                    digest: "head".into(),
                },
                date: "2026-12-19".parse()?,
                timezone: "UTC".into(),
                rows: vec![],
            },
        );
        desk.confirm = true;
        let ids = [Id::new_v4()];
        let start = "2026-12-19T13:00:00Z".parse()?;
        for end in [start, start - TimeDelta::hours(1)] {
            let error = desk
                .propose_slot_block(&ids, TimeBlock { start, end })
                .unwrap_err();
            assert_eq!(error.to_string(), "结束应晚于开始");
            assert!(desk.confirm);
        }
        let block = TimeBlock {
            start,
            end: start + TimeDelta::hours(1),
        };
        assert!(desk.propose_slot_block(&[], block).is_err());
        assert_eq!(
            desk.propose_slot_block(&ids, block)
                .unwrap_err()
                .to_string(),
            desk.propose_slots(&ids, "13:00 14:00")
                .unwrap_err()
                .to_string(),
        );
        assert!(desk.confirm);
        assert!(desk.messages.is_empty());
        Ok(())
    }
}

#[cfg(test)]
mod segment_tests {
    use super::*;
    use chrono_tz::{America::New_York, UTC};
    use mcbtodo_domain::{
        WorkItemStatus,
        workspace::{Cursor, WorkItem},
    };

    fn desk(start: &str, count: usize, zone: Tz) -> Result<Desk> {
        let start = start.parse::<chrono::DateTime<chrono::Utc>>()?;
        let mut blocks = (0..count).map(|i| {
            let start = start + TimeDelta::hours(i as i64);
            TimeBlock {
                start,
                end: start + TimeDelta::minutes(30),
            }
        });
        let root = Id::new_v4();
        Ok(Desk::from_view(
            "socket".into(),
            "vault".into(),
            zone,
            None,
            View {
                cursor: Cursor {
                    root,
                    epoch: Id::new_v4(),
                    seq: 1,
                    digest: "head".into(),
                },
                date: start.date_naive(),
                timezone: zone.name().into(),
                rows: vec![Row {
                    item: WorkItem {
                        id: root,
                        home: root,
                        rev: 2,
                        title: "报告".into(),
                        status: WorkItemStatus::Todo,
                        inbox: false,
                        due: None,
                        block: blocks.next(),
                        extra_blocks: blocks.collect(),
                        execution: Default::default(),
                    },
                    requires: vec![],
                    dependents: vec![],
                    blocked_by: vec![],
                    outside_blockers: None,
                    ready: true,
                    today: false,
                    overdue: false,
                    yesterday: false,
                    unscheduled: false,
                }],
            },
        ))
    }

    #[test]
    fn ambiguous_slots_and_oversized_shifts_fail_before_starting_a_draft() -> Result<()> {
        let mut d = desk("2027-01-07T09:00:00Z", MAX_PLAN_ROWS + 1, UTC)?;
        let ids = [d.view.rows[0].item.id];
        d.confirm = true;
        assert!(
            d.propose_shift(&ids, 1)
                .unwrap_err()
                .to_string()
                .contains("24")
        );
        assert!(
            d.propose_slots(&ids, "10:00 11:00")
                .unwrap_err()
                .to_string()
                .contains("多段")
        );
        assert!(d.confirm);
        Ok(())
    }

    #[test]
    fn every_segment_has_its_own_replace_time_and_dst_gap_stops_entire_batch() -> Result<()> {
        let d = desk("2027-01-07T09:00:00Z", MAX_PLAN_ROWS, UTC)?;
        let w = &d.view.rows[0].item;
        let edits = d.time_edits(&[w.id], BatchTiming::Shift(-1))?;
        assert_eq!(edits.len(), MAX_PLAN_ROWS);
        for (edit, old) in edits.iter().zip(w.blocks()) {
            let Edit::Schedule {
                start,
                end,
                replace: Some(replace),
                revision,
                ..
            } = edit
            else {
                panic!()
            };
            assert_eq!(revision.as_deref(), Some("head"));
            assert_eq!(
                (replace.start_utc(), replace.end_utc()),
                (old.start, old.end)
            );
            let moved = mcbtodo_domain::edit::parse_block(start, end, UTC).unwrap();
            assert_eq!(moved.start_utc(), old.start - TimeDelta::days(1));
            assert_eq!(moved.end_utc(), old.end - TimeDelta::days(1));
        }
        // 01:00 survives, but 02:00 does not exist the following day.
        let d = desk("2026-03-07T06:00:00Z", 2, New_York)?;
        assert!(
            d.time_edits(&[d.view.rows[0].item.id], BatchTiming::Shift(1))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn shift_preserves_elapsed_time_but_refuses_overlap_after_clock_change() -> Result<()> {
        let mut d = desk("2026-03-07T06:00:00Z", 1, New_York)?;
        let w = &mut Arc::make_mut(&mut d.view).rows[0].item;
        let id = w.id;
        w.block.as_mut().unwrap().end = "2026-03-07T07:30:00Z".parse()?;
        w.extra_blocks.push(TimeBlock {
            start: "2026-03-07T08:00:00Z".parse()?,
            end: "2026-03-07T09:00:00Z".parse()?,
        });
        // 01:00 EST + 90 minutes ends at 03:30 EDT on the target day.
        let err = d.time_edits(&[id], BatchTiming::Shift(1)).unwrap_err();
        assert!(err.to_string().contains("重叠"));
        Arc::make_mut(&mut d.view).rows[0].item.extra_blocks[0].start =
            "2026-03-07T08:30:00Z".parse()?;
        let edits = d.time_edits(&[id], BatchTiming::Shift(1))?;
        let Edit::Schedule { start, end, .. } = &edits[0] else {
            panic!()
        };
        assert_eq!(start, "2026-03-08T01:00:00-05:00");
        assert_eq!(end, "2026-03-08T03:30:00-04:00");
        Ok(())
    }

    #[test]
    fn grouped_toggle_leaves_deadlines_and_other_work_alone() -> Result<()> {
        let d = desk("2027-01-07T09:00:00Z", 2, UTC)?;
        let id = d.view.rows[0].item.id;
        let time = d.time_edits(&[id], BatchTiming::Shift(1))?;
        let row = |id, edit| PlanRow {
            id,
            edit,
            selected: true,
            title: String::new(),
            before: String::new(),
            after: String::new(),
        };
        let mut plan = DayPlan {
            id: Id::new_v4(),
            basis: None,
            source: "test".into(),
            status: PlanStatus::Draft,
            proof: String::new(),
            conflicts: vec![],
            issues: vec![],
            rows: vec![
                row(id, time[0].clone()),
                row(
                    id,
                    Edit::Due {
                        target: id.to_string(),
                        revision: None,
                        date: None,
                    },
                ),
                row(id, time[1].clone()),
                row(Id::new_v4(), time[1].clone()),
            ],
        };
        for (i, selected) in [(2, false), (0, true)] {
            let mut choices = plan.choices();
            choices[i].selected = selected;
            d.sync_segment_selection(&plan, &mut choices, i);
            assert!(
                choices
                    .iter()
                    .map(|r| r.selected)
                    .eq([selected, true, selected, true])
            );
            for (old, new) in plan.rows.iter_mut().zip(choices) {
                old.selected = new.selected;
            }
        }
        Ok(())
    }
}
