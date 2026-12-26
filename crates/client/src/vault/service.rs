//! A single resource client for all providers. Only the serving authority can
//! turn a resource ID into bytes. Never try alternate Vaults on a failed read.
use super::{sources::Route, *};
use crate::Session;
use anyhow::{Context, ensure};
use mcbtodo_protocol::vault::{Answer, Entry, Query, Reply, Ticket};
use std::path::{Path, PathBuf};

enum Access {
    Window(Box<(Source, Route, Session)>),
    Ticket(PathBuf, String),
}

#[derive(Clone)]
pub struct Service {
    access: Arc<Access>,
    id: VaultIdentity,
}
impl Service {
    /// Direct SDK connection for non-interactive consumers. Replacing the
    /// credential requires an explicit reconnect, even for the same Vault.
    pub fn connect(path: impl AsRef<Path>) -> Result<Self> {
        let (ticket, fingerprint) = sources::private(path.as_ref())?;
        Self::start(
            Access::Ticket(path.as_ref().to_owned(), fingerprint),
            ticket.identity,
        )
    }
    pub(super) fn bound(source: Source, route: Route, session: Session) -> Result<Self> {
        let id = source.current(&route)?.identity;
        Self::start(Access::Window(Box::new((source, route, session))), id)
    }
    fn start(access: Access, id: VaultIdentity) -> Result<Self> {
        let service = Self {
            access: Arc::new(access),
            id,
        };
        service.discover()?;
        Ok(service)
    }
    fn ticket(&self) -> Result<Ticket> {
        match self.access.as_ref() {
            Access::Window(context) => {
                let (source, route, session) = context.as_ref();
                session.identity()?;
                source.current(route)
            }
            Access::Ticket(path, expected) => {
                let (ticket, fp) = sources::private(path)?;
                ensure!(&fp == expected, ClientError::ContextMismatch);
                Ok(ticket)
            }
        }
    }
    fn fetch(&self, query: Query) -> Result<Reply> {
        let reply = self.ticket()?.exchange(query).context("Vault 连接失败")?;
        match reply.answer {
            Answer::Denied => Err(ClientError::PermissionDenied.into()),
            Answer::Offline => anyhow::bail!("Vault 上游暂不可用"),
            Answer::Unsupported => Err(ClientError::Incompatible.into()),
            _ => Ok(reply),
        }
    }
    fn discover(&self) -> Result<Rights> {
        let reply = self.fetch(Query::Discover)?;
        ensure!(
            matches!(reply.answer, Answer::Ready),
            ClientError::InvalidResponse
        );
        Ok(reply.rights)
    }
    fn selected(&self, entry: Entry, rights: Rights, pin: Option<String>) -> Resource {
        let id = entry.id;
        let address = Address {
            target: id,
            binding: Binding {
                vault: self.id.vault,
                epoch: self.id.epoch,
                kind: TargetKind::Resource,
                pin: pin.clone(),
            },
        };
        let service = self.clone();
        Resource {
            selection: Arc::new(Selection::Live {
                mount: self.id.vault,
                key: id.to_string(),
            }),
            label: entry.label.clone(),
            media: entry.media.clone(),
            #[cfg(feature = "native-agent")]
            window: match self.access.as_ref() {
                Access::Window(context) => Some(Arc::new(context.2.context)),
                Access::Ticket(..) => None,
            },
            address: Some(address),
            rights,
            reader: Arc::new(move |intent| {
                let reply = service.fetch(Query::Open { id, intent })?;
                ensure!(reply.rights.allows(intent), ClientError::PermissionDenied);
                let Answer::Document(doc) = reply.answer else {
                    anyhow::bail!("资料不可用或读取不完整")
                };
                ensure!(
                    doc.entry == entry && pin.as_ref().is_none_or(|p| p == &doc.pin),
                    ClientError::Conflict
                );
                ensure!(
                    doc.pin.len() == 64 && doc.pin.bytes().all(|c| c.is_ascii_hexdigit()),
                    ClientError::InvalidResponse
                );
                Ok((doc.text, Some(doc.pin)))
            }),
        }
    }
}

impl Vault for Service {
    fn identity(&self) -> Result<VaultIdentity> {
        self.discover()?;
        Ok(self.id)
    }
    fn operations(&self) -> Result<Operations<'_>> {
        let rights = self.discover()?;
        Ok(Operations {
            workspace_cursor: None,
            catalog: Ability::granted(rights.catalog, self),
            text: Ability::granted(rights.text, ()),
            daily: Ability::Unsupported,
            reconcile: Ability::Unsupported,
        })
    }
    fn resolve(&self, address: &Address) -> Result<Resolution> {
        if let Some(state) = address.check_origin(self.id.vault, self.id.epoch) {
            return Ok(state);
        }
        let id = address.target;
        let kind = address.binding.kind;
        let pin = address.binding.pin.clone();
        let reply = self.fetch(if kind == TargetKind::Resource {
            Query::Open {
                id,
                intent: Intent::Read,
            }
        } else {
            Query::Locate {
                id,
                kind,
                pin: pin.clone(),
            }
        })?;
        ensure!(
            reply.rights.allows(Intent::Read),
            ClientError::PermissionDenied
        );
        Ok(match reply.answer {
            Answer::Document(doc) if kind == TargetKind::Resource && doc.entry.id == id => {
                if pin.as_ref().is_some_and(|p| p != &doc.pin) {
                    return Ok(Resolution::Changed);
                }
                Resolution::Resource(self.selected(doc.entry, reply.rights, pin))
            }
            Answer::Scope(scope) if kind == TargetKind::Scope && scope.id == id => {
                Resolution::Scope(scope)
            }
            Answer::WorkItem(work) if kind == TargetKind::WorkItem && work.id == id => {
                Resolution::WorkItem(work)
            }
            Answer::Unavailable => Resolution::Unavailable,
            Answer::Incomplete => Resolution::Incomplete,
            Answer::Changed => Resolution::Changed,
            _ => return Err(ClientError::InvalidResponse.into()),
        })
    }
}
impl Catalog for Service {
    fn resources(&self, page: Page) -> Result<ResourcePage> {
        let reply = self.fetch(Query::List {
            offset: page.offset,
            limit: page.limit,
        })?;
        ensure!(reply.rights.catalog, ClientError::PermissionDenied);
        let Answer::Page(data) = reply.answer else {
            return Err(ClientError::InvalidResponse.into());
        };
        let count = data
            .entries
            .len()
            .checked_add(data.omitted)
            .context(ClientError::InvalidResponse)?;
        let next = page.next(
            if data.more { count } else { data.entries.len() },
            data.more,
        )?;
        Ok(ResourcePage {
            position: Position::Live {
                mount: self.id.vault,
                observed_at: crate::Utc::now(),
                index_state: None,
            },
            resources: data
                .entries
                .into_iter()
                .map(|e| self.selected(e, reply.rights, None))
                .collect(),
            next,
            omitted: data.omitted,
        })
    }
}
