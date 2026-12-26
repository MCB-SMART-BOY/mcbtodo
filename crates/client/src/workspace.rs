//! Full-fidelity workspace operations for terminal and tool integrations.
//! These preserve attribution, events, proofs and cursor envelopes. Session
//! verifiers are private to the owner, including on local fallback.
mod access;
mod plans;
#[cfg(feature = "terminal")]
pub mod terminal;
#[cfg(all(test, target_os = "linux", feature = "terminal"))]
mod tests;

use crate::{Client, Endpoint, RequestId, ScopeId, Session, outcome};
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_domain::workspace::service::{Command, Reply};
pub use mcbtodo_domain::{
    Id,
    planning::{PlanRequest, PlanResponse},
    workspace::{
        Action, Cursor, Project, Receipt, Request, Resource, Scope, TimeBlock, WorkItem,
        access::{Grant, Identity, Right, SessionInfo, Subject, UserView as User},
        service::{
            BoardUpdate, DailyReview, Page, PublicSnapshot, Query, ScopeNotes, Status, View,
        },
    },
};
pub use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{Access, request_as},
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

enum Route {
    Online(Box<Session>),
    #[cfg(feature = "terminal")]
    Pending {
        socket: PathBuf,
        access: Access,
        open: Option<terminal::Open>,
    },
    #[cfg(feature = "terminal")]
    Local(terminal::Execute, crate::session::Context),
    #[cfg(feature = "terminal")]
    Closed,
}

impl Route {
    fn online(&self) -> Option<&Session> {
        match self {
            Self::Online(session) => Some(session),
            #[cfg(feature = "terminal")]
            _ => None,
        }
    }
}

impl Session {
    /// Full-fidelity operations under this session's exact identity and scope.
    /// The route stays pinned to the online service. It cannot become a local
    /// owner or acquire the unscoped CLI's root-wide Apply authority.
    pub fn workspace(&self) -> Workspace {
        Workspace::bound(self.clone())
    }
}

/// A scope read is shared by session clones (notably MCP tool calls).
/// Merely checking an inventory or searching it never changes this context.
pub(crate) type Material = std::sync::Arc<std::sync::Mutex<Option<Box<crate::PlanBasis>>>>;

pub struct Workspace {
    material: Material,
    root: PathBuf,
    scope: Option<Id>,
    route: Route,
}

pub enum Submission {
    Receipt(Box<Receipt>),
    Review(Box<DailyReview>),
}

/// An MCP connection always uses a running daemon. The ticket, root and
/// epoch stay pinned across tool calls, even when the socket is replaced.
pub struct ToolSession {
    session: Session,
    scope: Option<Id>,
}

/// Resolve the CLI's workspace and credential together. A ticket replaced
/// between command dispatch and the first exchange must not change either.
#[derive(Clone)]
pub struct Target {
    root: Option<PathBuf>,
    access: Access,
}

impl Target {
    pub fn resolve(paths: &WorkspacePaths, requested: Option<&Path>) -> Result<Self> {
        let access = Access::load("cli")?;
        let root = if access.is_remote() {
            ensure!(
                requested.is_none(),
                "a remote MCB_SESSION cannot be combined with --vault"
            );
            None
        } else {
            Some(mcbtodo_platform::workspace::location::resolve(
                paths, requested,
            )?)
        };
        Ok(Self { root, access })
    }

    pub fn local_path(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    pub fn is_named(&self) -> bool {
        self.access.session_id().is_some()
    }

    pub fn is_workspace(&self) -> Result<bool> {
        match self.local_path() {
            Some(path) => mcbtodo_platform::workspace::is_workspace(path),
            None => Ok(true),
        }
    }

    pub(crate) fn into_parts(self, input: &str) -> (PathBuf, Access) {
        (self.root.unwrap_or_default(), self.access.with_input(input))
    }
}

impl ToolSession {
    pub fn connect(paths: &WorkspacePaths, root: &Path, scope: Option<Id>) -> Result<Self> {
        Self::open(paths, Target::resolve(paths, Some(root))?, scope)
    }

    pub fn open(paths: &WorkspacePaths, target: Target, scope: Option<Id>) -> Result<Self> {
        let (root, access) = target.into_parts("mcp");
        let root = if access.is_remote() {
            root
        } else {
            root.canonicalize()?
        };
        let scope = scope.or(access.scope());
        let socket = paths.socket_path();
        let capabilities = request_as(
            &socket,
            &root,
            None,
            &access,
            scoped(scope, Command::Capabilities),
        )?;
        let session = bind(&socket, &root, access, "mcp", scope, capabilities)?;
        // Starting an MCP session still requires read access. Capabilities
        // and identity alone are available even when read was revoked.
        let client = Self { session, scope };
        client.workspace().head()?;
        Ok(client)
    }
    pub fn scope(&self) -> Option<Id> {
        self.scope
    }
    pub fn home(&self) -> Id {
        self.session.scope().0
    }
    pub fn workspace(&self) -> Workspace {
        let mut workspace = Workspace::bound(self.session.clone());
        workspace.scope = self.scope;
        workspace
    }
}

fn scoped(scope: Option<Id>, command: Command) -> Command {
    match scope {
        None => command,
        Some(scope) => Command::Scoped {
            scope,
            operation: Box::new(command),
        },
    }
}

fn bind(
    socket: &Path,
    root: &Path,
    access: Access,
    input: &'static str,
    scope: Option<Id>,
    capabilities: Reply,
) -> Result<Session> {
    let Reply::Capabilities(caps) = capabilities else {
        bail!("expected workspace capabilities")
    };
    ensure!(
        scope.is_none_or(|id| caps.identity.scope == id),
        "unexpected workspace scope"
    );
    let endpoint = Endpoint::new(socket, root).with_timeout(Duration::from_secs(60));
    Ok(Client::from_capabilities(endpoint, access, input, *caps)?
        .bound_session(scope.map(ScopeId))?)
}

fn plan_command(zone: Tz, request: PlanRequest) -> Command {
    Command::Plan {
        timezone: zone.name().into(),
        request,
    }
}
fn query_command(zone: Tz, query: Query, date: Option<NaiveDate>, limit: Option<usize>) -> Command {
    Command::Query {
        timezone: zone.name().into(),
        query,
        date,
        limit,
    }
}

impl Workspace {
    pub(crate) fn bound(session: Session) -> Self {
        Self {
            material: session.material.clone(),
            scope: Some(session.scope().0),
            root: session.client.root_path().to_owned(),
            route: Route::Online(Box::new(session)),
        }
    }

    pub fn scope(&self) -> Option<Id> {
        self.scope
    }

    fn call(&mut self, command: Command) -> Result<Reply> {
        let command = scoped(self.scope, command);
        #[cfg(feature = "terminal")]
        self.connect_once()?;
        match &mut self.route {
            Route::Online(session) => Ok(session
                .client
                .request(&command)
                .map_err(|error| error.into_protocol_error(&command))?),
            #[cfg(feature = "terminal")]
            Route::Local(execute, _) => terminal::local(execute, command),
            #[cfg(feature = "terminal")]
            Route::Closed => bail!("workspace connection closed"),
            #[cfg(feature = "terminal")]
            Route::Pending { .. } => unreachable!(),
        }
    }

    fn check_cursor(&self, cursor: &Cursor) -> Result<()> {
        if let Some(session) = self.route.online() {
            session.cursor(cursor.clone(), None)?;
        }
        Ok(())
    }

    pub fn head(&mut self) -> Result<Cursor> {
        let Reply::Head(cursor) = self.call(Command::Head)? else {
            bail!("expected workspace cursor")
        };
        self.check_cursor(&cursor)?;
        Ok(cursor)
    }

    pub fn show(&mut self) -> Result<PublicSnapshot> {
        let Reply::Show(snapshot) = self.call(Command::Show)? else {
            bail!("expected workspace snapshot")
        };
        self.check_cursor(&snapshot.cursor)?;
        Ok(snapshot)
    }

    pub fn status(&mut self) -> Result<Status> {
        let Reply::Status(status) = self.call(Command::Status)? else {
            bail!("expected workspace status")
        };
        self.check_cursor(&status.head)?;
        Ok(status)
    }

    pub fn scopes(&mut self, on: Option<NaiveDate>) -> Result<Vec<Scope>> {
        let Reply::Scopes(scopes) = self.call(Command::Scopes { on })? else {
            bail!("expected workspace scopes")
        };
        Ok(scopes)
    }

    pub fn changes(&mut self, base: Cursor, limit: usize) -> Result<Page> {
        let Reply::Changes(page) = self.call(Command::Changes {
            base: base.clone(),
            limit,
        })?
        else {
            bail!("expected change page")
        };
        self.check_cursor(&page.head)?;
        crate::changes::validate_page(&base, limit, &page)?;
        Ok(page)
    }

    pub fn resource(&mut self, id: Id) -> Result<(Cursor, Option<Resource>)> {
        let Reply::Resource { cursor, resource } = self.call(Command::Resource { id })? else {
            bail!("expected resource metadata")
        };
        ensure!(
            resource.as_ref().is_none_or(|r| r.id == id),
            "unexpected resource"
        );
        self.check_cursor(&cursor)?;
        Ok((cursor, resource))
    }

    pub fn read(&mut self, id: Id, revision: Option<Id>) -> Result<String> {
        let Reply::Read(text) = self.call(Command::Read { id, revision })? else {
            bail!("expected resource text")
        };
        Ok(text)
    }

    fn caller(&self) -> (&crate::session::Context, &str) {
        match &self.route {
            Route::Online(session) => (&session.context, session.client.input()),
            #[cfg(feature = "terminal")]
            Route::Local(_, owner) => (owner, "cli"),
            #[cfg(feature = "terminal")]
            Route::Pending { .. } | Route::Closed => unreachable!("call succeeded without a route"),
        }
    }

    /// Managers can audit receipts from earlier epochs of this root.
    /// A historical cursor cannot be used to resume a write.
    pub fn receipt(&mut self, request_id: Id) -> Result<Receipt> {
        let Reply::Receipt(receipt) = self.call(Command::Receipt { request_id })? else {
            bail!("expected receipt")
        };
        if let Some(session) = self.route.online()
            && !session.client.capabilities().identity().is_owner()
        {
            session
                .context
                .check_receipt(RequestId(request_id), &receipt, None)?;
        } else {
            let (manager, _) = self.caller();
            ensure!(
                receipt.request_id == request_id
                    && receipt.cursor.root == manager.root.0
                    && !receipt.cursor.epoch.is_nil()
                    && self
                        .scope
                        .is_none_or(|id| receipt.actor.as_ref().is_some_and(|a| a.scope == id)),
                "unexpected receipt"
            );
        }
        Ok(receipt)
    }

    pub fn resolve(&mut self, targets: Vec<String>) -> Result<(Cursor, Vec<WorkItem>)> {
        if targets.is_empty() {
            return Ok((self.head()?, vec![]));
        }
        let count = targets.len();
        let Reply::Resolved { cursor, items } = self.call(Command::Resolve { targets })? else {
            bail!("expected resolved work")
        };
        ensure!(items.len() == count, "incomplete work selection");
        self.check_cursor(&cursor)?;
        Ok((cursor, items))
    }

    /// Weekly read under the exact terminal/MCP binding. Explicit scopes never expand.
    pub fn week(
        &mut self,
        zone: Tz,
        date: Option<NaiveDate>,
    ) -> Result<mcbtodo_domain::workspace::service::Week> {
        let Reply::Week(result) = self.call(Command::Week {
            timezone: zone.name().into(),
            date,
        })?
        else {
            bail!("expected weekly view")
        };
        self.check_cursor(&result.cursor)?;
        ensure!(
            self.scope.is_none_or(|s| result.scope == Some(s))
                && result.timezone == zone.name()
                && date.is_none_or(|d| (result.monday..=result.through).contains(&d)),
            "unexpected week context"
        );
        Ok(*result)
    }

    /// The only unscoped operation exposed by the interactive workbench.
    pub(crate) fn my_week(
        mut self,
        owner: bool,
        zone: Tz,
        date: NaiveDate,
    ) -> Result<mcbtodo_domain::workspace::service::Week> {
        if owner {
            self.scope = None;
        }
        self.week(zone, Some(date))
    }

    pub fn query(
        &mut self,
        zone: Tz,
        query: Query,
        date: Option<NaiveDate>,
        limit: Option<usize>,
    ) -> Result<View> {
        let Reply::View(view) = self.call(query_command(zone, query, date, limit))? else {
            bail!("expected workspace view")
        };
        self.check_cursor(&view.cursor)?;
        ensure!(
            date.is_none_or(|day| day == view.date) && view.timezone == zone.name(),
            "unexpected workspace date or timezone"
        );
        Ok(view)
    }

    pub fn board(
        &mut self,
        zone: Tz,
        date: Option<NaiveDate>,
        since: Option<(Cursor, NaiveDate)>,
    ) -> Result<BoardUpdate> {
        let Reply::Board(update) = self.call(Command::Board {
            calendar: false,
            timezone: zone.name().into(),
            date,
            since: since.clone(),
        })?
        else {
            bail!("expected a workbench update")
        };
        if let Some(session) = self.route.online() {
            // A reset explicitly replaces the old observation, including a
            // cursor from an earlier epoch. Only deltas extend that cursor.
            let prior = since
                .as_ref()
                .filter(|_| !update.reset)
                .map(|(cursor, day)| (cursor, *day));
            session.check_board(&update, date, zone, prior)?;
        }
        Ok(*update)
    }

    /// Root-wide prepared submissions use Apply. A selected scope always
    /// restricts the operation to work actions, including named tickets.
    pub fn apply(self, request: Request) -> Result<Receipt> {
        if self.scope.is_some() {
            return self.work(request);
        }
        let key = request.request_id;
        self.commit(key, Command::Apply(request))
    }

    /// MCP work transactions are restricted even when rooted at the owner.
    pub fn work(self, request: Request) -> Result<Receipt> {
        let key = request.request_id;
        self.commit(key, Command::Work(request))
    }

    fn commit(self, key: Id, command: Command) -> Result<Receipt> {
        let Submission::Receipt(receipt) = self.submit(key, command)? else {
            bail!("unexpected review response")
        };
        Ok(*receipt)
    }

    pub fn daily(
        self,
        request: Request,
        zone: Tz,
        preview: bool,
        confirm: Option<String>,
    ) -> Result<Submission> {
        self.submit(
            request.request_id,
            Command::Daily {
                request,
                timezone: zone.name().into(),
                preview,
                confirm,
            },
        )
    }

    fn submit(mut self, key: Id, command: Command) -> Result<Submission> {
        let (base, review_allowed) = match &command {
            Command::Work(req) | Command::Apply(req) => (req.base.clone(), false),
            Command::Daily { request, .. } => (request.base.clone(), true),
            Command::Manage { base, .. } => (base.clone(), false),
            _ => bail!("expected a workspace submission"),
        };
        let preview = matches!(command, Command::Daily { preview: true, .. });
        let descriptive = matches!(&command, Command::Daily { request, .. } if crate::daily::needs_description(request));
        let result = self.call(command);
        let lookup = || match self.scope {
            Some(scope) => format!("mcbtodo --scope {scope} workspace receipt {key}"),
            None => format!("mcbtodo workspace receipt {key}"),
        };
        let reply = result.with_context(|| {
            format!(
                "request {key}. If the outcome is uncertain, check {}",
                lookup()
            )
        })?;
        let (subject, input) = self.caller();
        match reply {
            Reply::Receipt(receipt)
                if !preview
                    && outcome::matches_decision(&base, &receipt)
                    && subject
                        .check_receipt(RequestId(key), &receipt, Some(input))
                        .is_ok() =>
            {
                Ok(Submission::Receipt(Box::new(receipt)))
            }
            Reply::Review(review)
                if review_allowed
                    && (!descriptive || !review.changes.is_empty())
                    && review.base == base
                    && review.request_id == key
                    && DailyReview::request_id_from_proof(&review.proof) == Some(key) =>
            {
                Ok(Submission::Review(review))
            }
            _ if preview => Err(crate::ClientError::InvalidResponse.into()),
            _ => Err(ProtocolError::OutcomeUnknown(format!(
                "unexpected submission result. Check {}",
                lookup()
            ))
            .into()),
        }
    }
}
