//! Full workbench projections share the same authenticated session and
//! validators as the small SDK. Keep raw board deltas, edit effects and
//! proposal proofs here so windows never reconstruct them from display text.
use crate::{Client, ClientError, Endpoint, Session, workspace::Workspace};
use anyhow::{Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_domain::{
    Id,
    planning::{DayPlan, PlanRequest, PlanResponse},
    workspace::{
        Cursor,
        access::{Identity, Right},
        service::{Activity, BoardUpdate, Command, Environment, Reply, ScopeNotes},
    },
};
use mcbtodo_protocol::{
    ProtocolError,
    workspace::{Access, ExchangeError, request_as},
};
use std::path::Path;

impl Client {
    pub(crate) fn open_workbench(
        socket: &Path,
        root: &Path,
        access: &Access,
        input: &'static str,
    ) -> Result<(Self, Identity)> {
        let timeout = std::time::Duration::from_secs(if access.is_remote() { 10 } else { 60 });
        let received = if access.is_remote() {
            ensure!(
                socket.as_os_str().is_empty() && root.as_os_str().is_empty(),
                ClientError::InvalidRequest
            );
            mcbtodo_protocol::workspace::request_typed(
                socket,
                root,
                None,
                access,
                &Command::Capabilities,
                timeout,
            )
            .map_err(ClientError::exchange)?
        } else {
            request_as(socket, root, None, access, Command::Capabilities)?
        };
        let Reply::Capabilities(caps) = received else {
            bail!(ClientError::Incompatible)
        };
        let identity = caps.identity.clone();
        let client = Self::from_capabilities(
            Endpoint::new(socket, root).with_timeout(timeout),
            access.clone(),
            input,
            *caps,
        )?;
        Ok((client, identity))
    }
}

impl Session {
    fn projection(&self, command: Command) -> Result<Reply> {
        match self.exchange(command) {
            Ok(reply) => Ok(reply),
            // Only a missing listener is eligible for a managed restart.
            Err(ExchangeError::NotSent(ProtocolError::Io(e)))
                if e.kind() == std::io::ErrorKind::NotConnected =>
            {
                Err(ProtocolError::Io(e).into())
            }
            Err(e) => Err(ClientError::exchange(e).into()),
        }
    }

    pub(crate) fn workbench_board(
        &self,
        zone: Tz,
        date: Option<NaiveDate>,
        calendar: bool,
        since: Option<(&Cursor, NaiveDate)>,
    ) -> Result<BoardUpdate> {
        let Reply::Board(update) = self.projection(Command::Board {
            calendar,
            timezone: zone.name().into(),
            date,
            since: since.map(|(c, day)| (c.clone(), day)),
        })?
        else {
            bail!(ClientError::InvalidResponse)
        };
        self.check_board(&update, date, zone, since)?;
        Ok(*update)
    }

    pub(crate) fn workbench_identity(&self) -> Result<Identity> {
        let Reply::Identity(info) = self.projection(Command::Whoami)? else {
            bail!(ClientError::InvalidResponse)
        };
        self.check_identity(&info)?;
        ensure!(
            info.rights.contains(&Right::Read),
            ClientError::PermissionDenied
        );
        Ok(info)
    }

    pub(crate) fn plan_detail(
        &self,
        zone: Tz,
        request: PlanRequest,
        agent: Option<&str>,
    ) -> Result<DayPlan> {
        let mut session = self.clone();
        if let Some(source) = agent {
            session.client = session.client.with_input(source);
        }
        let PlanResponse::Plan(plan) = Workspace::bound(session).plan(zone, request)? else {
            bail!(ClientError::InvalidResponse)
        };
        Ok(*plan)
    }

    pub(crate) fn inventory(&self, zone: Tz, date: NaiveDate) -> Result<Environment> {
        let Reply::Environment(view) = self.read(Command::Environment {
            timezone: zone.name().into(),
            date,
        })?
        else {
            bail!(ClientError::InvalidResponse)
        };
        self.cursor(view.cursor.clone(), None)?;
        Ok(*view)
    }

    pub(crate) fn activity(
        &self,
        zone: Tz,
        start: NaiveDate,
        through: NaiveDate,
    ) -> Result<Activity> {
        let Reply::Activity(view) = self.read(Command::Activity {
            timezone: zone.name().into(),
            start,
            through,
        })?
        else {
            bail!(ClientError::InvalidResponse)
        };
        self.cursor(view.cursor.clone(), None)?;
        ensure!(view.scope == self.scope().0, ClientError::ContextMismatch);
        Ok(*view)
    }

    pub(crate) fn notes(&self) -> Result<Box<ScopeNotes>> {
        let Reply::ScopeNotes(notes) = self.read(Command::ScopeNotes)? else {
            bail!(ClientError::InvalidResponse)
        };
        self.cursor(notes.cursor.clone(), None)?;
        ensure!(notes.scope == self.scope().0, ClientError::ContextMismatch);
        Ok(notes)
    }

    pub(crate) fn owner_revision(&self, id: Id, revision: Id) -> Result<String> {
        ensure!(
            self.client.capabilities().identity().is_owner(),
            ClientError::PermissionDenied
        );
        let Reply::Read(text) = self
            .client
            .request(&Command::Read {
                id,
                revision: Some(revision),
            })
            .map_err(ClientError::exchange)?
        else {
            bail!(ClientError::InvalidResponse)
        };
        Ok(text)
    }
}
