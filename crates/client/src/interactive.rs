//! Full workbench projections share the same authenticated session and
//! validators as the small SDK. Keep raw board deltas, edit effects and
//! proposal proofs here so windows never reconstruct them from display text.
use crate::{
    Client, ClientError, Endpoint, RequestId, Session,
    workspace::{Submission, Workspace},
};
use anyhow::{Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use mcbtodo_domain::{
    Id,
    planning::{DayPlan, PlanRequest, PlanResponse},
    workspace::{
        Cursor, Request,
        access::{Identity, Right},
        service::{Activity, BoardUpdate, Command, Environment, Management, Reply, ScopeNotes},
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
        let Reply::Capabilities(caps) =
            request_as(socket, root, None, access, Command::Capabilities)?
        else {
            bail!(ClientError::Incompatible)
        };
        let identity = caps.identity.clone();
        let client = Self::from_capabilities(
            Endpoint::new(socket, root).with_timeout(std::time::Duration::from_secs(60)),
            access.clone(),
            input,
            *caps,
        )?;
        Ok((client, identity))
    }
}

impl Session {
    // Keep the original 'shell' attribution of desk edits even when a
    // desktop window uses 'sdk' for recoverable completion requests.
    fn workbench(&self, input: &str) -> Workspace {
        let mut session = self.clone();
        session.client = session.client.with_input(input);
        Workspace::bound(session)
    }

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
        self.cursor(info.cursor.clone(), None)?;
        ensure!(
            info.scope == self.scope().0
                && info.session == self.context.session.map(|id| id.0)
                && info.user.id == self.context.user.0,
            ClientError::ContextMismatch
        );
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
        input: &str,
    ) -> Result<DayPlan> {
        let PlanResponse::Plan(plan) = self.workbench(input).plan(zone, request)? else {
            bail!(ClientError::InvalidResponse)
        };
        Ok(*plan)
    }

    pub(crate) fn edit_work(&self, zone: Tz, request: Request) -> Result<Submission> {
        let key = request.request_id;
        let base = request.base.clone();
        self.cursor(base.clone(), Some(zone))?;
        let result = self.workbench("shell").daily(request, zone, false, None)?;
        let valid = match &result {
            Submission::Receipt(r) => self.check_receipt(RequestId(key), r, "shell").is_ok(),
            Submission::Review(review) => review.base == base,
        };
        ensure!(
            valid,
            ProtocolError::OutcomeUnknown(format!(
                "工作回执不符，请先核实 workspace receipt {key}"
            ))
        );
        Ok(result)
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
            self.context.session.is_none(),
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

    pub(crate) fn manage_edit(&self, base: Cursor, edit: Management) -> Result<()> {
        self.cursor(base.clone(), None)?;
        let key = Id::new_v4();
        let operation = Command::Manage {
            request_id: key,
            base,
            edit,
        };
        let command = Command::Scoped {
            scope: self.scope().0,
            operation: Box::new(operation),
        };
        let reply = self
            .client
            .clone()
            .with_input("shell")
            .request(&command)
            .map_err(|e| e.into_protocol_error(&command))?;
        ensure!(
            matches!(reply,Reply::Receipt(ref r) if self.check_receipt(RequestId(key),r,"shell").is_ok()),
            ProtocolError::OutcomeUnknown(format!(
                "管理回执不符，请先核实 workspace receipt {key}"
            ))
        );
        Ok(())
    }
}
