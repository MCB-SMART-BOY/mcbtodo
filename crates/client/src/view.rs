use crate::{
    Capability, ClientError, Cursor, Date, DateTime, ItemId, PlanId, ScopeId, Session, TimeZone,
    Utc,
};
use mcbtodo_domain::{
    planning,
    workspace::{
        self,
        service::{self, Command, Reply},
    },
};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Status {
    Todo,
    InProgress,
    WaitingReview,
    Completed,
    Cancelled,
    Archived,
}
impl Status {
    fn from_domain(status: mcbtodo_domain::WorkItemStatus) -> Self {
        use mcbtodo_domain::WorkItemStatus::*;
        match status {
            Todo => Self::Todo,
            InProgress => Self::InProgress,
            WaitingReview => Self::WaitingReview,
            Completed => Self::Completed,
            Cancelled => Self::Cancelled,
            Archived => Self::Archived,
        }
    }
}

#[derive(Clone)]
pub struct Item(workspace::WorkItem);
impl Item {
    pub fn id(&self) -> ItemId {
        ItemId(self.0.id)
    }
    pub fn home(&self) -> ScopeId {
        ScopeId(self.0.home)
    }
    pub fn title(&self) -> &str {
        &self.0.title
    }
    pub fn status(&self) -> Status {
        Status::from_domain(self.0.status)
    }
    pub fn revision(&self) -> u64 {
        self.0.rev
    }
    pub fn due(&self) -> Option<Date> {
        self.0.due
    }
    /// All appointments, in the original user-defined order.
    pub fn segments(&self) -> impl Iterator<Item = (DateTime<Utc>, DateTime<Utc>)> + '_ {
        self.0.blocks().map(|b| (b.start, b.end))
    }
    /// First appointment only. Use segments() to inspect the whole schedule.
    pub fn scheduled(&self) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
        self.0.block.map(|b| (b.start, b.end))
    }
    pub fn execution(&self) -> &workspace::Execution {
        &self.0.execution
    }
    pub fn in_inbox(&self) -> bool {
        self.0.inbox
    }
}

#[derive(Clone)]
pub struct Row(service::Row);
impl Row {
    pub fn id(&self) -> ItemId {
        ItemId(self.0.item.id)
    }
    pub fn title(&self) -> &str {
        &self.0.item.title
    }
    pub fn item(&self) -> Item {
        Item(self.0.item.clone())
    }
    pub fn status(&self) -> Status {
        Status::from_domain(self.0.item.status)
    }
    pub fn ready(&self) -> bool {
        self.0.ready
    }
    pub fn today(&self) -> bool {
        self.0.today
    }
    pub fn overdue(&self) -> bool {
        self.0.overdue
    }
    pub fn unscheduled(&self) -> bool {
        self.0.unscheduled
    }
    pub fn yesterday(&self) -> bool {
        self.0.yesterday
    }
    /// A detail query can report hidden blockers without exposing their IDs.
    pub fn outside_blockers(&self) -> Option<usize> {
        self.0.outside_blockers
    }
    pub fn requires(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.0.requires.iter().copied().map(ItemId)
    }
    pub fn dependents(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.0.dependents.iter().copied().map(ItemId)
    }
    pub fn blocked_by(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.0.blocked_by.iter().copied().map(ItemId)
    }
}

#[derive(Clone)]
pub struct Scope(workspace::Scope);
impl Scope {
    pub fn id(&self) -> ScopeId {
        ScopeId(self.0.id)
    }
    pub fn name(&self) -> &str {
        &self.0.name
    }
    pub fn parent(&self) -> Option<ScopeId> {
        self.0.home.map(ScopeId)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PlanStatus {
    Draft,
    Applied,
    Undone,
}
#[derive(Clone)]
pub struct PlanSummary(pub(crate) planning::PlanSummary);
impl PlanSummary {
    pub fn id(&self) -> PlanId {
        PlanId(self.0.id)
    }
    pub fn source(&self) -> &str {
        &self.0.source
    }
    pub fn selected(&self) -> usize {
        self.0.selected
    }
    pub fn total(&self) -> usize {
        self.0.total
    }
    pub fn status(&self) -> PlanStatus {
        match self.0.status {
            planning::PlanStatus::Draft => PlanStatus::Draft,
            planning::PlanStatus::Applied => PlanStatus::Applied,
            planning::PlanStatus::Undone => PlanStatus::Undone,
        }
    }
}

#[derive(Clone)]
#[non_exhaustive]
pub enum Query {
    Today,
    Next,
    Review,
    Inbox,
    Workbench,
    Calendar { through: Date },
    Show(Vec<ItemId>),
    Why(Vec<ItemId>),
}

#[derive(Clone)]
pub struct QueryResult {
    cursor: Cursor,
    date: Date,
    rows: Vec<Row>,
}
impl QueryResult {
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    pub fn date(&self) -> Date {
        self.date
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
}

#[derive(Clone)]
pub struct Resolved {
    cursor: Cursor,
    items: Vec<Item>,
}
impl Resolved {
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    pub fn items(&self) -> &[Item] {
        &self.items
    }
}

/// Calendar projection, including completed tasks and visible relationships.
#[derive(Clone)]
pub struct BoardSnapshot {
    // Fresh even after empty updates on the same journal head. A background
    // reader can take a clone of this exact snapshot for its refresh.
    observation: Arc<()>,
    cursor: Cursor,
    date: Date,
    zone: TimeZone,
    rows: Vec<Row>,
    plans: Vec<PlanSummary>,
    scopes: Vec<Scope>,
}
impl BoardSnapshot {
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    pub fn date(&self) -> Date {
        self.date
    }
    pub fn timezone(&self) -> TimeZone {
        self.zone
    }
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    pub fn get(&self, id: ItemId) -> Option<&Row> {
        self.rows.iter().find(|r| r.id() == id)
    }
    pub fn scopes(&self) -> &[Scope] {
        &self.scopes
    }
    pub fn plans(&self) -> &[PlanSummary] {
        &self.plans
    }

    /// Reject delayed replies, including resets for a different civil day.
    /// A rejected delta leaves this snapshot untouched.
    pub fn apply(&mut self, delta: BoardDelta) -> Result<(), ClientError> {
        if !Arc::ptr_eq(&delta.observation, &self.observation)
            || delta.base != self.cursor
            || delta.from_date != self.date
            || delta.base.zone != Some(self.zone)
        {
            return Err(ClientError::ContextMismatch);
        }
        let update = delta.update;
        if update.reset {
            *self = snapshot(update, delta.target, self.zone)?;
            return Ok(());
        }
        // An idle window can poll frequently without walking the entire board.
        if !update.removed.is_empty() || !update.view.rows.is_empty() {
            let replaced: HashSet<_> = update
                .removed
                .into_iter()
                .chain(update.view.rows.iter().map(|row| row.item.id))
                .collect();
            self.rows.retain(|row| !replaced.contains(&row.0.item.id));
            if !update.view.rows.is_empty() {
                self.rows.extend(update.view.rows.into_iter().map(Row));
                self.rows.sort_unstable_by(|a, b| a.0.board_order(&b.0));
            }
        }
        if let Some(scopes) = update.scopes {
            self.scopes = scopes.into_iter().map(Scope).collect();
        }
        if let Some(changed) = update.plans {
            let ids: HashSet<_> = changed.iter().map(|plan| plan.id).collect();
            self.plans = changed
                .into_iter()
                .map(PlanSummary)
                .chain(
                    self.plans
                        .drain(..)
                        .filter(|plan| !ids.contains(&plan.0.id)),
                )
                .collect();
        }
        self.observation = Arc::new(());
        self.cursor = delta.target;
        Ok(())
    }
}

fn snapshot(
    update: service::BoardUpdate,
    cursor: Cursor,
    zone: TimeZone,
) -> Result<BoardSnapshot, ClientError> {
    if !update.reset {
        return Err(ClientError::InvalidResponse);
    }
    Ok(BoardSnapshot {
        observation: Arc::new(()),
        cursor,
        zone,
        date: update.view.date,
        rows: update.view.rows.into_iter().map(Row).collect(),
        scopes: update
            .scopes
            .ok_or(ClientError::InvalidResponse)?
            .into_iter()
            .map(Scope)
            .collect(),
        plans: update
            .plans
            .ok_or(ClientError::InvalidResponse)?
            .into_iter()
            .map(PlanSummary)
            .collect(),
    })
}

/// Produced by a single refresh against an exact base. Not a history page.
pub struct BoardDelta {
    observation: Arc<()>,
    base: Cursor,
    from_date: Date,
    target: Cursor,
    update: service::BoardUpdate,
}
impl BoardDelta {
    pub fn base(&self) -> &Cursor {
        &self.base
    }
    pub fn target(&self) -> &Cursor {
        &self.target
    }
    pub fn date(&self) -> Date {
        self.update.view.date
    }
    pub fn reset(&self) -> bool {
        self.update.reset
    }
    pub fn removed(&self) -> impl Iterator<Item = ItemId> + '_ {
        self.update.removed.iter().copied().map(ItemId)
    }
}

impl Session {
    fn read_board(
        &self,
        date: Option<Date>,
        zone: TimeZone,
        prior: Option<&BoardSnapshot>,
    ) -> Result<(service::BoardUpdate, Cursor), ClientError> {
        if let Some(base) = prior {
            self.check(&base.cursor)?;
        }
        let Reply::Board(update) = self.read(Command::Board {
            calendar: true,
            timezone: zone.name().to_owned(),
            date,
            since: prior.map(|base| (base.cursor.raw.clone(), base.date)),
        })?
        else {
            return Err(ClientError::InvalidResponse);
        };
        let target =
            self.check_board(&update, date, zone, prior.map(|b| (&b.cursor.raw, b.date)))?;
        Ok((*update, target))
    }

    pub(crate) fn check_board(
        &self,
        update: &service::BoardUpdate,
        date: Option<Date>,
        zone: TimeZone,
        prior: Option<(&mcbtodo_domain::workspace::Cursor, Date)>,
    ) -> Result<Cursor, ClientError> {
        let target = self.cursor(update.view.cursor.clone(), Some(zone))?;
        if date.is_some_and(|day| day != update.view.date)
            || update.view.timezone != zone.name()
            || prior.is_some_and(|(cursor, day)| {
                cursor.seq > target.sequence()
                    || (cursor.seq == target.sequence() && cursor != &target.raw)
                    || (day != update.view.date && !update.reset)
            })
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(target)
    }
    /// Pass None to use the service's current civil day in this zone.
    pub fn board(&self, date: Option<Date>, zone: TimeZone) -> Result<BoardSnapshot, ClientError> {
        let (update, cursor) = self.read_board(date, zone, None)?;
        snapshot(update, cursor, zone)
    }
    /// Pass None to follow day rollover, Some(board.date()) to stay on that day.
    /// Change scope or timezone with a fresh board, never an incremental merge.
    pub fn refresh(
        &self,
        base: &BoardSnapshot,
        date: Option<Date>,
    ) -> Result<BoardDelta, ClientError> {
        let (update, target) = self.read_board(date, base.zone, Some(base))?;
        Ok(BoardDelta {
            observation: Arc::clone(&base.observation),
            base: base.cursor.clone(),
            from_date: base.date,
            target,
            update,
        })
    }

    pub fn query(
        &self,
        query: Query,
        date: Option<Date>,
        zone: TimeZone,
    ) -> Result<QueryResult, ClientError> {
        use service::Query as Q;
        if !self.client.capabilities().supports(Capability::Query) {
            return Err(ClientError::Incompatible);
        }
        let targets = |items: Vec<ItemId>| items.into_iter().map(|id| id.to_string()).collect();
        let query = match query {
            Query::Today => Q::Today,
            Query::Next => Q::Next,
            Query::Review => Q::Review,
            Query::Inbox => Q::Inbox,
            Query::Workbench => Q::Workbench,
            Query::Calendar { through } => Q::Calendar { through },
            Query::Show(ids) => Q::Show {
                targets: targets(ids),
            },
            Query::Why(ids) => Q::Why {
                targets: targets(ids),
            },
        };
        let Reply::View(view) = self.read(Command::Query {
            query,
            date,
            timezone: zone.name().to_owned(),
            limit: None,
        })?
        else {
            return Err(ClientError::InvalidResponse);
        };
        if date.is_some_and(|day| day != view.date) || view.timezone != zone.name() {
            return Err(ClientError::InvalidResponse);
        }
        Ok(QueryResult {
            cursor: self.cursor(view.cursor, Some(zone))?,
            date: view.date,
            rows: view.rows.into_iter().map(Row).collect(),
        })
    }

    /// Resolve ambiguous user input once, retaining the observation used.
    pub fn resolve(&self, targets: &[&str]) -> Result<Resolved, ClientError> {
        if !self.client.capabilities().supports(Capability::Resolve) {
            return Err(ClientError::Incompatible);
        }
        let Reply::Resolved { cursor, items } = self.read(Command::Resolve {
            targets: targets.iter().map(|v| (*v).to_owned()).collect(),
        })?
        else {
            return Err(ClientError::InvalidResponse);
        };
        Ok(Resolved {
            cursor: self.cursor(cursor, None)?,
            items: items.into_iter().map(Item).collect(),
        })
    }
}

/// A week in the exact scope of the session. Unlike a board, this does not
/// contain execution history, team members or document bodies.
pub struct Week {
    pub cursor: Cursor,
    pub monday: Date,
    pub through: Date,
    pub rows: Vec<WeekItem>,
}

pub struct WeekItem {
    pub id: ItemId,
    pub title: String,
    pub home: ScopeId,
    pub home_name: String,
    pub targets: Vec<ScopeId>,
    pub can_draft: bool,
    pub can_write: bool,
    pub status: Status,
    pub inbox: bool,
    pub due: Option<Date>,
    pub first_day: Option<Date>,
    pub segments: Vec<(DateTime<Utc>, DateTime<Utc>)>,
}

impl Session {
    /// Read one authorized scope. The desktop's owner-only aggregate is a
    /// distinct operation and never widens this session's authority.
    pub fn week(&self, date: Date, zone: TimeZone) -> Result<Week, ClientError> {
        let Reply::Week(week) = self.read(Command::Week {
            date: Some(date),
            timezone: zone.name().into(),
        })?
        else {
            return Err(ClientError::InvalidResponse);
        };
        if week.scope != Some(self.scope().0)
            || week.timezone != zone.name()
            || !(week.monday..=week.through).contains(&date)
            || (week.through - week.monday).num_days() != 6
        {
            return Err(ClientError::ContextMismatch);
        }
        let cursor = self.cursor(week.cursor, Some(zone))?;
        let mut ids = HashSet::new();
        let mut rows = Vec::new();
        for r in week.rows {
            if !ids.insert(r.id)
                || r.targets != [self.scope().0]
                || r.id.is_nil()
                || r.home.is_nil()
            {
                return Err(ClientError::InvalidResponse);
            }
            rows.push(WeekItem {
                id: ItemId(r.id),
                title: r.title,
                home: ScopeId(r.home),
                home_name: week
                    .names
                    .get(&r.home)
                    .ok_or(ClientError::InvalidResponse)?
                    .clone(),
                targets: r.targets.into_iter().map(ScopeId).collect(),
                can_draft: r.can_draft,
                can_write: r.can_write,
                status: Status::from_domain(r.status),
                inbox: r.inbox,
                due: r.due,
                first_day: r.first_day,
                segments: r.blocks.into_iter().map(|b| (b.start, b.end)).collect(),
            });
        }
        Ok(Week {
            cursor,
            monday: week.monday,
            through: week.through,
            rows,
        })
    }
}
