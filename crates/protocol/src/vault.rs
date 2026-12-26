//! Vault resource protocol. One request per authenticated TLS connection.
//! Business identity is independent of the IP address and of any one grant.
use crate::workspace::remote::Server;
use mcbtodo_domain::{
    Id,
    workspace::{Scope, TargetKind, WorkItem},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    net::SocketAddr,
    sync::atomic::AtomicBool,
    time::Duration,
};

pub const VERSION: u16 = 1;
pub const MAX_FRAME: usize = 8 * 1024 * 1024;
pub const MAX_REQUEST: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub vault: Id,
    pub epoch: Id,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rights {
    pub catalog: bool,
    pub text: bool,
    pub cite: bool,
    pub agent: bool,
}
impl Rights {
    pub fn intersect(self, other: Self) -> Self {
        let catalog = self.catalog && other.catalog;
        let text = catalog && self.text && other.text;
        Self {
            catalog,
            text,
            cite: text && self.cite && other.cite,
            agent: text && self.agent && other.agent,
        }
    }
    pub fn allows(self, purpose: Intent) -> bool {
        self.catalog
            && self.text
            && match purpose {
                Intent::Read => true,
                Intent::Cite => self.cite,
                Intent::Agent => self.agent,
            }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    Read,
    Cite,
    Agent,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: Id,
    pub label: String,
    pub media: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Page {
    pub entries: Vec<Entry>,
    pub more: bool,
    pub omitted: usize,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub entry: Entry,
    pub text: String,
    pub pin: String,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    Discover,
    List {
        offset: usize,
        limit: usize,
    },
    Open {
        id: Id,
        intent: Intent,
    },
    Locate {
        id: Id,
        kind: TargetKind,
        pin: Option<String>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "status",
    content = "data",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum Answer {
    Ready,
    Page(Page),
    Document(Document),
    Scope(Scope),
    WorkItem(Box<WorkItem>),
    Unavailable,
    Denied,
    Changed,
    Incomplete,
    Unsupported,
    Offline,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Access {
    pub grant: Id,
    pub secret: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub version: u16,
    pub identity: Identity,
    pub endpoint: SocketAddr,
    pub ca: String,
    pub access: Access,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub identity: Identity,
    pub access: Access,
    pub query: Query,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub version: u16,
    pub identity: Identity,
    pub rights: Rights,
    pub answer: Answer,
}

/// Length-framed hashes prevent ambiguity when individual fields contain separators.
pub fn digest(parts: &[&[u8]]) -> String {
    let mut h = Sha256::new();
    for part in parts {
        h.update((part.len() as u64).to_be_bytes());
        h.update(part);
    }
    hex::encode(h.finalize())
}

pub fn receive<T: DeserializeOwned>(io: &mut impl Read, max: usize) -> io::Result<T> {
    let mut header = [0u8; 4];
    io.read_exact(&mut header)?;
    let len = u32::from_be_bytes(header) as usize;
    if len == 0 || len > max.min(MAX_FRAME) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0u8; len];
    io.read_exact(&mut data)?;
    serde_json::from_slice(&data).map_err(|_| io::ErrorKind::InvalidData.into())
}
pub fn send<T: Serialize>(io: &mut impl Write, data: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(data).map_err(|_| io::ErrorKind::InvalidData)?;
    if bytes.len() > MAX_FRAME {
        return Err(io::ErrorKind::InvalidData.into());
    }
    io.write_all(&(bytes.len() as u32).to_be_bytes())?;
    io.write_all(&bytes)?;
    io.flush()
}

impl Ticket {
    pub fn exchange(self, query: Query) -> io::Result<Reply> {
        if self.version != VERSION
            || self.identity.vault.is_nil()
            || self.identity.epoch.is_nil()
            || self.access.secret.len() != 64
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let server =
            Server::new(self.endpoint, &self.ca).map_err(|_| io::ErrorKind::InvalidData)?;
        let cancel = AtomicBool::new(false);
        let mut channel = server.connect(Duration::from_secs(15), &cancel)?;
        send(
            &mut channel,
            &Request {
                version: VERSION,
                identity: self.identity,
                access: self.access,
                query,
            },
        )?;
        let reply: Reply = receive(&mut channel, MAX_FRAME)?;
        if reply.version != VERSION || reply.identity != self.identity {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_oversize_before_payload_and_restrict_purpose() {
        assert!(receive::<Request>(&mut u32::MAX.to_be_bytes().as_slice(), MAX_REQUEST).is_err());
        let all = Rights {
            catalog: true,
            text: true,
            agent: true,
            cite: true,
        };
        let grant = Rights {
            agent: false,
            ..all
        };
        assert!(all.intersect(grant).allows(Intent::Cite));
        assert!(!all.intersect(grant).allows(Intent::Agent));
        assert!(
            !all.intersect(Rights { text: false, ..all })
                .allows(Intent::Cite)
        );
    }
}
