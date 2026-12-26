//! A Vault offers independent operations. Discover them for the current
//! principal, then use only the operation the consumer needs. Discovery
//! never replaces authorisation on the actual request.
//!
//! A selected resource retains its original provider. It carries no transferable
//! authority and cannot be reopened by passing a provider-local ID elsewhere.
//!
//! A consumer using only the catalog and an explicitly selected resource
//! works with either a native session or a delegated email grant.
//!
//! ```no_run
//! use mcbtodo_client::vault::{Page, ResourcePage, Vault};
//!
//! fn choose_text(
//!     source: &dyn Vault,
//!     choose: impl FnOnce(&ResourcePage) -> Option<usize>,
//! ) -> anyhow::Result<Option<String>> {
//!     let operations = source.operations()?;
//!     let page = operations.catalog.require()?.resources(Page::default())?;
//!     let Some(index) = choose(&page) else { return Ok(None) };
//!     operations.text.require()?;
//!     let resource = page.resources.get(index).ok_or(mcbtodo_client::ClientError::InvalidRequest)?;
//!     Ok(Some(resource.read_text()?))
//! }
//! ```
use crate::{
    ClientError, Cursor, DailyAction, DailyReview, Pending, PreparedDaily, Receipt, SubmitOutcome,
    TimeZone,
};
use anyhow::Result;
use mcbtodo_domain::Id;

#[cfg(all(target_os = "linux", feature = "msgvault"))]
pub mod msgvault;
#[cfg(all(target_os = "linux", feature = "vault-service"))]
mod service;
#[cfg(all(target_os = "linux", feature = "vault-service"))]
pub use service::Service;
#[cfg(all(target_os = "linux", feature = "vault-service"))]
mod sources;
pub use mcbtodo_protocol::vault::Identity as VaultIdentity;
use mcbtodo_protocol::vault::{Intent, Rights};
#[cfg(all(target_os = "linux", feature = "vault-service"))]
pub use sources::Source;
mod citation;
mod native;
pub use citation::{Address, Resolution};
pub use mcbtodo_domain::workspace::{Binding, TargetKind};
use std::sync::Arc;

/// Absence of an implementation differs from an insufficient current grant.
/// A failed discovery returns an error instead of guessing either state.
pub enum Ability<T> {
    Unsupported,
    Denied,
    Available(T),
}

impl<T> Ability<T> {
    fn granted(allowed: bool, op: T) -> Self {
        if allowed {
            Self::Available(op)
        } else {
            Self::Denied
        }
    }

    pub fn require(self) -> Result<T, ClientError> {
        match self {
            Self::Available(op) => Ok(op),
            Self::Denied => Err(ClientError::PermissionDenied),
            Self::Unsupported => Err(ClientError::Incompatible),
        }
    }
}

pub trait Vault: Send + Sync {
    fn identity(&self) -> Result<VaultIdentity>;
    /// Re-authorize a saved endpoint. Never infer deletion from absence.
    fn resolve(&self, address: &Address) -> Result<Resolution>;
    fn operations(&self) -> Result<Operations<'_>>;
}

pub struct Operations<'a> {
    /// Observation taken during native identity discovery. Choose a base
    /// explicitly. Never replace a reviewed edit's original cursor.
    pub workspace_cursor: Option<Cursor>,
    pub catalog: Ability<&'a dyn Catalog>,
    /// The grant permits text in principle. Visibility, representation and
    /// size constraints are checked for each selected resource.
    pub text: Ability<()>,
    pub daily: Ability<&'a dyn DailyWriter>,
    pub reconcile: Ability<&'a dyn Reconcile>,
}

pub trait DailyWriter {
    fn prepare_daily(
        &self,
        base: &Cursor,
        zone: TimeZone,
        actions: Vec<DailyAction>,
    ) -> Result<PreparedDaily, ClientError>;
    fn preview(&self, work: &PreparedDaily) -> Result<DailyReview, ClientError>;
    fn submit(&self, work: &PreparedDaily) -> SubmitOutcome;
    fn confirm(&self, review: &DailyReview) -> SubmitOutcome;
}

pub trait Reconcile {
    fn reconcile(&self, pending: &Pending) -> Result<Receipt, ClientError>;
}

pub trait Catalog {
    fn resources(&self, page: Page) -> Result<ResourcePage>;
}

/// A window into one query. Offsets do not certify a common snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    offset: usize,
    limit: usize,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            offset: 0,
            limit: 25,
        }
    }
}

impl Page {
    pub fn new(offset: usize, limit: usize) -> Result<Self, ClientError> {
        if !(1..=100).contains(&limit) || offset > i32::MAX as usize - limit {
            return Err(ClientError::InvalidRequest);
        }
        Ok(Self { offset, limit })
    }
    pub fn offset(self) -> usize {
        self.offset
    }
    pub fn limit(self) -> usize {
        self.limit
    }
    fn next(self, count: usize, more: bool) -> Result<Option<Self>, ClientError> {
        if count > self.limit || (more && count == 0) {
            return Err(ClientError::InvalidResponse);
        }
        more.then(|| Self::new(self.offset + count, self.limit))
            .transpose()
    }
}

#[non_exhaustive]
pub enum Position {
    Workspace(Cursor),
    /// An observation on this connection only. Every page and body can
    /// have its own read point, even when the server reports a ready index.
    Live {
        mount: Id,
        observed_at: crate::DateTime<crate::Utc>,
        index_state: Option<String>,
    },
}

pub struct ResourcePage {
    pub position: Position,
    pub resources: Vec<Resource>,
    pub next: Option<Page>,
    /// Known omissions beyond pagination, e.g. the scope's notes budget.
    /// Zero does not establish completeness of a live result.
    pub omitted: usize,
}

/// Descriptive identity only. Reading always goes through the original
/// selection. A live key expires with its mount and is unsafe to persist.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Selection {
    Revision {
        origin: Cursor,
        home: crate::ScopeId,
        id: Id,
        revision: Id,
    },
    Live {
        mount: Id,
        key: String,
    },
}

type ResourceReader = dyn Fn(Intent) -> Result<(String, Option<String>)> + Send + Sync;
#[derive(Clone)]
pub struct Resource {
    selection: Arc<Selection>,
    pub label: String,
    pub media: String,
    reader: Arc<ResourceReader>,
    rights: Rights,
    // Only a window-mounted service binds a live selection to a workbench.
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub(crate) window: Option<Arc<crate::session::Context>>,
    pub(crate) address: Option<Address>,
}

impl Resource {
    pub fn new(
        selection: Selection,
        label: String,
        media: String,
        reader: impl Fn() -> Result<String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            selection: Arc::new(selection),
            label,
            media,
            reader: Arc::new(move |_| Ok((reader()?, None))),
            rights: Rights {
                catalog: true,
                text: true,
                cite: true,
                agent: true,
            },
            #[cfg(all(target_os = "linux", feature = "native-agent"))]
            window: None,
            address: None,
        }
    }
    pub fn selection(&self) -> &Selection {
        &self.selection
    }
    /// Untrusted input. This call authorises no subsequent model request.
    pub fn read_text(&self) -> Result<String> {
        (self.reader)(Intent::Read).map(|v| v.0)
    }
    pub fn can_pin(&self) -> bool {
        self.rights.allows(Intent::Cite)
            && (self.address.is_some() || matches!(self.selection(), Selection::Revision { .. }))
    }
    pub fn can_ask(&self) -> bool {
        self.rights.allows(Intent::Agent)
    }
    #[cfg(all(target_os = "linux", feature = "native-agent"))]
    pub(crate) fn read_for_agent(&self) -> Result<String> {
        (self.reader)(Intent::Agent).map(|v| v.0)
    }
}
