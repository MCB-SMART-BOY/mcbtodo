//! Snapshot-bound grant reviews. Grant operations have no client request key.
//! After a lost reply, inspect a fresh snapshot and reconcile the visible
//! rights with the user. A missing grant can also mean lost visibility.
use crate::{Capability, ClientError, Cursor, GrantId, Right, ScopeId, Session, UserId};
use mcbtodo_domain::workspace::{
    access::{self, Admin},
    service::{Command, Reply},
};
use mcbtodo_protocol::workspace::ExchangeError;
use std::collections::BTreeSet;

/// Directory entry visible to authenticated managers.
#[derive(Clone)]
pub struct AccessUser(access::UserView);
impl AccessUser {
    pub fn id(&self) -> UserId {
        UserId(self.0.id)
    }
    pub fn name(&self) -> &str {
        &self.0.name
    }
    /// Root management entitlement, independent of any particular ticket.
    pub fn is_owner(&self) -> bool {
        self.0.owner
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantSubject {
    User(UserId),
    Team(ScopeId),
}

/// A single grant within one scope and delegation lineage.
#[derive(Clone)]
pub struct Grant {
    id: GrantId,
    issuer: UserId,
    subject: GrantSubject,
    scope: ScopeId,
    rights: Vec<Right>,
    via: Option<GrantId>,
    revoked: bool,
}
impl Grant {
    fn from_reply(g: access::Grant) -> Self {
        Self {
            id: GrantId(g.id),
            issuer: UserId(g.issuer),
            subject: match g.subject {
                access::Subject::User(id) => GrantSubject::User(UserId(id)),
                access::Subject::Team(id) => GrantSubject::Team(ScopeId(id)),
            },
            scope: ScopeId(g.scope),
            rights: g.rights.into_iter().map(Right::from_domain).collect(),
            via: g.parent.map(GrantId),
            revoked: g.revoked,
        }
    }
    pub fn id(&self) -> GrantId {
        self.id
    }
    pub fn issuer(&self) -> UserId {
        self.issuer
    }
    pub fn subject(&self) -> GrantSubject {
        self.subject
    }
    pub fn scope(&self) -> ScopeId {
        self.scope
    }
    pub fn rights(&self) -> &[Right] {
        &self.rights
    }
    pub fn via(&self) -> Option<GrantId> {
        self.via
    }
    pub fn revoked(&self) -> bool {
        self.revoked
    }
}

/// The visible active grants and directory at one cursor.
#[derive(Clone)]
pub struct AccessSnapshot {
    manager: bool,
    held_teams: BTreeSet<ScopeId>,
    cursor: Cursor,
    users: Vec<AccessUser>,
    grants: Vec<Grant>,
}
impl AccessSnapshot {
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    pub fn users(&self) -> &[AccessUser] {
        &self.users
    }
    pub fn grants(&self) -> &[Grant] {
        &self.grants
    }

    fn reviewed_rights(&self, rights: &[Right]) -> Result<Vec<Right>, ClientError> {
        let root = self.cursor.scope().0 == self.cursor.root().0;
        let set = access::Right::ALL
            .into_iter()
            .filter(|r| rights.contains(&Right::from_domain(*r)))
            .collect();
        if !access::Right::valid_set(&set, root) {
            return Err(ClientError::InvalidRequest);
        }
        if !self.manager && set.contains(&access::Right::Manage) {
            return Err(ClientError::PermissionDenied);
        }
        Ok(set.into_iter().map(Right::from_domain).collect())
    }

    fn give(
        &self,
        user: UserId,
        rights: &[Right],
        via: Option<GrantId>,
    ) -> Result<GrantReview, ClientError> {
        let ctx = self.cursor.context;
        if user == ctx.user || (self.manager && !self.users.iter().any(|u| u.id() == user)) {
            return Err(ClientError::InvalidRequest);
        }
        let rights = self.reviewed_rights(rights)?;
        if (!self.manager || via.is_some())
            && !self.grants.iter().any(|g| {
                Some(g.id) == via
                    && match g.subject {
                        GrantSubject::User(id) => id == ctx.user,
                        GrantSubject::Team(id) => !self.manager || self.held_teams.contains(&id),
                    }
                    && g.rights.contains(&Right::Delegate)
                    && rights.iter().all(|r| g.rights.contains(r))
            })
        {
            // Never combine partial authorizations from separate parents.
            return Err(ClientError::PermissionDenied);
        }
        Ok(GrantReview {
            cursor: self.cursor.clone(),
            issuer: ctx.user,
            subject: GrantSubject::User(user),
            rights,
            via,
            revoking: None,
        })
    }

    fn revoke(&self, id: GrantId) -> Result<GrantReview, ClientError> {
        let g = self
            .grants
            .iter()
            .find(|g| g.id == id)
            .ok_or(ClientError::InvalidRequest)?;
        let ctx = self.cursor.context;
        if !self.manager && (g.via.is_none() || g.issuer != ctx.user) {
            return Err(ClientError::PermissionDenied);
        }
        Ok(GrantReview {
            cursor: self.cursor.clone(),
            issuer: g.issuer,
            subject: g.subject,
            rights: g.rights.clone(),
            via: g.via,
            revoking: Some(g.id),
        })
    }
}

/// A local review bound to the observed scope, session and full cursor.
/// The service validates credentials, lineage and the cursor again on dispatch.
#[derive(Clone)]
pub struct GrantReview {
    cursor: Cursor,
    issuer: UserId,
    subject: GrantSubject,
    rights: Vec<Right>,
    via: Option<GrantId>,
    revoking: Option<GrantId>,
}
impl GrantReview {
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    pub fn issuer(&self) -> UserId {
        self.issuer
    }
    pub fn subject(&self) -> GrantSubject {
        self.subject
    }
    pub fn rights(&self) -> &[Right] {
        &self.rights
    }
    pub fn via(&self) -> Option<GrantId> {
        self.via
    }
    pub fn revoking(&self) -> Option<GrantId> {
        self.revoking
    }

    fn command(&self) -> Command {
        let operation = match self.revoking {
            Some(id) => Admin::Revoke { id: id.0 },
            None => Admin::Grant {
                subject: match self.subject {
                    GrantSubject::User(user) => access::Subject::User(user.0),
                    GrantSubject::Team(team) => access::Subject::Team(team.0),
                },
                rights: access::Right::ALL
                    .into_iter()
                    .filter(|r| self.rights.contains(&Right::from_domain(*r)))
                    .collect(),
                via: self.via.map(|id| id.0),
            },
        };
        Command::AdminAt {
            base: self.cursor.raw.clone(),
            operation,
        }
    }

    fn matches(&self, g: &Grant) -> bool {
        !g.id.0.is_nil()
            && g.scope == self.cursor.scope()
            && g.issuer == self.issuer
            && g.subject == self.subject
            && g.rights == self.rights
            && g.via == self.via
            && self.revoking == g.revoked.then_some(g.id)
    }
}

/// Grants have no client-selected receipt key. On an unknown outcome, read
/// [Session::scope_access] again and let the user reconcile the visible facts.
#[non_exhaustive]
#[must_use]
pub enum GrantOutcome {
    NotSent(ClientError),
    Rejected(ClientError),
    Acknowledged(Grant),
    OutcomeUnknown(ClientError),
}

impl Session {
    /// Return only current readers in this exact scope. Execution roles do
    /// not grant access, and the server checks grants again for every write.
    pub fn scope_members(&self) -> Result<Vec<access::ScopeMember>, ClientError> {
        let Reply::ScopeMembers {
            cursor,
            scope,
            members,
        } = self.read(Command::ScopeMembers)?
        else {
            return Err(ClientError::InvalidResponse);
        };
        self.cursor(cursor, None)?;
        let mut ids = BTreeSet::new();
        if scope != self.scope().0
            || members.iter().any(|m| {
                m.id.is_nil()
                    // A directory reports eligibility. An ordinary ticket remains
                    // ordinary when its user acquires root management rights.
                    || (m.id == self.context.user.0
                        && self.client.capabilities().identity().is_owner() && !m.owner)
                    || !ids.insert(m.id)
                    || m.name.trim().is_empty()
                    || m.name.chars().any(char::is_control)
                    || m.name.len() > 4096
                    || m.owner && !(m.can_execute && m.can_review)
            })
            || !members.iter().any(|m| m.owner)
            || !ids.contains(&self.context.user.0)
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(members)
    }

    /// Observe active grants in this scope. Ordinary callers see only grants
    /// received or issued by them. The service requires current read access.
    pub fn scope_access(&self) -> Result<AccessSnapshot, ClientError> {
        self.decode_scope_access(self.fetch_scope_access()?)
    }

    pub(crate) fn fetch_scope_access(&self) -> Result<access::ScopeAccess, ClientError> {
        if !self.client.capabilities().supports(Capability::Access) {
            return Err(ClientError::Incompatible);
        }
        let Reply::ScopeAccess(s) = self.read(Command::Admin(Admin::ScopeAccess))? else {
            return Err(ClientError::InvalidResponse);
        };
        Ok(*s)
    }

    pub(crate) fn decode_scope_access(
        &self,
        s: access::ScopeAccess,
    ) -> Result<AccessSnapshot, ClientError> {
        let cursor = self.cursor(s.cursor, None)?;
        let ordinary = !self.client.capabilities().identity().is_owner();
        let caller = self.context.user.0;
        let mut ids = BTreeSet::new();
        if s.scope != self.scope().0
            || (ordinary && (!s.users.is_empty() || !s.rosters.is_empty()))
            || s.grants.iter().any(|g| {
                g.scope != s.scope
                    || g.revoked
                    || g.id.is_nil()
                    || !ids.insert(g.id)
                    || !access::Right::valid_set(&g.rights, g.scope == cursor.root().0)
                    || (ordinary && g.rights.contains(&access::Right::Manage))
                    || match g.subject {
                        access::Subject::User(user) => {
                            ordinary && user != caller && (g.parent.is_none() || g.issuer != caller)
                        }
                        access::Subject::Team(team) => {
                            team.is_nil()
                                || (!ordinary && !s.rosters.contains_key(&team))
                                || g.parent.is_some()
                        }
                    }
            })
        {
            return Err(ClientError::InvalidResponse);
        }
        Ok(AccessSnapshot {
            manager: !ordinary,
            held_teams: s
                .rosters
                .into_iter()
                .filter_map(|(id, members)| members.contains(&caller).then_some(ScopeId(id)))
                .collect(),
            cursor,
            users: s.users.into_iter().map(AccessUser).collect(),
            grants: s.grants.into_iter().map(Grant::from_reply).collect(),
        })
    }

    /// Prepare without sending. Delegation requires one held parent covering
    /// every requested right. Manage also requires a management credential.
    pub fn review_grant(
        &self,
        observed: &AccessSnapshot,
        user: UserId,
        rights: impl IntoIterator<Item = Right>,
        via: Option<GrantId>,
    ) -> Result<GrantReview, ClientError> {
        self.check(observed.cursor())?;
        observed.give(user, &rights.into_iter().collect::<Vec<_>>(), via)
    }

    /// Review one direct team grant against the same workspace cursor.
    pub fn review_team_grant(
        &self,
        observed: &AccessSnapshot,
        team: ScopeId,
        rights: impl IntoIterator<Item = Right>,
    ) -> Result<GrantReview, ClientError> {
        self.check(observed.cursor())?;
        if !self.client.capabilities().identity().is_owner() {
            return Err(ClientError::PermissionDenied);
        }
        if team.0.is_nil() {
            return Err(ClientError::InvalidRequest);
        }
        Ok(GrantReview {
            cursor: observed.cursor.clone(),
            issuer: self.context.user,
            subject: GrantSubject::Team(team),
            rights: observed.reviewed_rights(&rights.into_iter().collect::<Vec<_>>())?,
            via: None,
            revoking: None,
        })
    }

    pub fn review_revoke(
        &self,
        observed: &AccessSnapshot,
        id: GrantId,
    ) -> Result<GrantReview, ClientError> {
        self.check(observed.cursor())?;
        observed.revoke(id)
    }

    /// Send one reviewed edit. Do not automatically retry a disconnected write.
    pub fn confirm_grant(&self, review: &GrantReview) -> GrantOutcome {
        use GrantOutcome::*;
        if let Err(e) = self.check(review.cursor()) {
            return NotSent(e);
        }
        if !self.client.capabilities().supports(Capability::Access) {
            return NotSent(ClientError::Incompatible);
        }
        match self.exchange(review.command()) {
            Err(ExchangeError::NotSent(e)) => NotSent(ClientError::protocol(e)),
            Err(ExchangeError::Rejected(failure)) => Rejected(ClientError::code(failure.code)),
            Err(ExchangeError::Unknown(e)) => OutcomeUnknown(ClientError::protocol(e)),
            Ok(Reply::Grant(g)) => {
                let grant = Grant::from_reply(g);
                if review.matches(&grant) {
                    Acknowledged(grant)
                } else {
                    OutcomeUnknown(ClientError::InvalidResponse)
                }
            }
            _ => OutcomeUnknown(ClientError::InvalidResponse),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EpochId, RootId, SessionId, session::Context};
    use mcbtodo_domain::{Id, workspace};

    fn snapshot() -> AccessSnapshot {
        let context = Context {
            root: RootId(Id::new_v4()),
            epoch: EpochId(Id::new_v4()),
            user: UserId(Id::new_v4()),
            session: Some(SessionId(Id::new_v4())),
            scope: ScopeId(Id::new_v4()),
        };
        let raw = workspace::Cursor {
            root: context.root.0,
            epoch: context.epoch.0,
            seq: 10,
            digest: "visible".into(),
        };
        let owner = UserId(Id::new_v4());
        let grant = |right| Grant {
            id: GrantId(Id::new_v4()),
            issuer: owner,
            subject: GrantSubject::User(context.user),
            scope: context.scope,
            rights: vec![Right::Read, right],
            via: None,
            revoked: false,
        };
        AccessSnapshot {
            manager: false,
            held_teams: BTreeSet::new(),
            cursor: Cursor {
                raw,
                context,
                zone: None,
            },
            users: vec![],
            grants: vec![grant(Right::Delegate), grant(Right::Write)],
        }
    }

    #[test]
    fn management_review_requires_root_mode_and_one_held_parent() {
        let mut access = snapshot();
        let target = UserId(Id::new_v4());
        access.manager = true;
        access.users.push(AccessUser(access::UserView {
            id: target.0,
            name: "peer".into(),
            owner: true,
        }));
        assert!(access.give(target, &[Right::Manage], None).is_err());
        access.cursor.context.scope = ScopeId(access.cursor.root().0);
        assert!(
            access
                .give(target, &[Right::Read, Right::Manage], None)
                .is_err()
        );
        assert!(access.give(target, &[Right::Read], None).is_ok());
        let direct = access.give(target, &[Right::Manage], None).unwrap();
        assert!(direct.via().is_none());

        let team = ScopeId(Id::new_v4());
        let via = Some(access.grants[0].id);
        access.grants[0].scope = access.cursor.scope();
        access.grants[0].subject = GrantSubject::Team(team);
        access.grants[0].rights = vec![Right::Manage, Right::Delegate];
        assert!(access.give(target, &[Right::Manage], via).is_err());
        access.held_teams.insert(team);
        assert_eq!(
            access.give(target, &[Right::Manage], via).unwrap().via(),
            via
        );
        access.manager = false;
        assert!(matches!(
            access.give(target, &[Right::Manage], via),
            Err(ClientError::PermissionDenied)
        ));
    }

    #[test]
    fn a_team_can_supply_one_complete_parent() {
        let mut access = snapshot();
        access.grants[0].subject = GrantSubject::Team(access.cursor.scope());
        let via = Some(access.grants[0].id());
        let target = UserId(Id::new_v4());
        assert!(access.give(target, &[Right::Read], via).is_ok());
        assert!(
            access
                .give(target, &[Right::Read, Right::Write], via)
                .is_err()
        );
    }

    #[test]
    fn a_delegation_requires_one_complete_visible_parent() {
        let access = snapshot();
        let target = UserId(Id::new_v4());
        let parent = access.grants()[0].id();
        for via in [None, Some(parent), Some(access.grants()[1].id())] {
            assert!(matches!(
                access.give(target, &[Right::Read, Right::Write], via),
                Err(ClientError::PermissionDenied)
            ));
        }
        let review = access.give(target, &[Right::Read], Some(parent)).unwrap();
        assert_eq!(review.cursor(), access.cursor());
        assert_eq!(review.via(), Some(parent));
        assert!(matches!(
            access.revoke(parent),
            Err(ClientError::PermissionDenied)
        ));
    }

    #[test]
    fn acknowledgement_must_match_the_exact_reviewed_grant() {
        let mut access = snapshot();
        let target = UserId(Id::new_v4());
        let mut issued = Grant {
            id: GrantId(Id::new_v4()),
            issuer: access.cursor.context.user,
            subject: GrantSubject::User(target),
            scope: access.cursor.scope(),
            rights: vec![Right::Read],
            via: Some(access.grants()[0].id()),
            revoked: false,
        };
        let grant = access.give(target, &issued.rights, issued.via).unwrap();
        assert!(grant.matches(&issued));
        access.grants.push(issued.clone());
        let revoke = access.revoke(issued.id).unwrap();
        assert!(!revoke.matches(&issued));
        issued.revoked = true;
        assert!(revoke.matches(&issued));
        assert!(!grant.matches(&issued));
        issued.id = GrantId(Id::new_v4());
        assert!(!revoke.matches(&issued));
        issued.revoked = false;
        issued.via = None;
        assert!(!grant.matches(&issued));
    }
}
