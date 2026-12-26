//! CLI-only ownership policy. The executable supplies the in-process
//! executor and holds any exclusive lock for the lifetime of that executor.
//! Interactive and MCP sessions cannot opt into fallback after a connection.
use super::{Id, Route, Target, Workspace, WorkspacePaths, bind, scoped};
use anyhow::{Context, Result, bail, ensure};
pub use mcbtodo_domain::workspace::service::{Command, Reply};
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{request_id, request_if_running_as},
};
use std::path::{Path, PathBuf};

/// Execute using one exclusively held local workspace. Return a result only
/// for a known decision. None means an uncertain commit, never a rejection.
pub type Execute = Box<dyn FnMut(Command) -> Option<Result<Reply>>>;
pub type Open = fn(&Path) -> Result<Execute>;

pub(super) fn local(execute: &mut Execute, command: Command) -> Result<Reply> {
    let key = request_id(&command);
    if let Some(reply) = execute(command) {
        return reply;
    }
    let message = key.map_or_else(
        || "local commit outcome unknown. Inspect the workspace before retrying".into(),
        |id| {
            format!(
                "request {id} has an unknown outcome. Check workspace receipt {id} before retrying"
            )
        },
    );
    Err(ProtocolError::OutcomeUnknown(message).into())
}

impl Workspace {
    /// The callback runs only on a confirmed missing listener before the
    /// first operation. Named tickets and daemon-only calls cannot use it.
    pub fn cli(
        paths: &WorkspacePaths,
        root: PathBuf,
        scope: Option<Id>,
        open: Option<Open>,
    ) -> Result<Self> {
        Self::cli_target(paths, Target::resolve(paths, Some(&root))?, scope, open)
    }

    pub fn cli_target(
        paths: &WorkspacePaths,
        target: Target,
        scope: Option<Id>,
        open: Option<Open>,
    ) -> Result<Self> {
        let (root, access) = target.into_parts("cli");
        let ticket = access.scope();
        let mut workspace = Self {
            material: Default::default(),
            root,
            scope,
            route: Route::Pending {
                socket: paths.socket_path(),
                open: if access.session_id().is_some() {
                    None
                } else {
                    open
                },
                access,
            },
        };
        // Only the service knows the mode chosen at ticket issuance.
        // A regular ticket remains pinned to its exact scope.
        if scope.is_none() && ticket.is_some() {
            workspace.connect_once()?;
            if !workspace
                .route
                .online()
                .context("expected named session")?
                .client
                .capabilities()
                .identity()
                .is_owner()
            {
                workspace.scope = ticket;
            }
        }
        Ok(workspace)
    }

    pub(super) fn connect_once(&mut self) -> Result<()> {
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
                    let mut execute = open.context("workspace daemon unavailable")?(&self.root)?;
                    let Reply::Identity(identity) =
                        local(&mut execute, scoped(self.scope, Command::Whoami))?
                    else {
                        bail!("expected local workspace identity")
                    };
                    ensure!(
                        identity.user.owner
                            && identity.session.is_none()
                            && identity.scope == self.scope.unwrap_or(identity.cursor.root),
                        "unexpected local workspace owner"
                    );
                    Route::Local(execute, (&identity).into())
                }
            };
        }
        Ok(())
    }
}
