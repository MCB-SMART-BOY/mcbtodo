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
    /// Book equal durations in selection order.
    pub fn propose_slots(&mut self, ids: &[Id], first: &str) -> Result<()> {
        ensure!(!ids.is_empty(), "请先选择工作");
        let (a, b) = on_date(first, self.view.date)?;
        let slot =
            mcbtodo_domain::edit::parse_block(&a, &b, self.zone).map_err(anyhow::Error::msg)?;
        let step = slot.end_utc() - slot.start_utc();
        let mut start = slot.start_utc();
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
