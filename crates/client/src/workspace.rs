//! Full-fidelity workspace operations for terminal and tool integrations.
//! These preserve attribution, events, proofs and cursor envelopes. Session
//! verifiers are private to the owner, including on local fallback.
mod access;
mod plans;
#[cfg(all(test, target_os = "linux"))]
mod tests;

use crate::{Client, Endpoint, RequestId, ScopeId, Session, outcome};
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_domain::{
    Id,
    planning::PlanRequest,
    workspace::{
        Change, Cursor, Receipt, Request, Resource, Scope, Snapshot, WorkItem,
        service::{BoardUpdate, Command, DailyReview, Page, Query, Reply, Status, View},
    },
};
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{Access, request_as, request_if_running_as},
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Host-owned local execution. The SDK itself never opens a database.
pub trait LocalOwner {
    fn handle(&mut self, operation: Command) -> Result<Reply>;
    fn uncertain(&self) -> bool;
}

type OpenOwner = fn(&Path) -> Result<Box<dyn LocalOwner>>;

enum Route {
    Pending {
        socket: PathBuf,
        access: Access,
        open: Option<OpenOwner>,
    },
    Local(Box<dyn LocalOwner>, crate::session::Context),
    Online(Box<Session>),
    Closed,
}

pub struct Workspace {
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

impl ToolSession {
    pub fn connect(paths: &WorkspacePaths, root: &Path, scope: Option<Id>) -> Result<Self> {
        let access = Access::load("mcp")?;
        let scope = scope.or(access.scope());
        let socket = paths.socket_path();
        let capabilities = request_as(
            &socket,
            root,
            None,
            &access,
            scoped(scope, Command::Capabilities),
        )?;
        let session = bind(&socket, root, access, "mcp", scope, capabilities)?;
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
            scope: Some(session.scope().0),
            root: session.client.root_path().to_owned(),
            route: Route::Online(Box::new(session)),
        }
    }

    /// The callback runs only on a confirmed missing listener before the
    /// first operation. Named tickets and daemon-only calls cannot use it.
    pub fn cli(
        paths: &WorkspacePaths,
        root: PathBuf,
        scope: Option<Id>,
        open: Option<OpenOwner>,
    ) -> Result<Self> {
        let access = Access::load("cli")?;
        Ok(Self {
            root,
            scope: scope.or(access.scope()),
            route: Route::Pending {
                socket: paths.socket_path(),
                open: if access.session_id().is_some() {
                    None
                } else {
                    open
                },
                access,
            },
        })
    }

    pub fn scope(&self) -> Option<Id> {
        self.scope
    }

    fn call(&mut self, command: Command) -> Result<Reply> {
        let command = scoped(self.scope, command);
        if matches!(self.route, Route::Pending { .. }) {
            let Route::Pending {
                socket,
                access,
                open,
            } = std::mem::replace(&mut self.route, Route::Closed)
            else {
                unreachable!()
            };
            let probe = scoped(self.scope, Command::Capabilities);
            // Bind even prepared transactions before the single submission.
            // A request's base names a workspace, but never a user.
            self.route = match request_if_running_as(&socket, &self.root, &access, &probe)? {
                Some(reply) => Route::Online(Box::new(bind(
                    &socket, &self.root, access, "cli", self.scope, reply,
                )?)),
                None => {
                    let mut owner = open.context("workspace daemon unavailable")?(&self.root)?;
                    let Reply::Identity(identity) =
                        owner.handle(scoped(self.scope, Command::Whoami))?
                    else {
                        bail!("expected local workspace identity")
                    };
                    ensure!(
                        identity.user.owner
                            && identity.session.is_none()
                            && identity.scope == self.scope.unwrap_or(identity.cursor.root),
                        "unexpected local workspace owner"
                    );
                    Route::Local(owner, (&identity).into())
                }
            };
        }
        match &mut self.route {
            Route::Online(session) => Ok(session
                .client
                .request(&command)
                .map_err(|error| error.into_protocol_error(&command))?),
            Route::Local(owner, _) => owner.handle(command),
            Route::Closed => bail!("workspace connection closed"),
            Route::Pending { .. } => unreachable!(),
        }
    }

    fn check_cursor(&self, cursor: &Cursor) -> Result<()> {
        if let Route::Online(session) = &self.route {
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

    /// Retain the existing JSON shape while withholding ticket verifiers.
    pub fn show(&mut self) -> Result<Snapshot> {
        let Reply::Show(mut snapshot) = self.call(Command::Show)? else {
            bail!("expected workspace snapshot")
        };
        self.check_cursor(&snapshot.cursor)?;
        for session in &mut snapshot.sessions {
            session.verifier = String::new();
        }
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
        let Reply::Changes(mut page) = self.call(Command::Changes {
            base: base.clone(),
            limit,
        })?
        else {
            bail!("expected change page")
        };
        self.check_cursor(&page.head)?;
        crate::changes::validate_page(&base, limit, &page)?;
        // An old open or close event can contain a verifier even if the
        // current session has been closed or removed from the workspace.
        for batch in &mut page.batches {
            for change in &mut batch.changes {
                if let Change::Session(session) = change {
                    session.verifier = String::new();
                }
            }
        }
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

    pub fn receipt(&mut self, request_id: Id) -> Result<Receipt> {
        let Reply::Receipt(receipt) = self.call(Command::Receipt { request_id })? else {
            bail!("expected receipt")
        };
        if let Route::Online(session) = &self.route
            && session.context.session.is_some()
        {
            session
                .context
                .check_receipt(RequestId(request_id), &receipt, None)?;
        } else {
            // The owner also audits other users' receipts.
            ensure!(receipt.request_id == request_id, "unexpected receipt");
            self.check_cursor(&receipt.cursor)?;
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
        if let Route::Online(session) = &self.route {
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

    pub(crate) fn commit(self, key: Id, command: Command) -> Result<Receipt> {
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
        let result = self.call(command);
        if matches!(&self.route, Route::Local(owner, _) if owner.uncertain()) {
            return Err(ProtocolError::OutcomeUnknown(format!(
                "request {key} has an unknown outcome. Check workspace receipt {key} or retry the identical request"
            )).into());
        }
        let reply = result.with_context(|| {
            format!("request {key}. If the outcome is uncertain, check workspace receipt {key}")
        })?;
        let (subject, input) = match &self.route {
            Route::Online(session) => (&session.context, session.client.input()),
            Route::Local(_, owner) => (owner, "cli"),
            Route::Pending { .. } | Route::Closed => unreachable!("call succeeded without a route"),
        };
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
                    && review.base == base
                    && review.request_id == key
                    && DailyReview::request_id_from_proof(&review.proof) == Some(key) =>
            {
                Ok(Submission::Review(review))
            }
            _ => Err(ProtocolError::OutcomeUnknown(format!(
                "unexpected submission result. Check workspace receipt {key}"
            ))
            .into()),
        }
    }
}
