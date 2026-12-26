use crate::{ClientError, TimeZone};
use mcbtodo_domain::{
    Id,
    workspace::{
        self, access as auth,
        service::{self, Command, Reply},
    },
};
use mcbtodo_protocol::workspace::{Access, ExchangeError, request_typed};
use std::{
    fmt,
    path::{Path, PathBuf},
    str::FromStr,
    time::Duration,
};

macro_rules! ids {
    ($($name:ident),+) => {$(
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(pub(crate) Id);
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }
        impl FromStr for $name {
            type Err = ClientError;
            fn from_str(text: &str) -> Result<Self, ClientError> {
                Id::parse_str(text).ok().filter(|id| !id.is_nil())
                    .map(Self).ok_or(ClientError::InvalidRequest)
            }
        }
    )+};
}
ids!(
    ItemId, ScopeId, UserId, SessionId, CommitId, RequestId, RootId, EpochId, PlanId, GrantId
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Context {
    pub root: RootId,
    pub epoch: EpochId,
    pub user: UserId,
    pub session: Option<SessionId>,
    pub scope: ScopeId,
}

impl From<&auth::Identity> for Context {
    fn from(identity: &auth::Identity) -> Self {
        Self {
            root: RootId(identity.cursor.root),
            epoch: EpochId(identity.cursor.epoch),
            scope: ScopeId(identity.scope),
            session: identity.session.map(SessionId),
            user: UserId(identity.user.id),
        }
    }
}

/// A complete observation bound to one principal and one scope.
/// Equality compares durable position and authority. The projection's
/// timezone constrains a new edit but does not change journal position.
#[derive(Clone, Debug)]
pub struct Cursor {
    pub(crate) raw: workspace::Cursor,
    pub(crate) context: Context,
    pub(crate) zone: Option<TimeZone>,
}
impl PartialEq for Cursor {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw && self.context == other.context
    }
}
impl Eq for Cursor {}
impl Cursor {
    pub fn root(&self) -> RootId {
        self.context.root
    }
    pub fn epoch(&self) -> EpochId {
        self.context.epoch
    }
    pub fn sequence(&self) -> u64 {
        self.raw.seq
    }
    pub fn digest(&self) -> &str {
        &self.raw.digest
    }
    pub fn scope(&self) -> ScopeId {
        self.context.scope
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Right {
    Read,
    Write,
    Decide,
    Draft,
    Notes,
    Citations,
    Delegate,
    Tool,
    Manage,
}
impl Right {
    pub(crate) fn from_domain(value: auth::Right) -> Self {
        use auth::Right::*;
        match value {
            Read => Self::Read,
            Write => Self::Write,
            Decide => Self::Decide,
            Draft => Self::Draft,
            Notes => Self::Notes,
            Citations => Self::Citations,
            Delegate => Self::Delegate,
            Tool => Self::Tool,
            Manage => Self::Manage,
        }
    }
}

/// A point-in-time observation. The service checks permission again at admission.
#[derive(Clone)]
pub struct Identity {
    cursor: Cursor,
    name: String,
    owner: bool,
    rights: Vec<Right>,
}
impl Identity {
    fn new(identity: auth::Identity) -> Self {
        let context = Context::from(&identity);
        Self {
            cursor: Cursor {
                raw: identity.cursor,
                context,
                zone: None,
            },
            name: identity.user.name,
            owner: identity.user.owner,
            rights: identity
                .rights
                .into_iter()
                .map(Right::from_domain)
                .collect(),
        }
    }
    pub fn cursor(&self) -> &Cursor {
        &self.cursor
    }
    pub fn user(&self) -> UserId {
        self.cursor.context.user
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn session(&self) -> Option<SessionId> {
        self.cursor.context.session
    }
    pub fn scope(&self) -> ScopeId {
        self.cursor.context.scope
    }
    /// Whether this credential currently authorizes workspace management.
    pub fn is_owner(&self) -> bool {
        self.owner
    }
    pub fn rights(&self) -> &[Right] {
        &self.rights
    }
    pub fn has(&self, right: Right) -> bool {
        self.rights.contains(&right)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Capability {
    Board,
    Query,
    Resolve,
    Daily,
    Receipt,
    Changes,
    Plans,
    Access,
}
impl Capability {
    fn from_domain(value: service::Capability) -> Self {
        use service::Capability::*;
        match value {
            Board => Self::Board,
            Query => Self::Query,
            Resolve => Self::Resolve,
            Daily => Self::Daily,
            Receipt => Self::Receipt,
            Changes => Self::Changes,
            Plans => Self::Plans,
            Access => Self::Access,
        }
    }
}

/// Service capabilities describe the server, not a user's permissions.
#[derive(Clone)]
pub struct Capabilities {
    identity: Identity,
    build: String,
    operations: Vec<Capability>,
}
impl Capabilities {
    pub fn protocol(&self) -> u16 {
        crate::WORKSPACE_IPC
    }
    /// The service's build label for diagnostics. Every frame is checked against
    /// [`crate::WORKSPACE_IPC`] independently of this label.
    pub fn build(&self) -> &str {
        &self.build
    }
    pub fn identity(&self) -> &Identity {
        &self.identity
    }
    pub fn supports(&self, op: Capability) -> bool {
        self.operations.contains(&op)
    }
}

/// Explicit local paths or the service bound to a remote session file.
/// Neither lookup in PATH nor service startup is performed.
#[derive(Clone)]
pub struct Endpoint {
    socket: PathBuf,
    root: PathBuf,
    timeout: Duration,
}
impl Endpoint {
    /// Select a local daemon and workspace by absolute path.
    pub fn new(socket: impl Into<PathBuf>, root: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            root: root.into(),
            timeout: Duration::from_secs(30),
        }
    }
    /// Use only the address and trust anchor in a remote ticket.
    /// Local and unbound credentials are rejected.
    pub fn remote() -> Self {
        Self::new(PathBuf::new(), PathBuf::new())
    }
    /// Total time budget for each IPC exchange, including connect and reply.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }
}

/// Credentials are loaded once. A missing or invalid named ticket never
/// falls back to the local owner's credential.
#[derive(Clone)]
pub struct Credentials(Access);
impl Credentials {
    /// Whether the file supplies its own service address and trust anchor.
    pub fn is_remote(&self) -> bool {
        self.0.is_remote()
    }
    /// Use MCB_SESSION if set, otherwise use the local daemon's private cookie.
    pub fn from_env() -> Result<Self, ClientError> {
        Access::load("sdk")
            .map(Self)
            .map_err(|_| ClientError::Authentication)
    }
    /// Require this private session file, regardless of the environment.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ClientError> {
        Access::from_file(path.as_ref(), "sdk")
            .map(Self)
            .map_err(|_| ClientError::Authentication)
    }
}

/// One authenticated endpoint. No background thread, offline fallback or
/// hidden writes. All later exchanges pin the original root and epoch.
#[derive(Clone)]
pub struct Client {
    endpoint: Endpoint,
    access: Access,
    capabilities: Capabilities,
}
impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}
impl Client {
    pub fn is_remote(&self) -> bool {
        self.access.is_remote()
    }

    pub fn connect(mut endpoint: Endpoint, credentials: Credentials) -> Result<Self, ClientError> {
        if !cfg!(any(
            target_os = "linux",
            target_os = "macos",
            target_os = "android",
            windows
        )) {
            return Err(ClientError::Incompatible);
        }
        if endpoint.timeout.is_zero() || endpoint.timeout > Duration::from_secs(300) {
            return Err(ClientError::InvalidRequest);
        }
        if credentials.is_remote() {
            if !endpoint.root.as_os_str().is_empty() || !endpoint.socket.as_os_str().is_empty() {
                return Err(ClientError::InvalidRequest);
            }
        } else {
            if !endpoint.socket.is_absolute() || !endpoint.root.is_absolute() {
                return Err(ClientError::InvalidRequest);
            }
            endpoint.root = endpoint
                .root
                .canonicalize()
                .map_err(|_| ClientError::Unavailable)?;
        }
        let access = credentials.0;
        let Reply::Capabilities(caps) = request_typed(
            &endpoint.socket,
            &endpoint.root,
            None,
            &access,
            &Command::Capabilities,
            endpoint.timeout,
        )
        .map_err(ClientError::exchange)?
        else {
            return Err(ClientError::Incompatible);
        };
        Self::from_capabilities(endpoint, access, "sdk", *caps)
    }

    // Interactive startup must distinguish an absent listener from a failed
    // handshake before considering an attached service. Reuse the verified
    // handshake here without reloading a ticket or opening another connection.
    pub(crate) fn from_capabilities(
        endpoint: Endpoint,
        access: Access,
        input: &'static str,
        caps: service::Capabilities,
    ) -> Result<Self, ClientError> {
        let identity = Identity::new(caps.identity);
        if identity.session() != access.session_id().map(SessionId)
            || identity.is_owner() != identity.has(Right::Manage)
            || access.scope().is_some_and(|id| {
                if identity.is_owner() {
                    id != identity.cursor.context.root.0
                } else {
                    id != identity.scope().0
                }
            })
            || identity.session().is_none() && !identity.is_owner()
        {
            return Err(ClientError::Authentication);
        }
        if caps.workspace != service::WorkspaceKind::SingleRoot {
            return Err(ClientError::Incompatible);
        }
        let capabilities = Capabilities {
            identity,
            build: caps.build,
            operations: caps
                .operations
                .into_iter()
                .map(Capability::from_domain)
                .collect(),
        };
        if ![Capability::Board, Capability::Daily, Capability::Receipt]
            .into_iter()
            .all(|op| capabilities.supports(op))
        {
            return Err(ClientError::Incompatible);
        }
        Ok(Self {
            endpoint,
            access: access.with_input(input),
            capabilities,
        })
    }
    #[cfg(all(any(unix, windows), feature = "interactive"))]
    pub(crate) fn root_path(&self) -> &Path {
        &self.endpoint.root
    }

    #[cfg(all(any(unix, windows), feature = "interactive"))]
    pub(crate) fn with_input(mut self, input: &str) -> Self {
        self.access = self.access.with_input(input);
        self
    }

    pub(crate) fn input(&self) -> &str {
        self.access.input()
    }

    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }
    /// None selects the authenticated home, including the ticket's scope.
    pub fn session(&self, scope: Option<ScopeId>) -> Result<Session, ClientError> {
        let session = self.bound_session(scope)?;
        session.identity()?;
        Ok(session)
    }
    // Desk already holds a scoped board from this endpoint. Deriving the
    // same binding does not grant rights: each request is admitted anew.
    pub(crate) fn bound_session(&self, scope: Option<ScopeId>) -> Result<Session, ClientError> {
        let original = &self.capabilities.identity;
        let scope = scope.unwrap_or(original.scope());
        if !original.is_owner() && scope != original.scope() {
            return Err(ClientError::PermissionDenied);
        }
        let context = Context {
            scope,
            ..original.cursor.context
        };
        Ok(Session {
            #[cfg(all(any(unix, windows), feature = "interactive"))]
            material: Default::default(),
            client: self.clone(),
            context,
        })
    }
    pub(crate) fn request(&self, command: &Command) -> Result<Reply, ExchangeError> {
        request_typed(
            &self.endpoint.socket,
            &self.endpoint.root,
            Some(&self.capabilities.identity.cursor.raw),
            &self.access,
            command,
            self.endpoint.timeout,
        )
    }
}

/// Immutable identity and selected scope. Safe to clone for independent windows.
#[derive(Clone)]
pub struct Session {
    #[cfg(all(any(unix, windows), feature = "interactive"))]
    pub(crate) material: crate::workspace::Material,
    pub(crate) client: Client,
    pub(crate) context: Context,
}
impl Session {
    pub fn in_scope(&self, scope: ScopeId) -> Result<Self, ClientError> {
        self.client.session(Some(scope))
    }
    pub fn scope(&self) -> ScopeId {
        self.context.scope
    }
    /// Read current permissions. Discard previously visible data on revocation.
    pub fn identity(&self) -> Result<Identity, ClientError> {
        let Reply::Identity(value) = self.read(Command::Whoami)? else {
            return Err(ClientError::InvalidResponse);
        };
        self.check_identity(&value)?;
        Ok(Identity::new(value))
    }

    // Refresh ordinary permissions freely. A change of credential mode
    // requires a new session and a new handshake.
    pub(crate) fn check_identity(&self, value: &auth::Identity) -> Result<(), ClientError> {
        self.check_context(Context::from(value))?;
        if value.user.owner != self.client.capabilities().identity().is_owner()
            || value.user.owner != value.rights.contains(&auth::Right::Manage)
        {
            return Err(ClientError::ContextMismatch);
        }
        Ok(())
    }
    pub(crate) fn read(&self, operation: Command) -> Result<Reply, ClientError> {
        self.exchange(operation).map_err(ClientError::exchange)
    }
    pub(crate) fn exchange(&self, operation: Command) -> Result<Reply, ExchangeError> {
        self.client.request(&Command::Scoped {
            scope: self.context.scope.0,
            operation: Box::new(operation),
        })
    }
    pub(crate) fn check(&self, cursor: &Cursor) -> Result<(), ClientError> {
        self.check_context(cursor.context)
    }
    fn check_context(&self, context: Context) -> Result<(), ClientError> {
        if context.root != self.context.root || context.epoch != self.context.epoch {
            return Err(ClientError::RootChanged);
        }
        if context != self.context {
            return Err(ClientError::ContextMismatch);
        }
        Ok(())
    }
    pub(crate) fn cursor(
        &self,
        raw: workspace::Cursor,
        zone: Option<TimeZone>,
    ) -> Result<Cursor, ClientError> {
        if raw.root != self.context.root.0 || raw.epoch != self.context.epoch.0 {
            return Err(ClientError::RootChanged);
        }
        Ok(Cursor {
            raw,
            context: self.context,
            zone,
        })
    }
}
