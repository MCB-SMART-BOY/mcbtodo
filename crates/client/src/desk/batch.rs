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
        let step = first.end - first.start;
        let mut start = first.start;
        self.draft_times(ids, "连续排期", |_| {
            let end = start.checked_add_signed(step).context("时间超出范围")?;
            let block = TimeBlock { start, end };
            start = end;
            Ok(block)
        })
    }

    /// Shift local start dates together. Never collapse gaps or
    /// rewrite deadlines. Every row must have an unambiguous destination.
    pub fn propose_shift(&mut self, ids: &[Id], days: i64) -> Result<()> {
        ensure!(days != 0, "请选择不同的日期");
        let zone = self.zone;
        self.draft_times(ids, "整体改期", |old| {
            let block = old.context("未定时的工作请先安排时间")?;
            shift_block(block, days, zone).context("目标时刻不存在或可能有两个偏移，请单独安排")
        })
    }

    fn draft_times(
        &mut self,
        ids: &[Id],
        source: &str,
        mut next: impl FnMut(Option<TimeBlock>) -> Result<TimeBlock>,
    ) -> Result<()> {
        ensure!(!ids.is_empty(), "请先选择工作");
        let mut edits = Vec::with_capacity(ids.len());
        let mut seen = std::collections::HashSet::new();
        for id in ids {
            ensure!(seen.insert(*id), "不能重复安排同一工作");
            let work = &self
                .view
                .rows
                .iter()
                .find(|r| r.item.id == *id)
                .context("所选工作已变化，请重新选择")?
                .item;
            ensure!(work.status.is_active(), "{} 已结束，请重新选择", work.title);
            let TimeBlock { start, end } = next(work.block).with_context(|| work.title.clone())?;
            edits.push(Edit::Schedule {
                target: id.to_string(),
                revision: Some(self.view.cursor.digest.clone()),
                start: start.with_timezone(&self.zone).to_rfc3339(),
                end: end.with_timezone(&self.zone).to_rfc3339(),
                replace: work
                    .block
                    .map(|b| DateTimeSpan::from_utc(b.start, b.end, self.zone))
                    .transpose()?,
                preview: false,
            });
        }
        self.cancel();
        self.change(PlanRequest::Draft {
            source: source.into(),
            edits,
        })?;
        self.drafting = false;
        Ok(())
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
