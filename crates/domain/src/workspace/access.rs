//! Authorization follows direct subject membership and a single live grant path.
//! The authenticated actor and their exact target scope never change.
use super::{Change, Cursor, Facts, Id, Invalid, State, Valid, check, label};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub id: Id,
    pub name: String,
}

/// Read projection only. Never accepted as a user fact.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserView {
    pub id: Id,
    pub name: String,
    pub owner: bool,
}
/// The first User decision creates a normal, revocable root grant. Its ID
/// is reproducible during replay and has no special meaning after genesis.
pub fn bootstrap(root: Id, user: Id) -> Grant {
    Grant {
        id: Id::new_v5(&root, b"mcbtodo/bootstrap-manage"),
        issuer: user,
        subject: Subject::User(user),
        scope: root,
        rights: [Right::Manage].into(),
        parent: None,
        revoked: false,
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub id: Id,
    pub user: Id,
    pub scope: Id,
    pub verifier: String,
    pub closed: bool,
    /// Fixed at issuance. Ordinary sessions never acquire management authority.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub management: bool,
}
/// Public session handle. The verifier stays inside the root.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionInfo {
    pub id: Id,
    pub user: Id,
    pub scope: Id,
    pub closed: bool,
    /// Fixed at issuance. Ordinary sessions never acquire management authority.
    pub management: bool,
}
impl Session {
    pub fn info(&self) -> SessionInfo {
        SessionInfo {
            id: self.id,
            user: self.user,
            scope: self.scope,
            closed: self.closed,
            management: self.management,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Right {
    Read,
    Notes,
    Draft,
    Decide,
    Write,
    Delegate,
    Tool,
    Manage,
    /// Read only citations collected by their own home. Grants no target access.
    Citations,
}
impl Right {
    pub const ORDINARY: [Self; 8] = [
        Self::Read,
        Self::Notes,
        Self::Draft,
        Self::Decide,
        Self::Write,
        Self::Delegate,
        Self::Tool,
        Self::Citations,
    ];
    pub const ALL: [Self; 9] = [
        Self::Read,
        Self::Notes,
        Self::Draft,
        Self::Decide,
        Self::Write,
        Self::Delegate,
        Self::Tool,
        Self::Manage,
        Self::Citations,
    ];

    /// Keep the authority to administer the workspace separate from
    /// the ordinary grants consumed by scoped clients.
    pub fn valid_set(rights: &BTreeSet<Self>, root: bool) -> bool {
        if rights.contains(&Self::Manage) {
            root && rights
                .iter()
                .all(|r| matches!(r, Self::Manage | Self::Delegate))
        } else {
            rights.contains(&Self::Read)
        }
    }
}
impl std::fmt::Display for Right {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Read => "read",
            Self::Notes => "notes",
            Self::Draft => "draft",
            Self::Decide => "decide",
            Self::Write => "write",
            Self::Delegate => "delegate",
            Self::Tool => "tool",
            Self::Manage => "manage",
            Self::Citations => "citations",
        })
    }
}
/// Compare and change direct membership in one decision. Replacing a holder
/// has no intermediate state with either two holders or no holder.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RosterEdit {
    pub team: Id,
    pub remove: Option<Id>,
    pub add: Option<Id>,
    /// Only for replaying a converted admission from the old roster contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<Id>,
}

impl RosterEdit {
    pub fn changes(self) -> impl Iterator<Item = (super::Member, bool)> {
        self.remove
            .into_iter()
            .map(|id| (id, false))
            .chain(self.add.map(|id| (id, true)))
            .map(move |(item, present)| {
                (
                    super::Member {
                        scope: self.team,
                        item,
                    },
                    present,
                )
            })
    }
}

/// A virtual immutable singleton, or the explicitly managed User members
/// of a real scope. Collection, nesting and resource ownership are irrelevant.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    User(Id),
    Team(Id),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Grant {
    pub id: Id,
    pub issuer: Id,
    #[serde(flatten)]
    pub subject: Subject,
    pub scope: Id,
    pub rights: BTreeSet<Right>,
    pub parent: Option<Id>,
    pub revoked: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// A single, authenticated member update, bound to the same durable decision.
    Run {
        item: Id,
        run: Id,
        operation: super::service::RunOperation,
        status: super::RunStatus,
    },
    Restored {
        from: Id,
    },

    UserAdded(Id),
    Roster(RosterEdit),
    SessionOpened(Id),
    SessionClosed(Id),
    Granted(Id),
    Revoked(Id),
    Direct {
        item: Id,
        revision: u64,
        previous: super::Previous,
    },
    Withdrawn {
        item: Id,
        home: Id,
        dependencies: Vec<(Id, Id)>,
    },
    Plan {
        id: Id,
        status: crate::planning::PlanStatus,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attribution {
    pub user: Id,
    pub session: Option<Id>,
    pub scope: Id,
    pub grant: Option<Id>,
    pub input: String,
}
impl Attribution {
    /// A current grant can replace an earlier one and input labels describe
    /// channels. Neither permits changing the subject of a durable request.
    pub fn same_session(&self, other: &Self) -> bool {
        self.user == other.user && self.scope == other.scope && self.session == other.session
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Identity {
    pub cursor: Cursor,
    pub user: UserView,
    pub session: Option<Id>,
    pub scope: Id,
    pub rights: BTreeSet<Right>,
}

/// The only account information visible in a scope's assignment picker.
/// No other scopes, sessions, grants or delegation details are included.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeMember {
    pub id: Id,
    pub name: String,
    pub owner: bool,
    pub can_execute: bool,
    pub can_review: bool,
}

/// A single read for authorization review, scoped to what the caller can see.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScopeAccess {
    pub cursor: Cursor,
    pub scope: Id,
    pub users: Vec<UserView>,
    pub grants: Vec<Grant>,
    /// Owner-only direct membership, limited to teams with a visible grant.
    pub rosters: std::collections::BTreeMap<Id, BTreeSet<Id>>,
}

impl ScopeAccess {
    pub fn covers_user(&self, g: &Grant, user: Id) -> bool {
        match g.subject {
            Subject::User(id) => id == user,
            Subject::Team(team) => self
                .rosters
                .get(&team)
                .is_some_and(|ids| ids.contains(&user)),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Admin {
    ScopeAccess,
    Roster {
        team: Id,
    },
    OpenManagement {
        id: Id,
        user: Id,
        verifier: String,
    },
    EditRoster(RosterEdit),
    AddUser {
        name: String,
    },
    Users,
    Sessions,
    Open {
        id: Id,
        user: Id,
        verifier: String,
    },
    Close {
        id: Id,
    },
    Grant {
        subject: Subject,
        rights: BTreeSet<Right>,
        via: Option<Id>,
    },
    Revoke {
        id: Id,
    },
    Grants,
    Audit {
        after: u64,
        limit: usize,
    },
}
/// Produced by the trusted transport. Never accepted as a wire command.
pub struct Caller {
    pub session: Option<(Id, String)>,
    pub input: String,
}
impl Caller {
    pub fn local(input: &str) -> Self {
        Self {
            session: None,
            input: input.into(),
        }
    }
}

impl Facts {
    fn check_session(&self, row: &Session) -> Valid<()> {
        check(
            self.users.contains_key(&row.user)
                && self.scopes.contains_key(&row.scope)
                && row.verifier.len() == 64
                && row
                    .verifier
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "invalid session user, scope or verifier",
        )
    }
    // Every delegated right must be justified by one complete live path.
    // Validate the whole lineage on restore as well, allowing revoked paths there.
    fn lineage<'a>(&'a self, mut g: &'a Grant, live: bool, pending: Option<&Change>) -> Valid<()> {
        let mut seen = BTreeSet::new();
        loop {
            if live {
                let cut =
                    matches!(pending, Some(Change::Grant(row)) if row.revoked && row.id == g.id);
                check(!g.revoked && !cut, "grant revoked")?;
            }
            check(
                seen.len() < 32
                    && seen.insert(g.subject)
                    && match g.subject {
                        Subject::User(id) => self.users.contains_key(&id),
                        Subject::Team(id) => self.scopes.contains_key(&id) && g.parent.is_none(),
                    }
                    && self
                        .scopes
                        .get(&g.scope)
                        .is_some_and(|s| Right::valid_set(&g.rights, s.home.is_none())),
                "invalid grant, rights, delegation cycle or depth exceeded",
            )?;
            let Some(parent) = g.parent else {
                return check(
                    self.users.contains_key(&g.issuer),
                    "unknown original issuer",
                );
            };
            let p = self
                .grants
                .get(&parent)
                .ok_or(Invalid::Rule("missing parent grant"))?;
            check(
                self.users.contains_key(&g.issuer)
                    && match p.subject {
                        Subject::User(id) => id == g.issuer,
                        Subject::Team(scope) => {
                            !seen.contains(&Subject::User(g.issuer))
                                && (!live || self.member_after(scope, g.issuer, pending))
                        }
                    }
                    && g.scope == p.scope
                    && p.rights.contains(&Right::Delegate)
                    && g.rights.is_subset(&p.rights),
                "delegation exceeds parent grant",
            )?;
            g = p;
        }
    }
    pub fn is_user(&self, id: Id) -> bool {
        self.users.contains_key(&id)
    }

    fn member_after(&self, scope: Id, item: Id, pending: Option<&Change>) -> bool {
        if let Some(Change::Roster(edit)) = pending
            && edit.team == scope
        {
            if edit.add == Some(item) {
                return true;
            }
            if edit.remove == Some(item) {
                return false;
            }
        }
        self.members.contains(&super::Member { scope, item })
    }

    fn holds(&self, user: Id, grant: &Grant) -> bool {
        match grant.subject {
            Subject::User(id) => id == user,
            Subject::Team(scope) => self.member_after(scope, user, None),
        }
    }

    /// Replay has no reverse index. Live requests use State's indexed
    /// lookup with the same lineage rules and deterministic tie-break.
    pub fn management_grant(&self, user: Id) -> Option<&Grant> {
        self.grants.values().find(|g| {
            g.rights.contains(&Right::Manage)
                && self.holds(user, g)
                && self.lineage(g, true, None).is_ok()
        })
    }

    fn is_manager(&self, user: Id) -> bool {
        self.management_grant(user).is_some()
    }

    fn manages_team(&self, team: Id) -> bool {
        self.grants.values().any(|g| {
            g.subject == Subject::Team(team)
                && g.rights.contains(&Right::Manage)
                && self.lineage(g, true, None).is_ok()
        })
    }

    fn root_scope(&self, id: Id) -> bool {
        self.scopes.get(&id).is_some_and(|s| s.home.is_none())
    }

    pub(super) fn validate_access(&self) -> Valid<()> {
        if !self.users.is_empty() {
            check(
                self.local_user.is_none_or(|u| self.is_manager(u))
                    && (self.local_user.is_some()
                        || self.sessions.values().any(|s| s.management && !s.closed)),
                "missing management path",
            )?;
        }
        for u in self.users.values() {
            label(&u.name)?;
        }
        for s in self.sessions.values() {
            self.check_session(s)?;
            check(
                !s.management || self.root_scope(s.scope) && (s.closed || self.is_manager(s.user)),
                "invalid manager ticket",
            )?;
        }
        for g in self.grants.values() {
            self.lineage(g, false, None)?;
        }
        Ok(())
    }

    pub fn recovery_user(&self, requested: Option<Id>) -> Valid<Id> {
        if let Some(id) = requested.or(self.local_user) {
            check(self.is_manager(id), "recovery user must be a root manager")?;
            return Ok(id);
        }
        let mut managers = self.users.keys().copied().filter(|u| self.is_manager(*u));
        let user = managers.next().ok_or(Invalid::Rule("no root manager"))?;
        check(
            managers.next().is_none(),
            "multiple managers without local binding: choose --manager USER",
        )?;
        Ok(user)
    }

    /// Derive implicit revocations from the unmodified facts. Only the grants
    /// issued directly through a departing member's team are permanently cut.
    /// Descendants lose their live path without rewriting their own history.
    pub(super) fn retiring(&self, change: &Change) -> Retired {
        let mut retired = Retired::default();
        let management_cut = match change {
            Change::Grant(g) => g.revoked && g.rights.contains(&Right::Manage),
            Change::Roster(edit) => {
                let Some(user) = edit.remove else {
                    return retired;
                };
                for g in self.grants.values() {
                    if !g.revoked
                        && g.issuer == user
                        && let Some(parent) = g.parent.and_then(|id| self.grants.get(&id))
                        && parent.subject == Subject::Team(edit.team)
                    {
                        retired.grants.push(g.id);
                    }
                }
                self.manages_team(edit.team)
            }
            Change::Restored { .. } => {
                for g in self.grants.values() {
                    if !g.revoked && !g.rights.contains(&Right::Manage) {
                        retired.grants.push(g.id);
                    }
                }
                false
            }
            _ => false,
        };
        if !management_cut {
            return retired;
        }
        // A management credential may depend on the cut several levels down.
        let subjects: BTreeSet<_> = self
            .grants
            .values()
            .filter(|g| {
                g.rights.contains(&Right::Manage) && self.lineage(g, true, Some(change)).is_ok()
            })
            .map(|g| g.subject)
            .collect();
        let loses = |user| {
            !subjects.contains(&Subject::User(user))
                && !subjects.iter().any(|s| match s {
                    Subject::Team(team) => self.member_after(*team, user, Some(change)),
                    Subject::User(_) => false,
                })
        };
        retired.local = self.local_user.is_some_and(loses);
        retired.sessions.extend(
            self.sessions
                .values()
                .filter(|s| s.management && !s.closed && loses(s.user))
                .map(|s| s.id),
        );
        retired
    }

    pub(super) fn retire(&mut self, retired: &Retired) {
        if retired.local {
            self.local_user = None;
        }
        for id in &retired.sessions {
            self.sessions.get_mut(id).unwrap().closed = true;
        }
        for id in &retired.grants {
            self.grants.get_mut(id).unwrap().revoked = true;
        }
    }

    fn management_credential(&self, a: &Attribution) -> bool {
        match a.session {
            None => self.local_user == Some(a.user),
            Some(id) => self.sessions.get(&id).is_some_and(|s| {
                s.management && !s.closed && s.user == a.user && self.root_scope(s.scope)
            }),
        }
    }

    pub(super) fn manager_actor(&self, a: &Attribution) -> bool {
        self.management_credential(a)
            && a.grant
                .and_then(|id| self.grants.get(&id))
                .is_some_and(|g| {
                    g.rights.contains(&Right::Manage)
                        && self.holds(a.user, g)
                        && self.lineage(g, true, None).is_ok()
                })
    }

    fn delegated_by(&self, a: &Attribution, g: &Grant) -> bool {
        let Some(p) = g.parent.and_then(|id| self.grants.get(&id)) else {
            return false;
        };
        a.user == g.issuer
            && a.scope == g.scope
            && a.grant == Some(p.id)
            && self.holds(a.user, p)
            && self.lineage(p, true, None).is_ok()
            && (self.management_credential(a) && self.is_manager(a.user)
                || !p.rights.contains(&Right::Manage)
                    && a.session
                        .and_then(|id| self.sessions.get(&id))
                        .is_some_and(|s| {
                            !s.management && !s.closed && s.user == a.user && s.scope == a.scope
                        }))
    }

    /// Live planning and replay share both authority checks and postconditions.
    pub fn access_effect(&self, c: &Change, actor: Option<&Attribution>) -> Valid<Effect> {
        self.access_decision(c, actor).map(|(effect, _)| effect)
    }

    /// Check the recorded effect before applying the same decision once.
    pub fn replay_access(&mut self, change: &Change, receipt: &super::Receipt) -> Valid<()> {
        let (effect, retired) = self.access_decision(change, receipt.actor.as_ref())?;
        check(
            receipt.effect.as_ref() == Some(&effect),
            "invalid access receipt",
        )?;
        self.retire(&retired);
        self.replace(change);
        Ok(())
    }

    pub(super) fn access_decision(
        &self,
        c: &Change,
        actor: Option<&Attribution>,
    ) -> Valid<(Effect, Retired)> {
        let a = actor.ok_or(Invalid::Rule("authenticated access decision required"))?;
        let manager = self.manager_actor(a);
        check(
            manager || matches!(c, Change::Grant(g) if self.delegated_by(a, g)),
            "authenticated root manager or issuing delegate required",
        )?;
        let effect = match c {
            Change::Roster(edit) => {
                let governs = self.manages_team(edit.team);
                check(
                    !governs || self.root_scope(a.scope),
                    "select root to manage this roster",
                )?;
                check(
                    edit.remove != edit.add
                        && self.scopes.contains_key(&edit.team)
                        && edit.changes().all(|(m, present)| {
                            self.users.contains_key(&m.item) && self.members.contains(&m) != present
                        }),
                    "invalid or unchanged subject membership",
                )?;
                if let Some(id) = edit.session {
                    check(
                        governs
                            && self.sessions.get(&id).is_some_and(|s| {
                                Some(s.user) == edit.add
                                    && !s.closed
                                    && !s.management
                                    && self.root_scope(s.scope)
                            }),
                        "invalid converted admission",
                    )?;
                }
                Effect::Roster(*edit)
            }
            Change::User(u) => {
                label(&u.name)?;
                check(
                    self.available(u.id)
                        && !u.name.chars().any(char::is_control)
                        && !self.users.values().any(|p| p.name == u.name),
                    "duplicate or invalid user",
                )?;
                Effect::UserAdded(u.id)
            }
            Change::Session(s) if s.closed => {
                check(
                    self.sessions.get(&s.id)
                        == Some(&Session {
                            closed: false,
                            ..s.clone()
                        }),
                    "invalid session close",
                )?;
                Effect::SessionClosed(s.id)
            }
            Change::Session(s) => {
                check(self.available(s.id), "session id unavailable")?;
                self.check_session(s)?;
                check(
                    !s.management
                        || self.root_scope(a.scope)
                            && self.root_scope(s.scope)
                            && self.is_manager(s.user),
                    "management tickets require a root manager and root scope",
                )?;
                Effect::SessionOpened(s.id)
            }
            Change::Grant(g) if g.revoked => {
                check(
                    self.grants.get(&g.id)
                        == Some(&Grant {
                            revoked: false,
                            ..g.clone()
                        }),
                    "invalid revocation",
                )?;
                check(
                    !g.rights.contains(&Right::Manage) || self.root_scope(a.scope),
                    "select root to revoke management",
                )?;
                Effect::Revoked(g.id)
            }
            Change::Grant(g) => {
                check(
                    g.issuer == a.user
                        && g.scope == a.scope
                        && (g.parent.is_none() || self.delegated_by(a, g))
                        && g.subject != Subject::User(g.issuer),
                    "invalid issuer or self delegation",
                )?;
                check(self.available(g.id), "grant id unavailable")?;
                self.lineage(g, true, None)?;
                Effect::Granted(g.id)
            }
            _ => return Err(Invalid::Rule("invalid access change")),
        };

        let retired = self.retiring(c);
        let closing = match c {
            Change::Session(s) if s.closed => Some(s.id),
            _ => None,
        };
        let promoted = matches!(c, Change::Roster(e) if e.session.is_some());
        check(
            promoted
                || self.local_user.is_some() && !retired.local
                || self.sessions.values().any(|s| {
                    s.management
                        && !s.closed
                        && Some(s.id) != closing
                        && retired.sessions.binary_search(&s.id).is_err()
                }),
            "cannot remove last management path",
        )?;
        Ok((effect, retired))
    }
}

/// Derived effects in ID order, like the corresponding fact maps. Not journaled.
#[derive(Default)]
pub(super) struct Retired {
    pub local: bool,
    pub sessions: Vec<Id>,
    pub grants: Vec<Id>,
}

impl State {
    pub fn management_grant(&self, user: Id) -> Option<&Grant> {
        self.available_grants(user, self.root)
            .filter(|g| g.rights.contains(&Right::Manage))
            .min_by_key(|g| g.id)
    }

    pub fn local_user(&self) -> Option<&User> {
        self.user(self.facts.local_user?)
    }
    pub fn view_user(&self, u: &User) -> UserView {
        UserView {
            id: u.id,
            name: u.name.clone(),
            owner: self.is_manager(u.id),
        }
    }
    pub fn is_manager(&self, user: Id) -> bool {
        self.management_grant(user).is_some()
    }
    pub fn users(&self) -> impl Iterator<Item = &User> {
        self.facts.users.values()
    }
    pub fn user(&self, id: Id) -> Option<&User> {
        self.facts.users.get(&id)
    }
    /// Effective access includes the owner and live delegation chains only.
    pub(super) fn allowed(&self, id: Id, scope: Id, right: Right) -> bool {
        self.is_manager(id)
            || self
                .available_grants(id, scope)
                .any(|g| g.rights.contains(&right))
    }

    pub fn scope_members(&self, scope: Id) -> Vec<ScopeMember> {
        let mut members: Vec<_> = self
            .users()
            .filter(|u| self.allowed(u.id, scope, Right::Read))
            .map(|u| {
                let write = self.allowed(u.id, scope, Right::Write);
                ScopeMember {
                    id: u.id,
                    name: u.name.clone(),
                    owner: self.is_manager(u.id),
                    can_execute: write,
                    can_review: write,
                }
            })
            .collect();
        members.sort_unstable_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        members
    }

    pub fn sessions(&self) -> impl Iterator<Item = &Session> {
        self.facts.sessions.values()
    }
    pub fn session(&self, id: Id) -> Option<&Session> {
        self.facts.sessions.get(&id)
    }
    pub fn grants(&self) -> impl Iterator<Item = &Grant> {
        self.facts.grants.values()
    }
    pub fn grant(&self, id: Id) -> Option<&Grant> {
        self.facts.grants.get(&id)
    }
    pub fn roster(&self, team: Id) -> impl Iterator<Item = Id> + '_ {
        self.facts
            .members
            .range(
                super::Member {
                    scope: team,
                    item: Id::nil(),
                }..,
            )
            .take_while(move |m| m.scope == team)
            .filter(|m| self.facts.users.contains_key(&m.item))
            .map(|m| m.item)
    }
    fn in_roster(&self, user: Id, team: Id) -> bool {
        self.teams.get(&user).is_some_and(|t| t.contains(&team))
    }

    pub fn holds(&self, user: Id, g: &Grant) -> bool {
        match g.subject {
            Subject::User(id) => user == id,
            Subject::Team(team) => self.in_roster(user, team),
        }
    }

    pub fn available_grants(&self, user: Id, scope: Id) -> impl Iterator<Item = &Grant> {
        std::iter::once(Subject::User(user))
            .chain(
                self.teams
                    .get(&user)
                    .into_iter()
                    .flatten()
                    .copied()
                    .map(Subject::Team),
            )
            .filter_map(move |subject| self.by_subject.get(&(subject, scope)))
            .flatten()
            .filter_map(|id| self.grant(*id))
            .filter(|g| self.active(g))
    }
    pub fn active(&self, g: &Grant) -> bool {
        self.grant(g.id) == Some(g) && self.facts.lineage(g, true, None).is_ok()
    }
}
