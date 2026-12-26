//! All decisions run on the same Meros partition as the mutation. Credentials
//! are checked after queueing. No cached scope, role or input implies authority.
use super::*;
use mcbtodo_domain::{
    planning::PlanRequest,
    workspace::{Action, Scope, access::*},
};

impl Resident {
    pub(super) fn actor(&self) -> Option<&Attribution> {
        self.admission.as_ref().map(|a| &a.actor)
    }
    pub(super) fn restricted(&self) -> bool {
        self.admission.as_ref().is_some_and(|a| !a.management)
    }
    pub(super) fn directory(&self) -> Result<Vec<Scope>> {
        let state = self.workspace.current()?;
        if let Some(a) = self.actor()
            && self.restricted()
        {
            let mut one = state
                .scope(a.scope)
                .context("unknown session scope")?
                .clone();
            one.home = None;
            return Ok(vec![one]);
        }
        Ok(state.scope_tree(self.workspace.head().root))
    }
    pub fn handle_as(&mut self, caller: Caller, command: Command) -> Result<Reply> {
        let state = self.workspace.current()?;
        let input = caller.input;
        if input.is_empty() || input.len() > 128 || input.chars().any(char::is_control) {
            return Err(FailureCode::InvalidRequest).context("invalid input label");
        }
        let (mut scope, mut command) = match command {
            Command::Scoped { scope, operation } => (Some(scope), *operation),
            operation => (None, operation),
        };
        let (user, session, manager) = if let Some((id, verifier)) = caller.session {
            let s = state
                .session(id)
                .filter(|s| !s.closed && s.verifier == verifier)
                .context(FailureCode::Authentication)
                .context("invalid or closed session")?;
            if !s.management {
                if scope.is_some_and(|k| k != s.scope) {
                    return Err(FailureCode::PermissionDenied).context("outside session scope");
                }
                scope = Some(s.scope);
            }
            (
                state.user(s.user).context("unknown session user")?,
                Some(id),
                s.management,
            )
        } else {
            (
                state
                    .local_user()
                    .context(FailureCode::Authentication)
                    .context("no local manager binding")?,
                None,
                true,
            )
        };
        // Admission is evaluated anew for every queued command, including
        // identity queries and retries. A stale manager credential fails closed.
        let authority = if manager {
            Some(
                state
                    .management_grant(user.id)
                    .context(FailureCode::Authentication)
                    .context("missing active management grant")?
                    .id,
            )
        } else {
            None
        };
        let home = scope.unwrap_or(self.workspace.head().root);
        state
            .scope(home)
            .context(FailureCode::InvalidRequest)
            .context("unknown scope")?;
        // Normalize before checking *all* existing scope and lineage rules.
        // The same resident processes the cursor check and the mutation.
        let approved = if let Command::AdminAt { base, operation } = command {
            if !matches!(
                operation,
                Admin::Grant { .. } | Admin::Revoke { .. } | Admin::EditRoster(_)
            ) {
                return Err(FailureCode::InvalidRequest)
                    .context("expected a grant, revocation or roster change");
            }
            command = Command::Admin(operation);
            Some(base)
        } else {
            None
        };
        let available = || {
            state
                .available_grants(user.id, home)
                .filter(|g| manager || !g.rights.contains(&Right::Manage))
        };
        if matches!(command, Command::Whoami | Command::Capabilities) {
            let rights = if manager {
                Right::ALL.into_iter().collect()
            } else {
                available().flat_map(|g| g.rights.iter().copied()).collect()
            };
            let identity = Identity {
                cursor: self.workspace.head().clone(),
                user: UserView {
                    id: user.id,
                    name: user.name.clone(),
                    owner: manager,
                },
                session,
                scope: home,
                rights,
            };
            return Ok(if matches!(command, Command::Capabilities) {
                Reply::Capabilities(Box::new(Capabilities {
                    identity,
                    build: env!("CARGO_PKG_VERSION").into(),
                    workspace: WorkspaceKind::SingleRoot,
                    operations: vec![
                        Capability::Board,
                        Capability::Query,
                        Capability::Resolve,
                        Capability::Daily,
                        Capability::Receipt,
                        Capability::Changes,
                        Capability::Plans,
                        Capability::Access,
                    ],
                }))
            } else {
                Reply::Identity(identity)
            });
        }
        // Explicit scope selection has the same meaning for a prepared
        // submission as for a Work command, even with a management ticket.
        if scope.is_some()
            && let Command::Apply(req) = command
        {
            command = Command::Work(req);
        }
        let required = match &command {
            Command::Scoped { .. } => {
                return Err(FailureCode::InvalidRequest).context("cannot nest scope operations");
            }
            Command::Work(_) | Command::Daily { .. } => Right::Write,
            Command::ScopeNotes => Right::Notes,
            Command::Plan {
                request: PlanRequest::Draft { .. } | PlanRequest::DraftFromNotes { .. },
                ..
            } => Right::Draft,
            Command::Plan {
                request:
                    PlanRequest::Revise { .. } | PlanRequest::Apply { .. } | PlanRequest::Undo { .. },
                ..
            } => Right::Decide,
            Command::Admin(Admin::Grant { .. } | Admin::Revoke { .. }) => Right::Delegate,
            Command::Admin(Admin::Grants | Admin::ScopeAccess)
            | Command::Head
            | Command::ScopeMembers
            | Command::Query { .. }
            | Command::Resolve { .. }
            | Command::Board { .. }
            | Command::Week { .. }
            | Command::Environment { .. }
            | Command::Activity { .. }
            | Command::Plan { .. }
            | Command::Scopes { .. }
            | Command::Receipt { .. } => Right::Read,
            Command::Admin(
                Admin::Open { .. }
                | Admin::Close { .. }
                | Admin::Sessions
                | Admin::Users
                | Admin::Roster { .. }
                | Admin::OpenManagement { .. }
                | Admin::EditRoster(_)
                | Admin::AddUser { .. }
                | Admin::Audit { .. },
            ) => {
                if !manager {
                    return Err(FailureCode::PermissionDenied)
                        .context("management credential required");
                }
                Right::Read
            }
            Command::Capabilities | Command::Whoami | Command::AdminAt { .. } => {
                unreachable!("already handled")
            }
            Command::Manage { .. } => {
                if !manager {
                    return Err(FailureCode::PermissionDenied)
                        .context("management credential required");
                }
                Right::Write
            }
            Command::Show
            | Command::Apply(_)
            | Command::Resource { .. }
            | Command::Read { .. }
            | Command::Status
            | Command::Changes { .. } => {
                if !manager || scope.is_some() {
                    return Err(FailureCode::PermissionDenied).context("not a scope operation");
                }
                Right::Read
            }
        };
        let grant = match (&command, authority) {
            // Explicit delegation names one complete path. A manager can
            // choose this instead of issuing an independent organization grant.
            (
                Command::Admin(Admin::Grant {
                    via: Some(id),
                    rights,
                    ..
                }),
                _,
            ) => {
                available()
                    .find(|g| {
                        g.id == *id
                            && g.rights.contains(&Right::Delegate)
                            && rights.is_subset(&g.rights)
                    })
                    .context(FailureCode::PermissionDenied)
                    .context("delegation exceeds current parent grant")?
                    .id
            }
            (_, Some(grant)) => grant,
            (Command::Admin(Admin::Grant { .. }), None) => {
                return Err(FailureCode::PermissionDenied).context("delegation requires --via");
            }
            _ => {
                let via = if let Command::Admin(Admin::Revoke { id }) = &command {
                    state
                        .grant(*id)
                        .filter(|g| {
                            g.parent.is_some()
                                && g.issuer == user.id
                                && g.scope == home
                                && !g.rights.contains(&Right::Manage)
                        })
                        .context(FailureCode::PermissionDenied)
                        .context("only the manager or the issuing delegate may revoke")?
                        .parent
                } else {
                    None
                };
                available()
                    .find(|g| via.is_none_or(|id| id == g.id) && g.rights.contains(&required))
                    .context(FailureCode::PermissionDenied)
                    .with_context(|| format!("permission denied: {required} in scope {home}"))?
                    .id
            }
        };
        let home = match &command {
            Command::Admin(Admin::Close { id }) => {
                state
                    .session(*id)
                    .context(FailureCode::InvalidRequest)
                    .context("unknown session")?
                    .scope
            }
            Command::Admin(Admin::Revoke { id }) => {
                state
                    .grant(*id)
                    .context(FailureCode::InvalidRequest)
                    .context("unknown grant")?
                    .scope
            }
            _ => home,
        };
        if scope.is_some_and(|s| s != home) {
            return Err(FailureCode::PermissionDenied).context("outside selected scope");
        }
        if approved.is_some_and(|base| &base != self.workspace.head()) {
            return Err(FailureCode::Conflict).context("工作区已更新，请重新核对授权");
        }
        self.admission = Some(Admission {
            actor: Attribution {
                user: user.id,
                session,
                scope: home,
                grant: Some(grant),
                input,
            },
            management: manager,
        });
        let result = self.dispatch(scope, command);
        self.admission = None;
        let mut reply = result?;
        if !manager && let Reply::Receipt(r) = &mut reply {
            // Lookup and replay both verified ownership before reaching here.
            // Never perform a fallible check after a fresh commit.
            self.workspace.restrict_unlocks(r, home);
        }
        Ok(reply)
    }

    pub(super) fn admin(&mut self, op: Admin) -> Result<Reply> {
        let a = self.actor().context("required caller")?;
        let manager = !self.restricted();
        let state = self.workspace.current()?;
        let visible = |g: &Grant| {
            g.scope == a.scope
                && !g.rights.contains(&Right::Manage)
                && (state.holds(a.user, g) || (g.parent.is_some() && g.issuer == a.user))
        };
        let change = match op {
            Admin::ScopeAccess => {
                let users = if manager {
                    state.users().map(|u| state.view_user(u)).collect()
                } else {
                    vec![]
                };
                let grants: Vec<_> = state
                    .grants()
                    .filter(|g| g.scope == a.scope && (manager || visible(g)) && state.active(g))
                    .cloned()
                    .collect();
                let mut rosters = std::collections::BTreeMap::new();
                if manager {
                    for g in &grants {
                        if let Subject::Team(team) = g.subject {
                            rosters
                                .entry(team)
                                .or_insert_with(|| state.roster(team).collect());
                        }
                    }
                }
                return Ok(Reply::ScopeAccess(Box::new(ScopeAccess {
                    rosters,
                    cursor: self.workspace.head().clone(),
                    scope: a.scope,
                    users,
                    grants,
                })));
            }
            Admin::AddUser { name } => Change::User(User {
                id: Id::new_v4(),
                name: name.trim().to_owned(),
            }),
            Admin::Sessions => {
                return Ok(Reply::Sessions(
                    state.sessions().map(Session::info).collect(),
                ));
            }
            Admin::Users => {
                return Ok(Reply::Users(
                    state.users().map(|u| state.view_user(u)).collect(),
                ));
            }
            Admin::Grants => {
                return Ok(Reply::Grants(
                    state
                        .grants()
                        .filter(|g| manager || (visible(g) && state.active(g)))
                        .cloned()
                        .collect(),
                ));
            }
            Admin::Audit { after, limit } => {
                return Ok(Reply::Audit(self.workspace.audit(after, limit)?));
            }
            Admin::Open { id, user, verifier } => Change::Session(Session {
                id,
                user,
                verifier,
                scope: a.scope,
                closed: false,
                management: false,
            }),
            Admin::OpenManagement { id, user, verifier } => {
                ensure!(
                    state.is_manager(user) && a.scope == self.workspace.head().root,
                    "management tickets require a root manager and root scope"
                );
                Change::Session(Session {
                    id,
                    user,
                    verifier,
                    scope: a.scope,
                    closed: false,
                    management: true,
                })
            }
            Admin::Close { id } => {
                let mut s = state.session(id).context("unknown session")?.clone();
                if s.closed {
                    return Ok(Reply::Session(s.info()));
                }
                s.closed = true;
                Change::Session(s)
            }
            Admin::Roster { team } => {
                ensure!(state.scope(team).is_some(), "unknown team scope");
                return Ok(Reply::Roster(state.roster(team).collect()));
            }

            Admin::EditRoster(edit) => {
                ensure!(edit.session.is_none(), "issue a separate management ticket");
                Change::Roster(edit)
            }
            Admin::Grant {
                subject,
                rights,
                via,
            } => Change::Grant(Grant {
                id: Id::new_v4(),
                issuer: a.user,
                subject,
                scope: a.scope,
                rights,
                parent: via,
                revoked: false,
            }),
            Admin::Revoke { id } => {
                let mut g = state.grant(id).context("unknown grant")?.clone();
                if g.revoked {
                    return Ok(Reply::Grant(g));
                }
                g.revoked = true;
                Change::Grant(g)
            }
        };
        let receipt = self.submit(&Request {
            request_id: Id::new_v4(),
            base: self.workspace.head().clone(),
            actions: vec![Action::Access {
                change: Box::new(change.clone()),
            }],
        })?;
        Ok(match change {
            Change::Roster(_) => Reply::Receipt(receipt),
            Change::User(u) => Reply::User(self.workspace.current()?.view_user(&u)),
            Change::Session(s) => Reply::Session(s.info()),
            Change::Grant(g) => Reply::Grant(g),
            _ => unreachable!(),
        })
    }
}
