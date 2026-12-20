//! One observed grant set, reviewed and committed against the same cursor.
//! Local agent preferences are never an input to this shared authority.
use super::{Desk, Id, Right};
use crate::{GrantId, GrantOutcome, UserId};
use anyhow::{Result, ensure};
pub use mcbtodo_domain::workspace::access::ScopeAccess;
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub enum GrantEdit {
    Give { user: Id, rights: BTreeSet<Right> },
    Revoke(Id),
}

impl Desk {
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
            "需要本范围的所有者确认"
        );
        let session = self.sdk_session()?;
        let snapshot = session.decode_scope_access(observed.clone())?;
        let review = match edit {
            GrantEdit::Give { user, rights } => {
                ensure!(
                    observed.users.iter().any(|u| !u.owner && u.id == user),
                    "请选择已存在的其他成员"
                );
                ensure!(rights.contains(&Right::Read), "授权必须包括查看工作");
                ensure!(
                    !observed.grants.iter().any(|g| g.user == user
                        && g.issuer == self.user_id()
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
