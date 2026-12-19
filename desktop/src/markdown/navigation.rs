//! Selection survives reordering, renames and multiple occurrences of the
//! same item. Nothing in history points into the mutable projection arrays.
use std::collections::HashMap;

use chrono::{Duration, NaiveDate};
use chrono_tz::Tz;
use mcbtodo_client::daemon_client::{DependencyDetails, ViewCache};
use mcbtodo_client::model::{
    CalendarItem, CalendarKind, Id, Occurrence, WorkSummary, WorkUnitGraphNode, time::DateTimeSpan,
    time::Span,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Slot(Id, Option<(CalendarKind, Occurrence)>);

impl Slot {
    // Pending and ready lanes represent the work, independent of its schedule.
    pub fn work(id: Id) -> Self {
        Self(id, None)
    }

    pub fn work_id(self) -> Id {
        self.0
    }

    pub fn block(id: Id, when: DateTimeSpan) -> Self {
        Self(
            id,
            Some((
                CalendarKind::TimeBlock,
                Occurrence::Span(Span::DateTimeSpan(when)),
            )),
        )
    }

    pub fn when(self) -> Option<DateTimeSpan> {
        match self {
            Self(
                _,
                Some((CalendarKind::TimeBlock, Occurrence::Span(Span::DateTimeSpan(span)))),
            ) => Some(span),
            _ => None,
        }
    }
}

impl From<&CalendarItem> for Slot {
    fn from(row: &CalendarItem) -> Self {
        Self(row.id, Some((row.kind, row.occurrence)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Location {
    Board(usize, Option<Slot>),
    Day(Option<Slot>),
    Work(Option<Id>),
    Review(Option<Id>),
    Inbox(Option<Id>),
    Graph { root: Id, edge: Option<Id> },
}

impl Location {
    pub fn id(self) -> Option<Id> {
        match self {
            Self::Board(_, slot) | Self::Day(slot) => slot.map(|s| s.0),
            Self::Work(id) | Self::Review(id) => id,
            Self::Inbox(_) => None,
            Self::Graph { root, .. } => Some(root),
        }
    }
}

pub(super) fn neighbors(details: &DependencyDetails) -> impl Iterator<Item = &WorkSummary> {
    details.prerequisites.iter().chain(&details.dependents)
}

#[derive(Default)]
pub(super) struct Schedule {
    /// Indices into the shared calendar, in display order.
    days: HashMap<NaiveDate, Vec<usize>>,
    pub start: Option<NaiveDate>,
    pub blocks: HashMap<Id, usize>,
    pub work: HashMap<Id, usize>,
}

impl Schedule {
    pub fn build(cache: &ViewCache, start: NaiveDate, zone: Tz) -> Self {
        let work = cache
            .graph()
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id, i))
            .collect();
        let mut schedule = Self {
            start: Some(start),
            work,
            ..Self::default()
        };
        let rows = cache.calendar();
        for i in 0..42 {
            let day = start + Duration::days(i);
            let mut indices: Vec<_> = rows
                .iter()
                .enumerate()
                .filter(|(_, r)| r.on_day(day, zone))
                .map(|(i, _)| i)
                .collect();
            indices.sort_by_key(|&i| match rows[i].occurrence {
                Occurrence::Span(Span::DateSpan(_)) => (0, 0),
                Occurrence::Span(Span::DateTimeSpan(span)) => (1, span.start().timestamp()),
                Occurrence::Deadline(_) => (2, 0),
            });
            for &index in &indices {
                if rows[index].kind == CalendarKind::TimeBlock {
                    schedule.blocks.entry(rows[index].id).or_insert(index);
                }
            }
            schedule.days.insert(day, indices);
        }
        schedule
    }

    pub fn day(&self, day: NaiveDate) -> &[usize] {
        self.days.get(&day).map(Vec::as_slice).unwrap_or_default()
    }
}

pub(super) fn restore_day(
    indices: &[usize],
    rows: &[CalendarItem],
    previous: Option<Slot>,
) -> Option<Slot> {
    let mut iter = indices.iter().map(|&i| &rows[i]);
    let row = previous
        .and_then(|key| {
            iter.clone().find(|&r| Slot::from(r) == key).or_else(|| {
                iter.clone()
                    .find(|r| r.id == key.0 && Some(r.kind) == key.1.map(|k| k.0))
            })
        })
        .or_else(|| iter.clone().find(|r| r.kind == CalendarKind::TimeBlock))
        .or_else(|| iter.next());
    row.map(Slot::from)
}

impl Schedule {
    pub fn restore_work(&self, rows: &[WorkUnitGraphNode], previous: Option<Id>) -> Option<Id> {
        previous
            .filter(|id| self.work.contains_key(id))
            .or_else(|| rows.first().map(|r| r.id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_client::model::time::DateSpan;
    fn row(id: u128, date: u32) -> CalendarItem {
        let day = NaiveDate::from_ymd_opt(2026, 12, date).unwrap();
        CalendarItem {
            occurrence_key: None,
            id: Id::from_u128(id),
            title: "同名".into(),
            kind: CalendarKind::TimeBlock,
            busy: true,
            occurrence: Occurrence::Span(Span::DateSpan(DateSpan::new(day, day).unwrap())),
        }
    }
    #[test]
    fn selects_exact_occurrence_after_reorder_or_rename() {
        let key = Slot::from(&row(1, 3));
        let mut rows = [row(1, 2), row(2, 3), row(1, 3)];
        rows[2].title = "改名".into();
        assert_eq!(restore_day(&[1, 0, 2], &rows, Some(key)), Some(key));
        assert_eq!(
            restore_day(&[1, 0], &rows, Some(key)),
            Some(Slot::from(&rows[0]))
        );
        assert_eq!(restore_day(&[], &rows, Some(key)), None);
    }

    #[test]
    fn keeps_deadline_distinct_from_block_and_falls_back_after_removal() {
        let mut deadline = row(1, 3);
        deadline.kind = CalendarKind::Deadline;
        deadline.occurrence = Occurrence::Deadline(mcbtodo_client::model::time::Deadline::Date {
            value: NaiveDate::from_ymd_opt(2026, 12, 3).unwrap(),
        });
        let key = Slot::from(&deadline);
        let rows = [deadline, row(1, 3)];
        let default = Some(Slot::from(&rows[1]));
        assert_eq!(restore_day(&[0, 1], &rows, None), default);
        assert_eq!(restore_day(&[1, 0], &rows, Some(key)), Some(key));
        assert_eq!(restore_day(&[1], &rows, Some(key)), default);
    }

    #[test]
    fn work_list_uses_uuid_and_never_reuses_a_removed_id() {
        let rows = [1, 2].map(|n| WorkUnitGraphNode {
            id: Id::from_u128(n),
            title: "同名".into(),
            blocked: false,
            status: mcbtodo_client::model::WorkUnitStatus::Todo,
            prerequisites: vec![],
            dependents: vec![],
        });
        let schedule = Schedule {
            work: rows
                .iter()
                .enumerate()
                .map(|(i, row)| (row.id, i))
                .collect(),
            ..Default::default()
        };
        assert_eq!(
            schedule.restore_work(&rows, Some(rows[1].id)),
            Some(rows[1].id)
        );
        assert_eq!(
            schedule.restore_work(&rows, Some(Id::from_u128(3))),
            Some(rows[0].id)
        );
        assert_eq!(
            Schedule::default().restore_work(&[], Some(rows[1].id)),
            None
        );
    }
}
