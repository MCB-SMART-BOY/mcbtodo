//! Keep the complete observed UTC interval through rendering, editing and
//! submission. An item ID alone cannot identify a move or a cancellation.
use super::{placement::Observation, *};
use crate::tui::desk::{Action, Submission};
use anyhow::{Context, Result, ensure};
use mcbtodo_client::desk::{DeskAction, WriteStatus};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::tui::desk) struct Selection {
    seen: Observation,
    id: Id,
    revision: u64,
    old: Option<TimeBlock>,
}

impl Selection {
    fn at(desk: &Desk, row: &Row, old: Option<TimeBlock>) -> Self {
        Self {
            seen: Observation::capture(desk),
            id: row.item.id,
            revision: row.item.rev,
            old,
        }
    }

    fn current(&self, desk: &Desk, row: &Row) -> bool {
        self.id == row.item.id
            && self.revision == row.item.rev
            && self.seen.current(desk)
            && self
                .old
                .is_none_or(|old| row.item.blocks().any(|b| b == old))
    }

    pub(in crate::tui::desk) fn for_editor(ui: &Ui, append: bool) -> Option<Self> {
        let row = ui.row()?;
        let old = if append {
            None
        } else if !row.item.extra_blocks.is_empty() {
            Some(selected(ui, row)?)
        } else {
            return None;
        };
        Some(Self::at(&ui.desk, row, old))
    }

    pub(in crate::tui::desk) fn schedule(&self, desk: &Desk, value: &str) -> Result<Action> {
        let DeskAction::Schedule { mut start, end } = DeskAction::schedule(value)? else {
            unreachable!()
        };
        if !start.contains('T') {
            start = format!("{}T{start}", desk.view.date);
        }
        let span = mcbtodo_domain::edit::parse_block(&start, &end, desk.zone)
            .map_err(anyhow::Error::msg)?;
        let to = TimeBlock {
            start: span.start_utc(),
            end: span.end_utc(),
        };
        let row = desk
            .view
            .rows
            .iter()
            .find(|r| r.item.id == self.id)
            .context("工作已移出")?;
        ensure!(self.current(desk, row), "原排期已变化，请重新选择时段");
        check_target(row, self.old, to)?;
        Ok(self.submit(Some(to)))
    }

    fn submit(&self, to: Option<TimeBlock>) -> Action {
        Action::Send(Submission::Segment(Box::new(Edit {
            selection: self.clone(),
            to,
        })))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::tui::desk) struct Edit {
    selection: Selection,
    to: Option<TimeBlock>,
}

impl Edit {
    pub(in crate::tui::desk) fn run(&self, desk: &mut Desk) -> Result<()> {
        let s = &self.selection;
        let row = desk
            .view
            .rows
            .iter()
            .find(|r| r.item.id == s.id)
            .context("工作已移出")?;
        ensure!(
            desk.focus == Some(s.id) && s.current(desk, row),
            "工作或时段已变化，请重新选择"
        );
        apply(desk, s.id, &s.seen, s.old, self.to)
    }
}

pub(in crate::tui::desk) fn can_schedule(desk: &Desk) -> bool {
    if desk.drafting() {
        desk.can_draft()
    } else {
        desk.can_write_work()
    }
}

pub(in crate::tui::desk) fn selected(ui: &Ui, row: &Row) -> Option<TimeBlock> {
    if row.item.extra_blocks.is_empty() {
        return row.item.block;
    }
    ui.segment
        .as_ref()
        .filter(|s| s.current(&ui.desk, row))
        .and_then(|s| s.old)
        .or_else(|| {
            row.item
                .blocks_on(ui.desk.view.date, ui.desk.zone)
                .min_by_key(|b| b.start)
        })
        .or(row.item.block)
}

pub(super) fn remember(ui: &mut Ui, id: Id, original: Option<TimeBlock>) {
    if let Some(old) = original
        && let Some(row) = ui.row()
        && row.item.id == id
        && !row.item.extra_blocks.is_empty()
        && row.item.blocks().any(|b| b == old)
    {
        ui.segment = Some(Selection::at(&ui.desk, row, Some(old)));
        ui.mouse.timeline.set(None);
    }
}

pub(in crate::tui::desk) fn step(ui: &mut Ui, forward: bool) -> Action {
    if let Some(row) = ui.row()
        && !row.item.extra_blocks.is_empty()
        && let Some(old) = selected(ui, row)
    {
        let Some(i) = row.item.blocks().position(|b| b == old) else {
            return Action::Draw;
        };
        let n = 1 + row.item.extra_blocks.len();
        let next = (i + if forward { 1 } else { n - 1 }) % n;
        let Some(slot) = row.item.blocks().nth(next) else {
            return Action::Draw;
        };
        let id = row.item.id;
        remember(ui, id, Some(slot));
        ui.feedback = Some(format!(
            "第{}/{n}段 · {} · , . 切换时段",
            next + 1,
            mouse::interval(slot, ui.desk.zone)
        ));
    }
    Action::Draw
}

pub(in crate::tui::desk) fn remove(ui: &mut Ui) -> Action {
    if let Some(s) = &ui.segment
        && ui.row().is_some_and(|row| s.current(&ui.desk, row))
    {
        return s.submit(None);
    }
    ui.error = Some("多段排期，请按 , 或 . 选中原时段后再按 n".into());
    Action::Draw
}

pub(super) fn check_target(row: &Row, old: Option<TimeBlock>, next: TimeBlock) -> Result<()> {
    ensure!(Some(next) != old, "排期未变化");
    ensure!(
        old.is_some() || row.item.blocks().count() < 32,
        "每项工作最多安排 32 个时段"
    );
    ensure!(
        row.item
            .blocks()
            .all(|b| Some(b) == old || b.end <= next.start || next.end <= b.start),
        "与同一工作的其他时段重叠，请调整"
    );
    Ok(())
}

pub(super) fn apply(
    desk: &mut Desk,
    id: Id,
    seen: &Observation,
    old: Option<TimeBlock>,
    to: Option<TimeBlock>,
) -> Result<()> {
    ensure!(
        seen.current(desk)
            && !desk.confirm
            && can_schedule(desk)
            && desk.write_status() == WriteStatus::Ready,
        "排期、授权或回执已变化，请核对后重试"
    );
    let row = desk
        .view
        .rows
        .iter()
        .find(|r| r.item.id == id && r.item.status.is_active() && !r.item.inbox)
        .context("当前工作不可排期")?;
    if let Some(block) = to {
        check_target(row, old, block)?;
    }
    if desk.drafting() {
        ensure!(old.is_some(), "追加时段需退出草拟模式并核对写入权限");
        return desk.draft_segment(id, &seen.cursor, old, to);
    }
    let mut blocks: Vec<_> = row.item.blocks().collect();
    if let Some(previous) = old {
        let index = blocks
            .iter()
            .position(|b| *b == previous)
            .context("原排期已变化")?;
        if let Some(block) = to {
            blocks[index] = block;
        } else {
            blocks.remove(index);
        }
    } else {
        blocks.push(to.context("需要指定追加的时段")?);
    }
    desk.set_segments(id, &seen.cursor, blocks)
}
