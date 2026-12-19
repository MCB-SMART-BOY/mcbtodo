use super::*;
use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use mcbtodo_domain::{
    WorkItemStatus,
    time::{DateSpan, date_window},
};

struct Day {
    date: NaiveDate,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    timezone: Tz,
}

impl Day {
    fn row(&self, item: &WorkItem, ready: bool) -> Row {
        let active = !item.inbox && item.status.is_active();
        let today = active
            && (item.due == Some(self.date)
                || item
                    .block
                    .is_some_and(|b| b.start < self.end && b.end > self.start));
        let overdue = active && item.due.is_some_and(|d| d < self.date);
        let unscheduled = active && item.block.is_none_or(|b| b.end <= self.start);
        let yesterday = active
            && item.block.is_some_and(|b| {
                Some(
                    (b.end - chrono::Duration::nanoseconds(1))
                        .with_timezone(&self.timezone)
                        .date_naive(),
                ) == self.date.pred_opt()
            });
        Row {
            item: item.clone(),
            requires: vec![],
            dependents: vec![],
            blocked_by: vec![],
            outside_blockers: None,
            ready,
            today,
            overdue,
            yesterday,
            unscheduled,
        }
    }
}

impl Resident {
    pub fn query(
        &mut self,
        query: Query,
        zone: Tz,
        date: Option<NaiveDate>,
        limit: Option<usize>,
    ) -> Result<View> {
        self.query_in(None, query, zone, date, limit)
    }
    pub(super) fn query_in(
        &mut self,
        scope: Option<Id>,
        query: Query,
        zone: Tz,
        date: Option<NaiveDate>,
        limit: Option<usize>,
    ) -> Result<View> {
        ensure!(
            limit.is_none_or(|n| (1..=1024).contains(&n)),
            "expected 1 to 1024 rows"
        );
        let max = limit.unwrap_or(usize::MAX);
        let strict = self.restricted();
        let state = self.workspace.current()?;
        let head = self.workspace.head();
        let date = date.unwrap_or_else(|| Utc::now().with_timezone(&zone).date_naive());
        let (start, end) = date_window(DateSpan::new(date, date)?, zone)
            .context("no such civil day in timezone")?;
        let (through, window_end) = if let Query::Calendar { through } = query {
            ensure!(
                (through - date).num_days() < 366,
                "calendar window exceeds 366 days"
            );
            let (_, last) = date_window(DateSpan::new(date, through)?, zone)
                .context("invalid calendar range")?;
            (through, last)
        } else {
            (date, end)
        };
        let day = Day {
            date,
            start,
            end,
            timezone: zone,
        };
        let mut rows = match &query {
            Query::Show { targets } | Query::Why { targets } => {
                let items = self.titles.resolve(targets, scope, state, head, strict)?;
                // Bound repeated detail requests before growing reply arrays.
                let mut budget = 500_000usize;
                let mut rows = Vec::new();
                for item in items.into_iter().take(max) {
                    let mut row = day.row(item, state.ready(item.id));
                    let show = matches!(query, Query::Show { .. });
                    let mut include = |ids: &mut Vec<Id>, id| -> Result<bool> {
                        budget = budget
                            .checked_sub(1)
                            .context("too many relationships, request fewer targets")?;
                        let visible = state.visible(scope, id, strict);
                        if visible {
                            ids.push(id);
                        }
                        Ok(visible)
                    };
                    if show || !row.ready {
                        for id in state.prerequisites(item.id) {
                            if show {
                                include(&mut row.requires, id)?;
                            }
                            if state
                                .item(id)
                                .is_some_and(|p| p.status != WorkItemStatus::Completed)
                                && !include(&mut row.blocked_by, id)?
                            {
                                *row.outside_blockers.get_or_insert(0) += 1;
                            }
                        }
                    }
                    if show {
                        for id in state.dependents(item.id) {
                            include(&mut row.dependents, id)?;
                        }
                    }
                    rows.push(row);
                }
                rows
            }
            Query::Next => {
                let ready = self.readiness.catch_up(state, head)?;
                ready
                    .next
                    .iter()
                    .filter(|(_, id)| state.visible(scope, *id, strict))
                    .take(max)
                    .map(|(_, id)| day.row(state.item(*id).unwrap(), true))
                    .collect()
            }
            Query::Inbox => {
                let calendar = self.calendar.catch_up(state, head)?;
                calendar
                    .inbox
                    .iter()
                    .filter(|&&id| state.visible(scope, id, strict))
                    .take(max)
                    .map(|&id| day.row(state.item(id).unwrap(), false))
                    .collect()
            }
            _ => {
                let calendar = self.calendar.catch_up(state, head)?;
                let ids = match query {
                    Query::Calendar { .. } | Query::Today => {
                        calendar.span(date, through, start, window_end)
                    }
                    Query::Review => calendar.review(date, start),
                    Query::Workbench => {
                        let ready = self.readiness.catch_up(state, head)?;
                        let mut ids = calendar.review(date, start);
                        ids.extend(ready.next.iter().map(|k| k.1));
                        ids.extend(calendar.span(date, date, start, end));
                        ids
                    }
                    _ => unreachable!(),
                };
                ids.into_iter()
                    .filter(|&id| state.visible(scope, id, strict))
                    .map(|id| day.row(state.item(id).unwrap(), state.ready(id)))
                    .collect()
            }
        };
        match query {
            Query::Review | Query::Workbench => rows.sort_unstable_by(Row::board_order),
            Query::Today | Query::Calendar { .. } => rows.sort_unstable_by_key(|r| {
                let w = &r.item;
                // A different occurrence outside the requested range must
                // never displace an earlier visible item when truncating.
                let at = w
                    .block
                    .filter(|b| b.start < window_end && b.end > start)
                    .map(|b| b.start.max(start));
                let block_day = at.map(|t| t.with_timezone(&zone).date_naive());
                let due = w.due.filter(|d| (date..=through).contains(d));
                let first = block_day.into_iter().chain(due).min();
                (first, at.filter(|_| first == block_day), w.id)
            }),
            _ => {}
        }
        rows.truncate(max);
        Ok(View {
            cursor: head.clone(),
            timezone: zone.name().to_owned(),
            date,
            rows,
        })
    }
}

impl Resident {
    // Only the owner can certify that this window bridges the exact base.
    // On day rollover or eviction replace the view, never append a partial suffix.
    pub fn board(
        &mut self,
        zone: Tz,
        date: Option<NaiveDate>,
        since: Option<(Cursor, NaiveDate)>,
    ) -> Result<BoardUpdate> {
        self.board_in(None, zone, date, since)
    }
    pub(super) fn board_in(
        &mut self,
        scope: Option<Id>,
        zone: Tz,
        date: Option<NaiveDate>,
        since: Option<(Cursor, NaiveDate)>,
    ) -> Result<BoardUpdate> {
        let date = date.unwrap_or_else(|| Utc::now().with_timezone(&zone).date_naive());
        let head = self.workspace.head();
        let patches = since
            .as_ref()
            .filter(|(_, d)| *d == date)
            .and_then(|(base, _)| self.window.since(base, head));
        // A move can change which older plans are readable even if no plan
        // row changed. Reset those scopes so obsolete summaries disappear.
        let strict = self.restricted();
        let state = self.workspace.current()?;
        let patches = patches.filter(|pages| {
            !strict
                || !pages.iter().any(|p| {
                    let moved = p
                        .departures
                        .iter()
                        .any(|(old, id)| Some(*old) == scope || state.visible(scope, *id, true));
                    moved
                        || p.batch.changes.iter().any(|c| match c {
                            Change::Proposal(plan) if Some(plan.scope) == scope => {
                                !self.can_view_plan(state, plan)
                            }
                            _ => false,
                        })
                })
        });
        let Some(patches) = patches else {
            return Ok(BoardUpdate {
                view: self.query_in(scope, Query::Workbench, zone, Some(date), None)?,
                scopes: Some(self.directory()?),
                reset: true,
                removed: vec![],
                plans: Some(self.summaries(scope)?),
            });
        };
        let mut view = View {
            date,
            timezone: zone.name().into(),
            cursor: head.clone(),
            rows: vec![],
        };
        let mut removed = Vec::new();
        let mut directory_changed = false;
        let mut dirty = BTreeSet::new();
        let mut plans = std::collections::BTreeMap::new();
        for patch in patches {
            dirty.extend(
                patch
                    .visibility
                    .iter()
                    .copied()
                    .filter(|&id| state.visible(scope, id, strict)),
            );
            if let Some(scope) = scope {
                dirty.extend(
                    patch
                        .departures
                        .iter()
                        .filter(|(prior, _)| *prior == scope)
                        .map(|p| p.1),
                );
            }
            for change in &patch.batch.changes {
                match change {
                    Change::Scope(_) => directory_changed = true,
                    Change::Item(w) if state.visible(scope, w.id, strict) => {
                        dirty.insert(w.id);
                    }
                    Change::Relation(r) | Change::RemovedRelation(r)
                        if r.kind == RelationKind::Requires
                            && state.visible(scope, r.source, strict) =>
                    {
                        dirty.insert(r.source);
                    }
                    Change::Membership { member, .. }
                        if !strict
                            && Some(member.scope) == scope
                            && state.item(member.item).is_some() =>
                    {
                        dirty.insert(member.item);
                    }
                    Change::Proposal(p) if p.scope == scope.unwrap_or(head.root) => {
                        plans.insert(p.plan.id, p);
                    }
                    _ => {}
                }
            }
        }
        if !dirty.is_empty() {
            let (start, end) =
                date_window(DateSpan::new(date, date)?, zone).context("invalid board date")?;
            let day = Day {
                date,
                start,
                end,
                timezone: zone,
            };
            for id in dirty {
                if let Some(w) = state.item(id).filter(|_| state.visible(scope, id, strict)) {
                    let row = day.row(w, state.ready(id));
                    if row.ready || row.today || row.overdue || row.unscheduled {
                        view.rows.push(row);
                        continue;
                    }
                }
                removed.push(id);
            }
            view.rows.sort_unstable_by(Row::board_order);
        }
        let plans = (!plans.is_empty()).then(|| {
            let mut touched = plans.into_values().collect::<Vec<_>>();
            touched.sort_unstable_by_key(|p| std::cmp::Reverse(p.seq));
            touched.into_iter().map(|p| p.plan.summary()).collect()
        });
        Ok(BoardUpdate {
            view,
            reset: false,
            scopes: if directory_changed && !strict {
                Some(self.directory()?)
            } else {
                None
            },
            removed,
            plans,
        })
    }
}
