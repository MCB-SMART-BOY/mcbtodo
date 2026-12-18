use std::collections::BTreeSet;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use chrono::{Datelike, NaiveDate};
use chrono_tz::Tz;
use mcbtodo_application::{ProjectPlan, VaultCommands, VaultQueries};
use mcbtodo_domain::{DependencyOperation, time::DateSpan};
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

mod connection;
mod ipc;

use connection::{Connection, ConnectionEvent};

pub struct Server {
    ipc: ipc::Ipc,
    endpoint: Endpoint,
    timer: Timer,
    runtime: Runtime,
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
        let runtime = Runtime::new(state_dir, paths, workflow, LinuxWorkerLauncher, options)?;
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
            ipc: ipc::Ipc::new()?,
            endpoint,
            timer,
            runtime,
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
            Request::Calendar {
                start,
                through,
                timezone,
            } => query_calendar(self.runtime.paths(), start, through, &timezone),
            Request::Outline { timezone } => query_outline(self.runtime.paths(), &timezone),
            Request::DocumentSource { id } => query_document_source(self.runtime.paths(), id),
            Request::DeadlineContext { id } => query_deadline(self.runtime.paths(), id),
            Request::Inbox => query_inbox(self.runtime.paths()),
            Request::WorkUnitGraph { timezone } => self.work_unit_graph_response(&timezone),
            Request::PreviewWorkUnitDependencyChange {
                target,
                sources,
                operation,
                timezone,
            } => preview_work_unit_dependency_change(
                self.runtime.paths(),
                target,
                &sources,
                operation,
                &timezone,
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

fn query_calendar(
    paths: &WorkspacePaths,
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
