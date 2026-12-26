//! Identity, grant and private ticket operations for the terminal.
use super::{Access, Command, Id, Reply, Workspace};
use anyhow::{Context, Result, bail, ensure};
use mcbtodo_domain::workspace::{
    Receipt,
    access::{Admin, Grant, Identity, Right, RosterEdit, SessionInfo, Subject, UserView as User},
    service::ScopeNotes,
};
use std::{collections::BTreeSet, io::Write, net::SocketAddr, path::Path};

impl Workspace {
    pub fn whoami(&mut self) -> Result<Identity> {
        let Reply::Identity(result) = self.call(Command::Whoami)? else {
            bail!("unexpected identity response")
        };
        if let Some(session) = self.route.online() {
            session.check_identity(&result)?;
        }
        Ok(result)
    }

    /// Bind subsequent drafts from this workspace (including session clones)
    /// to exactly this read. Failed reads never clear a previous binding.
    pub fn notes(&mut self) -> Result<Box<ScopeNotes>> {
        let Reply::ScopeNotes(result) = self.call(Command::ScopeNotes)? else {
            bail!("unexpected identity response")
        };
        self.check_cursor(&result.cursor)?;
        ensure!(
            result.scope == self.scope.unwrap_or(result.cursor.root),
            "unexpected notes scope"
        );
        *self.material.lock().expect("scope material") = Some(Box::new(result.basis()));
        Ok(result)
    }

    pub fn add_user(&mut self, name: String) -> Result<User> {
        let Reply::User(result) = self.call(Command::Admin(Admin::AddUser { name }))? else {
            bail!("unexpected identity response")
        };
        Ok(result)
    }

    pub fn users(&mut self) -> Result<Vec<User>> {
        let Reply::Users(result) = self.call(Command::Admin(Admin::Users))? else {
            bail!("unexpected identity response")
        };
        Ok(result)
    }

    pub fn close_session(&mut self, id: Id) -> Result<SessionInfo> {
        let Reply::Session(result) = self.call(Command::Admin(Admin::Close { id }))? else {
            bail!("unexpected identity response")
        };
        Ok(result)
    }

    pub fn sessions(&mut self) -> Result<Vec<SessionInfo>> {
        let Reply::Sessions(result) = self.call(Command::Admin(Admin::Sessions))? else {
            bail!("unexpected identity response")
        };
        Ok(result)
    }

    pub fn grant(&mut self, user: Id, rights: BTreeSet<Right>, via: Option<Id>) -> Result<Grant> {
        self.issue(Subject::User(user), rights, via)
    }

    fn issue(
        &mut self,
        subject: Subject,
        rights: BTreeSet<Right>,
        via: Option<Id>,
    ) -> Result<Grant> {
        let Reply::Grant(result) = self.call(Command::Admin(Admin::Grant {
            subject,
            rights: rights.clone(),
            via,
        }))?
        else {
            bail!("unexpected identity response")
        };
        ensure!(
            result.subject == subject
                && result.rights == rights
                && result.parent == via
                && !result.revoked
                && self.scope.is_none_or(|id| result.scope == id),
            "unexpected grant response"
        );
        Ok(result)
    }

    pub fn roster(&mut self, team: Id) -> Result<Vec<Id>> {
        let Reply::Roster(users) = self.call(Command::Admin(Admin::Roster { team }))? else {
            bail!("unexpected roster response")
        };
        Ok(users)
    }

    pub fn edit_roster(
        &mut self,
        team: Id,
        remove: Option<Id>,
        add: Option<Id>,
    ) -> Result<Receipt> {
        let edit = RosterEdit {
            team,
            remove,
            add,
            session: None,
        };
        let Reply::Receipt(receipt) = self.call(Command::Admin(Admin::EditRoster(edit)))? else {
            bail!("unexpected roster response")
        };
        ensure!(
            receipt.effect == Some(mcbtodo_domain::workspace::access::Effect::Roster(edit)),
            "unexpected roster receipt"
        );
        self.check_cursor(&receipt.cursor)?;
        Ok(receipt)
    }

    pub fn grant_team(&mut self, team: Id, rights: BTreeSet<Right>) -> Result<Grant> {
        self.issue(Subject::Team(team), rights, None)
    }

    pub fn grants(&mut self) -> Result<Vec<Grant>> {
        let Reply::Grants(result) = self.call(Command::Admin(Admin::Grants))? else {
            bail!("unexpected identity response")
        };
        Ok(result)
    }

    pub fn revoke(&mut self, id: Id) -> Result<Grant> {
        let Reply::Grant(result) = self.call(Command::Admin(Admin::Revoke { id }))? else {
            bail!("unexpected identity response")
        };
        Ok(result)
    }

    pub fn audit(&mut self, after: u64, limit: usize) -> Result<Vec<Receipt>> {
        let Reply::Audit(result) = self.call(Command::Admin(Admin::Audit { after, limit }))? else {
            bail!("unexpected identity response")
        };
        Ok(result)
    }

    pub fn open_session(&mut self, user: Id, out: &Path) -> Result<SessionInfo> {
        self.issue_ticket(user, out, false)
    }

    pub fn issue_ticket(&mut self, user: Id, out: &Path, management: bool) -> Result<SessionInfo> {
        self.issue_ticket_at(user, out, management, None)
    }

    /// Optionally bind the new ticket to a TLS address and trusted CA.
    /// This selects the recipient's route, never the issuer's workspace.
    pub fn issue_ticket_at(
        &mut self,
        user: Id,
        out: &Path,
        management: bool,
        remote: Option<(SocketAddr, &Path)>,
    ) -> Result<SessionInfo> {
        let info = self.whoami()?;
        ensure!(info.user.owner, "workspace owner required");
        let dir = out
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .canonicalize()?;
        if self.route.online().is_some_and(|s| s.client.is_remote()) {
            ensure!(
                remote.is_some(),
                "remote issuance requires --connect and --ca"
            );
        } else {
            ensure!(
                !dir.starts_with(self.root.canonicalize()?),
                "keep session files outside the workspace"
            );
        }
        let id = Id::new_v4();
        let (bytes, verifier) = match remote {
            Some((address, ca)) => Access::issue_remote(&info.cursor, id, info.scope, address, ca)?,
            None => Access::issue(&info.cursor, id, info.scope),
        };
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        // Publish first. Even if the answer is lost, the owner knows which
        // credential to verify or close. Never overwrite another session.
        file.persist_noclobber(dir.join(out.file_name().context("expected ticket file")?))?;
        std::fs::File::open(&dir)?.sync_all()?;
        let open = if management {
            Admin::OpenManagement { id, user, verifier }
        } else {
            Admin::Open { id, user, verifier }
        };
        let Reply::Session(session) = self.call(Command::Admin(open)).with_context(|| {
            format!(
                "check session {id} before discarding the ticket at {}",
                out.display()
            )
        })?
        else {
            bail!(
                "check session {id} before discarding the ticket at {}",
                out.display()
            )
        };
        ensure!(
            session.id == id
                && session.user == user
                && session.scope == info.scope
                && !session.closed
                && session.management == management,
            "unexpected session. Check session {id}"
        );
        Ok(session)
    }
}
