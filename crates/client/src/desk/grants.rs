//! One observed grant set, reviewed and committed against the same cursor.
//! Local agent preferences are never an input to this shared authority.
use super::{Command, Desk, Id, Reply, Right};
use anyhow::{Result, bail, ensure};
use mcbtodo_domain::workspace::access::Admin;
pub use mcbtodo_domain::workspace::access::ScopeAccess;
use std::collections::BTreeSet;

#[derive(Debug, Clone)]
pub enum GrantEdit {
    Give { user: Id, rights: BTreeSet<Right> },
    Revoke(Id),
}

impl Desk {
    pub fn scope_access(&self) -> Result<ScopeAccess> {
        let Reply::ScopeAccess(snapshot) = self.call(Command::Admin(Admin::ScopeAccess))? else {
            bail!("未取得工作区授权");
        };
        ensure!(
            snapshot.scope == self.scope
                && snapshot.cursor.root == self.view.cursor.root
                && snapshot.cursor.epoch == self.view.cursor.epoch,
            "当前范围已变化，请重新打开"
        );
        Ok(*snapshot)
    }

    pub fn update_scope_access(&self, observed: &ScopeAccess, edit: GrantEdit) -> Result<()> {
        ensure!(
            self.is_owner() && observed.scope == self.scope,
            "需要本范围的所有者确认"
        );
        let operation = match edit {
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
                Admin::Grant {
                    user,
                    rights,
                    via: None,
                }
            }
            GrantEdit::Revoke(id) => {
                ensure!(observed.grants.iter().any(|g| g.id == id), "授权已失效");
                Admin::Revoke { id }
            }
        };
        let Reply::Grant(_) = self.call(Command::AdminAt {
            base: observed.cursor.clone(),
            operation,
        })?
        else {
            bail!("未收到授权回执，请刷新后核实");
        };
        Ok(())
    }
}
