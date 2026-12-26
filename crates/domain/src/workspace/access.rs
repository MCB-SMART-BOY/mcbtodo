//! Authorization follows direct subject membership and a single live grant path.
//! The authenticated actor and their exact target scope never change.
use super::{Change, Cursor, Facts, Id, Invalid, State, Valid, check, label};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct User {
    pub id: Id,
    pub name: String,
    pub owner: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub id: Id,
    pub user: Id,
    pub scope: Id,
    pub verifier: String,
    pub closed: bool,
}
/// Public session handle. The verifier stays inside the root.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionInfo {
    pub id: Id,
    pub user: Id,
    pub scope: Id,
    pub closed: bool,
}
impl Session {
    pub fn info(&self) -> SessionInfo {
        SessionInfo {
            id: self.id,
            user: self.user,
            scope: self.scope,
            closed: self.closed,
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
}
impl Right {
    pub const ALL: [Self; 7] = [
        Self::Read,
        Self::Notes,
        Self::Draft,
        Self::Decide,
        Self::Write,
        Self::Delegate,
        Self::Tool,
    ];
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
    pub user: User,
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
    pub users: Vec<User>,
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
            self.users.get(&row.user).is_some_and(|u| !u.owner)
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
    fn lineage<'a>(&'a self, mut g: &'a Grant, live: bool) -> Valid<()> {
        let mut seen = BTreeSet::new();
        loop {
            check(!live || !g.revoked, "grant revoked")?;
            check(
                seen.len() < 32
                    && seen.insert(g.subject)
                    && match g.subject {
                        Subject::User(id) => self.users.get(&id).is_some_and(|u| !u.owner),
                        // Membership can change without a new grant. Until delegated
                        // issuance is bound to a membership interval, fail closed.
                        Subject::Team(id) => {
                            self.scopes.contains_key(&id)
                                && g.parent.is_none()
                                && !g.rights.contains(&Right::Delegate)
                        }
                    }
                    && self.scopes.contains_key(&g.scope)
                    && g.rights.contains(&Right::Read),
                "invalid grant, missing read, delegation cycle or depth exceeded",
            )?;
            let Some(parent) = g.parent else {
                return check(
                    self.users.get(&g.issuer).is_some_and(|u| u.owner),
                    "grant must originate with owner",
                );
            };
            let p = self
                .grants
                .get(&parent)
                .ok_or(Invalid("missing parent grant"))?;
            check(
                p.subject == Subject::User(g.issuer)
                    && g.scope == p.scope
                    && p.rights.contains(&Right::Delegate)
                    && g.rights.is_subset(&p.rights),
                "delegation exceeds parent grant",
            )?;
            g = p;
        }
    }
    pub(super) fn validate_access(&self) -> Valid<()> {
        check(
            self.users.is_empty() || self.users.values().filter(|u| u.owner).count() == 1,
            "expected one owner",
        )?;
        for u in self.users.values() {
            label(&u.name)?;
        }
        for s in self.sessions.values() {
            self.check_session(s)?;
        }
        for g in self.grants.values() {
            self.lineage(g, false)?;
        }
        Ok(())
    }
    pub fn check_roster_actor(&self, actor: Option<&Attribution>) -> Valid<()> {
        check(
            actor.is_some_and(|a| {
                a.session.is_none() && self.users.get(&a.user).is_some_and(|u| u.owner)
            }),
            "roster edits require an authenticated owner",
        )
    }

    pub fn check_change(&self, c: &Change) -> Valid<()> {
        match c {
            Change::Roster(edit) => check(
                edit.remove != edit.add
                    && self.scopes.contains_key(&edit.team)
                    && edit.changes().all(|(m, present)| {
                        self.users.get(&m.item).is_some_and(|u| !u.owner)
                            && self.members.contains(&m) != present
                    }),
                "invalid or unchanged subject membership",
            ),
            Change::User(u) => {
                label(&u.name)?;
                check(
                    self.available(u.id)
                        && !u.owner
                        && !u.name.chars().any(char::is_control)
                        && !self.users.values().any(|p| p.name == u.name),
                    "duplicate or invalid user",
                )
            }
            Change::Session(s) if s.closed => check(
                self.sessions.get(&s.id)
                    == Some(&Session {
                        closed: false,
                        ..s.clone()
                    }),
                "invalid session close",
            ),
            Change::Session(s) => {
                check(self.available(s.id), "session id unavailable")?;
                self.check_session(s)
            }
            Change::Grant(g) if g.revoked => check(
                self.grants.get(&g.id)
                    == Some(&Grant {
                        revoked: false,
                        ..g.clone()
                    }),
                "invalid revocation",
            ),
            Change::Grant(g) => {
                if matches!(g.subject, Subject::Team(_)) {
                    check(
                        !g.rights.contains(&Right::Delegate) && g.parent.is_none(),
                        "team grants must be direct and cannot delegate",
                    )?;
                }
                check(self.available(g.id), "grant id unavailable")?;
                self.lineage(g, true)
            }
            _ => Err(Invalid("invalid access change")),
        }
    }
}
impl State {
    pub fn owner(&self) -> Option<&User> {
        self.users().find(|u| u.owner)
    }
    pub fn users(&self) -> impl Iterator<Item = &User> {
        self.facts.users.values()
    }
    pub fn user(&self, id: Id) -> Option<&User> {
        self.facts.users.get(&id)
    }
    /// Effective access includes the owner and live delegation chains only.
    pub(super) fn allowed(&self, id: Id, scope: Id, right: Right) -> bool {
        self.user(id).is_some_and(|user| user.owner)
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
                    owner: u.owner,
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

    pub fn holds(&self, user: Id, g: &Grant) -> bool {
        match g.subject {
            Subject::User(id) => user == id,
            Subject::Team(team) => self.teams.get(&user).is_some_and(|t| t.contains(&team)),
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
        self.facts.lineage(g, true).is_ok()
    }
}
