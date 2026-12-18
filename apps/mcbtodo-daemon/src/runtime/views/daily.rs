//! Small queries are submitted to the same owner as Views and Vault writes.
//! A successful observation must reach subscribers even on a lookup error.
use super::*;
use mcbtodo_application::meros_graph::{DailyError, DailyRequest, DailyTicket, DailyUpdate};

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

    fn daily_capture(&mut self) -> CaptureMode {
        let changes = self.watch_changes(true);
        if self.vault_watcher.is_some()
            && self.audited.elapsed() < VAULT_AUDIT
            && self.last_vault_error.is_none()
        {
            CaptureMode::Watch(changes.unwrap_or_else(|| WatchChange::Paths(Default::default())))
        } else {
            CaptureMode::Verify
        }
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
            self.daily_capture()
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
            audited = verify && projected;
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
        respond: impl FnOnce(T, bool) -> Response,
    ) -> Response {
        match self.finish_command(timezone, result) {
            Ok((receipt, projected)) => respond(receipt, projected),
            Err(error) => {
                let code = match &error {
                    WriteError::Blocked { .. } | WriteError::Cancelled { .. } => {
                        ErrorCode::Rejected
                    }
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
                Response::Error {
                    code,
                    message: error.to_string(),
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
        if self
            .active_views
            .as_ref()
            .is_some_and(|a| a.timezone != timezone)
        {
            self.active_views = None;
        }
        let mode = self.daily_capture();
        let verify = matches!(mode, CaptureMode::Verify);
        let active = self.active_views.as_ref().map(|a| (a.window, a.version));
        let published = self
            .source_revision
            .filter(|_| self.last_vault_error.is_none());
        let ticket = self
            .work_unit_graph
            .as_ref()
            .context("Meros Runtime unavailable")?
            .submit_daily(
                self.paths.vault_root(),
                timezone,
                mode,
                request.clone(),
                published,
                active,
            )?;
        Ok((timezone, verify, ticket))
    }

    pub(crate) fn finish_daily(
        &mut self,
        timezone: Tz,
        verify: bool,
        reply: Result<Result<DailyUpdate, MerosGraphError>, RuntimeError>,
    ) -> Response {
        let update = match reply
            .map_err(MerosGraphError::from)
            .and_then(|result| result)
        {
            Ok(update) => update,
            Err(error) => return self.failed_view(error.into()),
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
        match update.page {
            Ok(page) => Response::Daily(page),
            Err(error) => Response::Error {
                code: daily_error_code(&error),
                message: error.to_string(),
            },
        }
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
