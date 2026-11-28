use std::collections::BTreeSet;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::{Datelike, NaiveDate};
use chrono_tz::Tz;
use mcbtodo_application::{ProjectPlan, VaultCommands, VaultQueries};
use mcbtodo_domain::{DependencyOperation, WorkItem, time::DateSpan};
use mcbtodo_execution::notification::NotifySend;
use mcbtodo_platform::WorkspacePaths;
use mcbtodo_protocol::{ErrorCode, ProjectDates, Request, Response};
use mcbtodo_storage_sqlite::focus::FocusStore;
use mcbtodo_storage_sqlite::run_store::RunStore;
use mcbtodo_vault::{PersistedDocument, WriteError};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use uuid::Uuid;

use crate::endpoint::Endpoint;
use crate::notifications::{DesktopNotifications, reminders::ReminderPoller};
use crate::runtime::Runtime;
use crate::timer::Timer;
use crate::worker_process::LinuxWorkerLauncher;
use crate::workspace_service::{QueryCache, WorkspaceService};

mod connection;

use connection::{Connection, ConnectionEvent};

pub struct Server {
    connection: Option<Connection>,
    endpoint: Endpoint,
    timer: Timer,
    runtime: Runtime,
    workspace: WorkspaceService,
    desktop: Option<DesktopNotifications>,
    reminders: ReminderPoller,
}

impl Server {
    pub fn open(paths: WorkspacePaths, worker_slots: u8) -> Result<Self> {
        let state_dir = paths.state_dir();
        let socket_path = paths.socket_path();
        let lock_path = paths.daemon_lock_path();
        Self::open_components(&state_dir, &socket_path, &lock_path, paths, worker_slots)
    }

    #[cfg(test)]
    fn open_with_paths(
        state_dir: &Path,
        socket_path: &Path,
        paths: WorkspacePaths,
    ) -> Result<Self> {
        let lock_path = state_dir.join("mcbtodo-daemon.lock");
        Self::open_components(
            state_dir,
            socket_path,
            &lock_path,
            paths,
            crate::DEFAULT_WORKER_SLOTS,
        )
    }

    fn open_components(
        state_dir: &Path,
        socket_path: &Path,
        lock_path: &Path,
        paths: WorkspacePaths,
        worker_slots: u8,
    ) -> Result<Self> {
        let endpoint = Endpoint::bind(state_dir, socket_path, lock_path)?;
        let path = if state_dir == paths.state_dir() {
            paths.focus_database_path()
        } else {
            state_dir.join("focus.sqlite3")
        };
        let (focus, recovered) =
            FocusStore::open(&path).with_context(|| format!("opening {}", path.display()))?;
        let timer = Timer::new(focus, recovered);
        let workflow_path = if state_dir == paths.state_dir() {
            paths.workflow_database_path()
        } else {
            state_dir.join("workflow.sqlite3")
        };
        let workflow = RunStore::open(&workflow_path)
            .with_context(|| format!("opening {}", workflow_path.display()))?;
        let runtime = Runtime::new(
            state_dir,
            paths.clone(),
            workflow,
            LinuxWorkerLauncher,
            worker_slots,
        )?;
        let workspace = WorkspaceService::open(paths);
        let reminders = ReminderPoller::start()?;
        let desktop = if let Some(sink) = NotifySend::for_session() {
            match DesktopNotifications::start(runtime.notifications(), sink) {
                Ok(desktop) => {
                    runtime.notifications().recover_reminder_deliveries()?;
                    Some(desktop)
                }
                Err(error) => {
                    eprintln!("mcbtodo-daemon: starting desktop notifications: {error:#}");
                    None
                }
            }
        } else {
            None
        };
        Ok(Self {
            connection: None,
            endpoint,
            timer,
            runtime,
            workspace,
            desktop,
            reminders,
        })
    }

    pub fn run(mut self) -> Result<()> {
        loop {
            self.step()?;
        }
    }

    fn step(&mut self) -> Result<()> {
        let focus_wait = self
            .timer
            .checkpoint_due()
            .map(|due| due.saturating_duration_since(Instant::now()));
        let runtime_wait = self.runtime.wait_timeout()?;
        let timeout = focus_wait
            .into_iter()
            .chain(runtime_wait)
            .chain(self.workspace.wait_timeout())
            .chain(self.reminders.wait_timeout())
            .min()
            .map(|left| Timespec {
                tv_sec: left.as_secs() as i64,
                tv_nsec: left.subsec_nanos().into(),
            });
        let mut fds = [match &self.connection {
            Some(connection) => PollFd::new(connection.wake(), PollFlags::IN),
            None => PollFd::new(&self.endpoint.listener, PollFlags::IN),
        }];
        let ready = match poll(&mut fds, timeout.as_ref()) {
            Err(Errno::INTR) => return Ok(()),
            Err(error) => return Err(error).context("waiting for a daemon connection"),
            Ok(ready) => ready,
        };
        self.timer
            .checkpoint(Instant::now())
            .context("checkpointing focus timer")?;
        self.runtime
            .poll_workers_and_triggers()
            .context("advancing workflow queue")?;
        // Preserve reload order between trigger delivery and run admission.
        self.workspace.tick();
        self.runtime
            .advance_pending()
            .context("advancing workflow queue")?;
        let (generation, reminders) = self.workspace.reminder_snapshot();
        match self
            .reminders
            .tick(self.runtime.notifications(), generation, reminders)
        {
            Ok(_published) => {
                if let Some(desktop) = &mut self.desktop
                    && let Err(error) = desktop.dispatch_reminders(self.runtime.notifications())
                {
                    eprintln!("mcbtodo-daemon: dispatching reminder deliveries: {error:#}");
                }
            }
            Err(error) => eprintln!("mcbtodo-daemon: publishing reminders: {error:#}"),
        }
        if ready != 0 {
            self.handle_ipc_event()?;
        }
        if let Some(desktop) = &mut self.desktop
            && let Err(error) = desktop.dispatch(self.runtime.notifications())
        {
            eprintln!("mcbtodo-daemon: dispatching desktop notifications: {error:#}");
        }
        Ok(())
    }

    fn handle_ipc_event(&mut self) -> Result<()> {
        if let Some(mut connection) = self.connection.take() {
            if let ConnectionEvent::Request(request) = connection.event()? {
                connection.reply(self.reply(request));
                self.connection = Some(connection);
            }
        } else {
            match self.endpoint.listener.accept() {
                Ok((stream, _)) => match Connection::start(stream, self.workspace.query_cache()) {
                    Ok(connection) => self.connection = Some(connection),
                    Err(error) => {
                        eprintln!("mcbtodo-daemon: starting local connection: {error}")
                    }
                },
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                Err(error) => return Err(error).context("accepting daemon connection"),
            }
        }
        Ok(())
    }

    fn reply(&mut self, request: Request) -> Response {
        match request {
            Request::Workflow(command) => self.runtime.handle(command),
            Request::VaultWatch => Response::VaultWatch(self.workspace.watch_status()),
            Request::Calendar {
                start,
                through,
                timezone,
            }
            | Request::CalendarStream {
                start,
                through,
                timezone,
            } => query_calendar(self.workspace.paths(), start, through, &timezone),
            Request::Outline { timezone } => query_outline(self.workspace.paths(), &timezone),
            Request::QueryWorkItems { .. } => unreachable!("handled by the connection lane"),
            Request::DocumentSource { id } => query_document_source(self.workspace.paths(), id),
            Request::DeadlineContext { id } => query_deadline(self.workspace.paths(), id),
            Request::WorkItemEvidence { item_id } => {
                query_work_item_evidence(self.workspace.paths(), item_id)
            }
            Request::WorkItemHistory { item_id } => {
                query_work_item_history(self.workspace.paths(), item_id)
            }
            Request::SetDeadline {
                id,
                revision,
                deadline,
            } => create_in_vault(
                &self.workspace,
                "Deadline",
                id,
                |commands| commands.try_set_deadline(id, deadline, &revision),
                |synced| Response::DeadlineSet { synced },
            ),
            Request::Inbox => query_inbox(self.workspace.paths()),
            Request::WorkUnitGraph { timezone } => {
                query_work_unit_graph(self.workspace.paths(), &timezone)
            }
            Request::PreviewWorkUnitDependencyChange {
                target,
                sources,
                operation,
                timezone,
            } => preview_work_unit_dependency_change(
                self.workspace.paths(),
                target,
                &sources,
                operation,
                &timezone,
            ),
            Request::SetWorkUnitDependencies {
                target,
                prerequisites,
                revision,
            } => create_in_vault(
                &self.workspace,
                "WorkUnit dependencies",
                target,
                |commands| {
                    commands.try_set_work_unit_dependencies(target, prerequisites, &revision)
                },
                |synced| Response::WorkUnitDependenciesSet { synced },
            ),
            Request::TriageInbox {
                inbox_id,
                project_id,
                inbox_revision,
            } => create_in_vault(
                &self.workspace,
                "Inbox assignment",
                inbox_id,
                |commands| commands.try_triage_inbox_entry(inbox_id, project_id, &inbox_revision),
                |synced| Response::InboxTriaged { synced },
            ),
            Request::CaptureTask {
                task_id,
                project_id,
                project_revision,
                title,
            } => create_in_vault(
                &self.workspace,
                "Task",
                task_id,
                |commands| {
                    commands.try_capture_task(task_id, project_id, &title, &project_revision)
                },
                |synced| Response::TaskCaptured { task_id, synced },
            ),
            Request::CreateWorkItem {
                item_id,
                title,
                body,
                priority,
                tags,
            } => create_in_vault(
                &self.workspace,
                "WorkItem",
                item_id,
                |commands| {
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
                |synced| Response::WorkItemCreated { item_id, synced },
            ),
            Request::CreateScopedWorkItem {
                item_id,
                title,
                body,
                priority,
                tags,
                placement,
                expected_revision,
            } => create_in_vault(
                &self.workspace,
                "WorkItem",
                item_id,
                |commands| {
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
                |synced| Response::WorkItemCreated { item_id, synced },
            ),
            Request::SetWorkItemStatus {
                item_id,
                revision,
                status,
            } => write_in_vault(
                &self.workspace,
                "WorkItem status",
                item_id,
                |commands| commands.set_work_item_status(item_id, &revision, status, true),
                |document, synced| Response::WorkItemStatusSet {
                    item_id,
                    revision: document.revision.digest(),
                    synced,
                },
            ),
            Request::EditWorkItemPlanning {
                item_id,
                revision,
                edit,
            } => write_in_vault(
                &self.workspace,
                "WorkItem planning",
                item_id,
                |commands| commands.edit_work_item_planning(item_id, &revision, edit, true),
                |document, synced| Response::WorkItemPlanningEdited {
                    item_id,
                    revision: document.revision.digest(),
                    synced,
                },
            ),
            Request::PatchWorkItem {
                item_id,
                revision,
                patch,
            } => write_in_vault(
                &self.workspace,
                "WorkItem properties",
                item_id,
                |commands| commands.patch_work_item(item_id, &revision, patch, true),
                |document, synced| Response::WorkItemPatched {
                    item_id,
                    revision: document.revision.digest(),
                    synced,
                },
            ),
            Request::EditWorkItemDependency {
                item_id,
                revision,
                edit,
            } => write_in_vault(
                &self.workspace,
                "WorkItem dependency",
                item_id,
                |commands| commands.edit_work_item_dependency(item_id, &revision, edit, true),
                |document, synced| Response::WorkItemDependencyEdited {
                    item_id,
                    revision: document.revision.digest(),
                    synced,
                },
            ),
            Request::PreviewWorkItemBatch { selection } => {
                let preview = (|| -> Result<Response> {
                    let selection = serde_json::from_value(selection)?;
                    let preview = self
                        .workspace
                        .commands()?
                        .review_work_item_batch(selection)?;
                    Ok(Response::WorkItemBatchPreview {
                        preview: serde_json::to_value(preview)?,
                    })
                })();
                preview.unwrap_or_else(batch_error)
            }
            Request::CommitWorkItemBatch { confirmation } => {
                let receipt = (|| -> Result<Response> {
                    let confirmation = serde_json::from_value(confirmation)?;
                    let receipt = self
                        .workspace
                        .commands()?
                        .commit_work_item_batch(confirmation, true)?;
                    self.workspace.invalidate_query_cache();
                    Ok(Response::WorkItemBatchCommitted {
                        receipt: serde_json::to_value(receipt)?,
                    })
                })();
                receipt.unwrap_or_else(batch_error)
            }
            Request::CreateAllDayEvent {
                event_id,
                title,
                start,
                through,
            } => {
                let span = match DateSpan::new(start, through) {
                    Ok(span) => span,
                    Err(error) => {
                        return Response::Error {
                            code: ErrorCode::InvalidRequest,
                            message: error.to_string(),
                        };
                    }
                };
                create_in_vault(
                    &self.workspace,
                    "All-day event",
                    event_id,
                    |commands| commands.try_create_all_day_event(event_id, span, title),
                    |synced| Response::AllDayEventCreated { event_id, synced },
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
                                return Response::Error {
                                    code: ErrorCode::InvalidRequest,
                                    message: error.to_string(),
                                };
                            }
                        };
                        ("Project", ProjectPlan::ActivePeriod(span))
                    }
                    ProjectDates::Deadline { due } => ("Deadline", ProjectPlan::Deadline(due)),
                };
                create_in_vault(
                    &self.workspace,
                    label,
                    project_id,
                    |commands| commands.try_create_planned_project(project_id, plan, title),
                    |synced| Response::PlannedProjectCreated { project_id, synced },
                )
            }
            Request::CreateReminder {
                reminder_id,
                target_id,
                title,
                at,
            } => create_in_vault(
                &self.workspace,
                "Reminder",
                reminder_id,
                |commands| commands.try_create_one_time_reminder(reminder_id, target_id, at, title),
                |synced| Response::ReminderCreated {
                    reminder_id,
                    synced,
                },
            ),
            Request::CreateTimeBlock {
                work_unit_id,
                work_unit_revision,
                start,
                end,
            } => create_in_vault(
                &self.workspace,
                "Time block",
                work_unit_id,
                |commands| {
                    commands.try_create_busy_time_block(
                        work_unit_id,
                        start,
                        end,
                        &work_unit_revision,
                    )
                },
                |synced| Response::TimeBlockCreated {
                    work_unit_id,
                    synced,
                },
            ),
            Request::ListNotifications { before } => {
                match self.runtime.notifications().workflow_page(before) {
                    Ok(page) => Response::Notifications(page),
                    Err(error) => {
                        eprintln!("mcbtodo-daemon: loading notifications: {error:#}");
                        Response::Error {
                            code: ErrorCode::Internal,
                            message: "could not load notifications".into(),
                        }
                    }
                }
            }
            Request::ListReminderNotifications { before } => {
                match self.runtime.notifications().reminder_page(before) {
                    Ok(page) => Response::ReminderNotifications(page),
                    Err(error) => {
                        eprintln!("mcbtodo-daemon: loading reminder notifications: {error:#}");
                        Response::Error {
                            code: ErrorCode::Internal,
                            message: "could not load reminder notifications".into(),
                        }
                    }
                }
            }
            Request::FocusReport { date, timezone } => match timezone.parse::<Tz>() {
                Ok(zone) if (1..=9999).contains(&date.year()) => {
                    match self.timer.daily_report(date, zone, Instant::now()) {
                        Ok(report) => Response::FocusReport(report),
                        Err(error) => {
                            eprintln!("mcbtodo-daemon: focus report: {error:#}");
                            Response::Error {
                                code: ErrorCode::Internal,
                                message: "could not load focus history".into(),
                            }
                        }
                    }
                }
                _ => Response::Error {
                    code: ErrorCode::InvalidRequest,
                    message: "expected an IANA timezone and a date with a year from 0001 to 9999"
                        .into(),
                },
            },
            command => match self.timer.apply(command, Instant::now()) {
                Ok(Ok(status)) => Response::Status(status),
                Ok(Err(message)) => Response::Error {
                    code: ErrorCode::Conflict,
                    message: message.into(),
                },
                Err(error) => {
                    eprintln!("mcbtodo-daemon: focus timer: {error:#}");
                    Response::Error {
                        code: ErrorCode::Internal,
                        message: "could not persist focus timer".into(),
                    }
                }
            },
        }
    }
}

fn batch_error(error: anyhow::Error) -> Response {
    let busy = error.chain().any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|error| error.kind() == io::ErrorKind::WouldBlock)
    });
    Response::Error {
        code: if busy {
            ErrorCode::Conflict
        } else {
            ErrorCode::InvalidRequest
        },
        message: if busy {
            "Vault is busy · no selected documents written".into()
        } else {
            format!("{error:#}").chars().take(1024).collect()
        },
    }
}

fn query_calendar(
    paths: &WorkspacePaths,
    start: NaiveDate,
    through: NaiveDate,
    timezone: &str,
) -> Response {
    let (Ok(window), Ok(timezone)) = (DateSpan::new(start, through), timezone.parse::<Tz>()) else {
        return Response::Error {
            code: ErrorCode::InvalidRequest,
            message: "expected an ordered date range and an IANA timezone".into(),
        };
    };
    if !(1..=9999).contains(&start.year())
        || !(1..=9999).contains(&through.year())
        || (through - start).num_days() >= 366
    {
        return Response::Error {
            code: ErrorCode::InvalidRequest,
            message: "expected at most 366 inclusive dates with years from 0001 to 9999".into(),
        };
    }
    // A fresh validated snapshot includes writes acknowledged by earlier requests.
    match VaultQueries::new(paths.vault_root(), timezone).calendar(window) {
        Ok(items) => Response::Calendar { items },
        Err(error) => {
            eprintln!("mcbtodo-daemon: loading calendar: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not load the default Vault calendar; check the daemon log".into(),
            }
        }
    }
}

fn query_work_items(
    query_cache: &QueryCache,
    timezone: &str,
    as_of: chrono::DateTime<chrono::Utc>,
    preset: Option<&str>,
    query_json: Option<&str>,
) -> Response {
    use mcbtodo_application::work_query::{self, QueryContext};
    let validate = || -> Result<_> {
        let timezone = timezone
            .parse::<Tz>()
            .map_err(|_| anyhow::anyhow!("expected an IANA timezone"))?;
        let query = work_query::parse(preset, query_json)?;
        let context = QueryContext::new(timezone, as_of)?;
        Ok((timezone, query, context))
    };
    let (timezone, query, context) = match validate() {
        Ok(request) => request,
        Err(error) => {
            return Response::Error {
                code: ErrorCode::InvalidRequest,
                message: error.to_string(),
            };
        }
    };
    let result = query_cache
        .snapshot(timezone)
        .and_then(|vault| work_query::query_work_items(&vault, &query, context))
        .and_then(|page| Ok(serde_json::from_slice(page.json())?));
    match result {
        Ok(page) => Response::WorkItemQuery { page },
        Err(error)
            if error.is::<work_query::InvalidDateRange>()
                || error.is::<work_query::ResultTooLarge>() =>
        {
            Response::Error {
                code: ErrorCode::InvalidRequest,
                message: error.to_string(),
            }
        }
        Err(error) => {
            eprintln!("mcbtodo-daemon: WorkItem query: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not query the default Vault; check the daemon log".into(),
            }
        }
    }
}

fn query_outline(paths: &WorkspacePaths, timezone: &str) -> Response {
    let Ok(timezone) = timezone.parse::<Tz>() else {
        return Response::Error {
            code: ErrorCode::InvalidRequest,
            message: "expected an IANA timezone".into(),
        };
    };
    match VaultQueries::new(paths.vault_root(), timezone).outline() {
        Ok(items) => Response::Outline { items, more: false },
        Err(error) => {
            eprintln!("mcbtodo-daemon: loading outline: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not load the default Vault outline; check the daemon log".into(),
            }
        }
    }
}

fn query_document_source(paths: &WorkspacePaths, id: Uuid) -> Response {
    match paths.load_config().and_then(|config| {
        VaultQueries::new(paths.vault_root(), config.timezone).document_source(id)
    }) {
        Ok(Some(path)) => Response::DocumentSource {
            unix_path: path.as_os_str().as_bytes().to_vec(),
        },
        Ok(None) => Response::Error {
            code: ErrorCode::NotFound,
            message: format!("No source document for {id}"),
        },
        Err(error) => {
            eprintln!("mcbtodo-daemon: locating document source: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not locate the default Vault document; check the daemon log".into(),
            }
        }
    }
}

fn query_deadline(paths: &WorkspacePaths, id: Uuid) -> Response {
    match paths.load_config().and_then(|config| {
        VaultQueries::new(paths.vault_root(), config.timezone).deadline_edit_context(id)
    }) {
        Ok(Some(context)) => Response::DeadlineContext {
            revision: context.revision.digest(),
            deadline: context.deadline,
        },
        Ok(None) => Response::Error {
            code: ErrorCode::NotFound,
            message: "Selection does not support deadlines".into(),
        },
        Err(error) => {
            eprintln!("mcbtodo-daemon: loading deadline: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not load the default Vault deadline; check the daemon log".into(),
            }
        }
    }
}

fn query_inbox(paths: &WorkspacePaths) -> Response {
    match paths
        .load_config()
        .and_then(|config| VaultQueries::new(paths.vault_root(), config.timezone).list_inbox())
    {
        Ok(items) => Response::Inbox { items, more: false },
        Err(error) => {
            eprintln!("mcbtodo-daemon: loading Inbox: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not load the default Vault Inbox; check the daemon log".into(),
            }
        }
    }
}

fn query_work_item_evidence(paths: &WorkspacePaths, id: Uuid) -> Response {
    match paths.load_config().and_then(|config| {
        VaultQueries::new(paths.vault_root(), config.timezone).work_item_evidence(id)
    }) {
        Ok(Some(item)) => Response::WorkItemEvidence(item),
        Ok(None) => Response::Error {
            code: ErrorCode::NotFound,
            message: format!("WorkItem {id} was not found"),
        },
        Err(error) => {
            eprintln!("mcbtodo-daemon: querying WorkItem Evidence: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not query default Vault Evidence; check the daemon log".into(),
            }
        }
    }
}

fn query_work_item_history(paths: &WorkspacePaths, item_id: Uuid) -> Response {
    match paths.load_config().and_then(|config| {
        VaultQueries::new(paths.vault_root(), config.timezone).work_item_history(item_id)
    }) {
        Ok(Some(items)) => Response::WorkItemHistory {
            item_id,
            items,
            more: false,
        },
        Ok(None) => Response::Error {
            code: ErrorCode::NotFound,
            message: format!("Native WorkItem {item_id} was not found"),
        },
        Err(error) => {
            eprintln!("mcbtodo-daemon: querying WorkItem history: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not query default Vault WorkItem history; check the daemon log"
                    .into(),
            }
        }
    }
}

fn query_work_unit_graph(paths: &WorkspacePaths, timezone: &str) -> Response {
    let Ok(timezone) = timezone.parse::<Tz>() else {
        return Response::Error {
            code: ErrorCode::InvalidRequest,
            message: "expected an IANA timezone".into(),
        };
    };
    match VaultQueries::new(paths.vault_root(), timezone).work_unit_graph() {
        Ok(graph) => Response::WorkUnitGraph {
            items: graph.nodes,
            more: false,
        },
        Err(error) => {
            eprintln!("mcbtodo-daemon: loading WorkUnit graph: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not load the default Vault WorkUnit graph; check the daemon log"
                    .into(),
            }
        }
    }
}

fn preview_work_unit_dependency_change(
    paths: &WorkspacePaths,
    target: Uuid,
    sources: &BTreeSet<Uuid>,
    operation: DependencyOperation,
    timezone: &str,
) -> Response {
    let Ok(timezone) = timezone.parse::<Tz>() else {
        return Response::Error {
            code: ErrorCode::InvalidRequest,
            message: "expected an IANA timezone".into(),
        };
    };
    let vault = match mcbtodo_vault::Vault::load(&paths.vault_root(), timezone) {
        Ok(vault) => vault,
        Err(error) => {
            eprintln!("mcbtodo-daemon: loading Vault for dependency preview: {error:#}");
            return Response::Error {
                code: ErrorCode::Internal,
                message: "could not load the default Vault WorkUnit graph; check the daemon log"
                    .into(),
            };
        }
    };
    match mcbtodo_application::preview_work_unit_dependency_change(
        &vault, target, sources, operation,
    ) {
        Ok(edit) => Response::WorkUnitDependencyPreview(edit),
        Err(error) => Response::Error {
            code: ErrorCode::InvalidRequest,
            message: error.to_string(),
        },
    }
}

fn create_in_vault(
    workspace: &WorkspaceService,
    label: &str,
    id: Uuid,
    create: impl FnOnce(VaultCommands) -> Result<PersistedDocument, WriteError>,
    created: impl FnOnce(bool) -> Response,
) -> Response {
    write_in_vault(workspace, label, id, create, |_, synced| created(synced))
}

fn write_in_vault(
    workspace: &WorkspaceService,
    label: &str,
    id: Uuid,
    write: impl FnOnce(VaultCommands) -> Result<PersistedDocument, WriteError>,
    written: impl FnOnce(PersistedDocument, bool) -> Response,
) -> Response {
    let paths = workspace.paths();
    let timezone = match paths.load_config() {
        Ok(config) => config.timezone,
        Err(error) => {
            eprintln!(
                "mcbtodo-daemon: loading workspace configuration for {label} write: {error:#}"
            );
            return Response::Error {
                code: ErrorCode::Internal,
                message: "could not load workspace configuration".into(),
            };
        }
    };
    let error = match write(VaultCommands::new(paths.vault_root(), timezone)) {
        Ok(document) => {
            workspace.invalidate_query_cache();
            return written(document, true);
        }
        Err(WriteError::PublishedButNotSynced { document, source }) => {
            workspace.invalidate_query_cache();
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
            eprintln!("mcbtodo-daemon: saving {label} {id}: {error:#}");
            (
                ErrorCode::Internal,
                format!("could not save {label} to the Vault"),
            )
        }
    };
    Response::Error { code, message }
}

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
