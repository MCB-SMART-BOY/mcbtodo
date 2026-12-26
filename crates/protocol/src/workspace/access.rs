use super::remote::Server;
use super::{Cursor, Id, Path, ProtocolError};
use mcbtodo_domain::workspace::access::Caller;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{io::Read, net::SocketAddr};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ticket {
    id: Id,
    secret: String,
    root: Id,
    epoch: Id,
    scope: Id,
}
// The transport binding is private client configuration. Never accept it
// from an IPC frame or serialize it into a request.
#[derive(Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Stored {
    Remote {
        ticket: Ticket,
        connect: SocketAddr,
        ca: String,
    },
    Local(Ticket),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    #[serde(skip)]
    pub(super) server: Option<Server>,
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
            server: None,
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
        let stored: Stored = serde_json::from_slice(&bytes)
            .map_err(|_| ProtocolError::Workspace("invalid MCB_SESSION".into()))?;
        let (ticket, server) = match stored {
            Stored::Local(ticket) => (ticket, None),
            Stored::Remote {
                ticket,
                connect,
                ca,
            } => (ticket, Some(Server::new(connect, &ca)?)),
        };
        Ok(Self {
            server,
            ticket: Some(Box::new(ticket)),
            ..Self::local(input)
        })
    }
    pub fn is_remote(&self) -> bool {
        self.server.is_some()
    }

    /// Public routing metadata only. The session secret and trust anchor
    /// never leave the transport through this API.
    pub fn remote_target(&self) -> Option<(SocketAddr, Id, Id)> {
        let (root, epoch) = self.target()?;
        Some((self.server.as_ref()?.address, root, epoch))
    }

    /// Recheck both the destination and the pinned issuer before a child
    /// process opens a new TLS connection from its copy of the file.
    pub fn remote_binding(&self) -> Option<(SocketAddr, [u8; 32])> {
        let server = self.server.as_ref()?;
        Some((server.address, server.issuer))
    }

    pub(super) fn target(&self) -> Option<(Id, Id)> {
        self.ticket.as_ref().map(|t| (t.root, t.epoch))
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
    fn ticket(cursor: &Cursor, id: Id, scope: Id) -> Ticket {
        Ticket {
            id,
            scope,
            secret: secret(),
            epoch: cursor.epoch,
            root: cursor.root,
        }
    }

    pub fn issue(cursor: &Cursor, id: Id, scope: Id) -> (Vec<u8>, String) {
        let ticket = Self::ticket(cursor, id, scope);
        (
            serde_json::to_vec(&ticket).expect("serializable session"),
            hash(&ticket.secret),
        )
    }
    /// Bind a session to one TLS service. The recipient needs neither the
    /// issuer's filesystem path nor access to the issuer's local socket.
    pub fn issue_remote(
        cursor: &Cursor,
        id: Id,
        scope: Id,
        connect: SocketAddr,
        ca: &Path,
    ) -> Result<(Vec<u8>, String), ProtocolError> {
        let mut pem = String::new();
        std::fs::File::open(ca)?
            .take(4097)
            .read_to_string(&mut pem)?;
        Server::new(connect, &pem)?;
        let ticket = Self::ticket(cursor, id, scope);
        let verifier = hash(&ticket.secret);
        let bytes = serde_json::to_vec(&Stored::Remote {
            ticket,
            connect,
            ca: pem,
        })
        .expect("serializable session");
        if bytes.len() > 4096 {
            return Err(ProtocolError::Workspace(
                "CA too large for private session file".into(),
            ));
        }
        Ok((bytes, verifier))
    }

    #[cfg(any(windows, target_os = "macos", target_os = "android", test))]
    pub(super) fn for_pipe(&self, key: &str) -> Self {
        let mut access = self.clone();
        access.owner = access.ticket.is_none().then(|| key.to_owned());
        access
    }
    pub(super) fn wire(&self, socket: &Path) -> Result<Self, ProtocolError> {
        if self.is_remote() {
            return Err(ProtocolError::Workspace(
                "remote session requires TLS".into(),
            ));
        }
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
        key: Option<&str>,
        identity: (Id, Id),
    ) -> Result<Caller, ProtocolError> {
        let session = match (self.ticket, self.owner) {
            (Some(t), None) if (t.root, t.epoch) == identity => Some((t.id, hash(&t.secret))),
            (None, Some(k)) if !k.is_empty() && key == Some(k.as_str()) => None,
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
        assert!(
            local
                .clone()
                .authenticate(Some("key"), (root, epoch))
                .is_err()
        );
        let owner = Access {
            owner: Some("key".into()),
            ..local.clone()
        };
        assert!(
            owner
                .clone()
                .authenticate(Some("other"), (root, epoch))
                .is_err()
        );
        assert!(
            owner
                .authenticate(Some("key"), (root, epoch))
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
                .authenticate(Some("key"), (root, Id::new_v4()))
                .is_err()
        );
        assert_eq!(
            ticket
                .clone()
                .authenticate(Some("key"), (root, epoch))
                .unwrap()
                .session,
            Some((id, hash(&token)))
        );
        let mixed = Access {
            owner: Some("key".into()),
            ..ticket
        };
        assert!(mixed.authenticate(Some("key"), (root, epoch)).is_err());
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
