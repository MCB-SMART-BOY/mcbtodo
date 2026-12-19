//! One owner, one interactive calendar and at most one additional window.
//! Today and the workbench only own row positions into these projections.
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

use anyhow::Result;
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_domain::{
    Id, Occurrence,
    time::{DateSpan, Deadline, Span},
};
use mcbtodo_meros_adapter::ChangeWindow;
use mcbtodo_vault::{ChangeBatch, Vault};

use crate::{CalendarItem, project_calendar};

/// Projection work only. A subscriber and its initiating request report their
/// own contribution, so one expansion is counted once across the two.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
pub struct CalendarStats {
    pub full: usize,
    pub patch: usize,
    /// Calls to calendar_for during patching. Full windows are counted by full.
    pub expanded_documents: usize,
    pub hits: usize,
    pub sorted_days: usize,
    /// Occurrences checked for membership in a narrower window.
    pub scanned_rows: usize,
}

#[derive(Default)]
pub(super) struct Calendars {
    active: Option<Window>,
    extra: Option<Window>,
}

pub(super) struct Active<'a> {
    pub(super) window: DateSpan,
    pub(super) version: Id,
    pub(super) items: &'a [CalendarItem],
    patches: &'a ChangeWindow<Id, Vec<usize>>,
}

impl Active<'_> {
    /// None means send the whole window. A quiet refresh may still serve the
    /// previous delta, but a reader missing more than one change must reset.
    pub(super) fn rows_since(&self, base: Option<Id>) -> Option<&[usize]> {
        Some(
            self.patches
                .since(base?)?
                .next()
                .map_or(&[], |p| p.value.as_slice()),
        )
    }
}

impl Calendars {
    // The enclosing Index has checked source continuity, including zone and
    // identity. Defer expansion until a reader actually requests this window.
    pub(super) fn observe(&mut self, batch: &ChangeBatch) {
        for slot in [&mut self.active, &mut self.extra] {
            if let Some(w) = slot {
                w.dirty.extend(batch.documents.keys().copied());
                // Bound churn if a reader disappears for many revisions.
                if w.dirty.len() > 4096 {
                    *slot = None;
                }
            }
        }
    }

    /// The subscriber needs a stable row version even if another reader has
    /// already brought this window up to date in the same mailbox turn.
    pub(super) fn activate(
        &mut self,
        vault: &Vault,
        window: DateSpan,
        stats: &mut CalendarStats,
    ) -> Result<Active<'_>> {
        if self.active.as_ref().is_none_or(|w| w.span != window) {
            if self.extra.as_ref().is_some_and(|w| w.span == window) {
                self.active = self.extra.take();
            } else {
                self.active = Some(Window::build(vault, window, stats)?);
                if self.extra.as_ref().is_some_and(|w| covers(window, w.span)) {
                    self.extra = None;
                }
                return Ok(self.active.as_ref().unwrap().visible());
            }
        }
        let w = self.active.as_mut().unwrap();
        w.ensure_current(vault, stats)?;
        Ok(w.visible())
    }

    fn select(
        &mut self,
        vault: &Vault,
        requested: DateSpan,
        stats: &mut CalendarStats,
    ) -> Result<&mut Window> {
        if let Some(w) = self.active.as_mut().filter(|w| covers(w.span, requested)) {
            // Expanding a long recurrence in a larger window can fail its
            // occurrence limit while the requested subset remains valid.
            match w.ensure_current(vault, stats) {
                Ok(()) => return Ok(w),
                Err(e) if w.span == requested => return Err(e),
                Err(_) => (),
            }
        }
        if let Some(w) = self.extra.as_mut().filter(|w| covers(w.span, requested)) {
            match w.ensure_current(vault, stats) {
                Ok(()) => return Ok(self.extra.as_mut().unwrap()),
                Err(e) if w.span == requested => return Err(e),
                Err(_) => (),
            }
        }
        Ok(self.extra.insert(Window::build(vault, requested, stats)?))
    }

    pub(super) fn calendar(
        &mut self,
        vault: &Vault,
        span: DateSpan,
        stats: &mut CalendarStats,
    ) -> Result<Vec<CalendarItem>> {
        let w = self.select(vault, span, stats)?;
        if w.span == span {
            return Ok(w.items.clone());
        }
        let zone = vault.timezone();
        let indices = if span.start() == span.through() {
            w.day.each(span, &w.items, zone, stats)
        } else {
            w.subset.each(span, &w.items, zone, stats)
        };
        Ok(indices.iter().map(|&i| w.items[i].clone()).collect())
    }

    pub(super) fn agenda<'a>(
        &'a mut self,
        vault: &Vault,
        day: NaiveDate,
        stats: &mut CalendarStats,
    ) -> Result<impl ExactSizeIterator<Item = &'a CalendarItem> + use<'a>> {
        let span = DateSpan::new(day, day)?;
        let w = self.select(vault, span, stats)?;
        if w.ordered_day != Some(day) {
            w.ordered_day = Some(day);
            stats.sorted_days += 1;
            w.order.clear();
            if w.span == span {
                // Every row is on this day already. Avoid a second mask, date
                // conversion and occurrence test on a headless Today query.
                w.order.extend(0..w.items.len());
            } else {
                w.order
                    .extend_from_slice(w.day.each(span, &w.items, vault.timezone(), stats));
            }
            let items = &w.items;
            w.order.sort_by_key(|&i| {
                let row = &items[i];
                let instant = match row.occurrence {
                    Occurrence::Span(Span::DateTimeSpan(s)) => Some(s.start().to_utc()),
                    Occurrence::Deadline(Deadline::DateTime(t)) => Some(t.instant()),
                    _ => None,
                };
                (instant, row.kind, row.id)
            });
        }
        Ok(w.order.iter().map(|&i| &w.items[i]))
    }
}

fn covers(outer: DateSpan, inner: DateSpan) -> bool {
    outer.start() <= inner.start() && inner.through() <= outer.through()
}

#[derive(Default)]
struct Selection {
    span: Option<DateSpan>,
    rows: Vec<usize>,
}

impl Selection {
    fn each(
        &mut self,
        span: DateSpan,
        items: &[CalendarItem],
        zone: Tz,
        stats: &mut CalendarStats,
    ) -> &[usize] {
        if self.span != Some(span) {
            self.span = Some(span);
            stats.scanned_rows += items.len();
            self.rows.clear();
            self.rows.extend(
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, row)| row.occurrence.in_range(span, zone).then_some(i)),
            );
        }
        &self.rows
    }
}

struct Window {
    span: DateSpan,
    patches: ChangeWindow<Id, Vec<usize>>,
    items: Vec<CalendarItem>,
    calendar_slots: BTreeMap<Id, (Range<usize>, usize)>,
    dirty: BTreeSet<Id>,
    day: Selection,
    subset: Selection,
    ordered_day: Option<NaiveDate>,
    order: Vec<usize>,
}

impl Window {
    fn build(vault: &Vault, span: DateSpan, stats: &mut CalendarStats) -> Result<Self> {
        stats.full += 1;
        let mut window = Self {
            span,
            patches: ChangeWindow::new(Id::new_v4(), 1),
            items: Vec::new(),
            calendar_slots: BTreeMap::new(),
            dirty: BTreeSet::new(),
            day: Selection::default(),
            subset: Selection::default(),
            ordered_day: None,
            order: Vec::new(),
        };
        window.replace_calendar(vault, project_calendar(vault, span)?);
        Ok(window)
    }

    fn visible(&self) -> Active<'_> {
        Active {
            window: self.span,
            version: self.patches.version(),
            items: &self.items,
            patches: &self.patches,
        }
    }

    fn ensure_current(&mut self, vault: &Vault, stats: &mut CalendarStats) -> Result<()> {
        if self.dirty.is_empty() {
            stats.hits += 1;
            return Ok(());
        }
        stats.patch += 1;
        let window = self.span;
        let mut patches = Vec::new();
        let mut resized = BTreeMap::new();
        let mut moved = false;
        for &id in &self.dirty {
            stats.expanded_documents += 1;
            let next = vault.calendar_for(id, window)?;
            let (range, section) = self.calendar_slots.get(&id).cloned().unwrap_or_default();
            if range.len() != next.len() {
                resized.insert(id, next);
                continue;
            }
            moved |= !next.is_empty() && section != vault.calendar_order(id);
            for (i, entry) in range.zip(next) {
                let old = &self.items[i];
                if (
                    old.kind,
                    old.busy,
                    old.occurrence,
                    old.occurrence_key,
                    old.title.as_str(),
                ) != (
                    entry.kind,
                    entry.busy,
                    entry.occurrence,
                    entry.occurrence_key,
                    entry.title,
                ) {
                    patches.push((i, CalendarItem::from(entry)));
                }
            }
        }
        let mut changed = !patches.is_empty() || !resized.is_empty();
        let mut reordered = !resized.is_empty();
        let mut stable_slots = !moved && resized.is_empty();
        let mut positions = Vec::with_capacity(patches.len());
        for (i, entry) in patches {
            let old = &self.items[i];
            stable_slots &= old.occurrence_key == entry.occurrence_key;
            positions.push(i);
            reordered |= old.kind != entry.kind || old.occurrence != entry.occurrence;
            self.items[i] = entry;
        }
        if moved || !resized.is_empty() {
            // Reorder only the visible window. Other documents keep their
            // expanded occurrences, including those crossing a DST transition.
            let mut calendar = std::mem::take(&mut self.items);
            calendar.retain(|item| !resized.contains_key(&item.id));
            calendar.extend(resized.into_values().flatten().map(CalendarItem::from));
            // Follow the Vault section order, then UUID. A stable sort
            // preserves the order of time blocks and occurrences for each UUID.
            let key = |item: &CalendarItem| (vault.calendar_order(item.id), item.id);
            if !calendar.is_sorted_by_key(key) {
                calendar.sort_by_cached_key(key);
                changed = true;
                reordered = true;
            }
            self.replace_calendar(vault, calendar);
        }
        self.dirty.clear();
        if changed {
            // Documents are visited in UUID order, whereas positions also
            // reflect the Vault's calendar sections. Send ascending indices.
            if stable_slots {
                positions.sort_unstable();
                self.patches
                    .publish(self.patches.version(), Id::new_v4(), positions)?;
            } else {
                self.patches = ChangeWindow::new(Id::new_v4(), 1);
            }
        }
        if reordered {
            self.day.span = None;
            self.subset.span = None;
            self.ordered_day = None;
        }
        Ok(())
    }

    fn replace_calendar(&mut self, vault: &Vault, calendar: Vec<CalendarItem>) {
        self.calendar_slots.clear();
        for (i, item) in calendar.iter().enumerate() {
            self.calendar_slots
                .entry(item.id)
                .or_insert_with(|| (i..i, vault.calendar_order(item.id)))
                .0
                .end = i + 1;
        }
        self.items = calendar;
    }
}
