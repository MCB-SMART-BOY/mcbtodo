//! Carry the same work identity and board revision from the rendered
//! appointment to the serial worker. Never schedule the implicit selection.
use super::{mouse::Target, *};
use anyhow::{Context, Result, ensure};
use chrono::TimeDelta;
use mcbtodo_client::desk::{DeskAction, WriteStatus, place_block, shift_block};
use mcbtodo_domain::workspace::Cursor;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Observation {
    scope: Id,
    user: Id,
    session: Option<Id>,
    pub(super) cursor: Cursor,
    drafting: bool,
    draft: Option<(Id, String)>,
    date: NaiveDate,
    zone: Tz,
}

impl Observation {
    pub(super) fn capture(desk: &Desk) -> Self {
        Self {
            scope: desk.scope,
            user: desk.user_id(),
            session: desk.session_id(),
            cursor: desk.view.cursor.clone(),
            drafting: desk.drafting(),
            draft: desk
                .plan
                .as_ref()
                .filter(|_| desk.drafting())
                .map(|p| (p.id, p.proof.clone())),
            date: desk.view.date,
            zone: desk.zone,
        }
    }

    pub(super) fn current(&self, desk: &Desk) -> bool {
        self.scope == desk.scope
            && self.user == desk.user_id()
            && self.session == desk.session_id()
            && self.cursor == desk.view.cursor
            && self.drafting == desk.drafting()
            && (!self.drafting
                || self.draft.as_ref().map(|(id, proof)| (*id, proof))
                    == desk.plan.as_ref().map(|p| (p.id, &p.proof)))
            && self.date == desk.view.date
            && self.zone == desk.zone
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::tui::desk) struct Placement {
    seen: Observation,
    id: Id,
    rev: u64,
    pub(super) old: Option<TimeBlock>,
    pub(super) block: TimeBlock,
}

fn editable(desk: &Desk, id: Id) -> Result<&Row> {
    ensure!(
        segments::can_schedule(desk) && !desk.confirm,
        "当前范围不能改期"
    );
    ensure!(
        desk.write_status() == WriteStatus::Ready,
        "请先核对上次写入结果"
    );
    desk.view
        .rows
        .iter()
        .find(|r| r.item.id == id && r.item.status.is_active() && !r.item.inbox)
        .context("工作已结束或不可见，无法安排")
}

impl Placement {
    pub(super) fn propose(ui: &Ui, source: Target, target: Target, resize: bool) -> Result<Self> {
        ensure!(ui.offline.is_none(), "请先按 F5 重新连接");
        let id = source.id().context("请从日程卡片或底部工作列表开始拖动")?;
        let desk = &ui.desk;
        let row = editable(desk, id)?;
        let item = &row.item;
        let date = target.date().context("请拖到日历内的日期或时段")?;
        let old = if matches!(source, Target::List(_)) {
            segments::selected(ui, row)
        } else {
            source.block()
        };
        ensure!(
            old.map_or(item.block.is_none(), |b| item
                .blocks()
                .any(|slot| slot == b)),
            "请从实际排期拖动"
        );
        if let (Some(previous), Some(day)) = (old, source.date()) {
            ensure!(
                Day::new(day, desk.zone).clip(previous).is_some(),
                "这里仅显示截止日期，请从实际排期拖动"
            );
        }
        ensure!(!resize || old.is_some(), "未安排的工作没有可调整的时长");
        let block = if let Some(at) = target.instant() {
            // The painted time cell refers to an instant, including both
            // occurrences of a repeated hour. Move by the grab delta, not
            // by snapping the existing start to the top of the target row.
            let start = match (old, source.instant()) {
                (Some(previous), Some(grab)) => {
                    // Match Desktop's half-hour movement while preserving
                    // any smaller offset in the original appointment.
                    let delta = (at - grab).num_minutes();
                    let minutes = if resize {
                        delta
                    } else {
                        ((delta + delta.signum() * 15) / 30) * 30
                    };
                    previous.start.checked_add_signed(
                        TimeDelta::try_minutes(minutes).context("移动距离超出范围")?,
                    )
                }
                _ => Some(at),
            }
            .context("日期超出范围")?;
            place_block(start.naive_utc(), old, chrono_tz::UTC)
        } else if let Some(previous) = old {
            // A month cell has no clock. Move by local dates, preserving
            // the civil time and elapsed duration, even on a carry-over.
            let from = source
                .date()
                .unwrap_or_else(|| previous.start.with_timezone(&desk.zone).date_naive());
            shift_block(previous, (date - from).num_days(), desk.zone)
        } else {
            place_block(date.and_hms_opt(9, 0, 0).unwrap(), None, desk.zone)
        }
        .context("本地时间不存在或有两种偏移，请用 t 明确输入时区偏移")?;
        let block = if let Some(previous) = old.filter(|_| resize) {
            TimeBlock {
                start: previous.start,
                end: if source.instant().is_none() {
                    target.instant().unwrap_or(block.end)
                } else {
                    block.end
                },
            }
        } else {
            block
        };
        ensure!(block.start < block.end, "结束应晚于开始");
        if let Some(previous) = old.filter(|b| *b != block) {
            segments::check_target(row, previous, block)?;
        }
        Ok(Self {
            seen: Observation::capture(desk),
            id,
            rev: item.rev,
            old,
            block,
        })
    }

    pub(super) fn adjust(&mut self, minutes: i64, duration_only: bool) -> Result<()> {
        let delta = TimeDelta::minutes(minutes);
        let start = if duration_only {
            Some(self.block.start)
        } else {
            self.block.start.checked_add_signed(delta)
        };
        let next = TimeBlock {
            start: start.context("开始超出范围")?,
            end: self
                .block
                .end
                .checked_add_signed(delta)
                .context("结束超出范围")?,
        };
        ensure!(next.end > next.start, "结束应晚于开始");
        self.block = next;
        Ok(())
    }

    pub(super) fn row<'a>(&self, desk: &'a Desk) -> Result<&'a Row> {
        ensure!(self.seen.current(desk), "工作区已变化，请重新拖动");
        let row = editable(desk, self.id)?;
        ensure!(
            row.item.rev == self.rev
                && self.old.map_or(row.item.block.is_none(), |old| row
                    .item
                    .blocks()
                    .any(|b| b == old)),
            "原排期已变，请重新拖动"
        );
        Ok(row)
    }

    pub(in crate::tui::desk) fn run(&self, desk: &mut Desk) -> Result<()> {
        let multiple = !self.row(desk)?.item.extra_blocks.is_empty();
        ensure!(Some(self.block) != self.old, "排期未变化");
        desk.focus = Some(self.id);
        if multiple {
            return segments::apply(
                desk,
                self.id,
                &self.seen,
                self.old.context("需要选择原时段")?,
                Some(self.block),
            );
        }
        desk.execute(DeskAction::Schedule {
            start: self.block.start.to_rfc3339(),
            end: self.block.end.to_rfc3339(),
        })
    }

    pub(super) fn risks(&self, calendar: free::Occupancy<'_>, row: &Row) -> Vec<&'static str> {
        let desk = calendar.desk;
        let mut notes = Vec::new();
        let block = self.block;
        let last = (block.end - TimeDelta::nanoseconds(1))
            .with_timezone(&desk.zone)
            .date_naive();
        let limits = free::Limits::for_row(calendar, row);
        if limits.due.is_some_and(|due| last > due) {
            notes.push("超过工作截止");
        }
        if limits.project.is_some_and(|due| last > due) {
            notes.push("超过项目截止");
        }
        if limits.after.is_some_and(|at| at > block.start) {
            notes.push("前置未结束");
        }
        if limits.before.is_some_and(|at| at < block.end) {
            notes.push("晚于后续开始");
        }
        notes
    }

    pub(super) fn notes(&self, ui: &Ui, row: &Row) -> Vec<&'static str> {
        let calendar = free::Occupancy::of(ui);
        let mut notes = self.risks(calendar, row);
        let block = self.block;
        if calendar.items().any(|item| {
            item.id != self.id
                && !item.inbox
                && item.status.is_active()
                && item
                    .blocks()
                    .any(|other| other.start < block.end && block.start < other.end)
        }) {
            notes.push("并行安排");
        }
        notes
    }
}
