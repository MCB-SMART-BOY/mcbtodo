//! Suggestions use the same authorized projection as the calendar. The
//! domain merges busy intervals. Choosing a suggestion never writes it.
use super::*;
use crate::tui::desk::{Action, Field};
use anyhow::{Context, Result, ensure};
use chrono::{DurationRound, TimeDelta};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mcbtodo_client::desk::Environment;
use mcbtodo_domain::{
    scheduling::{AvailabilityQuery, ScheduleSnapshot, SlotRequest, WorkSchedule, WorkWindow},
    time::DateTimeSpan,
    workspace::{RelationKind, WorkItem},
};

const LENGTHS: [u32; 4] = [15, 30, 60, 90];
const LIMIT: usize = 3;

// A synchronized local-owner directory may contribute busy instants and
// timing constraints outside the board. Never expose titles from it.
#[derive(Clone, Copy)]
pub(super) struct Occupancy<'a> {
    pub(super) desk: &'a Desk,
    directory: Option<&'a Environment>,
    editing: Option<TimeBlock>,
}

impl<'a> Occupancy<'a> {
    pub(super) fn of(ui: &'a Ui) -> Self {
        use crate::tui::desk::{accounts, library};
        let directory = if accounts::local_owner(&ui.desk) && ui.offline.is_none() {
            library::searchable(ui)
                .map(|(inventory, _)| inventory)
                .filter(|v| v.editable)
        } else {
            None
        };
        Self {
            desk: &ui.desk,
            directory,
            editing: if ui
                .composer
                .as_ref()
                .is_some_and(|input| input.field == Some(Field::Append))
            {
                None
            } else {
                ui.row().and_then(|r| segments::selected(ui, r))
            },
        }
    }

    pub(super) fn items(self) -> impl Iterator<Item = &'a WorkItem> {
        let visible = if self.directory.is_some() {
            &[][..]
        } else {
            self.desk.view.rows.as_slice()
        };
        self.directory
            .into_iter()
            .flat_map(|env| env.items.iter())
            .chain(visible.iter().map(|r| &r.item))
    }
}

#[derive(Default)]
pub(super) struct Limits {
    pub(super) after: Option<DateTime<Utc>>,
    pub(super) before: Option<DateTime<Utc>>,
    pub(super) due: Option<NaiveDate>,
    pub(super) project: Option<NaiveDate>,
}

impl Limits {
    pub(super) fn for_row(calendar: Occupancy<'_>, row: &Row) -> Self {
        let desk = calendar.desk;
        let mut limits = Self {
            due: row.item.due,
            project: desk
                .scopes
                .iter()
                .find(|s| s.id == row.item.home)
                .and_then(|s| s.project?.due),
            ..Default::default()
        };
        let mut prior = HashSet::new();
        let mut later = HashSet::new();
        if let Some(env) = calendar.directory {
            for relation in env
                .relations
                .iter()
                .filter(|r| r.kind == RelationKind::Requires)
            {
                if relation.source == row.item.id {
                    prior.insert(relation.target);
                }
                if relation.target == row.item.id {
                    later.insert(relation.source);
                }
            }
        }
        for other in calendar.items() {
            if other.inbox || !other.status.is_active() {
                continue;
            }
            if row.requires.contains(&other.id) || prior.contains(&other.id) {
                limits.after = limits
                    .after
                    .into_iter()
                    .chain(other.blocks().map(|b| b.end))
                    .max();
            }
            if row.dependents.contains(&other.id) || later.contains(&other.id) {
                limits.before = limits
                    .before
                    .into_iter()
                    .chain(other.blocks().map(|b| b.start))
                    .min();
            }
        }
        limits
    }
}

pub(super) struct Suggestions {
    seen: placement::Observation,
    id: Id,
    anchor: Option<DateTime<Utc>>,
    duration: usize,
    slots: Vec<TimeBlock>,
    index: usize,
    text: String,
}

fn choices(
    calendar: Occupancy<'_>,
    row: &Row,
    anchor: Option<DateTime<Utc>>,
    minutes: u32,
    now: DateTime<Utc>,
    hours: settings::Hours,
) -> Result<Vec<TimeBlock>> {
    let desk = calendar.desk;
    let zone = desk.zone;
    let date = anchor
        .map(|at| at.with_timezone(&zone).date_naive())
        .unwrap_or(desk.view.date);
    let first = date.max(now.with_timezone(&zone).date_naive());
    let limits = Limits::for_row(calendar, row);
    let last = limits.due.into_iter().chain(limits.project).fold(
        first.checked_add_days(Days::new(31)).unwrap_or(first),
        NaiveDate::min,
    );
    let Some((mut start, mut end)) = DateSpan::new(first, last)
        .ok()
        .and_then(|range| date_window(range, zone))
    else {
        return Ok(vec![]);
    };
    let earliest = now.duration_round_up(TimeDelta::minutes(15)).unwrap_or(now);
    start = start.max(earliest).max(limits.after.unwrap_or(start));
    end = end.min(limits.before.unwrap_or(end));
    if start >= end {
        return Ok(vec![]);
    }
    let query = AvailabilityQuery::new(DateTimeSpan::from_utc(start, end, zone)?)?;
    let request = SlotRequest::try_from_minutes(query, minutes)?;
    let hours = WorkWindow::from_hm(
        hours.start / 60,
        hours.start % 60,
        hours.end / 60,
        hours.end % 60,
    )?;
    let mut snapshot = ScheduleSnapshot::new(WorkSchedule::uniform(zone, vec![hours])?);
    for item in calendar
        .items()
        .filter(|item| item.status.is_active() && !item.inbox)
    {
        for b in item.blocks().filter(|b| b.start < end && b.end > start) {
            // Only the interval being moved can be reused. Sibling segments
            // of the same task remain busy, even outside the visible day.
            if item.id == row.item.id && Some(b) == calendar.editing {
                continue;
            }
            snapshot =
                snapshot.with_planned_time(item.id, DateTimeSpan::from_utc(b.start, b.end, zone)?);
        }
    }
    let length = TimeDelta::minutes(minutes.into());
    let mut slots = Vec::new();
    let mut earlier = Vec::new();
    let mut later = Vec::new();
    let mut previous = None;
    for gap in snapshot.find_slots(&request)? {
        let mut at = gap.start_utc();
        let stop = gap.end_utc();
        let day = at.with_timezone(&zone).date_naive();
        if day != date {
            // If the requested day is full, offer a choice of dates
            // instead of spending the entire budget on one later morning.
            if !slots.is_empty() || !earlier.is_empty() {
                break;
            }
            if previous != Some(day) {
                later.push(TimeBlock {
                    start: at,
                    end: at + length,
                });
                previous = Some(day);
            }
            if later.len() == LIMIT {
                break;
            }
            continue;
        }
        if let Some(wanted) = anchor {
            while earlier.len() < LIMIT && at < wanted && stop - at >= length {
                earlier.push(TimeBlock {
                    start: at,
                    end: at + length,
                });
                at += length;
            }
            at = gap.start_utc().max(wanted);
        }
        while slots.len() < LIMIT && stop - at >= length {
            slots.push(TimeBlock {
                start: at,
                end: at + length,
            });
            at += length;
        }
        if slots.len() == LIMIT {
            break;
        }
    }
    slots.extend(earlier.into_iter().chain(later).take(LIMIT - slots.len()));
    Ok(slots)
}

fn as_input(slot: TimeBlock, desk: &Desk) -> String {
    let start = slot.start.with_timezone(&desk.zone);
    let end = slot.end.with_timezone(&desk.zone);
    let local = start.format("%FT%R").to_string();
    let until = end.format("%R").to_string();
    if mcbtodo_domain::edit::parse_block(&local, &until, desk.zone)
        .is_ok_and(|p| p.start_utc() == slot.start && p.end_utc() == slot.end)
    {
        if start.date_naive() == desk.view.date {
            format!("{} {until}", start.format("%R"))
        } else {
            format!("{local} {until}")
        }
    } else {
        format!("{} {}", start.to_rfc3339(), end.to_rfc3339())
    }
}

fn initial(desk: &Desk, hours: settings::Hours, date: NaiveDate) -> Result<TimeBlock> {
    let length = (hours.end - hours.start).min(60);
    let start = if hours.start <= 540 && 540 + length <= hours.end {
        540
    } else {
        hours.start
    };
    let instant = |minute: u32| {
        let day = if minute == 1440 {
            date.succ_opt()?
        } else {
            date
        };
        day.and_hms_opt(minute / 60 % 24, minute % 60, 0)?
            .and_local_timezone(desk.zone)
            .single()
            .map(|t| t.to_utc())
    };
    let (start, end) = instant(start)
        .zip(instant(start + length))
        .context("默认时段不存在或有两种偏移，请明确输入时区偏移")?;
    Ok(TimeBlock { start, end })
}

// Opening an editor must not relocate an old or cross-day block. Only
// the explicit carry shortcut may change the date of an elapsed block.
pub(in crate::tui::desk) fn schedule(ui: &mut Ui, carry: bool) -> Action {
    let move_to_day = carry && ui.row().is_some_and(|row| row.unscheduled);
    edit_time(ui, move_to_day)
}

// A trial explicitly picked the board date, even when the previous block
// lies in the future. Bind it to the exact work before opening the draft.
pub(in crate::tui::desk) fn schedule_trial(ui: &mut Ui, id: Id) -> Action {
    if ui.row().is_none_or(|r| r.item.id != id || r.today) || ui.focus() != Some(id) {
        ui.error = Some("试排已失效，请重新选择工作".into());
        return Action::Draw;
    }
    edit_time(ui, true)
}

fn edit_time(ui: &mut Ui, move_to_day: bool) -> Action {
    let Some(row) = ui.row() else {
        return ui.edit(Field::Time);
    };
    if !ui.batch.ids.is_empty() {
        ui.error = Some("按 Esc 退出多选后再操作单项".into());
        return Action::Draw;
    }
    if !row.item.status.is_active() || row.item.inbox || !segments::can_schedule(&ui.desk) {
        ui.error = Some("当前工作不可排期".into());
        return Action::Draw;
    }
    let desk = &ui.desk;
    let block = match segments::selected(ui, row) {
        Some(b) if move_to_day => {
            let time = b.start.with_timezone(&desk.zone).time();
            mcbtodo_client::desk::place_block(desk.view.date.and_time(time), Some(b), desk.zone)
                .context("新日期的本地时间不存在或有两种偏移，请明确输入时区偏移")
        }
        Some(b) => Ok(b),
        None => initial(desk, ui.mouse.settings.hours(), desk.view.date),
    };
    let action = ui.edit(Field::Time);
    if let Some(input) = &mut ui.composer {
        match block {
            Ok(b) => {
                input.text = as_input(b, &ui.desk);
                input.cursor = input.text.len();
                input.replace = true;
            }
            Err(e) => ui.error = Some(e.to_string()),
        }
    }
    action
}

fn typed(desk: &Desk, text: &str) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>) {
    let mut words = text.split_whitespace();
    let Some(word) = words.next() else {
        return (None, None);
    };
    let at = if word.contains('T') {
        word.into()
    } else {
        format!("{}T{word}", desk.view.date)
    };
    let start = mcbtodo_domain::edit::parse_start(&at, desk.zone)
        .ok()
        .map(|t| t.to_utc());
    let end = words
        .next()
        .and_then(|end| mcbtodo_domain::edit::parse_block(&at, end, desk.zone).ok())
        .map(|p| p.end_utc());
    (start, end)
}

fn current<'a>(ui: &'a Ui, text: &str) -> Option<&'a Suggestions> {
    ui.mouse
        .free
        .as_ref()
        .filter(|f| f.text == text && Some(f.id) == ui.focus() && f.seen.current(&ui.desk))
}

pub(in crate::tui::desk) fn shift_input(
    ui: &Ui,
    field: Field,
    value: &str,
    days: i64,
) -> Result<String> {
    use mcbtodo_client::desk::shift_block;
    let desk = &ui.desk;
    let value = value.trim();
    if field == Field::Due {
        let day = if value.is_empty() || value == "-" {
            desk.view.date
        } else {
            value.parse::<NaiveDate>().context("请先填写 YYYY-MM-DD")?
        };
        return Ok(day
            .checked_add_signed(TimeDelta::days(days))
            .context("日期超出范围")?
            .to_string());
    }
    let block = if value.is_empty() {
        if field != Field::Append
            && let Some(block) = ui.row().and_then(|r| segments::selected(ui, r))
        {
            block
        } else {
            ensure!(days != 0, "请先填写开始和结束时间，再选择次日结束");
            let target = desk
                .view
                .date
                .checked_add_signed(TimeDelta::days(days))
                .context("日期超出范围")?;
            return Ok(as_input(
                initial(desk, ui.mouse.settings.hours(), target)?,
                desk,
            ));
        }
    } else {
        let parts = value.split_whitespace().collect::<Vec<_>>();
        ensure!(parts.len() == 2, "请先填写开始和结束时间");
        let (start, end) = typed(desk, value);
        let start = start.context("开始时间无效，请核对时区")?;
        let end = if days == 0 {
            ensure!(!parts[1].contains('T'), "结束时间已包含日期，请直接编辑");
            let tomorrow = start
                .with_timezone(&desk.zone)
                .date_naive()
                .succ_opt()
                .context("日期超出范围")?;
            mcbtodo_domain::edit::parse_start(&format!("{tomorrow}T{}", parts[1]), desk.zone)
                .map_err(anyhow::Error::msg)?
                .to_utc()
        } else {
            end.context("结束应晚于开始，按 F2 可指定次日结束")?
        };
        TimeBlock { start, end }
    };
    let shifted = if days == 0 {
        block
    } else {
        shift_block(block, days, desk.zone)
            .context("新日期的本地时间不存在或有两种偏移，请明确输入时区偏移")?
    };
    Ok(as_input(shifted, desk))
}

pub(in crate::tui::desk) fn free_key(ui: &mut Ui, key: KeyEvent) -> Option<Action> {
    use KeyCode::*;
    let input = ui.composer.as_ref()?;
    if let Some(field @ (Field::Time | Field::Append | Field::Due)) = input.field
        && key.modifiers.difference(KeyModifiers::SHIFT).is_empty()
        && (matches!(key.code, PageUp | PageDown) || (key.code == F(2) && field != Field::Due))
    {
        if key.kind != crossterm::event::KeyEventKind::Press {
            return Some(Action::Draw);
        }
        if input.focus != ui.focus()
            || input.date != ui.desk.view.date
            || input.version != ui.version
        {
            ui.error = Some("目标或日期已变化，请重新选择工作".into());
            return Some(Action::Draw);
        }
        let step = if key.modifiers.contains(KeyModifiers::SHIFT) {
            1
        } else {
            7
        };
        let days = match key.code {
            PageUp => -step,
            PageDown => step,
            _ => 0,
        };
        let value = shift_input(ui, field, &input.text, days);
        ui.mouse.free = None;
        match value {
            Ok(text) => {
                ui.error = None;
                let input = ui.composer.as_mut().unwrap();
                input.cursor = text.len();
                input.text = text;
                input.replace = true;
            }
            Err(e) => ui.error = Some(e.to_string()),
        }
        return Some(Action::Draw);
    }
    if !matches!(input.field, Some(Field::Time | Field::Append)) {
        return None;
    }
    let old = current(ui, &input.text);
    if !matches!(key.code, Up | Down) && !(old.is_some() && matches!(key.code, Left | Right))
        || key.modifiers != KeyModifiers::NONE
    {
        ui.mouse.free = None;
        return None;
    }
    if ui.offline.is_some()
        || input.focus != ui.focus()
        || input.date != ui.desk.view.date
        || input.version != ui.version
    {
        ui.error = Some("请重新连接或重新选择工作，再查找空档".into());
        return Some(Action::Draw);
    }
    let Some(row) = ui
        .row()
        .filter(|r| r.item.status.is_active() && !r.item.inbox)
    else {
        ui.error = Some("请选择未完成的工作".into());
        return Some(Action::Draw);
    };
    let (mut anchor, end) = typed(&ui.desk, &input.text);
    // An untouched default is not a request for a specific time. Start
    // suggestions at the beginning of the preferred working day.
    if input.replace
        && row.item.block.is_none()
        && initial(&ui.desk, ui.mouse.settings.hours(), ui.desk.view.date)
            .is_ok_and(|b| Some(b.start) == anchor && Some(b.end) == end)
    {
        anchor = None;
    }
    let mut duration = anchor
        .zip(end)
        .and_then(|(a, b)| {
            LENGTHS
                .iter()
                .position(|&m| b - a == TimeDelta::minutes(m.into()))
        })
        .unwrap_or(2);
    if let Some(f) = old {
        anchor = f.anchor;
        duration = match key.code {
            Left => f.duration.saturating_sub(1),
            Right => (f.duration + 1).min(LENGTHS.len() - 1),
            _ => f.duration,
        };
    }
    let slots = match choices(
        Occupancy::of(ui),
        row,
        anchor,
        LENGTHS[duration],
        Utc::now(),
        ui.mouse.settings.hours(),
    ) {
        Ok(slots) => slots,
        Err(e) => {
            ui.error = Some(format!("无法查找空档 · {e}"));
            return Some(Action::Draw);
        }
    };
    let count = slots.len().max(1);
    let index = match key.code {
        Up => old.map_or(count - 1, |f| (f.index + count - 1) % count),
        Down => old.map_or(0, |f| (f.index + 1) % count),
        _ => 0,
    };
    let text = slots
        .get(index)
        .map_or_else(|| input.text.clone(), |&b| as_input(b, &ui.desk));
    let found = !slots.is_empty();
    ui.mouse.free = Some(Suggestions {
        seen: placement::Observation::capture(&ui.desk),
        id: row.item.id,
        anchor,
        duration,
        slots,
        index,
        text: text.clone(),
    });
    if found && let Some(input) = &mut ui.composer {
        input.cursor = text.len();
        input.text = text;
        input.replace = true;
    }
    Some(Action::Draw)
}

pub(in crate::tui::desk) fn free_hint(ui: &Ui) -> String {
    let Some(input) = ui
        .composer
        .as_ref()
        .filter(|input| matches!(input.field, Some(Field::Time | Field::Append)))
    else {
        return String::new();
    };
    if let Some(f) = current(ui, &input.text) {
        let minutes = LENGTHS[f.duration];
        if f.slots.is_empty() {
            return format!("未找到 {minutes} 分空档 · ←→ 换时长 · 已保留输入 · Enter 按输入保存");
        }
        return format!(
            "建议空档 {}/{} · ↑↓ 切换 · ←→ {minutes} 分 · Enter 保存 · Esc 取消",
            f.index + 1,
            f.slots.len()
        );
    }
    let (start, end) = typed(&ui.desk, &input.text);
    if let Some((start, end)) = start.zip(end) {
        let hours = ui.mouse.settings.hours();
        if !hours.contains(TimeBlock { start, end }, ui.desk.zone) {
            return format!(
                "偏好时段 {} 以外 · ↑↓ 建议空档 · Enter 仍可保存",
                hours.label()
            );
        }
    }
    if input.field == Some(Field::Append) {
        return "追加时段 · HH:MM HH:MM · F2 次日结束 · ↑↓ 建议空档 · Enter 直接保存 · Esc 取消"
            .into();
    }
    "HH:MM HH:MM · F2 次日结束 · PgUp/PgDn ±7 天 · ↑↓ 建议空档 · Enter 安排 · Esc 取消".into()
}

#[cfg(test)]
mod tests;
