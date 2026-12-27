//! Single-root business facts and candidate changes, independent of storage.
use crate::{Id, WorkItemStatus, time::DateSpan};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use meros_dag::Dag;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub mod access;
use access::{Attribution, Grant, Session, User};
mod citation;
pub use citation::{Binding, TargetKind};
mod daily;
mod execution;
pub use execution::{AgentDelivery, Assignment, Execution, Performer, Run, RunStatus, RunUpdate};
mod plans;
pub mod service;
pub use daily::Previous;
use daily::validate_dependency;

#[cfg(test)]
mod tests;

/// Measured in bytes of compact JSON change arrays, excluding any wrapper.
pub const CHANGE_BATCH_BYTES: usize = 32 * 1024 * 1024;
pub const CHANGE_PAGE_BYTES: usize = 48 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub root: Id,
    pub epoch: Id,
    pub seq: u64,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub request_id: Id,
    pub base: Cursor,
    pub actions: Vec<Action>,
}

// Missing fields in a command must never silently clear existing dates.
fn explicit_option<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::deserialize(d)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    #[serde(skip_deserializing)]
    Access {
        change: Box<Change>,
    },
    /// Internal operations admitted by the resident's management command.
    /// They publish ordinary Scope and RemovedRelation after-images.
    #[serde(skip_deserializing)]
    RenameScope {
        id: Id,
        name: String,
    },
    #[serde(skip_deserializing)]
    Unlink {
        id: Id,
    },
    /// Internal form of a reviewed replacement. Keeping the old ID in the
    /// request allows receipt replay after the old edge has been retired.
    #[serde(skip_deserializing)]
    ReplaceCitation {
        id: Id,
        replacement: Id,
        target: Id,
        binding: Binding,
    },
    /// Internal envelope. Clients can only submit reviewed PlanRequests.
    #[serde(skip_deserializing)]
    RecordPlan {
        record: Box<Proposal>,
    },
    Scope {
        id: Id,
        home: Id,
        name: String,
        #[serde(default)]
        project: Option<Project>,
    },
    Project {
        id: Id,
        active: Option<DateSpan>,
        due: Option<NaiveDate>,
        #[serde(default)]
        clear_active: bool,
        #[serde(default)]
        clear_due: bool,
    },
    Add {
        id: Id,
        home: Id,
        title: String,
        #[serde(default)]
        requires: Vec<Id>,
    },
    Edit {
        id: Id,
        title: String,
    },
    Due {
        id: Id,
        #[serde(deserialize_with = "explicit_option")]
        due: Option<NaiveDate>,
    },
    Assign {
        id: Id,
        assignment: Assignment,
    },
    Run {
        update: RunUpdate,
    },
    /// Atomically replace all intervals in user order. An explicit empty list clears them.
    Segments {
        id: Id,
        blocks: Vec<TimeBlock>,
    },
    Schedule {
        id: Id,
        #[serde(deserialize_with = "explicit_option")]
        block: Option<TimeBlock>,
    },
    Inbox {
        id: Id,
        present: bool,
    },
    Require {
        id: Id,
        prerequisite: Id,
        present: bool,
    },
    Collect {
        scope: Id,
        item: Id,
    },
    Remove {
        scope: Id,
        item: Id,
    },
    Move {
        id: Id,
        home: Id,
    },
    Put {
        id: Id,
        home: Id,
        media: String,
        text: String,
    },
    Link {
        id: Id,
        item: Id,
        resource: Id,
    },
    /// A qualified target is never implicitly resolved inside this root.
    Cite {
        id: Id,
        item: Id,
        target: Id,
        binding: Binding,
    },
    Done {
        items: Vec<Id>,
    },
    Reopen {
        items: Vec<Id>,
    },
    Undo {
        commit: Id,
    },
}

impl Action {
    /// Structural actions accepted in a management batch. Citations require
    /// that explicit management path even for a root-wide caller.
    pub fn is_structural_edit(&self) -> bool {
        matches!(
            self,
            Self::Scope { .. }
                | Self::Project { .. }
                | Self::Collect { .. }
                | Self::Remove { .. }
                | Self::Move { .. }
                | Self::Put { .. }
                | Self::Link { .. }
                | Self::Cite { .. }
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub id: Id,
    pub home: Option<Id>,
    pub rev: u64,
    pub name: String,
    pub project: Option<Project>,
}

/// Civil dates describe a project's horizon and deadline independently.
/// Neither reserves time nor changes the dates of work in this Scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub active: Option<DateSpan>,
    pub due: Option<NaiveDate>,
}

impl Project {
    pub fn on(self, day: NaiveDate) -> bool {
        self.active.is_some_and(|span| span.contains(day)) || self.due == Some(day)
    }

    fn validate(self) -> Valid<()> {
        let supported = |date: NaiveDate| (1..=9999).contains(&date.year());
        check(
            self.active
                .is_none_or(|span| supported(span.start()) && supported(span.through()))
                && self.due.is_none_or(supported),
            "project dates must be in years 1..9999",
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkItem {
    pub id: Id,
    pub home: Id,
    pub rev: u64,
    pub title: String,
    pub status: WorkItemStatus,
    pub inbox: bool,
    pub due: Option<NaiveDate>,
    /// First interval in user order. For all occupied time, use Self::blocks.
    pub block: Option<TimeBlock>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_blocks: Vec<TimeBlock>,
    #[serde(default, skip_serializing_if = "Execution::is_empty")]
    pub execution: Execution,
}

/// An appointment is an absolute, half-open interval. A due date is civil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeBlock {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Member {
    pub scope: Id,
    pub item: Id,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Requires,
    Describes,
    Cites,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relation {
    pub id: Id,
    pub home: Id,
    pub rev: u64,
    pub kind: RelationKind,
    pub source: Id,
    pub target: Id,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<Binding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resource {
    pub id: Id,
    pub home: Id,
    pub rev: u64,
    pub media: String,
    pub revision: Id,
    pub hash: String,
    pub len: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: Id,
    pub item: Id,
    pub home: Id,
    pub rev: u64,
    pub before_status: WorkItemStatus,
    pub status: WorkItemStatus,
    pub seq: u64,
    pub ordinal: usize,
    pub at_micros: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub effect: Option<access::Effect>,
    pub actor: Option<Attribution>,
    pub request_id: Id,
    pub commit: Option<Id>,
    pub cursor: Cursor,
    pub created: Vec<Id>,
    pub completed: Vec<Id>,
    pub unlocked: Vec<Id>,
    pub reopened: Vec<Id>,
    pub events: Vec<Event>,
}

impl Receipt {
    /// Whether this kind of commit has a direct inverse. Applying it still
    /// requires the original actor, current scope, revisions and dependencies.
    pub fn supports_undo(&self) -> bool {
        self.commit.is_some()
            && (matches!(self.effect, Some(access::Effect::Direct { .. }))
                || !self.completed.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub scope: Id,
    pub seq: u64,
    pub timezone: String,
    pub plan: crate::planning::DayPlan,
    pub undo: Vec<Action>,
    pub revisions: BTreeMap<Id, u64>,
    pub edges: Vec<(Id, Id, Option<Id>)>,
    pub approved: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot<S = Session> {
    pub local_user: Option<Id>,
    pub users: Vec<User>,
    pub sessions: Vec<S>,
    pub grants: Vec<Grant>,
    pub proposals: Vec<Proposal>,
    pub cursor: Cursor,
    pub scopes: Vec<Scope>,
    pub items: Vec<WorkItem>,
    pub members: Vec<Member>,
    pub resources: Vec<Resource>,
    pub relations: Vec<Relation>,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change<S = Session> {
    /// Disaster recovery closes all tickets and revokes ordinary grants.
    /// Management grants survive, with a new explicit local credential.
    Restored {
        from: Id,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        local: Option<Id>,
    },
    User(User),
    Session(S),
    Grant(Grant),
    Proposal(Box<Proposal>),
    Scope(Scope),
    Item(WorkItem),
    RemovedItem(WorkItem),
    Resource(Resource),
    Relation(Relation),
    RemovedRelation(Relation),
    /// Protected User membership, never a consequence of Collect/Remove.
    Roster(access::RosterEdit),
    Membership {
        member: Member,
        present: bool,
    },
    Event(Event),
}

/// Rebuildable, keyed current facts. Raw resource content stays outside this index.
#[derive(Default, Clone)]
pub struct Facts {
    local_user: Option<Id>,
    users: BTreeMap<Id, User>,
    grants: BTreeMap<Id, Grant>,
    sessions: BTreeMap<Id, Session>,
    proposals: BTreeMap<Id, Proposal>,
    scopes: BTreeMap<Id, Scope>,
    items: BTreeMap<Id, WorkItem>,
    members: BTreeSet<Member>,
    resources: BTreeMap<Id, Resource>,
    relations: BTreeMap<Id, Relation>,
    retired: BTreeSet<Id>,
    events: Vec<Event>,
}

pub struct State {
    root: Id,
    facts: Facts,
    // All and only non-revoked grants. Lineage is checked at lookup time.
    by_subject: BTreeMap<(access::Subject, Id), BTreeSet<Id>>,
    teams: BTreeMap<Id, BTreeSet<Id>>,
    dag: Dag<Id>,
    // Only blocked items need a row. Exact counts are sufficient to decide
    // readiness. Enumerating the actual blockers is an explicit detail query.
    blocked: BTreeMap<Id, usize>,
    requirements: BTreeMap<(Id, Id), Id>,
    collected: BTreeSet<Id>,
}

#[derive(Debug, thiserror::Error)]
pub enum Invalid {
    #[error("{0}")]
    Rule(&'static str),
    #[error("{0}")]
    Plan(#[from] crate::planning::PlanIssueReason),
    #[error(transparent)]
    Dependency(#[from] crate::GraphError),
}

impl Invalid {
    pub fn issue(&self) -> crate::planning::PlanIssueReason {
        use crate::planning::PlanIssueReason;
        match self {
            Self::Plan(reason) => *reason,
            Self::Dependency(crate::GraphError::Cycle { .. }) => PlanIssueReason::Cycle,
            _ => PlanIssueReason::Invalid,
        }
    }
}

impl From<&'static str> for Invalid {
    fn from(rule: &'static str) -> Self {
        Self::Rule(rule)
    }
}

type Valid<T> = Result<T, Invalid>;

fn check(condition: bool, why: impl Into<Invalid>) -> Valid<()> {
    if !condition {
        return Err(why.into());
    }
    Ok(())
}

fn label(s: &str) -> Valid<()> {
    check(
        !s.trim().is_empty() && s.len() <= 4096 && !s.contains('\0'),
        "expected nonempty text up to 4096 bytes",
    )
}

pub struct Plan {
    changes: Vec<Change>,
    retired: access::Retired,
    receipt: Receipt,
    graph: Option<GraphChange>,
    // Final counts for affected dependents, also used to compute unlocks.
    blocked: BTreeMap<Id, usize>,
    reblocked: Vec<Id>,
}

enum GraphChange {
    Rebuild(Box<State>),
    Edges(meros_dag::Plan<Id>),
    InsertLeaf(Id, Vec<Id>),
}

impl Facts {
    pub fn root(id: Id, name: &str) -> Valid<Scope> {
        label(name)?;
        check(!id.is_nil(), "nil root")?;
        Ok(Scope {
            id,
            home: None,
            rev: 1,
            name: name.to_owned(),
            project: None,
        })
    }

    fn contains(&self, id: Id) -> bool {
        self.users.contains_key(&id)
            || self.grants.contains_key(&id)
            || self.sessions.contains_key(&id)
            || self.scopes.contains_key(&id)
            || self.items.contains_key(&id)
            || self.relations.contains_key(&id)
            || self.resources.contains_key(&id)
    }

    fn available(&self, id: Id) -> bool {
        !id.is_nil() && !self.contains(id) && !self.retired.contains(&id)
    }

    pub fn apply(&mut self, change: &Change) {
        self.retire(&self.retiring(change));
        self.replace(change);
    }

    fn replace(&mut self, change: &Change) -> Option<WorkItem> {
        match change {
            Change::Restored { local, .. } => {
                self.local_user = local.or_else(|| self.recovery_user(None).ok());
                for session in self.sessions.values_mut() {
                    session.closed = true;
                }
            }
            Change::User(row) => {
                if self.users.is_empty()
                    && let Some(root) = self.scopes.values().find(|s| s.home.is_none())
                {
                    let grant = access::bootstrap(root.id, row.id);
                    self.local_user = Some(row.id);
                    self.grants.insert(grant.id, grant);
                }
                self.users.insert(row.id, row.clone());
            }
            Change::Grant(row) => {
                self.grants.insert(row.id, row.clone());
            }
            Change::Session(row) => {
                self.sessions.insert(row.id, row.clone());
            }
            Change::Proposal(row) => {
                self.proposals.insert(row.plan.id, (**row).clone());
            }
            Change::Scope(row) => {
                self.scopes.insert(row.id, row.clone());
            }
            Change::RemovedItem(row) => {
                self.retired.insert(row.id);
                return self.items.remove(&row.id);
            }
            Change::Item(row) => {
                return self.items.insert(row.id, row.clone());
            }
            Change::Resource(row) => {
                self.resources.insert(row.id, row.clone());
            }
            Change::Relation(row) => {
                self.relations.insert(row.id, row.clone());
            }
            Change::RemovedRelation(row) => {
                self.relations.remove(&row.id);
                self.retired.insert(row.id);
            }
            Change::Roster(edit) => {
                // Converted histories explicitly selected a single old ticket.
                // New requests cannot select or promote an existing ticket.
                if let Some(selected) = edit.session {
                    for s in self
                        .sessions
                        .values_mut()
                        .filter(|s| Some(s.user) == edit.add)
                    {
                        if s.id == selected {
                            s.management = true;
                        } else {
                            s.closed = true;
                        }
                    }
                }
                for (m, present) in edit.changes() {
                    if present {
                        self.members.insert(m);
                    } else {
                        self.members.remove(&m);
                    }
                }
            }
            Change::Membership { member, present } => {
                if *present {
                    self.members.insert(*member);
                } else {
                    self.members.remove(member);
                }
            }
            Change::Event(e) => self.events.push(e.clone()),
        }
        None
    }
    pub fn snapshot(&self, cursor: Cursor) -> Snapshot {
        self.snapshot_with(cursor, Session::clone)
    }

    fn snapshot_with<S>(&self, cursor: Cursor, session: impl Fn(&Session) -> S) -> Snapshot<S> {
        Snapshot {
            cursor,
            local_user: self.local_user,
            users: self.users.values().cloned().collect(),
            sessions: self.sessions.values().map(session).collect(),
            grants: self.grants.values().cloned().collect(),
            proposals: self.proposals.values().cloned().collect(),
            scopes: self.scopes.values().cloned().collect(),
            items: self.items.values().cloned().collect(),
            members: self.members.iter().copied().collect(),
            resources: self.resources.values().cloned().collect(),
            relations: self.relations.values().cloned().collect(),
            events: self.events.clone(),
        }
    }

    pub fn into_state(self, root: Id) -> Valid<State> {
        let mut ids = BTreeSet::new();
        for &id in self
            .scopes
            .keys()
            .chain(self.users.keys())
            .chain(self.grants.keys())
            .chain(self.sessions.keys())
            .chain(self.items.keys())
            .chain(self.resources.keys())
            .chain(self.relations.keys())
        {
            check(
                !id.is_nil() && !self.retired.contains(&id) && ids.insert(id),
                "duplicate or nil business identity",
            )?;
        }
        let mut dependencies: BTreeMap<_, Vec<_>> =
            self.items.keys().map(|&id| (id, vec![])).collect();
        for item in self.items.values() {
            item.validate()?;
            item.execution.check_accounts(&self.users)?;
            check(self.scopes.contains_key(&item.home), "missing work home")?;
        }
        for resource in self.resources.values() {
            check(
                self.scopes.contains_key(&resource.home),
                "missing resource home",
            )?;
        }
        let mut links = BTreeSet::new();
        let mut citations = BTreeSet::new();
        let mut requirements = BTreeMap::new();
        let mut blocked = BTreeMap::new();
        for r in self.relations.values() {
            r.validate_binding(root)?;
            match r.kind {
                RelationKind::Requires => {
                    let source = self
                        .items
                        .get(&r.source)
                        .ok_or(Invalid::Rule("unknown dependency source"))?;
                    let target = self
                        .items
                        .get(&r.target)
                        .ok_or(Invalid::Rule("unknown prerequisite"))?;
                    validate_dependency(source, target)?;
                    requirements.insert((r.source, r.target), r.id);
                    if target.status != WorkItemStatus::Completed {
                        *blocked.entry(r.source).or_default() += 1;
                    }
                    check(source.home == r.home, "invalid dependency home")?;
                    dependencies
                        .get_mut(&r.source)
                        .ok_or(Invalid::Rule("unknown work"))?
                        .push(r.target);
                }
                RelationKind::Describes => {
                    check(
                        self.resources.contains_key(&r.target)
                            && self.home_for_link(r.source)? == r.home,
                        "invalid description binding",
                    )?;
                    check(
                        links.insert((r.source, r.target)),
                        "duplicate resource link",
                    )?;
                }
                RelationKind::Cites => {
                    let binding = r
                        .binding
                        .as_ref()
                        .ok_or(Invalid::Rule("missing citation binding"))?;
                    check(
                        self.home_for_link(r.source)? == r.home,
                        "invalid citation home",
                    )?;
                    // A new pin for the same object replaces the existing edge.
                    check(
                        citations.insert((
                            r.source,
                            binding.vault,
                            binding.epoch,
                            binding.kind,
                            r.target,
                        )),
                        "duplicate citation",
                    )?;
                }
            }
        }
        let mut collected = BTreeSet::new();
        for m in &self.members {
            if self.users.contains_key(&m.item) {
                check(self.scopes.contains_key(&m.scope), "invalid team member")?;
                continue;
            }
            self.validate_member(m.scope, m.item)?;
            if self.relations.contains_key(&m.item) {
                collected.insert(m.item);
            }
        }
        self.validate_tree(root)?;
        self.validate_access()?;
        let dag = Dag::build(dependencies).map_err(crate::graph::graph_error)?;
        let mut teams = BTreeMap::<Id, BTreeSet<Id>>::new();
        for m in &self.members {
            if self.users.contains_key(&m.item) {
                teams.entry(m.item).or_default().insert(m.scope);
            }
        }
        let mut by_subject = BTreeMap::<_, BTreeSet<_>>::new();
        for g in self.grants.values().filter(|g| !g.revoked) {
            by_subject
                .entry((g.subject, g.scope))
                .or_default()
                .insert(g.id);
        }
        Ok(State {
            root,
            by_subject,
            teams,
            facts: self,
            dag,
            blocked,
            requirements,
            collected,
        })
    }

    fn validate_member(&self, scope: Id, item: Id) -> Valid<()> {
        check(
            self.scopes.contains_key(&scope)
                && (self.items.contains_key(&item)
                    || self.scopes.contains_key(&item)
                    || self.relations.contains_key(&item)
                    || self.resources.contains_key(&item)),
            "invalid scope member",
        )
    }

    fn home_for_link(&self, id: Id) -> Valid<Id> {
        if self.scopes.contains_key(&id) {
            Ok(id)
        } else {
            self.items
                .get(&id)
                .map(|w| w.home)
                .ok_or(Invalid::Rule("unknown document owner"))
        }
    }
    fn validate_tree(&self, root: Id) -> Valid<()> {
        check(
            self.scopes.get(&root).is_some_and(|s| s.home.is_none()),
            "invalid root",
        )?;
        for scope in self.scopes.values() {
            label(&scope.name)?;
            if let Some(project) = scope.project {
                project.validate()?;
            }
            check(
                (scope.id == root) == scope.home.is_none(),
                "expected exactly one root",
            )?;
        }
        Dag::build(self.scopes.values().map(|s| (s.id, s.home)))
            .map_err(|_| Invalid::Rule("unknown scope parent or home cycle"))?;
        Ok(())
    }
}

impl State {
    pub fn snapshot(&self, head: Cursor) -> Snapshot {
        self.facts.snapshot(head)
    }
    /// Project directly from the facts so a verifier never enters a reply.
    pub fn public_snapshot(&self, head: Cursor) -> service::PublicSnapshot {
        self.facts.snapshot_with(head, Session::info)
    }
    pub fn resource(&self, id: Id) -> Option<&Resource> {
        self.facts.resources.get(&id)
    }
    /// Direct Markdown descriptions only. A link into another home grants
    /// neither access to its body nor knowledge of its revision.
    pub fn scope_notes(&self, scope: Id) -> impl Iterator<Item = (Id, &Resource)> {
        self.facts.relations.values().filter_map(move |r| {
            if r.kind != RelationKind::Describes || r.source != scope || r.home != scope {
                return None;
            }
            let doc = self.resource(r.target)?;
            (doc.home == scope && doc.media == "text/markdown").then_some((r.id, doc))
        })
    }
    pub fn resources(&self) -> impl Iterator<Item = &Resource> {
        self.facts.resources.values()
    }
    pub fn events(&self) -> impl DoubleEndedIterator<Item = &Event> {
        self.facts.events.iter()
    }
    pub fn members(&self) -> impl Iterator<Item = &Member> {
        self.facts.members.iter()
    }
    /// Direct collection only. Neither home nor a nested collection implies it.
    pub fn collects(&self, scope: Id, item: Id) -> bool {
        self.facts.members.contains(&Member { scope, item })
    }
    pub fn relations(&self) -> impl Iterator<Item = &Relation> {
        self.facts.relations.values()
    }
    pub fn scopes(&self) -> impl Iterator<Item = &Scope> {
        self.facts.scopes.values()
    }
    pub fn scope(&self, id: Id) -> Option<&Scope> {
        self.facts.scopes.get(&id)
    }
    /// The management tree and explicit collection are independent. Root
    /// overview is requested by leaving the scope unspecified.
    pub fn includes(&self, scope: Option<Id>, id: Id) -> bool {
        self.visible(scope, id, false)
    }
    pub fn visible(&self, scope: Option<Id>, id: Id, home_only: bool) -> bool {
        self.item(id).is_some_and(|item| {
            scope.is_none_or(|scope| item.home == scope || !home_only && self.collects(scope, id))
        })
    }
    pub fn scope_tree(&self, root: Id) -> Vec<Scope> {
        let mut children = BTreeMap::<Id, Vec<&Scope>>::new();
        for scope in self.scopes() {
            if let Some(parent) = scope.home {
                children.entry(parent).or_default().push(scope)
            }
        }
        let mut result = Vec::with_capacity(self.facts.scopes.len());
        let mut pending = vec![&self.facts.scopes[&root]];
        while let Some(scope) = pending.pop() {
            result.push(scope.clone());
            if let Some(mut nested) = children.remove(&scope.id) {
                nested.sort_unstable_by(|a, b| b.name.cmp(&a.name).then(b.id.cmp(&a.id)));
                pending.extend(nested);
            }
        }
        result
    }
    pub fn proposal(&self, id: Id) -> Option<&Proposal> {
        self.facts.proposals.get(&id)
    }
    pub fn proposals(&self) -> impl Iterator<Item = &Proposal> {
        self.facts.proposals.values()
    }
    pub fn requirement(&self, id: Id, prerequisite: Id) -> Option<Id> {
        self.requirements.get(&(id, prerequisite)).copied()
    }
    pub fn item(&self, id: Id) -> Option<&WorkItem> {
        self.facts.items.get(&id)
    }
    pub fn items(&self) -> impl Iterator<Item = &WorkItem> {
        self.facts.items.values()
    }
    pub fn prerequisites(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        self.dag.prerequisites(id).into_iter().flatten().copied()
    }
    pub fn dependents(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        self.dag.dependents(id).iter().copied()
    }
    /// Executable now, independent of date and of the caller's view.
    pub fn ready(&self, id: Id) -> bool {
        self.item(id).is_some_and(WorkItem::executable) && !self.blocked.contains_key(&id)
    }
    pub fn apply(&mut self, plan: Plan) -> Receipt {
        self.apply_committed(plan).0
    }

    fn unindex_grant(&mut self, id: Id) {
        let grant = &self.facts.grants[&id];
        let key = (grant.subject, grant.scope);
        if let Some(ids) = self.by_subject.get_mut(&key) {
            ids.remove(&id);
            if ids.is_empty() {
                self.by_subject.remove(&key);
            }
        }
    }

    /// Install the accepted proposal on its exclusive base and hand ownership
    /// of its exact changes to the publisher without walking the store again.
    pub fn apply_committed(&mut self, plan: Plan) -> (Receipt, Vec<Change>, Vec<WorkItem>) {
        let mut replaced = Vec::new();
        match plan.graph {
            Some(GraphChange::Rebuild(mut next)) => {
                // Structural batches never change event history. Keep the
                // already validated candidate, including all of its indexes.
                for change in &plan.changes {
                    if let Change::Item(w) | Change::RemovedItem(w) = change
                        && let Some(before) = self.facts.items.remove(&w.id)
                    {
                        replaced.push(before);
                    }
                }
                next.facts.events = std::mem::take(&mut self.facts.events);
                *self = *next;
                return (plan.receipt, plan.changes, replaced);
            }
            Some(GraphChange::Edges(delta)) => self
                .dag
                .apply(&delta)
                .expect("plan must match exclusive base"),
            Some(GraphChange::InsertLeaf(id, deps)) => assert!(self.dag.try_insert_leaf(id, deps)),
            None => (),
        }
        for (item, count) in plan.blocked {
            if count == 0 {
                self.blocked.remove(&item);
            } else {
                self.blocked.insert(item, count);
            }
        }
        self.facts.retire(&plan.retired);
        for &id in &plan.retired.grants {
            self.unindex_grant(id);
        }
        for change in &plan.changes {
            match change {
                Change::Roster(edit) => {
                    for (m, present) in edit.changes() {
                        if present {
                            self.teams.entry(m.item).or_default().insert(m.scope);
                        } else if let Some(teams) = self.teams.get_mut(&m.item) {
                            teams.remove(&m.scope);
                            if teams.is_empty() {
                                self.teams.remove(&m.item);
                            }
                        }
                    }
                }
                Change::Grant(g) if g.revoked => self.unindex_grant(g.id),
                Change::Grant(g) => {
                    self.by_subject
                        .entry((g.subject, g.scope))
                        .or_default()
                        .insert(g.id);
                }
                Change::Relation(r) if r.kind == RelationKind::Requires => {
                    self.requirements.insert((r.source, r.target), r.id);
                }
                Change::RemovedRelation(r) if r.kind == RelationKind::Requires => {
                    self.requirements.remove(&(r.source, r.target));
                }
                _ => (),
            }
            if let Some(previous) = self.facts.replace(change) {
                replaced.push(previous);
            }
        }
        (plan.receipt, plan.changes, replaced)
    }

    /// This operation has no wire Action. Only an offline, staged restore
    /// may cross the epoch boundary. History before it remains immutable.
    pub fn restore_plan(&self, base: &Cursor, requested: Option<Id>) -> Valid<Plan> {
        let local = Some(self.facts.recovery_user(requested)?);
        let from = base.epoch;
        let mut plan = Plan::new(base, Id::new_v4());
        let change = Change::Restored { from, local };
        plan.retired = self.facts.retiring(&change);
        plan.changes.push(change);
        plan.receipt.effect = Some(access::Effect::Restored { from });
        plan.receipt.cursor.epoch = Id::new_v4();
        plan.receipt.cursor.seq += 1;
        plan.receipt.commit = Some(Id::new_v4());
        Ok(plan)
    }

    pub fn plan(
        &self,
        req: &Request,
        hashes: &BTreeMap<Id, String>,
        undo: Option<&Receipt>,
        at_micros: i64,
    ) -> Valid<Plan> {
        self.plan_as(req, hashes, undo, at_micros, None)
    }

    /// Attribution comes from the authenticated request context, never from
    /// the serialized action. Local attribution is available only while management is local.
    pub fn plan_as(
        &self,
        req: &Request,
        hashes: &BTreeMap<Id, String>,
        undo: Option<&Receipt>,
        at_micros: i64,
        actor: Option<&Attribution>,
    ) -> Valid<Plan> {
        check(!req.request_id.is_nil(), "nil request identity")?;
        check(
            (1..=4096).contains(&req.actions.len()),
            "expected 1 to 4096 actions",
        )?;
        let mut plan = Plan::new(&req.base, req.request_id);
        match req.actions.as_slice() {
            [Action::Access { change }] => {
                check(
                    !matches!(&**change, Change::Roster(edit) if edit.session.is_some()),
                    "management requires a newly issued credential",
                )?;
                let (effect, retired) = self.facts.access_decision(change, actor)?;
                plan.receipt.effect = Some(effect);
                plan.retired = retired;
                plan.changes.push((**change).clone());
            }
            [actions @ .., Action::RecordPlan { record }] => {
                self.plan_decision(&mut plan, actions, record)?;
            }
            [Action::Assign { .. } | Action::Run { .. }, ..] => {
                let user = actor
                    .map(|a| a.user)
                    .or_else(|| self.local_user().map(|u| u.id))
                    .filter(|id| self.user(*id).is_some())
                    .ok_or(Invalid::Rule("unknown recording user"))?;
                let management = actor.map_or_else(
                    || self.facts.local_user == Some(user),
                    |a| self.facts.manager_actor(a),
                );
                self.plan_execution(&mut plan, &req.actions, user, management, at_micros)?;
            }
            [Action::Done { items }] => self.complete(&mut plan, items, at_micros)?,
            [Action::Reopen { items }] => self.reopen(&mut plan, items, at_micros)?,
            [Action::Undo { commit }] => {
                let original = undo.ok_or(Invalid::Rule("unknown commit"))?;
                check(
                    original.commit == Some(*commit)
                        && original.cursor.root == req.base.root
                        && original.cursor.epoch == req.base.epoch
                        && original.cursor.seq <= req.base.seq,
                    "commit outside workspace history",
                )?;
                check(
                    original.supports_undo(),
                    "expected a direct edit or completion commit",
                )?;
                if let Some(access::Effect::Direct {
                    item,
                    revision,
                    previous,
                }) = &original.effect
                {
                    self.undo_direct(&mut plan, *item, *revision, previous)?;
                } else {
                    let seq = original.cursor.seq;
                    let events = &self.facts.events;
                    let start = events.partition_point(|e| e.seq < seq);
                    let end = events.partition_point(|e| e.seq <= seq);
                    check(
                        events[start..end] == original.events
                            && original.events.iter().all(|e| {
                                e.before_status.is_active() && e.status == WorkItemStatus::Completed
                            })
                            && original
                                .events
                                .iter()
                                .map(|e| e.item)
                                .eq(original.completed.iter().copied()),
                        "completion receipt differs from history",
                    )?;
                    let batch: BTreeSet<_> = original.completed.iter().copied().collect();
                    for e in original.events.iter().rev() {
                        let item = self
                            .facts
                            .items
                            .get(&e.item)
                            .ok_or(Invalid::Rule("missing completed item"))?;
                        check(
                            item.rev == e.rev && item.status == WorkItemStatus::Completed,
                            "completion changed since commit",
                        )?;
                        self.allow_reopen(&mut plan, item.id, &batch)?;
                        plan.transition(item, e.before_status, at_micros);
                    }
                }
            }
            _ => {
                // Single-interval commands cannot identify a segment. Limit this
                // guard to fresh edits: stored inverses from earlier approvals
                // and previous receipts still own their exact after-images.
                let mut sets = BTreeSet::new();
                for action in &req.actions {
                    if let Action::Segments { id, .. } = action {
                        sets.insert(*id);
                    }
                }
                for action in &req.actions {
                    if let Action::Schedule { id, .. } = action {
                        check(
                            !sets.contains(id)
                                && self.item(*id).is_none_or(|w| w.extra_blocks.is_empty()),
                            "multiple intervals: edit segments explicitly",
                        )?;
                    }
                }
                self.edit(&mut plan, &req.actions, hashes, vec![])?;
                self.check_citations(&plan.changes, actor)?;
                plan.receipt.effect = self.direct_effect(&req.actions, &plan.changes);
            }
        }
        if !plan.changes.is_empty() {
            plan.receipt.commit = Some(Id::new_v4());
            plan.receipt.cursor.seq += 1;
        }
        Ok(plan)
    }

    fn done(&self, id: Id) -> bool {
        self.facts.items[&id].status == WorkItemStatus::Completed
    }

    fn count<'a>(&self, plan: &'a mut Plan, id: Id) -> &'a mut usize {
        plan.blocked
            .entry(id)
            .or_insert_with(|| self.blocked.get(&id).copied().unwrap_or(0))
    }

    fn complete(&self, plan: &mut Plan, items: &[Id], at: i64) -> Valid<()> {
        check(
            (1..=crate::MAX_DONE_TARGETS).contains(&items.len()),
            "invalid completion batch length",
        )?;
        let mut pending = Vec::new();
        let mut batch = BTreeSet::new();
        for &id in items {
            let rank = self
                .dag
                .position(id)
                .ok_or(Invalid::Rule("unknown work item"))?;
            let status = self.facts.items[&id].status;
            check(
                !self.facts.items[&id].inbox,
                "triage inbox work before completion",
            )?;
            check(
                status.can_transition_to(WorkItemStatus::Completed),
                "cannot complete cancelled or archived work",
            )?;
            if status != WorkItemStatus::Completed && batch.insert(id) {
                pending.push((rank, id));
            }
        }
        pending.sort_unstable();
        let one = pending.len() == 1;
        for (_, id) in pending {
            check(
                plan.blocked
                    .get(&id)
                    .or_else(|| self.blocked.get(&id))
                    .is_none_or(|&count| count == 0),
                "work item has an unmet prerequisite",
            )?;
            plan.transition(&self.facts.items[&id], WorkItemStatus::Completed, at);
            if one {
                // The DAG already supplies a sorted, unique successor list.
                // Build the ordered patch directly for a single transition.
                plan.blocked = self
                    .dependents(id)
                    .map(|successor| {
                        let count = self.blocked[&successor] - 1;
                        if count == 0 && self.facts.items[&successor].executable() {
                            plan.receipt.unlocked.push(successor);
                        }
                        (successor, count)
                    })
                    .collect();
                return Ok(());
            }
            for successor in self.dependents(id) {
                *self.count(plan, successor) -= 1;
            }
        }
        plan.receipt.unlocked = plan
            .blocked
            .iter()
            .filter_map(|(&id, &count)| {
                (count == 0 && !batch.contains(&id) && self.facts.items[&id].executable())
                    .then_some(id)
            })
            .collect();
        Ok(())
    }
}
impl Plan {
    fn new(base: &Cursor, request_id: Id) -> Self {
        Self {
            changes: Vec::new(),
            retired: access::Retired::default(),
            graph: None,
            blocked: BTreeMap::new(),
            reblocked: Vec::new(),
            receipt: Receipt {
                actor: None,
                effect: None,
                request_id,
                commit: None,
                cursor: base.clone(),
                created: vec![],
                completed: vec![],
                reopened: vec![],
                unlocked: vec![],
                events: vec![],
            },
        }
    }

    pub fn attribute(&mut self, actor: Attribution) {
        self.receipt.actor = Some(actor);
    }
    /// Only a reopen or an undo can re-block a successor without changing
    /// its row or its incoming edges. This impact is independent of history.
    pub fn take_reblocked(&mut self) -> Vec<Id> {
        std::mem::take(&mut self.reblocked)
    }

    /// Deterministic effects of the same decision, for transactional row updates.
    pub fn retire_local(&self) -> bool {
        self.retired.local
    }
    pub fn retired_sessions(&self) -> &[Id] {
        &self.retired.sessions
    }
    /// Grants revoked implicitly by a roster change or recovery. Explicit
    /// revocations already carry their complete row in Change::Grant.
    pub fn retired_grants(&self) -> &[Id] {
        &self.retired.grants
    }

    pub fn changes(&self) -> &[Change] {
        &self.changes
    }
    pub fn receipt(&self) -> &Receipt {
        &self.receipt
    }

    /// Only the digest is filled in by the durable store. The business
    /// decision and event order cannot be edited after validation.
    pub fn set_digest(&mut self, digest: String) {
        self.receipt.cursor.digest = digest;
    }

    fn transition(&mut self, item: &WorkItem, status: WorkItemStatus, at_micros: i64) {
        let mut next = item.clone();
        next.rev += 1;
        next.status = status;
        let e = Event {
            id: Id::new_v4(),
            item: item.id,
            rev: next.rev,
            home: item.home,
            before_status: item.status,
            status,
            seq: self.receipt.cursor.seq + 1,
            ordinal: self.receipt.events.len(),
            at_micros,
        };
        if status == WorkItemStatus::Completed {
            self.receipt.completed.push(item.id);
        } else {
            self.receipt.reopened.push(item.id);
        }
        self.changes.push(Change::Item(next));
        self.changes.push(Change::Event(e.clone()));
        self.receipt.events.push(e);
    }
}

impl Resource {
    fn revision(
        id: Id,
        home: Id,
        media: &str,
        text: &str,
        hash: &str,
        prior: Option<&Self>,
    ) -> Valid<Option<Self>> {
        label(media)?;
        if let Some(r) = prior {
            check(home == r.home, "move a resource explicitly")?;
            if r.hash == hash && r.media == media {
                return Ok(None);
            }
        }
        Ok(Some(Self {
            id,
            home,
            media: media.to_owned(),
            rev: prior.map_or(1, |r| r.rev),
            revision: Id::new_v4(),
            hash: hash.to_owned(),
            len: text.len() as u64,
        }))
    }
}

impl State {
    // Structural edits use a private candidate. Nothing reaches readers before
    // the durable compare-and-set. Completion has a separate local graph plan.
    fn edit(
        &self,
        plan: &mut Plan,
        actions: &[Action],
        hashes: &BTreeMap<Id, String>,
        removals: Vec<Change>,
    ) -> Valid<()> {
        let old = &self.facts;
        if removals.is_empty() && self.plan_daily(plan, actions)? {
            return self.check_execution_locations(&plan.changes);
        }
        // A document-only batch cannot change membership, work or topology.
        // No candidate copies or walks of unrelated objects are required.
        if removals.is_empty() && actions.iter().all(|a| matches!(a, Action::Put { .. })) {
            let mut seen = BTreeSet::new();
            for action in actions {
                let Action::Put {
                    id,
                    home,
                    media,
                    text,
                } = action
                else {
                    unreachable!()
                };
                check(seen.insert(*id), "one revision per resource per commit")?;
                let prior = old.resources.get(id);
                check(old.scopes.contains_key(home), "missing resource home")?;
                if prior.is_none() {
                    check(old.available(*id), "duplicate or nil business identity")?;
                    plan.receipt.created.push(*id);
                }
                let hash = hashes
                    .get(id)
                    .ok_or(Invalid::Rule("resource content missing"))?;
                if let Some(mut r) = Resource::revision(*id, *home, media, text, hash, prior)? {
                    r.rev += u64::from(prior.is_some());
                    plan.changes.push(Change::Resource(r));
                }
            }
            return Ok(());
        }
        let mut next = Facts {
            local_user: self.facts.local_user,
            users: self.facts.users.clone(),
            grants: self.facts.grants.clone(),
            sessions: self.facts.sessions.clone(),
            proposals: old.proposals.clone(),
            scopes: old.scopes.clone(),
            items: old.items.clone(),
            members: old.members.clone(),
            resources: old.resources.clone(),
            relations: old.relations.clone(),
            retired: old.retired.clone(),
            // Historical events are immutable and cannot affect a structural edit.
            events: Vec::new(),
        };
        for change in removals {
            next.apply(&change);
            plan.changes.push(change);
        }
        let mut puts = BTreeSet::new();
        let mut requirements = BTreeMap::new();
        for action in actions {
            let new = match action {
                Action::Scope { id, .. }
                | Action::Add { id, .. }
                | Action::Link { id, .. }
                | Action::Cite { id, .. }
                | Action::ReplaceCitation {
                    replacement: id, ..
                } => Some(*id),
                Action::Put { id, .. } if !old.resources.contains_key(id) => Some(*id),
                _ => None,
            };
            if let Some(id) = new {
                check(next.available(id), "duplicate or nil business identity")?;
                plan.receipt.created.push(id);
            }
            match action {
                Action::Scope {
                    id,
                    home,
                    name,
                    project,
                } => {
                    next.scopes.insert(
                        *id,
                        Scope {
                            id: *id,
                            home: Some(*home),
                            rev: 1,
                            name: name.clone(),
                            project: *project,
                        },
                    );
                }
                Action::RenameScope { id, name } => {
                    next.scopes
                        .get_mut(id)
                        .ok_or(Invalid::Rule("unknown scope"))?
                        .name
                        .clone_from(name);
                }
                Action::Project {
                    id,
                    active,
                    due,
                    clear_active,
                    clear_due,
                } => {
                    let project = next
                        .scopes
                        .get_mut(id)
                        .and_then(|s| s.project.as_mut())
                        .ok_or(Invalid::Rule("expected a project scope"))?;
                    check(
                        active.is_some() || due.is_some() || *clear_active || *clear_due,
                        "specify a project date to set or clear",
                    )?;
                    check(
                        !(active.is_some() && *clear_active || due.is_some() && *clear_due),
                        "cannot set and clear the same project date",
                    )?;
                    if active.is_some() || *clear_active {
                        project.active = *active;
                    }
                    if due.is_some() || *clear_due {
                        project.due = *due;
                    }
                }
                Action::Add {
                    id,
                    home,
                    title,
                    requires,
                } => {
                    next.items.insert(*id, WorkItem::new(*id, *home, title));
                    let mut seen = BTreeSet::new();
                    for &target in requires {
                        check(seen.insert(target), "duplicate prerequisite")?;
                        requirements.insert((*id, target), true);
                    }
                }
                Action::Edit { id, .. }
                | Action::Due { id, .. }
                | Action::Schedule { id, .. }
                | Action::Segments { id, .. }
                | Action::Inbox { id, .. } => {
                    next.items
                        .get_mut(id)
                        .ok_or(Invalid::Rule("unknown work item"))?
                        .edit(action)?;
                }
                Action::Require {
                    id,
                    prerequisite,
                    present,
                } => {
                    requirements.insert((*id, *prerequisite), *present);
                }
                Action::Unlink { id } | Action::ReplaceCitation { id, .. } => {
                    let relation = old
                        .relations
                        .get(id)
                        .filter(|r| {
                            r.kind == RelationKind::Cites
                                || r.kind == RelationKind::Describes
                                    && matches!(action, Action::Unlink { .. })
                        })
                        .ok_or(Invalid::Rule("expected a removable link"))?;
                    check(
                        next.relations.contains_key(id) && !self.collected.contains(id),
                        "link already removed or collected",
                    )?;
                    let change = Change::RemovedRelation(relation.clone());
                    next.apply(&change);
                    plan.changes.push(change);
                    if let Action::ReplaceCitation {
                        replacement,
                        target,
                        binding,
                        ..
                    } = action
                    {
                        next.cite(*replacement, relation.source, *target, binding);
                    }
                }
                Action::Cite {
                    id,
                    item,
                    target,
                    binding,
                } => next.cite(*id, *item, *target, binding),
                Action::Link { id, item, resource } => {
                    next.relations.insert(
                        *id,
                        Relation {
                            id: *id,
                            home: plan.receipt.cursor.root,
                            rev: 1,
                            kind: RelationKind::Describes,
                            source: *item,
                            target: *resource,
                            binding: None,
                        },
                    );
                }
                Action::Collect { scope, item } | Action::Remove { scope, item } => {
                    let member = Member {
                        scope: *scope,
                        item: *item,
                    };
                    if matches!(action, Action::Collect { .. }) {
                        next.members.insert(member);
                    } else {
                        next.members.remove(&member);
                    }
                }
                Action::Move { id, home } => {
                    check(*id != plan.receipt.cursor.root, "cannot move the root")?;
                    if let Some(s) = next.scopes.get_mut(id) {
                        s.home = Some(*home);
                    } else if let Some(w) = next.items.get_mut(id) {
                        w.home = *home;
                    } else if let Some(r) = next.resources.get_mut(id) {
                        r.home = *home;
                    } else {
                        return Err(Invalid::Rule("unknown or non-movable object"));
                    }
                }
                Action::Put {
                    id,
                    home,
                    media,
                    text,
                } => {
                    check(puts.insert(*id), "one revision per resource per commit")?;
                    let hash = hashes
                        .get(id)
                        .ok_or(Invalid::Rule("resource content missing"))?;
                    if let Some(r) =
                        Resource::revision(*id, *home, media, text, hash, next.resources.get(id))?
                    {
                        next.resources.insert(*id, r);
                    }
                }
                Action::Assign { .. } | Action::Run { .. } => {
                    return Err(Invalid::Rule("execution updates require a separate batch"));
                }
                Action::Access { .. } => {
                    return Err(Invalid::Rule("access change must stand alone"));
                }
                Action::RecordPlan { .. } => {
                    return Err(Invalid::Rule("plan decision must be last"));
                }
                Action::Done { .. } | Action::Undo { .. } | Action::Reopen { .. } => {
                    return Err(Invalid::Rule(
                        "completion, reopen or undo must be one standalone batch",
                    ));
                }
            }
        }
        // A removed edge leaves no row for into_state to validate. Resolve
        // these endpoints after the batch so forward references still work.
        for action in actions {
            if let Action::Remove { scope, item } | Action::Collect { scope, item } = action {
                next.validate_member(*scope, *item)?;
            }
        }
        for ((id, prerequisite), present) in requirements {
            if let Some(change) =
                self.dependency_change(|key| next.items.get(&key), id, prerequisite, present)?
            {
                next.apply(&change);
                if matches!(change, Change::RemovedRelation(_)) {
                    plan.changes.push(change);
                }
            }
        }
        for r in next.relations.values_mut() {
            r.home = if r.kind != RelationKind::Requires && next.scopes.contains_key(&r.source) {
                r.source
            } else {
                next.items
                    .get(&r.source)
                    .ok_or(Invalid::Rule("missing relation source"))?
                    .home
            };
            // A move cannot silently turn an existing collection into a
            // publication, or leave one behind to reactivate on a return.
            if r.kind == RelationKind::Cites
                && let Some(prior) = old.relations.get(&r.id)
                && prior.home != r.home
            {
                check(
                    [prior.home, r.home]
                        .into_iter()
                        .all(|scope| !next.members.contains(&Member { scope, item: r.id })),
                    "remove citation collections at both homes before moving the work",
                )?;
            }
        }
        let mut touched = BTreeSet::new();
        for &member in next.members.symmetric_difference(&old.members) {
            touched.insert(member.scope);
            plan.changes.push(Change::Membership {
                member,
                present: next.members.contains(&member),
            });
        }
        for s in next.scopes.values_mut() {
            if let Some(prev) = old.scopes.get(&s.id) {
                if prev == s && !touched.contains(&s.id) {
                    continue;
                }
                s.rev += 1;
            }
            plan.changes.push(Change::Scope(s.clone()));
        }
        macro_rules! diff {
            ($table:ident, $kind:ident) => {
                for row in next.$table.values_mut() {
                    if let Some(prev) = old.$table.get(&row.id) {
                        if prev == row {
                            continue;
                        }
                        row.rev += 1;
                    }
                    plan.changes.push(Change::$kind(row.clone()));
                }
            };
        }
        diff!(items, Item);
        self.check_execution_locations(&plan.changes)?;
        diff!(resources, Resource);
        diff!(relations, Relation);
        plan.graph = Some(GraphChange::Rebuild(Box::new(
            next.into_state(plan.receipt.cursor.root)?,
        )));
        Ok(())
    }
}
