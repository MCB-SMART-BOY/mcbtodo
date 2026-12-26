use super::*;
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use chrono_tz::Tz;
use mcbtodo_domain::{
    WorkItemStatus,
    time::{DateSpan, date_window},
    workspace::access::Right,
};

fn resource_label(text: &str, markdown: bool) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let title = if markdown {
        line.trim_start_matches('#').trim_start()
    } else {
        line
    };
    let title: String = title.chars().filter(|c| !c.is_control()).take(60).collect();
    (!title.is_empty()).then_some(title)
}

struct Day {
    date: NaiveDate,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    timezone: Tz,
}

impl Resident {
    pub(super) fn activity(
        &self,
        scope: Id,
        zone: Tz,
        start: NaiveDate,
        through: NaiveDate,
    ) -> Result<Activity> {
        let days = DateSpan::new(start, through)?;
        ensure!(
            start.year() >= 1 && through.year() <= 9999,
            "activity date out of range"
        );
        ensure!(
            (through - start).num_days() < 366,
            "activity window exceeds 366 days"
        );
        let (from, until) = date_window(days, zone).context("invalid activity range")?;
        let window = from.timestamp_micros()..until.timestamp_micros();
        let state = self.workspace.current()?;
        let restricted = self.restricted();
        let mut result = Activity {
            cursor: self.workspace.head().clone(),
            scope,
            completed: 0,
            reopened: 0,
            events: vec![],
            omitted: 0,
            recent: if restricted {
                vec![]
            } else {
                self.recent_edits(scope, state)?
            },
        };
        // The original home owns the transition. A session also needs access
        // to the work today. A move or a collection cannot import history.
        for event in state.events().rev().filter(|e| {
            e.home == scope
                && window.contains(&e.at_micros)
                && (!restricted || state.visible(Some(scope), e.item, true))
        }) {
            if event.before_status.is_active() && event.status == WorkItemStatus::Completed {
                result.completed += 1;
            } else if event.before_status == WorkItemStatus::Completed && event.status.is_active() {
                result.reopened += 1;
            } else {
                continue;
            }
            if result.events.len() < 128 {
                result.events.push(ActivityEvent {
                    item: event.item,
                    status: event.status,
                    at_micros: event.at_micros,
                });
            } else {
                result.omitted += 1;
            }
        }
        Ok(result)
    }

    fn recent_edits(&self, scope: Id, state: &State) -> Result<Vec<RecentEdit>> {
        let mut recent: Vec<RecentEdit> = Vec::new();
        let page = self.workspace.recent_changes(32, 1024 * 1024)?;
        for (cursor, changes) in page.into_iter().rev() {
            // Completion and reopening are standalone batches and already
            // appear with their real time in the transition history.
            if changes.iter().any(|c| matches!(c, Change::Event(_))) {
                continue;
            }
            for change in changes {
                let (id, kind) = match change {
                    Change::Item(w)
                        if w.home == scope && state.visible(Some(scope), w.id, true) =>
                    {
                        (
                            w.id,
                            if w.rev == 1 {
                                RecentKind::WorkCreated
                            } else {
                                RecentKind::WorkUpdated
                            },
                        )
                    }
                    Change::Resource(r)
                        if r.home == scope
                            && state.resource(r.id).is_some_and(|now| now.home == scope) =>
                    {
                        (
                            r.id,
                            if r.media == "text/markdown" {
                                RecentKind::Markdown
                            } else {
                                RecentKind::Resource
                            },
                        )
                    }
                    Change::Scope(s)
                        if s.home == Some(scope)
                            && state.scope(s.id).is_some_and(|now| now.home == Some(scope)) =>
                    {
                        (s.id, RecentKind::Scope)
                    }
                    _ => continue,
                };
                if !recent.iter().any(|edit| edit.id == id) {
                    recent.push(RecentEdit {
                        id,
                        seq: cursor.seq,
                        kind,
                    });
                    if recent.len() == 8 {
                        return Ok(recent);
                    }
                }
            }
        }
        Ok(recent)
    }

    /// The inventory is a projection of one resident cursor. Do not route it
    /// through Show: that would copy sessions, grants and historical events.
    pub(super) fn environment(&self, scope: Id, zone: Tz, date: NaiveDate) -> Result<Environment> {
        let state = self.workspace.current()?;
        let day = Day::new(date, zone)?;
        let restricted = self.restricted();
        let items: Vec<_> = state
            .items()
            .filter(|item| !restricted || item.home == scope)
            .cloned()
            .collect();
        let today = items
            .iter()
            .filter(|item| day.today(item))
            .map(|item| item.id)
            .collect();
        let (members, resources, relations) = if restricted {
            // A scoped session can see the same direct descriptions as
            // ScopeNotes only with its own Notes grant, never via membership.
            let user = self.actor().context("required caller")?.user;
            let granted = |right| {
                state
                    .available_grants(user, scope)
                    .any(|g| g.rights.contains(&right))
            };
            let citations = granted(Right::Citations);
            let mut resources = vec![];
            let mut links = BTreeSet::new();
            if granted(Right::Notes) {
                for (link, doc) in state.scope_notes(scope).take(NOTE_LIMIT) {
                    links.insert(link);
                    resources.push(doc.clone());
                }
            }
            let relations = state
                .relations()
                .filter(|r| match r.kind {
                    // Visibility of the edge never authorizes the target.
                    RelationKind::Cites => {
                        citations && r.home == scope && state.collects(scope, r.id)
                    }
                    RelationKind::Describes => links.contains(&r.id),
                    RelationKind::Requires => {
                        r.home == scope && state.visible(Some(scope), r.target, true)
                    }
                })
                .cloned()
                .collect();
            (vec![], resources, relations)
        } else {
            (
                state.members().copied().collect(),
                state.resources().cloned().collect(),
                state.relations().cloned().collect(),
            )
        };
        // Scoped readers have exactly the ScopeNotes ordering and budget.
        // Fall back to the resource's identity for empty, large or non-text data.
        let mut labels = std::collections::BTreeMap::new();
        let mut budget = if restricted { NOTE_BYTES } else { 1024 * 1024 };
        for doc in resources.iter().take(128) {
            if !matches!(doc.media.as_str(), "text/plain" | "text/markdown") || doc.len > budget {
                continue;
            }
            budget -= doc.len;
            let bytes = self.workspace.read(doc.id, Some(doc.revision))?;
            if let Some(title) =
                resource_label(std::str::from_utf8(&bytes)?, doc.media == "text/markdown")
            {
                labels.insert(doc.id, title);
            }
        }
        Ok(Environment {
            cursor: self.workspace.head().clone(),
            date,
            scopes: self.directory()?,
            items,
            resources,
            labels,
            members,
            relations,
            today,
            editable: !restricted,
        })
    }

    // Read only complete revisions. The UI and MCP share the same budget
    // and must distinguish omitted text from an empty document.
    pub(super) fn scope_notes(&self, id: Id) -> Result<ScopeNotes> {
        let state = self.workspace.current()?;
        let scope = state.scope(id).context("unknown scope")?;
        let basis = state.note_basis(id).context("unknown scope")?;
        let mut notes = Vec::with_capacity(basis.notes.len());
        for note in basis.notes {
            let doc = state.resource(note.resource).context("unknown material")?;
            let text = if note.included {
                Some(String::from_utf8(
                    self.workspace.read(doc.id, Some(note.revision))?,
                )?)
            } else {
                None
            };
            notes.push(Note {
                link: note.link,
                resource: doc.id,
                revision: note.revision,
                bytes: doc.len,
                text,
            });
        }
        Ok(ScopeNotes {
            scope_revision: scope.rev,
            cursor: self.workspace.head().clone(),
            scope: id,
            name: scope.name.clone(),
            project: scope.project,
            notes,
            omitted: basis.omitted,
        })
    }
}

impl Day {
    fn new(date: NaiveDate, timezone: Tz) -> Result<Self> {
        let (start, end) = date_window(DateSpan::new(date, date)?, timezone)
            .context("no such civil day in timezone")?;
        Ok(Self {
            date,
            start,
            end,
            timezone,
        })
    }

    fn today(&self, item: &WorkItem) -> bool {
        !item.inbox
            && item.status.is_active()
            && (item.due == Some(self.date)
                || item
                    .blocks()
                    .any(|b| b.start < self.end && b.end > self.start))
    }

    fn row(&self, item: &WorkItem, ready: bool) -> Row {
        let active = !item.inbox && item.status.is_active();
        let today = self.today(item);
        let overdue = active && item.due.is_some_and(|d| d < self.date);
        let unscheduled = active && item.blocks().all(|b| b.end <= self.start);
        let yesterday = active
            && item.blocks().any(|b| {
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
    // Show, Why and the calendar use identical visibility rules, including
    // counts (never IDs) for unmet prerequisites outside the caller's scope.
    fn details(
        &self,
        item: &WorkItem,
        state: &State,
        scope: Option<Id>,
        strict: bool,
        show: bool,
        budget: &mut usize,
    ) -> Result<Row> {
        let mut row = self.row(item, state.ready(item.id));
        let mut include = |ids: &mut Vec<Id>, id| -> Result<bool> {
            *budget = budget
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

        Ok(row)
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
        let day = Day::new(date, zone)?;
        let (start, end) = (day.start, day.end);
        let (through, window_end) = if let Query::Calendar { through } = query {
            if (through - date).num_days() >= 366 {
                return Err(FailureCode::InvalidRequest)
                    .context("calendar window exceeds 366 days");
            }
            let span = DateSpan::new(date, through)
                .map_err(|e| anyhow::Error::new(FailureCode::InvalidRequest).context(e))?;
            let (_, last) = date_window(span, zone)
                .context(FailureCode::InvalidRequest)
                .context("invalid calendar range")?;
            (through, last)
        } else {
            (date, end)
        };
        let mut rows = match &query {
            Query::Show { targets } | Query::Why { targets } => {
                let items = self.titles.resolve(targets, scope, state, head, strict)?;
                // Bound repeated detail requests before growing reply arrays.
                let mut budget = 500_000usize;
                let mut rows = Vec::new();
                for item in items.into_iter().take(max) {
                    let show = matches!(query, Query::Show { .. });
                    rows.push(day.details(item, state, scope, strict, show, &mut budget)?);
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
                    .blocks()
                    .filter(|b| b.start < window_end && b.end > start)
                    .map(|b| b.start.max(start))
                    .min();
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
        self.board_projection(scope, zone, date, since, false)
    }
    pub(super) fn board_projection(
        &mut self,
        scope: Option<Id>,
        zone: Tz,
        date: Option<NaiveDate>,
        since: Option<(Cursor, NaiveDate)>,
        calendar: bool,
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
                            // A Notes grant (including a delegated path) changes
                            // which historical plan bindings are visible.
                            Change::Grant(grant)
                                if Some(grant.scope) == scope
                                    && grant.rights.contains(
                                        &mcbtodo_domain::workspace::access::Right::Notes,
                                    ) =>
                            {
                                true
                            }
                            Change::Proposal(plan) if Some(plan.scope) == scope => {
                                !self.can_view_plan(state, plan)
                            }
                            _ => false,
                        })
                })
        });
        // Moving between scopes can change the visibility of either endpoint
        // of a dependency. Re-evaluate the scoped projection in that case.
        let patches = patches.filter(|pages| {
            !calendar
                || !pages.iter().any(|p| {
                    !p.departures.is_empty()
                        || p.batch
                            .changes
                            .iter()
                            .any(|c| matches!(c, Change::Membership { .. }))
                })
        });
        let mut budget = 500_000usize;
        let calendar_day = || Day::new(date, zone);
        let Some(patches) = patches else {
            return Ok(BoardUpdate {
                view: if calendar {
                    let day = calendar_day()?;
                    let mut rows = state
                        .items()
                        .filter(|w| !w.inbox && state.visible(scope, w.id, strict))
                        .map(|item| day.details(item, state, scope, strict, true, &mut budget))
                        .collect::<Result<Vec<_>>>()?;
                    rows.sort_unstable_by(Row::board_order);
                    View {
                        date,
                        timezone: zone.name().into(),
                        cursor: head.clone(),
                        rows,
                    }
                } else {
                    self.query_in(scope, Query::Workbench, zone, Some(date), None)?
                },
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
        // A delayed reader can span both removal from a collection and
        // withdrawal in the home scope. Membership may also refer to a
        // document or relation, so only emit IDs known to have been work.
        let mut detached = BTreeSet::new();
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
                if calendar {
                    match change {
                        Change::Relation(r) | Change::RemovedRelation(r)
                            if r.kind == RelationKind::Requires
                                && state.visible(scope, r.target, strict) =>
                        {
                            dirty.insert(r.target);
                        }
                        // Even when a second blocker remains, the inspector must
                        // remove a finished prerequisite from the waiting list.
                        Change::Item(w) => dirty.extend(
                            state
                                .dependents(w.id)
                                .filter(|&id| state.visible(scope, id, strict)),
                        ),
                        _ => {}
                    }
                }
                match change {
                    Change::Scope(s) if !strict || Some(s.id) == scope => directory_changed = true,
                    Change::RemovedItem(w)
                        if scope.is_none() || scope == Some(w.home) || detached.contains(&w.id) =>
                    {
                        dirty.insert(w.id);
                    }
                    Change::Item(w) if state.visible(scope, w.id, strict) => {
                        dirty.insert(w.id);
                    }
                    Change::Relation(r) | Change::RemovedRelation(r)
                        if r.kind == RelationKind::Requires
                            && state.visible(scope, r.source, strict) =>
                    {
                        dirty.insert(r.source);
                    }
                    Change::Membership { member, present }
                        if !strict && Some(member.scope) == scope =>
                    {
                        if state.item(member.item).is_some() {
                            dirty.insert(member.item);
                        } else if !present {
                            detached.insert(member.item);
                        }
                    }
                    Change::Proposal(p) if p.scope == scope.unwrap_or(head.root) => {
                        plans.insert(p.plan.id, p);
                    }
                    _ => {}
                }
            }
        }
        if !dirty.is_empty() {
            let day = calendar_day()?;
            for id in dirty {
                if let Some(w) = state.item(id).filter(|_| state.visible(scope, id, strict)) {
                    if calendar {
                        if w.inbox {
                            removed.push(id);
                        } else {
                            view.rows.push(day.details(
                                w,
                                state,
                                scope,
                                strict,
                                true,
                                &mut budget,
                            )?);
                        }
                        continue;
                    }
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
            touched
                .into_iter()
                .map(|p| p.plan.workspace_summary())
                .collect()
        });
        Ok(BoardUpdate {
            view,
            reset: false,
            scopes: if directory_changed {
                Some(self.directory()?)
            } else {
                None
            },
            removed,
            plans,
        })
    }
}

impl Resident {
    pub(super) fn week(
        &self,
        scope: Option<Id>,
        zone: Tz,
        date: Option<NaiveDate>,
    ) -> Result<Week> {
        use mcbtodo_domain::workspace::access::Right;
        use std::collections::BTreeMap;
        let date = date.unwrap_or_else(|| Utc::now().with_timezone(&zone).date_naive());
        let monday = date
            .checked_sub_days(chrono::Days::new(
                date.weekday().num_days_from_monday().into(),
            ))
            .context("invalid week")?;
        let through = monday
            .checked_add_days(chrono::Days::new(6))
            .context("invalid week")?;
        let (start, end) =
            date_window(DateSpan::new(monday, through)?, zone).context("invalid local week")?;
        let state = self.workspace.current()?;
        let strict = self.restricted();
        let allowed = |right| {
            !strict
                || self.actor().is_some_and(|a| {
                    state
                        .available_grants(a.user, a.scope)
                        .any(|g| !g.rights.contains(&Right::Manage) && g.rights.contains(&right))
                })
        };
        let (can_write, can_draft) = (allowed(Right::Write), allowed(Right::Draft));
        let mut collected: BTreeMap<_, Vec<_>> = BTreeMap::new();
        if !strict && scope.is_none() {
            for member in state.members() {
                collected.entry(member.item).or_default().push(member.scope);
            }
        }
        let mut names = BTreeMap::new();
        let mut rows = Vec::new();
        for item in state.items().filter(|i| state.visible(scope, i.id, strict)) {
            let blocks: Vec<_> = item
                .blocks()
                .filter(|b| b.start < end && b.end > start)
                .collect();
            let first_day = blocks
                .iter()
                .map(|b| b.start.with_timezone(&zone).date_naive().max(monday))
                .chain(item.due.filter(|d| (monday..=through).contains(d)))
                .min();
            let backlog = item.status.is_active()
                && (item.inbox
                    || item.due.is_some_and(|d| d < monday)
                    || item.due.is_none() && item.blocks().all(|b| b.end <= start));
            if first_day.is_none() && !backlog {
                continue;
            }
            let mut targets = vec![scope.unwrap_or(item.home)];
            if let Some(mut others) = collected.remove(&item.id) {
                others.sort_unstable();
                targets.extend(others.into_iter().filter(|id| *id != item.home));
            }
            for id in targets.iter().copied().chain([item.home]) {
                if let Some(s) = state.scope(id) {
                    names.entry(id).or_insert_with(|| s.name.clone());
                }
            }
            rows.push(WeekRow {
                id: item.id,
                home: item.home,
                title: item.title.clone(),
                status: item.status,
                inbox: item.inbox,
                due: item.due,
                blocks,
                first_day,
                targets,
                can_write,
                can_draft,
            });
        }
        rows.sort_by_key(|r| (r.first_day.is_none(), r.first_day, r.due, r.id));
        Ok(Week {
            cursor: self.workspace.head().clone(),
            monday,
            through,
            timezone: zone.name().into(),
            scope,
            names,
            rows,
        })
    }
}
