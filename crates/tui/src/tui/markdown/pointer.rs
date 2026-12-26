//! Bind clicks to rendered cells only. A drop is an ordinary Move draft with
//! an explicit source occurrence, never a write, even on an occupied cell.
use super::*;
use chrono::TimeDelta;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use mcbtodo_domain::time::DateTimeSpan;
use ratatui::layout::{Constraint, Layout, Rect};
use screen_model::{MonthScreenModel, WeekScreenModel};
type Hit = (Rect, Destination);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum Destination {
    View(View),
    Command(registry::CommandId),
    Key(KeyCode, KeyModifiers),
    Month(u32, bool),
    Week(usize, Option<usize>),
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Selection {
    day: NaiveDate,
    hour: Option<(usize, u32)>,
    work: Option<FocusIdentity>,
}
#[derive(Default)]
pub(in crate::tui) struct Pointer {
    hits: RefCell<Vec<Hit>>,
    origin: RefCell<Option<(Hit, Option<Selection>)>>,
    last: RefCell<Option<(NaiveDate, Instant)>>,
}
impl Pointer {
    #[cfg(all(test, target_os = "linux"))]
    pub(super) fn point(&self, d: Destination) -> (u16, u16) {
        let (r, _) = self
            .hits
            .borrow()
            .iter()
            .copied()
            .find(|(_, target)| *target == d)
            .expect("rendered cell");
        (r.x, r.y)
    }
    pub(in crate::tui) fn clear(&self) {
        self.hits.borrow_mut().clear();
    }
    pub(in crate::tui) fn cancel(&self) {
        self.origin.take();
        self.last.take();
    }
    pub(in crate::tui) fn add(&self, area: Rect, destination: Destination) {
        self.hits.borrow_mut().push((area, destination));
    }
    pub(in crate::tui) fn month(&self, area: Rect, model: &MonthScreenModel, tall: bool) {
        let cols = Layout::horizontal([Constraint::Ratio(1, 7); 7]).split(area);
        let height = if tall { 2 } else { 1 };
        for (i, cell) in model.cells.iter().enumerate() {
            let Some(cell) = cell else { continue };
            let col = cols[i % 7];
            let y = col.y + 1 + height * (i / 7) as u16;
            if y < area.bottom() {
                self.add(
                    Rect::new(col.x, y, col.width, 1),
                    Destination::Month(cell.day_number, false),
                );
            }
            if tall && y + 1 < area.bottom() {
                self.add(
                    Rect::new(col.x, y + 1, col.width, 1),
                    Destination::Month(cell.day_number, !cell.detail.trim().is_empty()),
                );
            }
        }
    }
    pub(in crate::tui) fn week(&self, area: Rect, offset: usize, model: &WeekScreenModel) {
        let cols = Layout::horizontal(
            std::iter::once(Constraint::Length(8)).chain([Constraint::Fill(1); 7]),
        )
        .spacing(1)
        .split(area);
        for (day, col) in cols.iter().skip(1).enumerate() {
            self.add(
                Rect::new(col.x, col.y, col.width, 4),
                Destination::Week(day, None),
            );
            for (i, row) in col.rows().skip(4).enumerate() {
                if i + offset >= model.timed_rows.len() {
                    break;
                }
                self.add(row, Destination::Week(day, Some(offset + i)));
            }
        }
    }
    fn at(&self, x: u16, y: u16) -> Option<Hit> {
        self.hits
            .borrow()
            .iter()
            .copied()
            .find(|(r, _)| r.contains((x, y).into()))
    }
}
impl Destination {
    fn select(self, state: &State, vault: &Workspace) -> Option<Selection> {
        match self {
            Self::Month(n, _) if state.view == View::Month => {
                let day = state.day.with_day(n)?;
                let entries = state.calendar_entries(vault, View::Month).ok()?;
                let mut blocks = entries.iter().filter(|e| {
                    e.kind == CalendarKind::TimeBlock && e.on_day(day, vault.timezone())
                });
                let work = blocks
                    .next()
                    .map(calendar_focus)
                    .filter(|_| blocks.next().is_none());
                Some(Selection {
                    day,
                    hour: None,
                    work,
                })
            }
            Self::Week(index, slot) if state.view == View::Week => {
                let week = state.week(vault).ok()?;
                let day = *week.days.get(index)?;
                let hour = slot.and_then(|i| week.hours.get(i).map(|v| (i, *v)));
                let work = hour
                    .and_then(|(row, _)| week.focused_timed(day, row, vault.timezone()))
                    .map(calendar_focus);
                Some(Selection { day, hour, work })
            }
            _ => None,
        }
    }
}
impl Selection {
    fn proposal(
        self,
        to: Self,
        display_zone: chrono_tz::Tz,
        zone: chrono_tz::Tz,
    ) -> Option<Action> {
        let source @ FocusIdentity::Calendar {
            kind: CalendarKind::TimeBlock,
            occurrence: Occurrence::Span(Span::DateTimeSpan(old)),
            ..
        } = self.work?
        else {
            return None;
        };
        let hours = match (self.hour, to.hour) {
            (Some((_, a)), Some((_, b))) => i64::from(b) - i64::from(a),
            (None, None) => 0,
            _ => return None,
        };
        let delta = (to.day - self.day) + TimeDelta::hours(hours);
        if delta.is_zero() {
            return None;
        }
        let start = old
            .start()
            .with_timezone(&display_zone)
            .naive_local()
            .checked_add_signed(delta)?
            .and_local_timezone(display_zone)
            .single()?;
        let end = start.checked_add_signed(old.end() - old.start())?;
        let new = DateTimeSpan::from_utc(start.to_utc(), end.to_utc(), zone).ok()?;
        Some(Action::Daily(daily::Step::Drag(source, new)))
    }
}
impl State {
    pub(in crate::tui) fn markdown_mouse(
        &mut self,
        event: MouseEvent,
        vault: &Workspace,
    ) -> Action {
        use MouseEventKind::{Down, ScrollDown, ScrollUp, Up};
        let pointer = self.markdown.pointer.clone();
        if self.markdown.navigation.editing()
            || self.markdown.inbox.show
            || !matches!(self.overlay, Overlay::None)
            || self.calendar_detail.is_some()
            || self.anchor.is_some()
            || self.graph_selection.is_some()
            || !matches!(vault, Workspace::Daemon { .. })
        {
            pointer.cancel();
            return Action::Continue;
        }
        let hit = pointer.at(event.column, event.row);
        match event.kind {
            Down(MouseButton::Left) => {
                pointer
                    .origin
                    .replace(hit.map(|h| (h, h.1.select(self, vault))));
                return Action::Continue;
            }
            Up(MouseButton::Left) => {}
            ScrollDown | ScrollUp if matches!(self.view, View::Week | View::Month) => {
                pointer.cancel();
                let code = if event.kind == ScrollDown {
                    KeyCode::Down
                } else {
                    KeyCode::Up
                };
                return self.handle(code.into(), vault);
            }
            Down(_) => {
                pointer.cancel();
                return Action::Continue;
            }
            _ => return Action::Continue,
        }
        let (Some((from, start)), Some(to)) = (pointer.origin.take(), hit) else {
            return Action::Continue;
        };
        if !pointer.hits.borrow().contains(&from) || start != from.1.select(self, vault) {
            self.message = "日程已更新，请重新选择".into();
            return Action::Continue;
        }
        let destination = to.1;
        if from == to {
            match destination {
                Destination::Key(code, modifiers) => {
                    return self.handle(KeyEvent::new(code, modifiers), vault);
                }
                Destination::View(view) => return self.visit_view(vault, view),
                Destination::Command(id) => {
                    return self.dispatch_command_id(id, registry::EntryPoint::CommandLine, vault);
                }
                _ => {}
            }
        }
        let (Some(source), Some(target), Some(zone)) =
            (start, destination.select(self, vault), self.workspace_zone)
        else {
            return Action::Continue;
        };
        let drag = if from != to {
            let Some(action) = source.proposal(target, vault.timezone(), zone) else {
                self.message = "请选择单一时段和有效的目标时间，或按 M 手动移动".into();
                return Action::Continue;
            };
            Some(action)
        } else {
            None
        };
        if self.day != source.day
            || source
                .hour
                .is_some_and(|(index, _)| index != self.week_hour)
        {
            self.remember_markdown(self.snapshot(vault));
        }
        self.set_day(source.day);
        self.follow_today = false;
        if let Some((i, _)) = source.hour {
            self.week_hour = i;
        }
        self.calendar_focus = source.work;
        if let Some(action) = drag {
            pointer.last.take();
            return action;
        }
        let now = Instant::now();
        let twice = pointer
            .last
            .replace(Some((source.day, now)))
            .is_some_and(|(day, at)| day == source.day && now - at < Duration::from_millis(400));
        if twice || matches!(destination, Destination::Month(_, true)) {
            pointer.last.take();
            self.drill_down(View::Day, vault);
        } else if source.hour.is_some()
            && matches!(
                source.work,
                Some(FocusIdentity::Calendar {
                    kind: CalendarKind::TimeBlock,
                    ..
                })
            )
        {
            return Action::Markdown(Step::Details);
        }
        Action::Continue
    }
}
