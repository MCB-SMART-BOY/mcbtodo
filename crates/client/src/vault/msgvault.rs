//! Delegated, loopback-only access to one msgvault email source.
//!
//! Resolve the granted type and identifier against the live account table.
//! The grant's numeric source ID is historical and never used for routing.
//! No archive identifier or durable revision is assumed from these endpoints.
mod transport;

use super::*;
use anyhow::{Context, ensure};
use serde::Deserialize;
use std::{collections::BTreeSet, net::SocketAddr};
use transport::Transport;

const SELF: &str = "/api/v1/agent-tokens/self";
const MASK: &str = "[verification content masked]";

#[derive(Clone)]
pub struct MsgVault {
    http: Arc<Transport>,
    mount: Id,
    grant: Arc<str>,
    source: Arc<Source>,
    account: i64,
}

#[derive(Deserialize)]
struct Grant {
    id: String,
    sources: Vec<Source>,
    permissions: Vec<String>,
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
struct Source {
    #[serde(rename = "type")]
    kind: String,
    identifier: String,
    sender_keys: Option<BTreeSet<String>>,
    incoming_senders: Option<BTreeSet<String>>,
}

impl Grant {
    fn source(&self, kind: &str, identifier: &str) -> Result<&Source> {
        let mut matches = self
            .sources
            .iter()
            .filter(|s| s.kind == kind && s.identifier == identifier);
        let source = matches.next().context(ClientError::PermissionDenied)?;
        ensure!(matches.next().is_none(), ClientError::InvalidResponse);
        Ok(source)
    }

    fn permits(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }
}

#[derive(Deserialize)]
struct Accounts {
    accounts: Vec<Account>,
}
#[derive(Deserialize)]
struct Account {
    id: i64,
    #[serde(rename = "type")]
    kind: String,
    identifier: String,
    retired: Option<bool>,
    history_only: Option<bool>,
    merged_into_source_id: Option<i64>,
}

fn account_id(http: &Transport, source: &Source) -> Result<i64> {
    let catalog: Accounts = http.get("/api/v1/cli/accounts")?;
    let mut matches = catalog
        .accounts
        .iter()
        .filter(|a| a.kind == source.kind && a.identifier == source.identifier);
    let current = matches.next().context(ClientError::PermissionDenied)?;
    ensure!(
        current.id > 0
            && (current.retired == Some(false)
                || current.history_only == Some(false) && current.merged_into_source_id == Some(0))
            && current.retired != Some(true)
            && current.history_only != Some(true)
            && current.merged_into_source_id.is_none_or(|id| id == 0)
            && matches.next().is_none()
            && catalog
                .accounts
                .iter()
                .filter(|a| a.id == current.id)
                .count()
                == 1,
        ClientError::ContextMismatch
    );
    Ok(current.id)
}

#[derive(Deserialize)]
struct Listing {
    messages: Vec<Message>,
    count: usize,
    offset: usize,
    limit: usize,
    has_more: bool,
    applied_source_ids: Vec<i64>,
    index_state: Option<String>,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Message {
    id: i64,
    source_id: i64,
    source_message_id: Option<String>,
    message_type: Option<String>,
    subject: String,
    sent_at: String,
    deleted_at: Option<String>,
}

#[derive(Deserialize)]
struct Detail {
    #[serde(flatten)]
    message: Message,
    body_text: Option<String>,
}

impl MsgVault {
    /// The token must be a delegated token, never an owner API key.
    pub fn connect(
        endpoint: SocketAddr,
        token: String,
        kind: &str,
        identifier: &str,
    ) -> Result<Self> {
        ensure!(
            !kind.trim().is_empty() && !identifier.trim().is_empty(),
            ClientError::InvalidRequest
        );
        let http = Transport::new(endpoint, token)?;
        let grant: Grant = http.get(SELF)?;
        ensure!(!grant.id.is_empty(), ClientError::InvalidResponse);
        let source = grant.source(kind, identifier)?.clone();
        let account = account_id(&http, &source)?;
        Ok(Self {
            account,
            http: Arc::new(http),
            mount: Id::new_v4(),
            grant: grant.id.into(),
            source: Arc::new(source),
        })
    }

    // Check the mapping again before returning any rows or text. A
    // multi-source grant can still be valid after a numeric ID was reused.
    fn check_account(&self) -> Result<()> {
        ensure!(
            account_id(&self.http, &self.source)? == self.account,
            ClientError::ContextMismatch
        );
        Ok(())
    }

    fn current(&self) -> Result<Grant> {
        let grant: Grant = self.http.get(SELF)?;
        ensure!(
            grant.id == self.grant.as_ref()
                && grant.source(&self.source.kind, &self.source.identifier)?
                    == self.source.as_ref(),
            ClientError::ContextMismatch
        );
        Ok(grant)
    }

    fn open(&self, chosen: &Message) -> Result<String> {
        // A row number alone is insufficient even for reopening a selection.
        ensure!(
            chosen
                .source_message_id
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
                && chosen.subject != MASK,
            "邮件缺少可核对的标识或内容受限"
        );
        ensure!(
            self.current()?.permits("message.read"),
            ClientError::PermissionDenied
        );
        let detail: Detail = self.http.get(&format!("/api/v1/messages/{}", chosen.id))?;
        self.check_account()?;
        ensure!(detail.message == *chosen, ClientError::Conflict);
        // 'body' can contain HTML. Never silently substitute it for body_text.
        detail
            .body_text
            .filter(|text| !text.trim().is_empty() && text.trim() != MASK)
            .context("当前授权下没有可用的邮件纯文本")
    }
}

impl Vault for MsgVault {
    // The HTTP API exposes live selections, without a durable root or epoch.
    fn identity(&self) -> Result<VaultIdentity> {
        Err(ClientError::Incompatible.into())
    }

    fn resolve(&self, _address: &Address) -> Result<Resolution> {
        Err(ClientError::Incompatible.into())
    }

    fn operations(&self) -> Result<Operations<'_>> {
        let grant = self.current()?;
        Ok(Operations {
            workspace_cursor: None,
            catalog: Ability::granted(grant.permits("search.read"), self),
            text: Ability::granted(grant.permits("message.read"), ()),
            daily: Ability::Unsupported,
            reconcile: Ability::Unsupported,
        })
    }
}

impl Catalog for MsgVault {
    fn resources(&self, page: Page) -> Result<ResourcePage> {
        let grant = self.current()?;
        ensure!(grant.permits("search.read"), ClientError::PermissionDenied);
        let list: Listing = self.http.get(&format!(
            "/api/v1/messages/filter?source_id={}&message_type=email&hide_deleted=true&offset={}&limit={}",
            self.account, page.offset, page.limit
        ))?;
        self.check_account()?;
        ensure!(
            (!list.has_more || list.count == list.limit)
                && list.applied_source_ids == [self.account]
                && list.offset == page.offset
                && list.limit == page.limit
                && list.count == list.messages.len(),
            ClientError::InvalidResponse
        );
        let next = page.next(list.count, list.has_more)?;
        let mut seen = BTreeSet::new();
        let mut resources = Vec::with_capacity(list.count);
        for message in list.messages {
            ensure!(
                message.id > 0
                    && seen.insert(message.id)
                    && message.source_id == self.account
                    && matches!(message.message_type.as_deref(), None | Some("email"))
                    && !message.sent_at.is_empty()
                    && message.deleted_at.is_none(),
                ClientError::InvalidResponse
            );
            let selection = Selection::Live {
                mount: self.mount,
                // Bind a temporary selection to the original message too. A
                // replacement row can have exactly the same subject.
                key: serde_json::to_string(&(
                    message.id,
                    &message.source_message_id,
                    &message.sent_at,
                ))?,
            };
            let source = self.clone();
            let mut resource = Resource::new(
                selection,
                message.subject.clone(),
                "text/plain".into(),
                move || source.open(&message),
            );
            resource.rights.text = grant.permits("message.read");
            resource.rights.cite = false;
            resources.push(resource);
        }
        Ok(ResourcePage {
            position: Position::Live {
                mount: self.mount,
                observed_at: crate::Utc::now(),
                index_state: list.index_state,
            },
            resources,
            next,
            omitted: 0,
        })
    }
}
