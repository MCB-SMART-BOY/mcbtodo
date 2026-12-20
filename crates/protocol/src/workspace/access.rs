use super::{Cursor, Id, Path, ProtocolError};
use mcbtodo_domain::workspace::access::Caller;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    id: Id,
    secret: String,
    root: Id,
    epoch: Id,
    scope: Id,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    input: String,
    ticket: Option<Box<Ticket>>,
    owner: Option<String>,
}
impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("input", &self.input)
            .field("scope", &self.scope())
            .finish_non_exhaustive()
    }
}
pub fn secret() -> String {
    format!("{}{}", Id::new_v4().simple(), Id::new_v4().simple())
}
fn hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}
fn private(path: &Path) -> Result<Vec<u8>, ProtocolError> {
    #[cfg(windows)]
    let file = mcbtodo_platform::private_file::read_private_file(path)
        .map_err(|_| ProtocolError::Workspace("invalid private session file".into()))?;
    #[cfg(not(windows))]
    let mut opts = std::fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    #[cfg(not(windows))]
    let file = opts.read(true).open(path)?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(ProtocolError::Workspace(
                "session file must be private (0600)".into(),
            ));
        }
    }
    if !meta.is_file() || meta.len() > 4096 {
        return Err(ProtocolError::Workspace("invalid credential file".into()));
    }
    let mut bytes = vec![];
    file.take(4097).read_to_end(&mut bytes)?;
    Ok(bytes)
}
impl Access {
    pub fn local(input: &str) -> Self {
        Self {
            input: input.into(),
            ticket: None,
            owner: None,
        }
    }
    pub fn load(input: &str) -> Result<Self, ProtocolError> {
        let Some(path) = std::env::var_os("MCB_SESSION") else {
            return Ok(Self::local(input));
        };
        Self::from_file(Path::new(&path), input)
    }

    /// Load one private session file. An invalid or missing ticket is fatal.
    pub fn from_file(path: &Path, input: &str) -> Result<Self, ProtocolError> {
        let bytes = private(path)
            .map_err(|e| ProtocolError::Workspace(format!("opening MCB_SESSION: {e}")))?;
        let ticket: Ticket = serde_json::from_slice(&bytes)
            .map_err(|_| ProtocolError::Workspace("invalid MCB_SESSION".into()))?;
        Ok(Self {
            ticket: Some(Box::new(ticket)),
            ..Self::local(input)
        })
    }
    pub fn input(&self) -> &str {
        &self.input
    }
    pub fn with_input(&self, input: &str) -> Self {
        Self {
            input: input.into(),
            ..self.clone()
        }
    }
    pub fn scope(&self) -> Option<Id> {
        self.ticket.as_ref().map(|t| t.scope)
    }
    pub fn session_id(&self) -> Option<Id> {
        self.ticket.as_ref().map(|t| t.id)
    }
    pub fn issue(cursor: &Cursor, id: Id, scope: Id) -> (Vec<u8>, String) {
        let ticket = Ticket {
            id,
            scope,
            secret: secret(),
            epoch: cursor.epoch,
            root: cursor.root,
        };
        (
            serde_json::to_vec(&ticket).expect("serializable session"),
            hash(&ticket.secret),
        )
    }
    #[cfg(any(windows, target_os = "macos", test))]
    pub(super) fn for_pipe(&self, key: &str) -> Self {
        let mut access = self.clone();
        access.owner = access.ticket.is_none().then(|| key.to_owned());
        access
    }
    pub(super) fn wire(&self, socket: &Path) -> Result<Self, ProtocolError> {
        let mut access = self.clone();
        if self.ticket.is_none() {
            let key = match private(&socket.with_extension("owner")) {
                Err(ProtocolError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                    return Err(ProtocolError::MissingDaemonCredential);
                }
                other => other?,
            };
            access.owner = Some(
                String::from_utf8(key)
                    .map_err(|_| ProtocolError::Workspace("invalid daemon credential".into()))?,
            );
        }
        Ok(access)
    }
    pub(super) fn authenticate(
        self,
        key: &str,
        identity: (Id, Id),
    ) -> Result<Caller, ProtocolError> {
        let session = match (self.ticket, self.owner) {
            (Some(t), None) if (t.root, t.epoch) == identity => Some((t.id, hash(&t.secret))),
            (None, Some(k)) if !key.is_empty() && key == k => None,
            _ => {
                return Err(ProtocolError::Workspace(
                    "invalid session or workspace credential".into(),
                ));
            }
        };
        Ok(Caller {
            input: self.input,
            session,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claimed_owner_missing_or_wrong_cookie_and_wrong_epoch_are_rejected() {
        let root = Id::new_v4();
        let epoch = Id::new_v4();
        let local = Access::local("owner");
        assert!(local.clone().authenticate("key", (root, epoch)).is_err());
        let owner = Access {
            owner: Some("key".into()),
            ..local.clone()
        };
        assert!(owner.clone().authenticate("other", (root, epoch)).is_err());
        assert!(
            owner
                .authenticate("key", (root, epoch))
                .unwrap()
                .session
                .is_none()
        );
        let id = Id::new_v4();
        let token = secret();
        let ticket = Access {
            ticket: Some(Box::new(Ticket {
                root,
                epoch,
                scope: root,
                id,
                secret: token.clone(),
            })),
            ..local
        };
        assert!(!format!("{ticket:?}").contains(&token));
        assert!(
            ticket
                .clone()
                .authenticate("key", (root, Id::new_v4()))
                .is_err()
        );
        assert_eq!(
            ticket
                .clone()
                .authenticate("key", (root, epoch))
                .unwrap()
                .session,
            Some((id, hash(&token)))
        );
        let mixed = Access {
            owner: Some("key".into()),
            ..ticket
        };
        assert!(mixed.authenticate("key", (root, epoch)).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn credentials_reject_links_and_public_files() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let d = tempfile::tempdir().unwrap();
        let file = d.path().join("ticket");
        std::fs::write(&file, "test").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(private(&file).is_err());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let link = d.path().join("link");
        symlink(&file, &link).unwrap();
        assert!(private(&link).is_err());
        assert_eq!(private(&file).unwrap(), b"test");
    }
}
