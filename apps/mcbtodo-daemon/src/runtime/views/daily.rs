//! Small queries are submitted to the same owner as Views and Vault writes.
//! A successful observation must reach subscribers even on a lookup error.
use super::*;
use mcbtodo_application::meros_graph::{
    DailyError, DailyRequest, DailyTicket, DailyUpdate, ReadTicket, ReadUpdate, WorkspaceRead,
};

impl Runtime {
    fn submit_daily_write<T>(
        &self,
        submit: impl FnOnce(
            &mcbtodo_application::MerosWorkUnitGraph,
            Tz,
            Option<(DateSpan, Uuid)>,
        ) -> Result<CommandTicket<T>, MerosGraphError>,
    ) -> Result<(Tz, CommandTicket<T>)> {
        let service = self
            .work_unit_graph
            .as_ref()
            .context("Meros Runtime unavailable")?;
        let timezone = self.paths.load_config()?.timezone;
        let active = self
            .active_views
            .as_ref()
            .filter(|a| a.timezone == timezone)
            .map(|a| (a.window, a.version));
        Ok((timezone, submit(service, timezone, active)?))
    }

    pub(crate) fn begin_planning(
        &mut self,
        action: mcbtodo_domain::planning::PlanRequest,
    ) -> Result<(
        Tz,
        bool,
        CommandTicket<mcbtodo_domain::planning::PlanResponse>,
    )> {
        let board = matches!(
            action,
            mcbtodo_domain::planning::PlanRequest::Workbench { .. }
        );
        // Only a workbench read consumes the watch stream. Plan writes use
        // the writer's own locked preflight, listing uses no Vault observation.
        let mode = if board {
            self.read_capture()
        } else {
            CaptureMode::Verify
        };
        let verify = board && matches!(mode, CaptureMode::Verify);
        let (tz, ticket) = self.submit_daily_write(|service, tz, active| {
            service.submit_planning(self.paths.vault_root(), tz, active, action, mode)
        })?;
        Ok((tz, verify, ticket))
    }

    pub(crate) fn finish_planning(
        &mut self,
        timezone: Tz,
        verify: bool,
        result: Result<
            Result<Arc<PublishedCommand<mcbtodo_domain::planning::PlanResponse>>, WriteError>,
            RuntimeError,
        >,
    ) -> Response {
        let mut audited = false;
        let response = self.finish_daily_write(timezone, result, |receipt, projected| {
            audited = verify && projected.is_none();
            Response::Planning(receipt)
        });
        if audited {
            self.audited = Instant::now();
        }
        response
    }

    pub(crate) fn begin_edit(
        &self,
        edit: mcbtodo_protocol::Edit,
    ) -> Result<(Tz, CommandTicket<mcbtodo_protocol::EditReceipt>)> {
        self.submit_daily_write(|service, tz, active| {
            service.submit_edit(self.paths.vault_root(), tz, active, edit)
        })
    }

    pub(crate) fn begin_done(
        &self,
        target: String,
        revision: Option<String>,
    ) -> Result<(Tz, CommandTicket<mcbtodo_protocol::DoneReceipt>)> {
        let origin = self.paths.load_or_create_device_identity()?;
        self.submit_daily_write(|service, tz, active| {
            service.submit_done(
                self.paths.vault_root(),
                tz,
                active,
                target,
                revision,
                origin,
            )
        })
    }

    pub(crate) fn begin_done_batch(
        &self,
        targets: Vec<String>,
    ) -> Result<(Tz, CommandTicket<mcbtodo_protocol::DoneBatchReceipt>)> {
        let origin = self.paths.load_or_create_device_identity()?;
        self.submit_daily_write(|service, tz, active| {
            service.submit_done_batch(self.paths.vault_root(), tz, active, targets, origin)
        })
    }

    pub(crate) fn finish_daily_write<T>(
        &mut self,
        timezone: Tz,
        result: Result<Result<Arc<PublishedCommand<T>>, WriteError>, RuntimeError>,
        respond: impl FnOnce(T, Option<ProjectionWarning>) -> Response,
    ) -> Response {
        match self.finish_command(timezone, result) {
            Ok((receipt, projected)) => respond(receipt, projected),
            Err(error) => {
                let code = match &error {
                    WriteError::Blocked { .. } | WriteError::Cancelled { .. } => {
                        ErrorCode::Rejected
                    }
                    WriteError::StalePlanProof { .. } => ErrorCode::StalePlanProof,
                    WriteError::StaleRevision { .. } => ErrorCode::StaleRevision,
                    WriteError::WorkUnitNotFound { .. }
                    | WriteError::InboxEntryNotFound { .. }
                    | WriteError::TaskNotFound { .. } => ErrorCode::NotFound,
                    WriteError::BatchUncertain(_)
                    | WriteError::FilingUncertain { .. }
                    | WriteError::PublishedButNotSynced { .. } => ErrorCode::OutcomeUnknown,
                    WriteError::Storage(cause)
                        if cause
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::WouldBlock) =>
                    {
                        return Response::Error {
                            code: ErrorCode::Rejected,
                            message: "Vault is busy, no change was submitted".into(),
                        };
                    }
                    WriteError::InvalidDocument(cause) => {
                        if let Some(e) = cause.downcast_ref::<DailyError>() {
                            return Response::Error {
                                code: daily_error_code(e),
                                message: e.to_string(),
                            };
                        }
                        ErrorCode::InvalidRequest
                    }
                    _ => ErrorCode::Internal,
                };
                let message = match code {
                    ErrorCode::StalePlanProof => "plan proof expired",
                    ErrorCode::StaleRevision => "document revision changed",
                    ErrorCode::Rejected => "work is blocked or cancelled",
                    ErrorCode::NotFound => "work not found",
                    ErrorCode::OutcomeUnknown => "write outcome unknown, check the saved state",
                    ErrorCode::InvalidRequest => "invalid change, review the inputs",
                    _ => "Vault update failed",
                };
                Response::Error {
                    code,
                    message: message.into(),
                }
            }
        }
    }

    pub(crate) fn begin_daily(
        &mut self,
        request: &mut DailyRequest,
    ) -> Result<(Tz, bool, DailyTicket)> {
        let timezone = self.paths.load_config()?.timezone;
        // Resolve "today" at admission. A follower crossing midnight must
        // not join yesterday's still-pending query.
        if request.offset == 0
            && let mcbtodo_protocol::DailyQuery::Today { date }
            | mcbtodo_protocol::DailyQuery::Review { date } = &mut request.query
        {
            date.get_or_insert_with(|| chrono::Utc::now().with_timezone(&timezone).date_naive());
        }
        let root = self.paths.vault_root();
        self.submit_query(timezone, |graph, mode, published, active| {
            graph.submit_daily(root, timezone, mode, request.clone(), published, active)
        })
    }

    pub(crate) fn begin_projection(
        &mut self,
        project: impl FnOnce(WorkspaceRead<'_>) -> Response + Send + 'static,
    ) -> Result<(Tz, bool, ReadTicket<Response>)> {
        let timezone = self.paths.load_config()?.timezone;
        let root = self.paths.vault_root();
        self.submit_query(timezone, |graph, mode, published, active| {
            graph.submit_read(root, timezone, mode, published, active, project)
        })
    }

    fn submit_query<T>(
        &mut self,
        timezone: Tz,
        submit: impl FnOnce(
            &mcbtodo_application::MerosWorkUnitGraph,
            CaptureMode,
            Option<u64>,
            Option<(DateSpan, Uuid)>,
        ) -> Result<T, MerosGraphError>,
    ) -> Result<(Tz, bool, T)> {
        if self
            .active_views
            .as_ref()
            .is_some_and(|a| a.timezone != timezone)
        {
            self.active_views = None;
        }
        let mode = self.read_capture();
        let verify = matches!(mode, CaptureMode::Verify);
        let active = self.active_views.as_ref().map(|a| (a.window, a.version));
        let published = self
            .source_revision
            .filter(|_| self.last_vault_error.is_none());
        let graph = self
            .work_unit_graph
            .as_ref()
            .context("Meros Runtime unavailable")?;
        let ticket = submit(graph, mode, published, active)?;
        Ok((timezone, verify, ticket))
    }

    pub(crate) fn finish_daily(
        &mut self,
        timezone: Tz,
        verify: bool,
        reply: Result<Result<DailyUpdate, MerosGraphError>, RuntimeError>,
    ) -> Response {
        self.finish_query(timezone, verify, reply, |page| match page {
            Ok(page) => Response::Daily(page),
            Err(error) => Response::Error {
                code: daily_error_code(&error),
                message: error.to_string(),
            },
        })
    }

    pub(crate) fn finish_query<T>(
        &mut self,
        timezone: Tz,
        verify: bool,
        reply: Result<Result<ReadUpdate<T>, MerosGraphError>, RuntimeError>,
        respond: impl FnOnce(T) -> Response,
    ) -> Response {
        let update = match reply
            .map_err(MerosGraphError::from)
            .and_then(|result| result)
        {
            Ok(update) => update,
            Err(error) => {
                let busy = busy(error.code());
                let response = self.failed_view(error.into());
                if busy {
                    return conflict();
                }
                return response;
            }
        };
        if verify {
            self.audited = Instant::now();
        }
        match update.subscribers {
            Some(CommandUpdate::Views(views)) => {
                let window = self
                    .active_views
                    .as_ref()
                    .expect("window at dispatch")
                    .window;
                self.install(timezone, window, *views, false);
            }
            Some(CommandUpdate::Reminders(reminders)) => {
                self.active_views = None;
                self.publish_snapshot(Some(update.source_revision), Some(reminders.reminders))
            }
            None | Some(CommandUpdate::Unchanged) => {}
        }
        respond(update.page)
    }
}

fn daily_error_code(error: &DailyError) -> ErrorCode {
    match error {
        DailyError::Missing | DailyError::MissingEntry(_) => ErrorCode::NotFound,
        DailyError::Ambiguous(_) | DailyError::AmbiguousEntry(_) => ErrorCode::Conflict,
        DailyError::Stale => ErrorCode::StaleRevision,
        DailyError::Invalid(_) => ErrorCode::InvalidRequest,
        DailyError::Calendar => ErrorCode::Internal,
        DailyError::Target { source, .. } => daily_error_code(source),
    }
}
