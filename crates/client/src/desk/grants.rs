//! One observed grant set, reviewed and committed against the same cursor.
//! Local agent preferences are never an input to this shared authority.
use super::{Desk, Id, Right};
use crate::{GrantId, GrantOutcome, UserId, workspace::Subject};
use anyhow::{Result, ensure};
pub use mcbtodo_domain::workspace::access::ScopeAccess;
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub enum GrantEdit {
    Give { user: Id, rights: BTreeSet<Right> },
    Revoke(Id),
}

impl Desk {
    /// Minimal directory of users with effective read access to this scope.
    pub fn scope_members(&self) -> Result<Vec<crate::ScopeMember>> {
        Ok(self.sdk_session()?.scope_members()?)
    }

    pub fn scope_access(&self) -> Result<ScopeAccess> {
        let session = self.sdk_session()?;
        let snapshot = session.fetch_scope_access()?;
        session.decode_scope_access(snapshot.clone())?;
        Ok(snapshot)
    }

    /// Confirm the reviewed grant exactly once. Acknowledge independently of
    /// any subsequent access-list read. On uncertainty reload and check the
    /// new grant set before making another decision.
    pub fn update_scope_access(
        &self,
        observed: &ScopeAccess,
        edit: GrantEdit,
    ) -> Result<GrantOutcome> {
        ensure!(
            self.is_owner() && observed.scope == self.scope,
            "需要本范围的管理凭据"
        );
        let session = self.sdk_session()?;
        let snapshot = session.decode_scope_access(observed.clone())?;
        let review = match edit {
            GrantEdit::Give { user, rights } => {
                ensure!(
                    user != self.user_id() && observed.users.iter().any(|u| u.id == user),
                    "请选择已存在的其他成员"
                );
                ensure!(
                    Right::valid_set(&rights, observed.scope == observed.cursor.root),
                    "普通授权须包含查看工作。管理授权仅限根范围，可另加委托权"
                );
                ensure!(
                    !observed
                        .grants
                        .iter()
                        .any(|g| g.subject == Subject::User(user)
                            && g.issuer == self.user_id()
                            && g.parent.is_none()
                            && rights.is_subset(&g.rights)),
                    "已有直接授权覆盖这些权限"
                );
                session.review_grant(
                    &snapshot,
                    UserId(user),
                    rights.into_iter().map(crate::Right::from_domain),
                    None,
                )?
            }
            GrantEdit::Revoke(id) => {
                ensure!(observed.grants.iter().any(|g| g.id == id), "授权已失效");
                session.review_revoke(&snapshot, GrantId(id))?
            }
        };
        Ok(session.confirm_grant(&review))
    }
}

fn check_roster(observed: &ScopeAccess, team: Id, members: &[Id]) -> Result<()> {
    let users: BTreeSet<_> = observed.users.iter().map(|u| u.id).collect();
    let roster: BTreeSet<_> = members.iter().copied().collect();
    ensure!(
        members.len() == roster.len()
            && roster.is_subset(&users)
            && observed.rosters.get(&team).is_none_or(|ids| ids == &roster),
        "团队名册与授权列表不一致，请刷新后重新核对"
    );
    Ok(())
}

impl Desk {
    fn team_session(&self, observed: &ScopeAccess, team: Id) -> Result<crate::Session> {
        ensure!(
            self.is_owner() && observed.scope == self.scope && !team.is_nil(),
            "需要当前范围的管理凭据和有效团队"
        );
        self.sdk_session()
    }

    /// Read direct members and every active grant to this team across scopes.
    /// The final identity read pins both results to the original review.
    pub fn team_access_at(
        &self,
        observed: &ScopeAccess,
        team: Id,
    ) -> Result<(Vec<Id>, Vec<crate::workspace::Grant>)> {
        let session = self.team_session(observed, team)?;
        session.decode_scope_access(observed.clone())?;
        let mut workspace = session.workspace();
        let members = workspace.roster(team)?;
        let grants: Vec<_> = workspace
            .grants()?
            .into_iter()
            .filter(|g| !g.revoked && g.subject == Subject::Team(team))
            .collect();
        let identity = workspace.whoami()?;
        ensure!(
            identity.user.owner && identity.cursor == observed.cursor,
            "工作区已更新，请刷新后重新核对团队授权"
        );
        check_roster(observed, team, &members)?;
        // Team grants are always direct. A delegated path can be inactive
        // without a revoked flag and must never be shown as a team grant.
        ensure!(
            grants.iter().all(|g| g.parent.is_none()
                && Right::valid_set(&g.rights, g.scope == observed.cursor.root)),
            crate::ClientError::InvalidResponse
        );
        Ok((members, grants))
    }

    /// Grant the selected scope to all present and future direct members.
    pub fn grant_team_at(
        &self,
        observed: &ScopeAccess,
        team: Id,
        rights: BTreeSet<Right>,
    ) -> Result<GrantOutcome> {
        let session = self.team_session(observed, team)?;
        let snapshot = session.decode_scope_access(observed.clone())?;
        ensure!(
            !observed
                .grants
                .iter()
                .any(|g| g.subject == Subject::Team(team)
                    && g.issuer == self.user_id()
                    && rights.is_subset(&g.rights)),
            "已有团队授权覆盖这些权限"
        );
        let review = session.review_team_grant(
            &snapshot,
            crate::ScopeId(team),
            rights.into_iter().map(crate::Right::from_domain),
        )?;
        Ok(session.confirm_grant(&review))
    }

    /// Add, remove or replace a direct member atomically. Never retry with
    /// an unbound Admin command, including on IPC 9 services predating this
    /// operation. A lost reply must be reconciled against a new review.
    pub fn edit_team_at(
        &self,
        observed: &ScopeAccess,
        team: Id,
        remove: Option<Id>,
        add: Option<Id>,
    ) -> Result<()> {
        use crate::ClientError;
        use mcbtodo_domain::workspace::{
            access::{Admin, Effect, RosterEdit},
            service::{Command, Reply},
        };
        use mcbtodo_protocol::workspace::ExchangeError;
        let session = self.team_session(observed, team)?;
        session.decode_scope_access(observed.clone())?;
        ensure!(
            remove != add
                && remove
                    .into_iter()
                    .chain(add)
                    .all(|id| observed.users.iter().any(|u| u.id == id)),
            "请选择不同的已有账号"
        );
        let edit = RosterEdit {
            team,
            remove,
            add,
            session: None,
        };
        let base = &observed.cursor;
        match session.exchange(Command::AdminAt {
            base: base.clone(),
            operation: Admin::EditRoster(edit),
        }) {
            Ok(Reply::Receipt(r))
                if r.effect == Some(Effect::Roster(edit))
                    && r.actor.as_ref().is_some_and(|a| {
                        a.user == self.user_id()
                            && a.session == self.session_id()
                            && a.scope == self.scope
                    })
                    && r.cursor.root == base.root
                    && r.cursor.epoch == base.epoch
                    && Some(r.cursor.seq) == base.seq.checked_add(1) =>
            {
                Ok(())
            }
            Err(ExchangeError::NotSent(e)) => Err(ClientError::protocol(e).into()),
            Err(ExchangeError::Rejected(failure)) => match ClientError::code(failure.code) {
                ClientError::InvalidRequest => anyhow::bail!(
                    "核心拒绝名册变更。核心 0.10.0 不支持核对版本后变更名册，请升级核心或核对名单后使用 mcbtodo team 命令"
                ),
                ClientError::Conflict => anyhow::bail!("工作区已更新，请重新核对团队授权"),
                e => Err(e.into()),
            },
            _ => anyhow::bail!("名册变更结果未知，未重新提交，请核对名册和审计记录"),
        }
    }
}

impl Desk {
    fn reviewed_owner(&self, observed: &ScopeAccess) -> Result<crate::Session> {
        ensure!(
            self.is_owner() && self.session_id().is_none() && observed.scope == self.scope,
            "请使用当前范围的本地库主窗口"
        );
        let session = self.sdk_session()?;
        let mut workspace = session.workspace();
        let identity = workspace.whoami()?;
        ensure!(
            identity.user.owner
                && identity.session.is_none()
                && identity.cursor == observed.cursor
                && session.fetch_scope_access()? == *observed,
            "授权列表已变化，请刷新后重新核对"
        );
        Ok(session)
    }

    /// Creating a workspace identity grants no access, even to the selected scope.
    pub fn add_workspace_member(&self, observed: &ScopeAccess, name: &str) -> Result<Id> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && name.len() <= 4096 && !name.chars().any(char::is_control),
            "请输入有效的账号名称，最多 4096 字节"
        );
        ensure!(
            !observed.users.iter().any(|u| u.name == name),
            "此账号名称已存在"
        );
        let account = self
            .reviewed_owner(observed)?
            .workspace()
            .add_user(name.to_owned())?;
        ensure!(!account.owner && account.name == name, "请刷新并核对新账号");
        Ok(account.id)
    }
}

#[cfg(target_os = "linux")]
pub(in crate::desk) use member_windows::WindowLogin;
#[cfg(target_os = "linux")]
pub use member_windows::WindowOwner;

#[cfg(target_os = "linux")]
mod member_windows {
    use super::*;
    use crate::desk::Frontend;
    use crate::workspace::{Cursor, Identity, SessionInfo};
    use anyhow::Context;
    use mcbtodo_protocol::workspace::Access;
    use std::sync::Arc;
    use std::{
        path::{Path, PathBuf},
        process::{Command, Stdio},
    };

    #[cfg(all(feature = "host", feature = "native-agent"))]
    mod lease;

    const EXPECTED_LOGIN: &str = "MCB_DESKTOP_EXPECTED_MEMBER";

    /// Proof that this particular window began as the authenticated local
    /// owner. There is no serialized form, no password and no transferable key.
    #[derive(Clone)]
    pub struct WindowOwner {
        anchor: Arc<()>,
        root: Id,
        epoch: Id,
        user: Id,
        scope: Id,
    }

    #[derive(Default, Clone)]
    pub(in crate::desk) struct WindowLogin {
        anchor: Arc<()>,
        pub(in crate::desk) ticket: Option<PathBuf>,
        temporary: Option<Arc<SessionGuard>>,
    }

    impl std::fmt::Debug for WindowLogin {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("WindowLogin").finish_non_exhaustive()
        }
    }

    impl WindowLogin {
        pub(in crate::desk) fn independent(&self) -> Self {
            // The same member may open another view, but the new window
            // cannot reuse the original window's return-to-owner capability.
            Self {
                anchor: Arc::new(()),
                ticket: self.ticket.clone(),
                temporary: self.temporary.clone(),
            }
        }
    }

    fn validate_login(base: &Cursor, identity: &Identity) -> Result<Id> {
        let session = identity.session.context("需要独立的成员会话")?;
        ensure!(
            !session.is_nil()
                && !identity.user.owner
                && !identity.user.id.is_nil()
                && !identity.scope.is_nil()
                && identity.cursor.root == base.root
                && identity.cursor.epoch == base.epoch
                && identity.rights.contains(&Right::Read),
            "需要当前库、当前世代且有查看权限的成员凭证"
        );
        Ok(session)
    }

    // Only public identifiers cross this boundary. The child must still
    // authenticate independently with the SDK and verify this binding.
    fn binding(
        base: &Cursor,
        user: Id,
        session: Id,
        scope: Id,
        rights: &BTreeSet<Right>,
    ) -> String {
        let rights = rights
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{}:{}:{user}:{session}:{scope}:{rights}",
            base.root, base.epoch
        )
    }

    fn authorized(observed: &ScopeAccess, user: Id) -> bool {
        observed.users.iter().any(|u| u.id == user)
            && observed.grants.iter().any(|g| {
                g.scope == observed.scope
                    && observed.covers_user(g, user)
                    && !g.revoked
                    && g.rights.contains(&Right::Read)
            })
    }

    fn member_path(state: &Path, id: Id, temporary: bool) -> PathBuf {
        if temporary {
            state.join(format!(".member-temporary-{id}"))
        } else {
            state.join(format!(".member-session-{id}"))
        }
    }

    struct SessionGuard {
        owner: Option<crate::Session>,
        id: Id,
        file: Option<tempfile::TempPath>,
        #[cfg(all(feature = "host", feature = "native-agent"))]
        workers: std::sync::Mutex<Option<std::io::PipeWriter>>,
    }

    impl SessionGuard {
        fn path(&self) -> Result<&Path> {
            self.file.as_deref().context("缺少成员登录文件")
        }

        fn persist(mut self) -> Result<(Id, PathBuf)> {
            // The ticket itself was synced by Workspace::open_session. Sync
            // its final directory entry before giving up cleanup responsibility.
            let file = self.file.take().context("缺少成员登录文件")?;
            std::fs::File::open(file.parent().context("缺少登录目录")?)?.sync_all()?;
            let path = file
                .keep()
                .map_err(|_| anyhow::anyhow!("无法保存成员登录文件"))?;
            self.owner = None;
            Ok((self.id, path))
        }
    }

    impl Drop for SessionGuard {
        fn drop(&mut self) {
            // The file is removed even if the service is offline. Owners can
            // independently revoke an orphan through the scope's session list.
            if let Some(owner) = &self.owner {
                let _ = owner.workspace().close_session(self.id);
            }
            if let Some(file) = &mut self.file
                && !Access::from_file(file, "sdk").is_ok_and(|a| a.session_id() == Some(self.id))
            {
                // Never unlink a replacement credential from another session.
                file.disable_cleanup(true);
            }
        }
    }

    impl Desk {
        fn member_state(&self) -> Result<PathBuf> {
            let paths = self.paths.as_ref().context("缺少本地工作区路径")?;
            paths.prepare_state()?;
            let state = paths.state_dir().canonicalize()?;
            ensure!(
                state.starts_with(paths.home_dir().canonicalize()?)
                    && !state.starts_with(self.root.canonicalize()?),
                "会话须保存在当前用户的私有状态目录"
            );
            Ok(state)
        }

        /// Keep in the original UI only. Independent member views have a
        /// different anchor and cannot mint or accept this capability.
        pub fn window_owner(&self) -> Option<WindowOwner> {
            if !self.frontend.can_switch_account()
                || !self.is_owner()
                || self.session_id().is_some()
            {
                return None;
            }
            self.sdk_session().ok()?;
            Some(WindowOwner {
                anchor: Arc::clone(&self.login.anchor),
                root: self.view.cursor.root,
                epoch: self.view.cursor.epoch,
                user: self.user_id(),
                scope: self.scope,
            })
        }

        fn switched_projection(
            &self,
            scope: Id,
            login: WindowLogin,
            (access, sdk, identity): (Access, crate::Client, Identity),
        ) -> Result<Self> {
            ensure!(
                self.frontend.can_switch_account()
                    && self.view.cursor.root == identity.cursor.root
                    && self.view.cursor.epoch == identity.cursor.epoch,
                "原工作区已变化，请重新打开"
            );
            let paths = self.paths.as_ref().context("缺少本地工作区路径")?;
            let mut selected = Self::load_projection(
                paths,
                self.zone,
                self.date,
                Some(scope),
                self.frontend,
                access,
                (sdk, identity),
            )?;
            selected.login = login;
            #[cfg(feature = "host")]
            {
                selected.service = self.service.clone();
            }
            Ok(selected)
        }

        /// Reauthenticate the original owner even if the current member was
        /// revoked. A closed member credential is not used to open this view.
        pub fn switch_owner(&self, owner: &WindowOwner) -> Result<Self> {
            ensure!(
                Arc::ptr_eq(&self.login.anchor, &owner.anchor)
                    && self.frontend.can_switch_account()
                    && self.view.cursor.root == owner.root
                    && self.view.cursor.epoch == owner.epoch,
                "仅原库主窗口可返回本机账号"
            );
            let access = Access::local(self.frontend.input());
            let (sdk, identity) = crate::Client::open_workbench(
                &self.socket,
                &self.root,
                &access,
                self.frontend.input(),
            )?;
            ensure!(
                identity.cursor.root == owner.root
                    && identity.cursor.epoch == owner.epoch
                    && identity.user.owner
                    && identity.user.id == owner.user
                    && identity.session.is_none(),
                "原库主或工作区已变化，请重新打开"
            );
            let scope = if owner.scope == owner.root
                || sdk
                    .bound_session(None)?
                    .workspace()
                    .scopes(None)?
                    .iter()
                    .any(|s| s.id == owner.scope)
            {
                owner.scope
            } else {
                owner.root
            };
            self.switched_projection(
                scope,
                WindowLogin {
                    anchor: Arc::clone(&owner.anchor),
                    ..Default::default()
                },
                (access, sdk, identity),
            )
        }

        /// Issue a temporary credential and attach its lifetime to the
        /// authenticated window, independent views and active worker leases.
        pub fn switch_member_in(&self, observed: &ScopeAccess, user: Id) -> Result<Self> {
            self.check_write_ready()?;
            let (guard, identity) = self
                .member_issuer(observed)?
                .issue_member_session(observed, user, true)?;
            let path = guard.path()?.to_owned();
            let connection = self.connect_member(&path)?;
            ensure!(
                identity.user == connection.2.user
                    && identity.session == connection.2.session
                    && identity.scope == connection.2.scope
                    && identity.rights == connection.2.rights,
                "成员凭证或授权已变化，请重新核对"
            );
            self.switched_projection(
                identity.scope,
                WindowLogin {
                    anchor: Arc::clone(&self.login.anchor),
                    ticket: Some(path),
                    temporary: Some(Arc::new(guard)),
                },
                connection,
            )
        }

        /// Use an independent file. Its issuer remains responsible for
        /// revocation, so no automatic cleanup is attached to this login.
        pub fn switch_member_login(
            &self,
            path: &Path,
            expected: &(Id, String, Id),
        ) -> Result<Self> {
            self.check_write_ready()?;
            let path = std::path::absolute(path)?;
            let connection = self.connect_member(&path)?;
            let identity = &connection.2;
            ensure!(
                identity.user.id == expected.0
                    && identity.user.name == expected.1
                    && identity.scope == expected.2,
                "凭证身份已变化，请重新核对"
            );
            // Reopening the same temporary ticket must not drop the last
            // guard when the original view is replaced.
            let temporary = self
                .login
                .temporary
                .as_ref()
                .filter(|g| Some(g.id) == identity.session)
                .cloned();
            self.switched_projection(
                identity.scope,
                WindowLogin {
                    anchor: Arc::clone(&self.login.anchor),
                    ticket: Some(path),
                    temporary,
                },
                connection,
            )
        }

        #[cfg(all(feature = "host", feature = "native-agent"))]
        pub(in crate::desk) fn bind_worker_login(&self, command: &mut Command) -> Result<()> {
            command
                .env_remove("MCB_SESSION")
                .env_remove(EXPECTED_LOGIN)
                .env_remove(lease::REAPER);
            if let Some(id) = self.session_id() {
                let path = self.login.ticket.as_ref().context("缺少成员登录文件")?;
                let access = Access::from_file(path, "sdk")?;
                ensure!(
                    access.session_id() == Some(id)
                        && access.scope() == Some(self.scope)
                        && access.remote_target() == self.access.remote_target()
                        && access.remote_binding() == self.access.remote_binding(),
                    "成员凭证已更换，请重新登录"
                );
                command.env("MCB_SESSION", path).env(
                    EXPECTED_LOGIN,
                    binding(
                        &self.view.cursor,
                        self.user_id(),
                        id,
                        self.scope,
                        &self.rights,
                    ),
                );
            } else {
                ensure!(self.is_owner(), "缺少库主身份");
            }
            Ok(())
        }

        #[cfg(all(feature = "host", feature = "native-agent"))]
        pub(in crate::desk) fn retain_worker_login(&self) -> impl Send + 'static + use<> {
            (self.login.temporary.clone(), self.service.clone())
        }

        /// Local owners can switch into project-only accounts. The raw grant
        /// list is just a scope index. Only the server's effective grants in
        /// each authorized snapshot may be offered for selection.
        pub fn member_accesses(&self) -> Result<Vec<ScopeAccess>> {
            ensure!(
                self.is_owner() && self.session_id().is_none(),
                "仅本地库主可列出跨项目成员"
            );
            let owner = self.sdk_session()?;
            let scopes: BTreeSet<_> = owner
                .workspace()
                .grants()?
                .into_iter()
                .filter(|grant| !grant.revoked && grant.rights.contains(&Right::Read))
                .map(|grant| grant.scope)
                .collect();
            let mut snapshots = Vec::with_capacity(scopes.len());
            for scope in scopes {
                let session = owner.in_scope(crate::ScopeId(scope))?;
                let list = session.fetch_scope_access()?;
                session.decode_scope_access(list.clone())?;
                if !list.grants.is_empty() {
                    snapshots.push(list);
                }
            }
            Ok(snapshots)
        }

        // Restrict rebinding to the authorization request. The caller's
        // selected scope, displayed work, role and login remain unchanged.
        fn member_issuer(&self, observed: &ScopeAccess) -> Result<Self> {
            ensure!(
                self.is_owner() && self.session_id().is_none(),
                "需要本地库主窗口"
            );
            let mut selected = self.clone();
            selected.scope = observed.scope;
            Ok(selected)
        }

        pub fn open_member_window_in(&self, observed: &ScopeAccess, user: Id) -> Result<Id> {
            self.member_issuer(observed)?
                .open_member_window(observed, user)
        }

        /// Issue a persistent private login without starting a window. It
        /// grants no new rights and is revoked by the ordinary session ID.
        pub fn issue_member_login_in(
            &self,
            observed: &ScopeAccess,
            user: Id,
        ) -> Result<(Id, PathBuf)> {
            let (guard, _) = self
                .member_issuer(observed)?
                .issue_member_session(observed, user, false)?;
            guard.persist()
        }

        fn authenticated_member(&self, ticket_path: &Path) -> Result<Identity> {
            Ok(self.connect_member(ticket_path)?.2)
        }

        fn connect_member(&self, ticket_path: &Path) -> Result<(Access, crate::Client, Identity)> {
            ensure!(self.frontend.can_switch_account(), "需要交互式工作台");
            let _ = self.sdk_session()?;
            // Never use Access::load here. Absence or invalidity of the chosen
            // file is a hard error even in a window with owner credentials.
            let access = super::super::Access::from_file(ticket_path, self.frontend.input())
                .map_err(|_| anyhow::anyhow!("请选择有效的私有成员凭证文件（仅本人可读写）"))?;
            ensure!(
                !access.is_remote() && !self.access.is_remote(),
                "请在独立的远程工作区窗口中打开远程会话。"
            );
            let (sdk, identity) = crate::Client::open_workbench(
                &self.socket,
                &self.root,
                &access,
                self.frontend.input(),
            )
            .map_err(|_| anyhow::anyhow!("凭证不可用，请核对当前库、会话和服务连接"))?;
            let session = validate_login(&self.view.cursor, &identity)?;
            ensure!(
                access.session_id() == Some(session) && access.scope() == Some(identity.scope),
                "成员凭证与服务身份不符"
            );
            Ok((access, sdk, identity))
        }

        /// Validate an externally managed session without opening a window.
        pub fn preview_member(&self, ticket_path: &Path) -> Result<(Id, String, Id)> {
            let identity = self.authenticated_member(ticket_path)?;
            Ok((identity.user.id, identity.user.name, identity.scope))
        }

        /// Keep the original independent credential under its issuer's control.
        /// This path never issues, copies, deletes or revokes the credential.
        pub fn login_member_window(&self, ticket_path: &Path) -> Result<String> {
            self.login_external(ticket_path, None)
        }

        pub fn login_member_window_confirmed(
            &self,
            ticket_path: &Path,
            expected: &(Id, String, Id),
        ) -> Result<String> {
            self.login_external(ticket_path, Some(expected))
        }

        fn login_external(
            &self,
            ticket_path: &Path,
            expected: Option<&(Id, String, Id)>,
        ) -> Result<String> {
            let path = std::path::absolute(ticket_path)?;
            let identity = self.authenticated_member(&path)?;
            ensure!(
                expected.is_none_or(|(user, name, scope)| *user == identity.user.id
                    && name == &identity.user.name
                    && *scope == identity.scope),
                "凭证身份已变化，请重新核对"
            );
            self.launch_member(&path, &identity, None)?;
            let mut short = identity.user.name.chars().take(24).collect::<String>();
            if short.len() < identity.user.name.len() {
                short.push('…');
            }
            Ok(short)
        }

        /// Run in the new process after Desk::calendar and before rendering.
        /// A credential replaced after the parent's preview cannot silently
        /// start a different authenticated member, account, root or scope.
        pub fn verify_member_launch(&self) -> Result<()> {
            let Some(expected) = std::env::var_os(EXPECTED_LOGIN) else {
                return Ok(());
            };
            let id = self.session_id().context("需要独立成员会话")?;
            ensure!(
                !self.is_owner()
                    && self.has_right(Right::Read)
                    && expected.to_str()
                        == Some(
                            binding(
                                &self.view.cursor,
                                self.user_id(),
                                id,
                                self.scope,
                                &self.rights
                            )
                            .as_str()
                        ),
                "成员凭证或授权已变化，请重新核对"
            );
            Ok(())
        }

        /// Public handles only, confined to the reviewed scope.
        pub fn member_sessions(&self, observed: &ScopeAccess) -> Result<Vec<SessionInfo>> {
            let mut owner = self.reviewed_owner(observed)?.workspace();
            Ok(owner
                .sessions()?
                .into_iter()
                .filter(|s| s.scope == self.scope && !s.closed && !s.management)
                .collect())
        }

        pub fn revoke_member_session(
            &self,
            observed: &ScopeAccess,
            user: Id,
            id: Id,
        ) -> Result<()> {
            let mut owner = self.reviewed_owner(observed)?.workspace();
            ensure!(
                owner.sessions()?.iter().any(|s| s.id == id
                    && s.scope == self.scope
                    && s.user == user
                    && !s.closed
                    && !s.management),
                "会话已不可用，请刷新"
            );
            let closed = owner.close_session(id)?;
            ensure!(
                closed.closed
                    && closed.id == id
                    && closed.scope == self.scope
                    && closed.user == user,
                "请刷新核对会话状态"
            );
            if let Ok(state) = self.member_state() {
                for temporary in [false, true] {
                    let path = member_path(&state, id, temporary);
                    if Access::from_file(&path, "sdk").is_ok_and(|a| a.session_id() == Some(id)) {
                        let _ = std::fs::remove_file(path);
                    }
                }
            }
            Ok(())
        }

        /// The launcher owns the authenticated session until its child exits.
        /// No secret is returned to the UI or included in process arguments.
        pub fn open_member_window(&self, observed: &ScopeAccess, user: Id) -> Result<Id> {
            let (guard, identity) = self.issue_member_session(observed, user, true)?;
            let id = guard.id;
            let path = guard.path()?.to_owned();
            self.launch_member(&path, &identity, Some(guard))?;
            Ok(id)
        }

        fn issue_member_session(
            &self,
            observed: &ScopeAccess,
            user: Id,
            temporary: bool,
        ) -> Result<(SessionGuard, Identity)> {
            ensure!(
                self.frontend.can_switch_account() && authorized(observed, user),
                "请先给此成员授予当前范围的查看权限"
            );
            let owner = self.reviewed_owner(observed)?;
            let state = self.member_state()?;
            let staging = tempfile::Builder::new()
                .prefix(".member-")
                .tempdir_in(&state)?;
            let pending = staging.path().join("ticket");
            let info = owner
                .workspace()
                .open_session(user, &pending)
                .map_err(|_| anyhow::anyhow!("未确认会话签发结果，请刷新并核对有效会话"))?;
            let id = info.id;
            let mut guard = SessionGuard {
                owner: Some(owner),
                id,
                file: None,
                #[cfg(all(feature = "host", feature = "native-agent"))]
                workers: Default::default(),
            };
            // Verify the actual private credential, including the rights
            // displayed at confirmation. Never substitute owner credentials.
            let identity = self.authenticated_member(&pending)?;
            let reviewed_rights: BTreeSet<_> = observed
                .grants
                .iter()
                .filter(|g| observed.covers_user(g, user) && g.rights.contains(&Right::Read))
                .flat_map(|g| g.rights.iter().copied())
                .collect();
            ensure!(
                info.user == user
                    && info.scope == self.scope
                    && !info.closed
                    && !info.management
                    && identity.cursor.root == observed.cursor.root
                    && identity.cursor.epoch == observed.cursor.epoch
                    && identity.scope == observed.scope
                    && identity.session == Some(id)
                    && identity.user.id == user
                    && !identity.user.owner
                    && identity.rights == reviewed_rights,
                "成员权限已变化，请刷新后核对"
            );
            let path = member_path(&state, id, temporary);
            tempfile::TempPath::try_from_path(pending)?
                .persist_noclobber(&path)
                .map_err(|_| anyhow::anyhow!("无法保存本机私有会话"))?;
            guard.file = Some(tempfile::TempPath::try_from_path(path)?);
            Ok((guard, identity))
        }

        fn launch_member(
            &self,
            path: &Path,
            identity: &Identity,
            guard: Option<SessionGuard>,
        ) -> Result<()> {
            ensure!(
                self.frontend == Frontend::Desktop,
                "终端工作台使用独立窗口切换账号"
            );
            let session = validate_login(&self.view.cursor, identity)?;
            let mut command = Command::new("/proc/self/exe");
            command
                .arg("--vault")
                .arg(self.root.canonicalize()?)
                .arg("--scope")
                .arg(identity.scope.to_string())
                .arg("--timezone")
                .arg(self.zone.name())
                .arg("--date")
                .arg(self.view.date.to_string())
                .env("MCB_SESSION", path)
                .env(
                    EXPECTED_LOGIN,
                    binding(
                        &identity.cursor,
                        identity.user.id,
                        session,
                        identity.scope,
                        &identity.rights,
                    ),
                )
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            std::thread::Builder::new()
                .name("member-window".into())
                .spawn(move || {
                    match command.spawn() {
                        Ok(mut child) => {
                            let _ = tx.send(Ok(()));
                            let _ = child.wait();
                        }
                        Err(e) => {
                            let _ = tx.send(Err(e));
                        }
                    }
                    drop(guard);
                })?;
            rx.recv()??;
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use mcbtodo_domain::workspace::{
            Cursor,
            access::{Grant, UserView as User},
        };

        #[test]
        fn member_logins_are_pinned_to_the_authenticated_user_scope_and_workspace() {
            let cursor = Cursor {
                root: Id::from_u128(7),
                epoch: Id::from_u128(8),
                seq: 1,
                digest: String::new(),
            };
            let mut member = Identity {
                cursor: cursor.clone(),
                user: User {
                    id: Id::from_u128(11),
                    name: "林清".into(),
                    owner: false,
                },
                session: Some(Id::from_u128(12)),
                scope: Id::from_u128(9),
                rights: [Right::Read].into(),
            };
            let id = validate_login(&cursor, &member).unwrap();
            let marker = |member: &Identity| {
                binding(
                    &member.cursor,
                    member.user.id,
                    id,
                    member.scope,
                    &member.rights,
                )
            };
            let expected = marker(&member);
            member.cursor.seq += 1;
            assert_eq!(validate_login(&cursor, &member).unwrap(), id);
            assert_eq!(expected, marker(&member));
            member.user.id = Id::from_u128(13);
            assert_ne!(expected, marker(&member));
            member.user.id = Id::from_u128(11);
            member.scope = Id::from_u128(14);
            assert_ne!(expected, marker(&member));
            member.scope = Id::from_u128(9);
            member.rights.insert(Right::Write);
            assert_ne!(expected, marker(&member));
            member.cursor.epoch = Id::from_u128(18);
            assert!(validate_login(&cursor, &member).is_err());
            member.cursor = cursor.clone();
            member.cursor.root = Id::from_u128(19);
            assert!(validate_login(&cursor, &member).is_err());
            member.cursor = cursor.clone();
            member.user.owner = true;
            assert!(validate_login(&cursor, &member).is_err());
            member.user.owner = false;
            member.rights.clear();
            assert!(validate_login(&cursor, &member).is_err());
            member.rights.insert(Right::Read);
            member.session = None;
            assert!(validate_login(&cursor, &member).is_err());
        }

        #[test]
        fn persistent_member_login_keeps_the_private_file_until_explicit_revocation() -> Result<()>
        {
            exercise_member_switch(false, false)
        }

        #[test]
        fn temporary_members_follow_the_window_and_worker_leases() -> Result<()> {
            exercise_member_switch(true, false)
        }

        #[cfg(all(feature = "host", feature = "native-agent"))]
        #[test]
        fn temporary_member_waits_for_every_process_after_window_exit() -> Result<()> {
            exercise_member_switch(true, true)
        }

        fn exercise_member_switch(temporary: bool, orphaned: bool) -> Result<()> {
            assert!(!orphaned || temporary);
            use crate::{Client, Endpoint};
            use mcbtodo_domain::workspace::{
                access::Admin,
                service::{
                    BoardUpdate, Capabilities, Capability, Command, Reply, View, WorkspaceKind,
                },
            };
            use mcbtodo_platform::WorkspacePaths;
            use mcbtodo_protocol::workspace::{read_authorized, write_result};
            use std::{
                fs,
                os::unix::{fs::PermissionsExt, net::UnixListener},
            };

            let home = tempfile::tempdir()?;
            let paths = WorkspacePaths::from_home(home.path().to_owned());
            let socket = paths.socket_path();
            paths.write_state_file(&socket.with_extension("owner"), b"test")?;
            let listener = UnixListener::bind(&socket)?;
            let root = paths.vault_root();
            fs::create_dir(&root)?;
            let cursor = Cursor {
                root: Id::from_u128(1),
                epoch: Id::from_u128(2),
                seq: 3,
                digest: "snapshot".into(),
            };
            let scope = Id::from_u128(4);
            let owner = User {
                id: Id::from_u128(5),
                name: "库主".into(),
                owner: true,
            };
            let member = User {
                id: Id::from_u128(6),
                name: "测试成员".into(),
                owner: false,
            };
            let user = member.id;
            let mut observed = ScopeAccess {
                rosters: Default::default(),
                cursor: cursor.clone(),
                scope,
                users: vec![owner.clone(), member.clone()],
                grants: vec![Grant {
                    id: Id::from_u128(7),
                    issuer: owner.id,
                    subject: Subject::User(user),
                    scope,
                    rights: [Right::Read].into(),
                    parent: None,
                    revoked: false,
                }],
            };
            let identity = Identity {
                cursor: cursor.clone(),
                scope: cursor.root,
                session: None,
                user: owner.clone(),
                rights: Right::ALL.into(),
            };
            let capabilities = |identity| Capabilities {
                identity,
                build: "test".into(),
                workspace: WorkspaceKind::SingleRoot,
                operations: vec![
                    Capability::Board,
                    Capability::Daily,
                    Capability::Receipt,
                    Capability::Access,
                ],
            };
            let mut desk = Desk::from_view(
                socket.clone(),
                root.clone(),
                chrono_tz::UTC,
                None,
                View {
                    cursor: cursor.clone(),
                    date: "2026-12-19".parse()?,
                    timezone: "UTC".into(),
                    rows: vec![],
                },
            );
            desk.paths = Some(paths.clone());
            desk.frontend = crate::desk::Frontend::Desktop;
            #[cfg(feature = "host")]
            {
                desk.service = Some(Arc::new(Default::default()));
            }
            desk.user = Some(owner.clone());
            desk.sdk = Some(Client::from_capabilities(
                Endpoint::new(socket, root.clone()),
                desk.access.clone(),
                "sdk",
                capabilities(identity.clone()),
            )?);

            // Answer only the expected SDK requests on an isolated endpoint.
            // A persistent login must not close itself after the handshake.
            let mut unauthorized = desk.clone();
            unauthorized.user = Some(member.clone());
            assert!(unauthorized.issue_member_login_in(&observed, user).is_err());
            let mut list = observed.clone();
            let peer = std::thread::spawn(move || -> Result<()> {
                let mut session: Option<SessionInfo> = None;
                let mut issuer = Identity {
                    scope,
                    ..identity.clone()
                };
                loop {
                    let (mut stream, _) = listener.accept()?;
                    let (caller, call) =
                        read_authorized(&mut stream, &root, (cursor.root, cursor.epoch), "test")?;
                    let response = match call {
                        Command::Board {
                            calendar: true,
                            timezone,
                            date: Some(date),
                            since: None,
                        } => {
                            assert!(caller.session.is_none());
                            Reply::Board(Box::new(BoardUpdate {
                                view: View {
                                    cursor: list.cursor.clone(),
                                    timezone,
                                    date,
                                    rows: vec![],
                                },
                                reset: true,
                                removed: vec![],
                                plans: Some(vec![]),
                                scopes: Some(vec![]),
                            }))
                        }
                        Command::Capabilities if caller.session.is_none() => {
                            Reply::Capabilities(Box::new(capabilities(Identity {
                                cursor: list.cursor.clone(),
                                ..identity.clone()
                            })))
                        }
                        Command::Capabilities => {
                            let issued = session.as_ref().unwrap();
                            assert!(caller.session.is_some_and(|(id, _)| id == issued.id));
                            Reply::Capabilities(Box::new(capabilities(Identity {
                                cursor: list.cursor.clone(),
                                user: member.clone(),
                                scope,
                                session: Some(issued.id),
                                rights: [Right::Read].into(),
                            })))
                        }
                        Command::Scoped {
                            scope: target,
                            operation,
                        } => {
                            if let Command::Board {
                                date,
                                timezone,
                                calendar,
                                ..
                            } = operation.as_ref()
                            {
                                assert!(*calendar);
                                if let Some((id, _)) = caller.session {
                                    assert_eq!(scope, target);
                                    assert_eq!(id, session.as_ref().unwrap().id);
                                } else {
                                    assert_eq!(target, cursor.root);
                                }
                                let update = BoardUpdate {
                                    reset: true,
                                    removed: vec![],
                                    plans: Some(vec![]),
                                    scopes: Some(vec![]),
                                    view: View {
                                        cursor: list.cursor.clone(),
                                        timezone: timezone.clone(),
                                        date: date.unwrap_or("2026-12-19".parse()?),
                                        rows: vec![],
                                    },
                                };
                                write_result(&mut stream, Ok(Reply::Board(Box::new(update))))?;
                                if session.is_none() {
                                    return Ok(());
                                }
                                continue;
                            }
                            assert_eq!(scope, target);
                            assert!(caller.session.is_none());
                            match *operation {
                                Command::Whoami => Reply::Identity(issuer.clone()),
                                Command::Admin(Admin::ScopeAccess) => {
                                    Reply::ScopeAccess(Box::new(list.clone()))
                                }
                                Command::Admin(Admin::Open {
                                    id, user: chosen, ..
                                }) => {
                                    assert_eq!(chosen, user);
                                    assert!(session.is_none());
                                    let issued = SessionInfo {
                                        id,
                                        user,
                                        scope,
                                        management: false,
                                        closed: false,
                                    };
                                    session = Some(issued.clone());
                                    list.cursor.seq += 1;
                                    issuer.cursor = list.cursor.clone();
                                    Reply::Session(issued)
                                }
                                Command::Admin(Admin::Sessions) => {
                                    Reply::Sessions(vec![session.clone().unwrap()])
                                }
                                Command::Admin(Admin::Close { id }) => {
                                    let mut closed = session.take().unwrap();
                                    assert_eq!(id, closed.id);
                                    closed.closed = true;
                                    write_result(&mut stream, Ok(Reply::Session(closed)))?;
                                    if temporary {
                                        return Ok(());
                                    }
                                    continue;
                                }
                                _ => panic!("unexpected scope operation"),
                            }
                        }
                        _ => panic!("unexpected session request"),
                    };
                    write_result(&mut stream, Ok(response))?;
                }
            });
            assert!(desk.background_rows()?.is_empty());
            let owner_token = desk.window_owner().unwrap();
            let other_token = desk.independent_view().window_owner().unwrap();
            let original_env = std::env::var_os("MCB_SESSION");
            desk.focus = Some(Id::from_u128(72));
            desk.messages.push(crate::desk::Message {
                user: true,
                text: "owner's unsent context".into(),
                actor: None,
                model: None,
                plan: None,
                tools: vec![],
            });
            let (id, path, logged) = if temporary {
                let switched = desk.switch_member_in(&observed, user)?;
                (
                    switched.session_id().unwrap(),
                    switched.login.ticket.clone().unwrap(),
                    switched,
                )
            } else {
                let (id, path) = desk.issue_member_login_in(&observed, user)?;
                let preview = desk.preview_member(&path)?;
                assert_eq!(preview, (user, "测试成员".to_owned(), scope));
                assert!(
                    desk.switch_member_login(&path, &(user, preview.1.clone(), desk.scope))
                        .is_err()
                );
                let switched = desk.switch_member_login(&path, &preview)?;
                (id, path, switched)
            };
            assert_eq!(desk.scope, observed.cursor.root);
            assert_eq!(
                path,
                member_path(&paths.state_dir().canonicalize()?, id, temporary)
            );
            assert!(!path.starts_with(paths.vault_root()));
            assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o077, 0);
            assert!(logged.background_rows()?.is_empty());
            #[cfg(feature = "host")]
            assert!(Arc::ptr_eq(
                logged.service.as_ref().unwrap(),
                desk.service.as_ref().unwrap()
            ));
            assert_eq!(logged.user_id(), user);
            assert_eq!(logged.scope, scope);
            assert_eq!(logged.session_id(), Some(id));
            assert!(!logged.can_write_work());
            assert!(logged.messages.is_empty() && logged.focus.is_none());
            assert!(logged.window_owner().is_none());
            assert!(logged.switch_owner(&other_token).is_err());
            let sibling = logged.independent_view();
            assert!(sibling.switch_owner(&owner_token).is_err());
            assert!(sibling.window_owner().is_none());
            #[cfg(all(feature = "host", feature = "native-agent"))]
            let worker = {
                let mut member = std::process::Command::new("unused");
                logged.bind_worker_login(&mut member)?;
                let ticket = member
                    .get_envs()
                    .find(|(name, _)| *name == "MCB_SESSION")
                    .unwrap()
                    .1;
                assert_eq!(ticket, Some(path.as_os_str()));
                let mut owner = std::process::Command::new("unused");
                owner.env("MCB_SESSION", "other");
                desk.bind_worker_login(&mut owner)?;
                assert_eq!(
                    owner
                        .get_envs()
                        .find(|(name, _)| *name == "MCB_SESSION")
                        .unwrap()
                        .1,
                    None
                );
                logged.retain_worker_login()
            };
            assert!(desk.issue_member_login_in(&observed, user).is_err());
            if !temporary {
                observed.cursor.seq += 1;
                desk.scope = scope;
                desk.revoke_member_session(&observed, user, id)?;
                assert!(!path.exists());
            }
            // Even a revoked member can return in the original owner window.
            let restored = logged.switch_owner(&owner_token)?;
            #[cfg(feature = "host")]
            assert!(Arc::ptr_eq(
                restored.service.as_ref().unwrap(),
                desk.service.as_ref().unwrap()
            ));
            assert_eq!(restored.user_id(), owner.id);
            assert_eq!(restored.scope, observed.cursor.root);
            assert_eq!(restored.session_id(), None);
            assert!(restored.is_owner());
            assert_eq!(original_env, std::env::var_os("MCB_SESSION"));
            #[cfg(all(feature = "host", feature = "native-agent"))]
            let orphan = orphaned.then(|| logged.clone());
            drop(logged);
            assert_eq!(path.exists(), temporary);
            drop(sibling);
            #[cfg(all(feature = "host", feature = "native-agent"))]
            {
                assert_eq!(path.exists(), temporary);
                drop(worker);
                if let Some(orphan) = orphan {
                    lease::exercise_window_exit(orphan)?;
                }
            }
            assert!(!path.exists());
            peer.join().unwrap()?;
            Ok(())
        }

        #[test]
        fn member_windows_require_an_existing_account_with_active_scope_read() {
            let user = Id::from_u128(1);
            let scope = Id::from_u128(2);
            let caller = Id::from_u128(3);
            let mut list = ScopeAccess {
                rosters: Default::default(),
                cursor: Cursor {
                    root: scope,
                    epoch: Id::from_u128(4),
                    seq: 1,
                    digest: String::new(),
                },
                scope,
                users: vec![User {
                    id: user,
                    name: "林清".into(),
                    owner: false,
                }],
                grants: vec![Grant {
                    id: Id::from_u128(5),
                    issuer: caller,
                    subject: Subject::User(user),
                    scope,
                    rights: [Right::Read].into(),
                    parent: None,
                    revoked: false,
                }],
            };
            assert!(authorized(&list, user));
            assert!(!authorized(&list, caller));
            list.users[0].owner = true;
            assert!(authorized(&list, user));
            list.grants[0].rights = [Right::Manage].into();
            assert!(!authorized(&list, user));
            list.grants[0].rights = [Right::Read].into();
            list.users[0].owner = false;
            list.grants[0].revoked = true;
            assert!(!authorized(&list, user));
            list.grants[0].revoked = false;
            list.grants[0].scope = Id::from_u128(6);
            assert!(!authorized(&list, user));
            list.grants[0].scope = scope;
            list.grants[0].rights = [Right::Write].into();
            assert!(!authorized(&list, user));
        }
    }
}

/// Outstanding responsibility is distinct from access, team membership and
/// historical authorship. Keep the original user and work identities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duty {
    pub user: Id,
    pub work: Id,
    pub home: Id,
    pub title: String,
    pub completed: bool,
    pub role: &'static str,
}

impl Desk {
    pub fn team_duties_at(&self, observed: &ScopeAccess) -> Result<Vec<Duty>> {
        use super::{Performer, RunStatus};
        let session = self.team_session(observed, observed.scope)?;
        session.decode_scope_access(observed.clone())?;
        let env = session.inventory(self.zone, self.view.date)?;
        ensure!(
            env.editable && env.cursor == observed.cursor,
            "名册或工作已更新，请重新核对"
        );
        let mut duties = Vec::new();
        for item in env.items {
            let exec = &item.execution;
            let Some(by) = exec.assigned_by else { continue };
            let completed = !item.status.is_active();
            let account = |role: Option<&Performer>| match role {
                Some(Performer::Member(id)) => *id,
                _ => by,
            };
            let mut record = |user, role| {
                duties.push(Duty {
                    user,
                    role,
                    completed,
                    work: item.id,
                    home: item.home,
                    title: item.title.clone(),
                })
            };
            let latest = exec.runs.last();
            let status = latest.map(|r| r.status);
            if let Some(r) = latest.filter(|r| r.status == RunStatus::Running) {
                record(r.started_by, "计时中");
            }
            if status == Some(RunStatus::PendingReview) {
                record(account(exec.assignment.reviewer.as_ref()), "待复核");
                if let Some(run) = latest.filter(|r| {
                    r.agent_delivery == Some(mcbtodo_domain::workspace::AgentDelivery::ReceiptOnly)
                }) {
                    record(run.started_by, "仅收件，待核对交付");
                }
            } else if !completed && exec.assignment.reviewer.is_some() {
                record(account(exec.assignment.reviewer.as_ref()), "复核人");
            }
            if status == Some(RunStatus::Returned) {
                record(account(exec.assignment.executor.as_ref()), "退回跟进");
            } else if !completed && exec.assignment.executor.is_some() {
                record(account(exec.assignment.executor.as_ref()), "执行人");
            }
            if !completed
                || matches!(
                    status,
                    Some(RunStatus::Running | RunStatus::PendingReview | RunStatus::Returned)
                )
            {
                record(by, "指派人");
                for role in &exec.assignment.observers {
                    if matches!(role, Performer::Me | Performer::Member(_)) {
                        record(account(Some(role)), "关注人");
                    }
                }
            }
        }
        duties.sort_by_key(|d| (d.user, d.home, d.work, d.role));
        Ok(duties)
    }
}

#[cfg(test)]
mod team_tests {
    use super::*;
    use crate::workspace::{Cursor, User};

    #[test]
    fn roster_review_rejects_duplicates_and_unknown_or_missing_users() {
        let team = Id::new_v4();
        let user = Id::new_v4();
        let mut observed = ScopeAccess {
            cursor: Cursor {
                root: team,
                epoch: Id::new_v4(),
                seq: 1,
                digest: "current".into(),
            },
            scope: team,
            users: vec![User {
                id: user,
                name: "Manager".into(),
                owner: true,
            }],
            grants: vec![],
            rosters: [(team, [user].into())].into(),
        };
        assert!(check_roster(&observed, team, &[user]).is_ok());
        assert!(check_roster(&observed, team, &[user, user]).is_err());
        assert!(check_roster(&observed, team, &[]).is_err());
        observed.rosters.clear();
        assert!(check_roster(&observed, team, &[user]).is_ok());
        assert!(check_roster(&observed, team, &[Id::new_v4()]).is_err());
    }
}
