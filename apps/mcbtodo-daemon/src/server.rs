use std::collections::BTreeSet;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::{Datelike, NaiveDate};
use chrono_tz::Tz;
use mcbtodo_application::{
    ProjectPlan, VaultCommands, VaultQueries, project_calendar_in_timezone, project_outline,
};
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
use crate::runtime::{Runtime, RuntimeOptions};
use crate::timer::Timer;
use crate::worker_process::LinuxWorkerLauncher;
use crate::workspace_service::{QueryCache, WorkspaceService};

mod connection;
mod ipc;

use connection::{Connection, ConnectionEvent};

pub struct Server {
    ipc: ipc::Ipc,
    endpoint: Endpoint,
    timer: Timer,
    runtime: Runtime,
    workspace: WorkspaceService,
    desktop: Option<DesktopNotifications>,
    reminders: ReminderPoller,
}

impl Server {
    pub fn open(paths: WorkspacePaths, options: RuntimeOptions) -> Result<Self> {
        let state_dir = paths.state_dir();
        let socket_path = paths.socket_path();
        let lock_path = paths.daemon_lock_path();
        Self::open_components(&state_dir, &socket_path, &lock_path, paths, options)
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
            crate::TEST_OPTIONS,
        )
    }

    fn open_components(
        state_dir: &Path,
        socket_path: &Path,
        lock_path: &Path,
        paths: WorkspacePaths,
        options: RuntimeOptions,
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
            options,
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
            ipc: ipc::Ipc::new(workspace.query_cache())?,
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
        let runtime_wait = self.runtime.next_timeout(self.ipc.busy())?;
        let timeout = focus_wait
            .into_iter()
            .chain(runtime_wait)
            .chain(self.reminders.wait_timeout())
            .min()
            .map(|left| Timespec {
                tv_sec: left.as_secs() as i64,
                tv_nsec: left.subsec_nanos().into(),
            });
        self.ipc.poll(&self.endpoint, timeout.as_ref())?;
        self.timer
            .checkpoint(Instant::now())
            .context("checkpointing focus timer")?;
        #[cfg(feature = "meros-graph")]
        self.complete_flight();
        self.runtime
            .tick_with_vault(self.ipc.busy())
            .context("advancing workflow queue")?;
        let (generation, reminders) = self.runtime.reminder_snapshot();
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
        self.dispatch();
        if let Some(desktop) = &mut self.desktop
            && let Err(error) = desktop.dispatch(self.runtime.notifications())
        {
            eprintln!("mcbtodo-daemon: dispatching desktop notifications: {error:#}");
        }
        Ok(())
    }

    #[cfg(feature = "meros-graph")]
    fn work_unit_graph_response(&mut self, timezone: &str) -> Response {
        let Ok(parsed) = timezone.parse::<Tz>() else {
            return Response::Error {
                code: ErrorCode::InvalidRequest,
                message: "expected an IANA timezone".into(),
            };
        };
        self.runtime.invalidate_views();
        let Some(service) = &self.runtime.work_unit_graph else {
            return query_work_unit_graph(self.runtime.paths(), timezone);
        };
        match service.query(self.runtime.paths().vault_root(), parsed) {
            Ok(result) => Response::WorkUnitGraph {
                items: result.graph.nodes,
                more: false,
            },
            Err(error) => {
                eprintln!("mcbtodo-daemon: loading WorkUnit graph: {error}");
                Response::Error {
                    code: ErrorCode::Internal,
                    message:
                        "could not load the default Vault WorkUnit graph; check the daemon log"
                            .into(),
                }
            }
        }
    }

    #[cfg(not(feature = "meros-graph"))]
    fn work_unit_graph_response(&self, timezone: &str) -> Response {
        query_work_unit_graph(self.runtime.paths(), timezone)
    }

    fn reply_now(&mut self, request: Request) -> Response {
        match request {
            Request::Workflow(command) => self.runtime.handle(command),
            Request::VaultWatch => Response::VaultWatch(self.runtime.vault_watch_status()),
            Request::Inbox => query_inbox(self.runtime.paths()),
            Request::WorkUnitGraph { timezone } => self.work_unit_graph_response(&timezone),
            Request::Calendar { .. }
            | Request::CalendarStream { .. }
            | Request::Outline { .. }
            | Request::WorkItemEvidence { .. }
            | Request::WorkItemHistory { .. }
            | Request::QueryWorkItems { .. } => unreachable!("handled by the connection lane"),
            Request::DocumentSource { id } => query_document_source(self.workspace.paths(), id),
            Request::DeadlineContext { id } => query_deadline(self.workspace.paths(), id),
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
                    #[cfg(feature = "meros-graph")]
                    self.runtime.invalidate_views();
                    Ok(Response::WorkItemBatchCommitted {
                        receipt: serde_json::to_value(receipt)?,
                    })
                })();
                receipt.unwrap_or_else(batch_error)
            }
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

fn calendar_window(
    start: NaiveDate,
    through: NaiveDate,
    timezone: &str,
) -> std::result::Result<(DateSpan, Tz), &'static str> {
    let (Ok(window), Ok(timezone)) = (DateSpan::new(start, through), timezone.parse::<Tz>()) else {
        return Err("expected an ordered date range and an IANA timezone");
    };
    if !(1..=9999).contains(&start.year())
        || !(1..=9999).contains(&through.year())
        || (through - start).num_days() >= 366
    {
        return Err("expected at most 366 inclusive dates with years from 0001 to 9999");
    }
    Ok((window, timezone))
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
    query_cache: &QueryCache,
    start: NaiveDate,
    through: NaiveDate,
    timezone: &str,
) -> Response {
    let (window, timezone) = match calendar_window(start, through, timezone) {
        Ok(pair) => pair,
        Err(message) => {
            return Response::Error {
                code: ErrorCode::InvalidRequest,
                message: message.into(),
            };
        }
    };
    let result = query_cache
        .snapshot(timezone)
        .and_then(|vault| project_calendar_in_timezone(&vault, window, timezone));
    match result {
        Ok(items) => Response::Calendar { items },
        Err(error) if projection_is_busy(&error) => projection_busy(),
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
        Err(error) if projection_is_busy(&error) => projection_busy(),
        Err(error) => {
            eprintln!("mcbtodo-daemon: WorkItem query: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not query the default Vault; check the daemon log".into(),
            }
        }
    }
}

fn query_outline(query_cache: &QueryCache, timezone: &str) -> Response {
    let Ok(timezone) = timezone.parse::<Tz>() else {
        return Response::Error {
            code: ErrorCode::InvalidRequest,
            message: "expected an IANA timezone".into(),
        };
    };
    match query_cache.snapshot(timezone) {
        Ok(vault) => Response::Outline {
            items: project_outline(&vault),
            more: false,
        },
        Err(error) if projection_is_busy(&error) => projection_busy(),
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

fn projection_is_busy(error: &anyhow::Error) -> bool {
    use mcbtodo_vault::projection::{ProjectionError, codes};
    error
        .downcast_ref::<ProjectionError>()
        .is_some_and(|e| matches!(e.code(), codes::VAULT_LOCK_FAILED | codes::UNSTABLE_VAULT))
}

fn projection_busy() -> Response {
    Response::Error {
        code: ErrorCode::Conflict,
        message: "Vault is busy or changing. Retry after the write completes.".into(),
    }
}

fn query_work_item_evidence(cache: &QueryCache, id: Uuid) -> Response {
    match cache
        .default_snapshot()
        .map(|vault| mcbtodo_application::work_item_evidence_in_snapshot(&vault, id))
    {
        Ok(Some(item)) => Response::WorkItemEvidence(item),
        Ok(None) => Response::Error {
            code: ErrorCode::NotFound,
            message: format!("WorkItem {id} was not found"),
        },
        Err(error) if projection_is_busy(&error) => projection_busy(),
        Err(error) => {
            eprintln!("mcbtodo-daemon: querying WorkItem Evidence: {error:#}");
            Response::Error {
                code: ErrorCode::Internal,
                message: "could not query default Vault Evidence; check the daemon log".into(),
            }
        }
    }
}

fn query_work_item_history(cache: &QueryCache, item_id: Uuid) -> Response {
    match cache
        .default_snapshot()
        .and_then(|vault| vault.work_item_history(item_id))
    {
        Ok(Some(items)) => Response::WorkItemHistory {
            item_id,
            items,
            more: false,
        },
        Ok(None) => Response::Error {
            code: ErrorCode::NotFound,
            message: format!("Native WorkItem {item_id} was not found"),
        },
        Err(error) if projection_is_busy(&error) => projection_busy(),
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

#[cfg(test)]
#[path = "server_tests.rs"]
mod tests;
