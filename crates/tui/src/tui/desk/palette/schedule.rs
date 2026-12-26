//! Date arguments open the same editors as the board. Relative moves use
//! the first selected appointment's local day, never the cursor's row.
use crate::tui::desk::{Action, Field, Page, Ui, batch, calendar};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, NaiveDate, TimeDelta, Utc};

pub(super) fn resolve_day(input: &str, base: NaiveDate, today: NaiveDate) -> Option<NaiveDate> {
    let day = match input {
        "today" | "今天" => today,
        "tomorrow" | "明天" => today.succ_opt()?,
        _ if input.starts_with(['+', '-']) => {
            let days = input.strip_suffix('d')?.parse().ok()?;
            base.checked_add_signed(TimeDelta::try_days(days)?)?
        }
        _ => input.parse().ok()?,
    };
    (1..=9999).contains(&day.year()).then_some(day)
}

pub(super) fn preview(ui: &mut Ui, arg: &str) -> Action {
    ui.error = None;
    match prepare(ui, arg) {
        Ok(action) => action,
        Err(error) => {
            ui.error = Some(error.to_string());
            Action::Draw
        }
    }
}

fn prepare(ui: &mut Ui, arg: &str) -> Result<Action> {
    let desk = &ui.desk;
    ensure!(ui.offline.is_none(), "请先按 F5 重新连接工作区");
    ensure!(ui.batch.current(desk), "工作区已变化，请重新选择工作");
    let id = ui
        .batch
        .ids
        .first()
        .copied()
        .or_else(|| ui.focus())
        .context("请先选择工作")?;
    let selected = |id| {
        desk.view
            .rows
            .iter()
            .find(|r| r.item.id == id && r.item.status.is_active() && !r.item.inbox)
    };
    let row = selected(id).context("所选工作不可排期")?;
    let block = if ui.batch.ids.len() > 1 {
        row.item.block
    } else {
        calendar::segments::selected(ui, row)
    };
    let from = block.map_or(desk.view.date, |b| {
        b.start.with_timezone(&desk.zone).date_naive()
    });
    let today = Utc::now().with_timezone(&desk.zone).date_naive();
    let to = resolve_day(arg, from, today).context("日期请用 tomorrow、+2d 或 YYYY-MM-DD")?;
    let days = (to - from).num_days();
    if ui.batch.ids.len() > 1 {
        ensure!(
            ui.batch
                .ids
                .iter()
                .all(|&id| selected(id).is_some_and(|r| r.item.block.is_some())),
            "整体改期需要全部工作已有时间。未排期请使用连续排期"
        );
        return Ok(batch::open(ui, true, days));
    }

    ensure!(calendar::segments::can_schedule(desk), "当前范围不可排期");
    // One mark can outlive a filter change. Bind the editor to that UUID,
    // even if the selection cursor now points elsewhere.
    if ui.focus() != Some(id) {
        ui.open(Page::Items);
        ui.reveal_item(Some(id));
        ui.rebuild(Some(id));
    }
    ensure!(ui.focus() == Some(id), "工作已移出，请重新选择");
    if days == 0 && block.is_none() {
        ui.batch = Default::default();
        return Ok(calendar::schedule(ui, false));
    }
    let text = calendar::shift_input(ui, Field::Time, "", days)?;
    ui.batch = Default::default();
    let action = ui.edit(Field::Time);
    if let Some(input) = &mut ui.composer {
        input.cursor = text.len();
        input.text = text;
        input.replace = true;
    }
    Ok(action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::desk::{
        Submission,
        tests::{board, key, screen},
    };
    use crossterm::event::{Event, KeyCode::*};
    use mcbtodo_domain::workspace::TimeBlock;
    use std::sync::Arc;

    #[test]
    fn local_today_and_relative_moves_have_different_anchors() {
        let base = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let today = base.pred_opt().unwrap();
        assert_eq!(resolve_day("今天", base, today), Some(today));
        assert_eq!(resolve_day("tomorrow", base, today), Some(base));
        assert_eq!(resolve_day("明天", base, today), Some(base));
        assert_eq!(resolve_day("+1d", base, today), base.succ_opt());
        assert_eq!(resolve_day("-1d", base, today), Some(today));
        for bad in [
            "0000-01-01",
            "2027-02-29",
            "2d",
            "+1",
            "+9223372036854775807d",
        ] {
            assert!(resolve_day(bad, base, today).is_none(), "{bad}");
        }
    }

    #[test]
    fn unscheduled_opens_an_editable_default_and_escape_writes_nothing() {
        let mut ui = board();
        key(&mut ui, F(8));
        let original = ui.desk.view.clone();
        key(&mut ui, Char(':'));
        ui.handle(Event::Paste("schedule +2d".into()));
        assert_eq!(key(&mut ui, Enter), Action::Draw);
        let input = ui.composer.as_ref().unwrap();
        assert_eq!(input.field, Some(Field::Time));
        assert_eq!(input.text, "2026-12-21T09:00 10:00");
        assert_eq!(key(&mut ui, Esc), Action::Draw);
        assert!(Arc::ptr_eq(&ui.desk.view, &original));
    }

    #[test]
    fn single_mark_wins_over_cursor_and_retains_overnight_duration() {
        let mut ui = board();
        let slot = TimeBlock {
            start: "2026-12-20T15:30:00Z".parse().unwrap(),
            end: "2026-12-20T17:00:00Z".parse().unwrap(),
        };
        Arc::make_mut(&mut ui.desk.view).rows[0].item.block = Some(slot);
        key(&mut ui, F(8));
        key(&mut ui, Home);
        let id = ui.focus();
        key(&mut ui, Char('v'));
        key(&mut ui, Down);
        assert_ne!(ui.focus(), id);
        assert_eq!(preview(&mut ui, "+2d"), Action::Draw);
        let input = ui.composer.as_ref().unwrap();
        assert_eq!(input.focus, id);
        assert!(ui.batch.ids.is_empty());
        let (start, end) = input.text.split_once(' ').unwrap();
        let moved = mcbtodo_domain::edit::parse_block(start, end, ui.desk.zone).unwrap();
        assert_eq!(moved.start_utc(), slot.start + TimeDelta::days(2));
        assert_eq!(moved.end_utc(), slot.end + TimeDelta::days(2));
    }

    #[test]
    fn nonexistent_local_start_and_incomplete_group_preserve_the_marks() {
        let mut ui = board();
        ui.desk.zone = chrono_tz::America::New_York;
        Arc::make_mut(&mut ui.desk.view).rows[0].item.block = Some(TimeBlock {
            start: "2026-03-07T07:30:00Z".parse().unwrap(),
            end: "2026-03-07T08:00:00Z".parse().unwrap(),
        });
        key(&mut ui, F(8));
        key(&mut ui, Home);
        key(&mut ui, Char('v'));
        assert_eq!(preview(&mut ui, "+1d"), Action::Draw);
        assert!(ui.error.as_ref().unwrap().contains("不存在"));
        assert!(ui.composer.is_none() && ui.batch.ids.len() == 1);
        key(&mut ui, Char('%'));
        assert_eq!(preview(&mut ui, "+2d"), Action::Draw);
        assert!(ui.error.as_ref().unwrap().contains("全部工作"));
        assert!(!ui.batch.editing() && ui.batch.ids.len() == 2);
    }

    #[test]
    fn shift_previews_in_mark_order_and_stale_marks_cannot_open() {
        let mut ui = board();
        let view = Arc::make_mut(&mut ui.desk.view);
        for (i, row) in view.rows.iter_mut().enumerate() {
            let start = "2026-12-19T23:00:00Z"
                .parse::<chrono::DateTime<Utc>>()
                .unwrap()
                + TimeDelta::days(i as i64);
            row.item.block = Some(TimeBlock {
                start,
                end: start + TimeDelta::hours(1),
            });
        }
        key(&mut ui, F(8));
        for k in [End, Char('v'), Home, Char('v')] {
            key(&mut ui, k);
        }
        assert_eq!(preview(&mut ui, "2026-12-24"), Action::Draw);
        let output = screen(&ui, 116, 20);
        assert!(
            output.contains("整体改期")
                && output.contains("2026-12-24 07:00")
                && output.contains("2026-12-23 07:00"),
            "{output}"
        );
        assert!(matches!(
            key(&mut ui, Enter),
            Action::Send(Submission::Batch(_))
        ));
        key(&mut ui, Esc);
        Arc::make_mut(&mut ui.desk.view).cursor.seq += 1;
        assert_eq!(preview(&mut ui, "+2d"), Action::Draw);
        assert!(!ui.batch.editing() && ui.composer.is_none());
        assert!(ui.error.unwrap().contains("变化"));
    }
}
