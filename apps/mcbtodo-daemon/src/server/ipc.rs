//! A bounded set of connections, one FIFO for Vault operations and at most
//! one active observation. Only the daemon loop mutates subscriber state.
use super::*;
use crate::runtime::views::Reply;
use crate::runtime::views::{Query, Read, Write, WriteResult};
use connection::Responder;
use std::{collections::VecDeque, sync::Arc};
#[cfg(feature = "meros-graph")]
use {
    mcbtodo_application::meros_graph::{CommandTicket, DailyRequest, DailyTicket, ViewTicket},
    mcbtodo_protocol::DailyQuery,
    rustix::event::{EventfdFlags, eventfd},
    std::{
        os::fd::OwnedFd,
        pin::Pin,
        task::{Context as TaskContext, Poll, Wake, Waker},
    },
};

const MAX_CLIENTS: usize = 16;

#[cfg(all(test, feature = "meros-graph"))]
mod tests;

#[cfg(feature = "meros-graph")]
struct Signal(OwnedFd);

#[cfg(feature = "meros-graph")]
impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        while let Err(Errno::INTR) = rustix::io::write(&self.0, &1u64.to_ne_bytes()) {}
    }
}

#[cfg(feature = "meros-graph")]
pub(super) enum Pending {
    Planning {
        timezone: Tz,
        verify: bool,
        ticket: CommandTicket<mcbtodo_domain::planning::PlanResponse>,
    },
    Edit {
        timezone: Tz,
        ticket: CommandTicket<mcbtodo_protocol::EditReceipt>,
    },
    DoneBatch {
        timezone: Tz,
        ticket: CommandTicket<mcbtodo_protocol::DoneBatchReceipt>,
    },
    Done {
        timezone: Tz,
        ticket: CommandTicket<mcbtodo_protocol::DoneReceipt>,
    },
    Daily {
        request: DailyRequest,
        timezone: Tz,
        verify: bool,
        ticket: DailyTicket,
    },
    Read {
        query: Query,
        verify: bool,
        ticket: ViewTicket,
    },
    Write {
        timezone: Tz,
        ticket: CommandTicket,
        reply: Box<dyn FnOnce(WriteResult) -> Response + Send>,
    },
}

#[cfg(feature = "meros-graph")]
impl Pending {
    fn matching_timezone(&self, candidate: &Request) -> Option<Tz> {
        match (self, candidate) {
            (Self::Read { query, .. }, _) if query.matches(candidate) => Some(query.timezone),
            (
                Self::Daily {
                    request, timezone, ..
                },
                Request::Daily {
                    query,
                    limit,
                    offset,
                    version,
                },
            ) if request.limit == *limit
                && request.offset == *offset
                && request.version == *version =>
            {
                let same = match (&request.query, query) {
                    (DailyQuery::Today { date: Some(day) }, DailyQuery::Today { date: None })
                    | (DailyQuery::Review { date: Some(day) }, DailyQuery::Review { date: None })
                        if *offset == 0 =>
                    {
                        *day == chrono::Utc::now().with_timezone(timezone).date_naive()
                    }
                    (pending, candidate) => pending == candidate,
                };
                same.then_some(*timezone)
            }
            _ => None,
        }
    }
}

#[cfg(feature = "meros-graph")]
struct Flight {
    job: Pending,
    readers: Vec<Responder>,
}

pub(super) struct Ipc {
    query_cache: Arc<QueryCache>,
    lanes: Vec<Connection>,
    queue: VecDeque<(Request, Responder)>,
    #[cfg(feature = "meros-graph")]
    signal: Arc<Signal>,
    #[cfg(feature = "meros-graph")]
    flight: Option<Flight>,
}

impl Ipc {
    pub(super) fn new(query_cache: Arc<QueryCache>) -> Result<Self> {
        Ok(Self {
            query_cache,
            lanes: vec![],
            queue: VecDeque::new(),
            #[cfg(feature = "meros-graph")]
            signal: Arc::new(Signal(eventfd(
                0,
                EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK,
            )?)),
            #[cfg(feature = "meros-graph")]
            flight: None,
        })
    }

    pub(super) fn busy(&self) -> bool {
        #[cfg(feature = "meros-graph")]
        {
            self.flight.is_some()
        }
        #[cfg(not(feature = "meros-graph"))]
        {
            false
        }
    }

    // Poll all sockets including incomplete clients and slow response writers.
    // The kernel backlog supplies backpressure when the limit is reached.
    pub(super) fn poll(&mut self, endpoint: &Endpoint, timeout: Option<&Timespec>) -> Result<()> {
        let accept = self.lanes.len() < MAX_CLIENTS;
        let mut fds: Vec<_> = self
            .lanes
            .iter()
            .map(|lane| PollFd::new(lane.wake(), PollFlags::IN))
            .collect();
        if accept {
            fds.push(PollFd::new(&endpoint.listener, PollFlags::IN));
        }
        #[cfg(feature = "meros-graph")]
        if self.busy() {
            fds.push(PollFd::new(&self.signal.0, PollFlags::IN));
        }
        match poll(&mut fds, timeout) {
            Err(Errno::INTR) | Ok(0) => return Ok(()),
            Err(error) => return Err(error).context("waiting for IPC"),
            Ok(_) => (),
        }
        #[cfg(feature = "meros-graph")]
        if self.busy() && !fds.last().unwrap().revents().is_empty() {
            while let Err(Errno::INTR) = rustix::io::read(&self.signal.0, &mut [0; 8]) {}
        }
        let accepting = accept && !fds[self.lanes.len()].revents().is_empty();
        let mut ready = [false; MAX_CLIENTS];
        for (flag, fd) in ready.iter_mut().zip(&fds) {
            *flag = !fd.revents().is_empty();
        }
        drop(fds);
        // Leave completed connections in place until all indices from
        // poll have been processed, preserving request admission order.
        let mut finished = [false; MAX_CLIENTS];
        for (i, lane) in self.lanes.iter_mut().enumerate() {
            if ready[i] {
                match lane.event()? {
                    ConnectionEvent::Request(request) => {
                        self.queue.push_back((request, lane.responder()))
                    }
                    ConnectionEvent::Finished => finished[i] = true,
                }
            }
        }
        let mut done = finished.into_iter();
        self.lanes.retain(|_| !done.next().unwrap());
        if accepting {
            while self.lanes.len() < MAX_CLIENTS {
                match endpoint.listener.accept() {
                    Ok((stream, _)) => {
                        match Connection::start(stream, Arc::clone(&self.query_cache)) {
                            Ok(connection) => self.lanes.push(connection),
                            Err(error) => {
                                eprintln!("mcbtodo-daemon: starting local connection: {error}");
                                break;
                            }
                        }
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) => return Err(err).context("accepting daemon connection"),
                }
            }
        }
        Ok(())
    }
}

enum Dispatch {
    Now(Reply),
    #[cfg(feature = "meros-graph")]
    Later(Pending),
}

impl Dispatch {
    fn one(response: Response) -> Self {
        Self::Now(Reply::One(response))
    }
}

impl Server {
    pub(super) fn dispatch(&mut self) {
        // Timer requests do not read or write the Vault. A blocked reader
        // must not hold up a timer checkpoint or status inquiry.
        for _ in 0..self.ipc.queue.len() {
            let (request, peer) = self.ipc.queue.pop_front().unwrap();
            if matches!(
                request,
                Request::Status
                    | Request::Start { .. }
                    | Request::Pause
                    | Request::Stop
                    | Request::FocusReport { .. }
            ) {
                let response = self.reply_now(request);
                peer.send(Reply::One(response));
            } else {
                self.ipc.queue.push_back((request, peer));
            }
        }
        while !self.ipc.busy() {
            let Some((request, peer)) = self.ipc.queue.pop_front() else {
                return;
            };
            match self.dispatch_one(request) {
                Dispatch::Now(reply) => peer.send(reply),
                #[cfg(feature = "meros-graph")]
                Dispatch::Later(job) => {
                    self.ipc.flight = Some(Flight {
                        job,
                        readers: vec![peer],
                    });
                    self.complete_flight();
                }
            }
        }
    }

    // Join only a contiguous prefix that was already waiting at the
    // validation barrier. A write or a different scope ends this flight.
    #[cfg(feature = "meros-graph")]
    pub(super) fn complete_flight(&mut self) {
        let Some(flight) = self.ipc.flight.as_mut() else {
            return;
        };
        let waker = Waker::from(self.ipc.signal.clone());
        let mut cx = TaskContext::from_waker(&waker);
        if let Some((request, _)) = self.ipc.queue.front()
            && let Some(timezone) = flight.job.matching_timezone(request)
            && self.runtime.can_join(timezone)
        {
            while self
                .ipc
                .queue
                .front()
                .is_some_and(|(candidate, _)| flight.job.matching_timezone(candidate).is_some())
            {
                flight.readers.push(self.ipc.queue.pop_front().unwrap().1);
            }
        }
        let response = match &mut flight.job {
            Pending::Planning {
                timezone,
                verify,
                ticket,
            } => {
                let Poll::Ready(result) = Pin::new(ticket).poll(&mut cx) else {
                    return;
                };
                Reply::One(self.runtime.finish_planning(*timezone, *verify, result))
            }
            Pending::Edit { timezone, ticket } => {
                let Poll::Ready(result) = Pin::new(ticket).poll(&mut cx) else {
                    return;
                };
                Reply::One(self.runtime.finish_daily_write(
                    *timezone,
                    result,
                    |mut receipt, projected| {
                        receipt.projection_updated = projected;
                        Response::Edited(Box::new(receipt))
                    },
                ))
            }
            Pending::DoneBatch { timezone, ticket } => {
                let Poll::Ready(result) = Pin::new(ticket).poll(&mut cx) else {
                    return;
                };
                Reply::One(self.runtime.finish_daily_write(
                    *timezone,
                    result,
                    |mut receipt, projected| {
                        receipt.projection_updated = projected;
                        Response::DoneBatch(Box::new(receipt))
                    },
                ))
            }
            Pending::Done { timezone, ticket } => {
                let Poll::Ready(result) = Pin::new(ticket).poll(&mut cx) else {
                    return;
                };
                Reply::One(self.runtime.finish_daily_write(
                    *timezone,
                    result,
                    |mut receipt, projected| {
                        receipt.projection_updated = projected;
                        Response::Done(Box::new(receipt))
                    },
                ))
            }
            Pending::Read {
                query,
                verify,
                ticket,
            } => {
                let Poll::Ready(result) = Pin::new(ticket).poll(&mut cx) else {
                    return;
                };
                self.runtime.finish_views(*query, *verify, result)
            }
            Pending::Daily {
                timezone,
                verify,
                ticket,
                ..
            } => {
                let Poll::Ready(result) = Pin::new(ticket).poll(&mut cx) else {
                    return;
                };
                Reply::One(self.runtime.finish_daily(*timezone, *verify, result))
            }
            Pending::Write {
                timezone, ticket, ..
            } => {
                if let Poll::Ready(result) = Pin::new(ticket).poll(&mut cx) {
                    let result = self.runtime.finish_write(*timezone, result);
                    let mut done = self.ipc.flight.take().unwrap();
                    let Pending::Write { reply, .. } = done.job else {
                        unreachable!()
                    };
                    done.readers.pop().unwrap().send(Reply::One(reply(result)));
                }
                return;
            }
        };
        if matches!(
            &response,
            Reply::One(Response::Done(_) | Response::DoneBatch(_) | Response::Edited(_))
        ) || matches!(&response, Reply::One(Response::Planning(mcbtodo_domain::planning::PlanResponse::Plan(plan))) if plan.status != mcbtodo_domain::planning::PlanStatus::Draft)
        {
            self.workspace.invalidate_query_cache();
        }
        let mut readers = self.ipc.flight.take().unwrap().readers;
        let first = readers.pop().unwrap();
        if readers.is_empty() {
            first.send(response);
        } else {
            let shared = response.shared();
            for peer in readers {
                peer.send(shared.clone());
            }
            first.send(shared);
        }
    }

    fn dispatch_one(&mut self, request: Request) -> Dispatch {
        match request {
            #[cfg(feature = "meros-graph")]
            Request::Planning { action } => match self.runtime.begin_planning(action) {
                Ok((timezone, verify, ticket)) => Dispatch::Later(Pending::Planning {
                    timezone,
                    verify,
                    ticket,
                }),
                Err(error) => Dispatch::one(Response::Error {
                    code: ErrorCode::ServiceUnavailable,
                    message: error.to_string(),
                }),
            },
            #[cfg(feature = "meros-graph")]
            Request::Edit { edit } => match self.runtime.begin_edit(edit) {
                Ok((timezone, ticket)) => Dispatch::Later(Pending::Edit { timezone, ticket }),
                Err(error) => Dispatch::one(Response::Error {
                    code: ErrorCode::ServiceUnavailable,
                    message: error.to_string(),
                }),
            },
            #[cfg(feature = "meros-graph")]
            Request::DoneBatch { targets } => match self.runtime.begin_done_batch(targets) {
                Ok((timezone, ticket)) => Dispatch::Later(Pending::DoneBatch { timezone, ticket }),
                Err(error) => Dispatch::one(Response::Error {
                    code: ErrorCode::ServiceUnavailable,
                    message: error.to_string(),
                }),
            },
            #[cfg(feature = "meros-graph")]
            Request::Done { target, revision } => match self.runtime.begin_done(target, revision) {
                Ok((timezone, ticket)) => Dispatch::Later(Pending::Done { timezone, ticket }),
                Err(error) => Dispatch::one(Response::Error {
                    code: ErrorCode::ServiceUnavailable,
                    message: error.to_string(),
                }),
            },
            #[cfg(feature = "meros-graph")]
            Request::Daily {
                query,
                limit,
                offset,
                version,
            } => {
                if self.runtime.work_unit_graph.is_none() {
                    return Dispatch::one(Response::Error {
                        code: ErrorCode::ServiceUnavailable,
                        message: "Meros Runtime unavailable in mcbtodo-daemon".into(),
                    });
                }
                let mut request = DailyRequest {
                    query,
                    limit,
                    offset,
                    version,
                };
                match self.runtime.begin_daily(&mut request) {
                    Ok((timezone, verify, ticket)) => Dispatch::Later(Pending::Daily {
                        request,
                        timezone,
                        verify,
                        ticket,
                    }),
                    Err(error) => Dispatch::one(self.runtime.failed_view(error)),
                }
            }
            #[cfg(not(feature = "meros-graph"))]
            Request::Daily { .. }
            | Request::Planning { .. }
            | Request::Edit { .. }
            | Request::Done { .. }
            | Request::DoneBatch { .. } => Dispatch::one(Response::Error {
                code: ErrorCode::ServiceUnavailable,
                message: "Daily queries require a Meros-enabled mcbtodo-daemon".into(),
            }),
            Request::Views {
                start,
                through,
                timezone,
                base,
            } => {
                let (window, timezone) = match calendar_window(start, through, &timezone) {
                    Ok(scope) => scope,
                    Err(message) => {
                        return Dispatch::one(Response::Error {
                            code: ErrorCode::InvalidRequest,
                            message: message.into(),
                        });
                    }
                };
                let query = Query {
                    timezone,
                    window,
                    base,
                };
                match self.runtime.begin_views(query) {
                    Read::Ready(reply) => {
                        #[cfg(feature = "meros-graph")]
                        if let Reply::Shared(_) = &reply {
                            // These callers were all queued before the cache was
                            // validated. Reuse that single check up to a barrier.
                            while self
                                .ipc
                                .queue
                                .front()
                                .is_some_and(|(r, _)| query.matches(r))
                            {
                                self.ipc.queue.pop_front().unwrap().1.send(reply.clone());
                            }
                        }
                        Dispatch::Now(reply)
                    }
                    #[cfg(feature = "meros-graph")]
                    Read::Pending(ticket, verify) => Dispatch::Later(Pending::Read {
                        query,
                        verify,
                        ticket,
                    }),
                }
            }
            Request::CreateWorkItem {
                item_id,
                title,
                body,
                priority,
                tags,
            } => self.create_in_vault(
                "WorkItem",
                item_id,
                move |commands| {
                    commands.try_create_work_item(
                        WorkItem {
                            priority,
                            tags,
                            ..WorkItem::new(item_id)
                        },
                        title,
                        body,
                    )
                },
                move |synced| Response::WorkItemCreated { item_id, synced },
            ),
            Request::CreateScopedWorkItem {
                item_id,
                title,
                body,
                priority,
                tags,
                placement,
                expected_revision,
            } => self.create_in_vault(
                "WorkItem",
                item_id,
                move |commands| {
                    commands.create_work_item_at(
                        WorkItem {
                            priority,
                            tags,
                            ..WorkItem::new(item_id)
                        }
                        .with_placement(Some(placement)),
                        title,
                        body,
                        &expected_revision,
                        true,
                    )
                },
                move |synced| Response::WorkItemCreated { item_id, synced },
            ),
            Request::SetWorkItemStatus {
                item_id,
                revision,
                status,
            } => self.write_in_vault(
                "WorkItem status",
                item_id,
                move |commands| commands.set_work_item_status(item_id, &revision, status, true),
                move |document, synced| Response::WorkItemStatusSet {
                    item_id,
                    revision: document.revision.digest(),
                    synced,
                },
            ),
            Request::EditWorkItemPlanning {
                item_id,
                revision,
                edit,
            } => self.write_in_vault(
                "WorkItem planning",
                item_id,
                move |commands| commands.edit_work_item_planning(item_id, &revision, edit, true),
                move |document, synced| Response::WorkItemPlanningEdited {
                    item_id,
                    revision: document.revision.digest(),
                    synced,
                },
            ),
            Request::PatchWorkItem {
                item_id,
                revision,
                patch,
            } => self.write_in_vault(
                "WorkItem properties",
                item_id,
                move |commands| commands.patch_work_item(item_id, &revision, patch, true),
                move |document, synced| Response::WorkItemPatched {
                    item_id,
                    revision: document.revision.digest(),
                    synced,
                },
            ),
            Request::EditWorkItemDependency {
                item_id,
                revision,
                edit,
            } => self.write_in_vault(
                "WorkItem dependency",
                item_id,
                move |commands| commands.edit_work_item_dependency(item_id, &revision, edit, true),
                move |document, synced| Response::WorkItemDependencyEdited {
                    item_id,
                    revision: document.revision.digest(),
                    synced,
                },
            ),
            Request::SetDeadline {
                id,
                revision,
                deadline,
            } => self.create_in_vault(
                "Deadline",
                id,
                move |commands| commands.try_set_deadline(id, deadline, &revision),
                move |synced| Response::DeadlineSet { synced },
            ),
            Request::SetWorkUnitDependencies {
                target,
                prerequisites,
                revision,
            } => self.create_in_vault(
                "WorkUnit dependencies",
                target,
                move |commands| {
                    commands.try_set_work_unit_dependencies(target, prerequisites, &revision)
                },
                move |synced| Response::WorkUnitDependenciesSet { synced },
            ),
            Request::TriageInbox {
                inbox_id,
                project_id,
                inbox_revision,
            } => self.create_in_vault(
                "Inbox assignment",
                inbox_id,
                move |commands| {
                    commands.try_triage_inbox_entry(inbox_id, project_id, &inbox_revision)
                },
                move |synced| Response::InboxTriaged { synced },
            ),
            Request::CaptureTask {
                task_id,
                project_id,
                project_revision,
                title,
            } => self.create_in_vault(
                "Task",
                task_id,
                move |commands| {
                    commands.try_capture_task(task_id, project_id, &title, &project_revision)
                },
                move |synced| Response::TaskCaptured { task_id, synced },
            ),
            Request::CreateAllDayEvent {
                event_id,
                title,
                start,
                through,
            } => {
                let span = match DateSpan::new(start, through) {
                    Ok(span) => span,
                    Err(error) => {
                        return Dispatch::one(Response::Error {
                            code: ErrorCode::InvalidRequest,
                            message: error.to_string(),
                        });
                    }
                };
                self.create_in_vault(
                    "All-day event",
                    event_id,
                    move |commands| commands.try_create_all_day_event(event_id, span, title),
                    move |synced| Response::AllDayEventCreated { event_id, synced },
                )
            }
            Request::CreatePlannedProject {
                project_id,
                title,
                dates,
            } => {
                let (label, plan) = match dates {
                    ProjectDates::ActivePeriod { start, through } => {
                        let span = match DateSpan::new(start, through) {
                            Ok(span) => span,
                            Err(error) => {
                                return Dispatch::one(Response::Error {
                                    code: ErrorCode::InvalidRequest,
                                    message: error.to_string(),
                                });
                            }
                        };
                        ("Project", ProjectPlan::ActivePeriod(span))
                    }
                    ProjectDates::Deadline { due } => ("Deadline", ProjectPlan::Deadline(due)),
                };
                self.create_in_vault(
                    label,
                    project_id,
                    move |commands| commands.try_create_planned_project(project_id, plan, title),
                    move |synced| Response::PlannedProjectCreated { project_id, synced },
                )
            }
            Request::CreateReminder {
                reminder_id,
                target_id,
                title,
                at,
            } => self.create_in_vault(
                "Reminder",
                reminder_id,
                move |commands| {
                    commands.try_create_one_time_reminder(reminder_id, target_id, at, title)
                },
                move |synced| Response::ReminderCreated {
                    reminder_id,
                    synced,
                },
            ),
            Request::CreateTimeBlock {
                work_unit_id,
                work_unit_revision,
                start,
                end,
            } => self.create_in_vault(
                "Time block",
                work_unit_id,
                move |commands| {
                    commands.try_create_busy_time_block(
                        work_unit_id,
                        start,
                        end,
                        &work_unit_revision,
                    )
                },
                move |synced| Response::TimeBlockCreated {
                    work_unit_id,
                    synced,
                },
            ),
            req => Dispatch::one(self.reply_now(req)),
        }
    }
    fn create_in_vault(
        &mut self,
        label: &'static str,
        id: Uuid,
        create: impl FnOnce(VaultCommands) -> Result<PersistedDocument, WriteError> + Send + 'static,
        created: impl FnOnce(bool) -> Response + Send + 'static,
    ) -> Dispatch {
        self.write_in_vault(label, id, create, move |_, synced| created(synced))
    }

    fn write_in_vault(
        &mut self,
        label: &'static str,
        id: Uuid,
        create: impl FnOnce(VaultCommands) -> Result<PersistedDocument, WriteError> + Send + 'static,
        written: impl FnOnce(PersistedDocument, bool) -> Response + Send + 'static,
    ) -> Dispatch {
        let paths = self.runtime.paths();
        let timezone = match paths.load_config() {
            Ok(config) => config.timezone,
            Err(error) => {
                eprintln!(
                    "mcbtodo-daemon: loading workspace configuration for {label} creation: {error:#}"
                );
                return Dispatch::one(Response::Error {
                    code: ErrorCode::Internal,
                    message: "could not load workspace configuration".into(),
                });
            }
        };
        let cache = self.workspace.query_cache();
        let reply = move |result| {
            cache.invalidate();
            write_reply(result, label, id, written)
        };
        match self.runtime.begin_write(timezone, create) {
            Write::Ready(result) => Dispatch::one(reply(result)),
            #[cfg(feature = "meros-graph")]
            Write::Pending(ticket) => Dispatch::Later(Pending::Write {
                timezone,
                ticket,
                reply: Box::new(reply),
            }),
        }
    }
}

fn write_reply(
    result: WriteResult,
    label: &str,
    id: Uuid,
    written: impl FnOnce(PersistedDocument, bool) -> Response,
) -> Response {
    let error = match result {
        Ok(document) => return written(document, true),
        Err(WriteError::BatchUncertain(err)) => {
            eprintln!("mcbtodo-daemon: result of {label} {id} is unknown: {err:#}");
            return Response::Error {
                code: ErrorCode::Internal,
                message: "Vault write may have completed. Check the Vault before retrying.".into(),
            };
        }
        Err(WriteError::PublishedButNotSynced { document, source }) => {
            if document.id != id {
                eprintln!(
                    "mcbtodo-daemon: syncing related document {}: {source}",
                    document.id
                );
                return Response::Error {
                    code: ErrorCode::Internal,
                    message: format!(
                        "Task {} is visible but its durability is uncertain. The Inbox assignment was not saved. Reopen the Inbox before retrying.",
                        document.id
                    ),
                };
            }
            eprintln!("mcbtodo-daemon: syncing published {label} {id}: {source}");
            return written(document, false);
        }
        Err(error) => error,
    };
    let (code, message) = match &error {
        WriteError::StaleRevision { .. }
        | WriteError::DeadlineTargetNotFound { .. }
        | WriteError::ProjectNotFound { .. }
        | WriteError::InboxEntryNotFound { .. }
        | WriteError::WorkUnitNotFound { .. } => (ErrorCode::StaleRevision, error.to_string()),
        WriteError::DuplicateId { .. } | WriteError::DestinationExists { .. } => (
            ErrorCode::Conflict,
            format!("{label} ID {id} is already in use"),
        ),
        WriteError::Storage(cause)
            if cause
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == io::ErrorKind::WouldBlock) =>
        {
            (ErrorCode::Conflict, "Vault is busy".into())
        }
        WriteError::InvalidDocument(_)
        | WriteError::InvalidWorkItemTransition { .. }
        | WriteError::UnsupportedWorkItemField { .. } => {
            (ErrorCode::InvalidRequest, error.to_string())
        }
        WriteError::WorkItemBlocked { .. } => (ErrorCode::Conflict, error.to_string()),
        WriteError::ReminderTargetNotFound { .. } | WriteError::NativeWorkItemRequired { .. } => {
            (ErrorCode::NotFound, error.to_string())
        }
        _ => {
            eprintln!("mcbtodo-daemon: creating {label} {id}: {error:#}");
            (
                ErrorCode::Internal,
                format!("could not save {label} to the Vault"),
            )
        }
    };
    Response::Error { code, message }
}
