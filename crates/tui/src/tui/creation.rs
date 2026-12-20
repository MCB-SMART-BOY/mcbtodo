use std::path::Path;

use chrono::{DateTime, NaiveDate};
use chrono_tz::Tz;
use crossterm::event::KeyCode;
use mcbtodo_client::markdown_local::{LocalMarkdown, ProjectPlan};
use mcbtodo_client::markdown_local::{Revision, WriteError};
use mcbtodo_domain::{
    Availability, Id, Occurrence, Task, WorkItem, WorkItemPlacement,
    recurrence::ReminderSchedule,
    time::{DateSpan, Span, ZonedMoment},
};
use mcbtodo_platform::WorkspacePaths;

use mcbtodo_client::daemon_client::{self, WriteFailure, owns_vault};

use super::{Action, FocusIdentity, Overlay, State, View, Workspace, time_block};

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Project,
    Task,
    WorkItem,
    Event,
    Deadline,
    Reminder,
}

impl Kind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Project => "Project",
            Self::Task => "Task",
            Self::WorkItem => "WorkItem",
            Self::Event => "All-day event",
            Self::Deadline => "Deadline",
            Self::Reminder => "Reminder",
        }
    }
}

pub(super) struct Form {
    pub kind: Kind,
    pub fields: Vec<Field>,
    pub selected: usize,
    pub(super) task_project: Option<TaskProject>,
    pub(super) work_item: Option<WorkItemCapture>,
    reminder: Option<(Tz, Option<Id>)>,
}

pub(super) struct Field {
    pub label: &'static str,
    pub value: String,
    pub default_date: Option<NaiveDate>,
}

impl Field {
    fn new(label: &'static str, default_date: Option<NaiveDate>) -> Self {
        Self {
            label,
            value: String::new(),
            default_date,
        }
    }

    fn date(&self) -> Result<NaiveDate, String> {
        if self.value.is_empty()
            && let Some(date) = self.default_date
        {
            return Ok(date);
        }
        mcbtodo_client::parse_day(&self.value).map_err(|error| format!("{} · {error}", self.label))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Schedule {
    Project(DateSpan),
    Event(DateSpan),
    Deadline(NaiveDate),
    Reminder {
        at: ZonedMoment,
        target_id: Option<Id>,
    },
    Task {
        project_id: Id,
        expected_revision: ProjectRevision,
    },
    WorkItem(WorkItemCapture),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WorkItemCapture {
    pub(super) id: Id,
    pub(super) destination: Option<WorkItemDestination>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WorkItemDestination {
    pub(super) placement: WorkItemPlacement,
    pub(super) title: String,
    pub(super) revision: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ProjectRevision {
    Local(Revision),
    Daemon(String),
}

pub(super) struct TaskProject {
    pub(super) id: Id,
    pub(super) title: String,
    pub(super) revision: ProjectRevision,
}

impl ProjectRevision {
    fn digest(self) -> String {
        match self {
            Self::Local(revision) => revision.digest(),
            Self::Daemon(revision) => revision,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Submission {
    pub(super) title: String,
    pub(super) schedule: Schedule,
}

impl Form {
    pub(super) fn new(
        kind: Kind,
        day: NaiveDate,
        (start, through): (NaiveDate, NaiveDate),
    ) -> Self {
        let mut fields = vec![Field::new("Title", None)];
        match kind {
            Kind::Task | Kind::Reminder | Kind::WorkItem => {
                unreachable!("special forms have dedicated constructors")
            }
            Kind::Project | Kind::Event => {
                fields.push(Field::new("Start", Some(start)));
                fields.push(Field::new("Through", Some(through)));
            }
            Kind::Deadline => fields.push(Field::new("Due", Some(day))),
        }
        Self {
            kind,
            fields,
            selected: 0,
            task_project: None,
            work_item: None,
            reminder: None,
        }
    }

    pub(super) fn work_item(destination: Option<WorkItemDestination>) -> Self {
        Self {
            kind: Kind::WorkItem,
            fields: vec![Field::new("Title", None)],
            selected: 0,
            task_project: None,
            work_item: Some(WorkItemCapture {
                id: Id::new_v4(),
                destination,
            }),
            reminder: None,
        }
    }

    pub(super) fn reminder(timezone: Tz, target_id: Option<Id>) -> Self {
        Self {
            kind: Kind::Reminder,
            fields: vec![
                Field::new("Title", None),
                Field::new("When (RFC3339)", None),
            ],
            selected: 0,
            task_project: None,
            work_item: None,
            reminder: Some((timezone, target_id)),
        }
    }

    pub(super) fn task(project: TaskProject) -> Self {
        Self {
            kind: Kind::Task,
            fields: vec![Field::new("Title", None)],
            selected: 0,
            task_project: Some(project),
            work_item: None,
            reminder: None,
        }
    }

    pub(super) fn handle(&mut self, code: KeyCode, message: &mut String) -> Option<Action> {
        let count = self.fields.len();
        let input = &mut self.fields[self.selected];
        match code {
            KeyCode::Esc => return None,
            KeyCode::Tab => self.selected = (self.selected + 1) % count,
            KeyCode::BackTab => self.selected = (self.selected + count - 1) % count,
            KeyCode::Enter if self.selected + 1 < count => self.selected += 1,
            KeyCode::Enter => match self.submission() {
                Ok(submission) => {
                    return Some(match submission.schedule {
                        Schedule::Task { .. } => Action::CreateTask(submission),
                        Schedule::WorkItem(_) => Action::CreateWorkItem(submission),
                        Schedule::Reminder { .. } => Action::CreateReminder(submission),
                        _ => Action::CreateCalendar(submission),
                    });
                }
                Err((field, error)) => {
                    self.selected = field;
                    *message = error;
                    return Some(Action::Continue);
                }
            },
            KeyCode::Backspace => {
                input.value.pop();
            }
            KeyCode::Delete => input.value.clear(),
            KeyCode::Char(ch) if !ch.is_control() => {
                input.value.push(ch);
            }
            _ => return Some(Action::Continue),
        }
        message.clear();
        Some(Action::Continue)
    }

    fn submission(&self) -> Result<Submission, (usize, String)> {
        let title = self.fields[0].value.trim();
        if title.is_empty() {
            return Err((0, "Enter a title".into()));
        }
        if matches!(self.kind, Kind::Task) {
            let project = self
                .task_project
                .as_ref()
                .expect("task form has a destination Project");
            return Ok(Submission {
                title: title.to_owned(),
                schedule: Schedule::Task {
                    project_id: project.id,
                    expected_revision: project.revision.clone(),
                },
            });
        }
        if matches!(self.kind, Kind::WorkItem) {
            return Ok(Submission {
                title: title.to_owned(),
                schedule: Schedule::WorkItem(
                    self.work_item
                        .clone()
                        .expect("WorkItem form has capture context"),
                ),
            });
        }
        if matches!(self.kind, Kind::Reminder) {
            let value = DateTime::parse_from_rfc3339(&self.fields[1].value)
                .map_err(|error| (1, format!("When · expected RFC3339 timestamp · {error}")))?;
            let (timezone, target_id) = self.reminder.expect("reminder form has timezone");
            let at = ZonedMoment::new(value, timezone)
                .map_err(|error| (1, format!("When · {error}")))?;
            return Ok(Submission {
                title: title.to_owned(),
                schedule: Schedule::Reminder { at, target_id },
            });
        }
        let start = self.fields[1].date().map_err(|error| (1, error))?;
        let schedule = match self.kind {
            Kind::Task | Kind::WorkItem | Kind::Reminder => {
                unreachable!("special submissions are created above")
            }
            Kind::Deadline => Schedule::Deadline(start),
            Kind::Project | Kind::Event => {
                let through = self.fields[2].date().map_err(|error| (2, error))?;
                let span = DateSpan::new(start, through).map_err(|error| (2, error.to_string()))?;
                match self.kind {
                    Kind::Project => Schedule::Project(span),
                    _ => Schedule::Event(span),
                }
            }
        };
        Ok(Submission {
            title: title.to_owned(),
            schedule,
        })
    }
}

impl State {
    pub(super) fn create_work_item(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        request: Submission,
    ) {
        let label = "WorkItem";
        let Schedule::WorkItem(capture) = request.schedule else {
            unreachable!("create_work_item receives a WorkItem submission");
        };
        let id = capture.id;
        let saved = match owns_vault(paths, root) {
            Ok(true) => match capture.destination {
                Some(destination) => daemon_client::create_scoped_work_item(
                    paths,
                    WorkItem::new(id),
                    request.title,
                    String::new(),
                    destination.placement,
                    destination.revision,
                ),
                None => daemon_client::create_work_item(
                    paths,
                    id,
                    request.title,
                    String::new(),
                    Default::default(),
                    Vec::new(),
                ),
            }
            .map(|synced| publication_message(label, id, synced)),
            Ok(false) => {
                let commands = LocalMarkdown::new(root, vault.timezone()).commands();
                let result = match capture.destination {
                    Some(destination) => commands.create_work_item_at(
                        WorkItem::new(id).with_placement(Some(destination.placement)),
                        request.title,
                        String::new(),
                        &destination.revision,
                        false,
                    ),
                    None => {
                        commands.create_work_item(WorkItem::new(id), request.title, String::new())
                    }
                };
                local_publication(label, result)
            }
            Err(error) => Err(WriteFailure::Rejected(format!("{error:#}"))),
        };
        match saved {
            Ok(message) => {
                self.overlay = Overlay::None;
                self.reload(root, vault);
                if self.view.uses_task_workspace() {
                    self.pane_workspace_mut().select_capture(id);
                } else {
                    self.switch(View::Outline, vault);
                    self.restore_focus(vault, Some(FocusIdentity::Document(id)));
                }
                self.message = format!("{message} · {}", self.message);
            }
            Err(WriteFailure::Unknown) => {
                self.message = format!("WorkItem {id} · {}", WriteFailure::Unknown);
            }
            Err(error) => self.message = format!("WorkItem capture failed · {error}"),
        }
    }

    pub(super) fn create_calendar(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        request: Submission,
    ) {
        let id = Id::new_v4();
        let title = request.title;
        let (kind, day) = match request.schedule {
            Schedule::Project(span) => (Kind::Project, span.start()),
            Schedule::Event(span) => (Kind::Event, span.start()),
            Schedule::Deadline(day) => (Kind::Deadline, day),
            Schedule::Reminder { .. } => unreachable!("reminders use create_reminder"),
            Schedule::Task { .. } => unreachable!("task submissions use create_task"),
            Schedule::WorkItem(_) => unreachable!("WorkItem submissions use create_work_item"),
        };
        let label = kind.label();
        let use_daemon = match owns_vault(paths, root) {
            Ok(value) => value,
            Err(error) => {
                self.message = format!("{label} failed · {error:#}");
                return;
            }
        };
        let commands = LocalMarkdown::new(root, vault.timezone()).commands();
        let saved = if use_daemon {
            match request.schedule {
                Schedule::Project(span) => daemon_client::create_planned_project(
                    paths,
                    id,
                    title,
                    ProjectPlan::ActivePeriod(span),
                ),
                Schedule::Deadline(due) => daemon_client::create_planned_project(
                    paths,
                    id,
                    title,
                    ProjectPlan::Deadline(due),
                ),
                Schedule::Event(span) => {
                    daemon_client::create_all_day_event(paths, id, title, span)
                }
                _ => unreachable!("expected a calendar submission"),
            }
            .map(|synced| publication_message(label, id, synced))
        } else {
            let saved = match request.schedule {
                Schedule::Project(span) => {
                    commands.create_planned_project(id, ProjectPlan::ActivePeriod(span), title)
                }
                Schedule::Deadline(due) => {
                    commands.create_planned_project(id, ProjectPlan::Deadline(due), title)
                }
                Schedule::Event(span) => commands.create_all_day_event(id, span, title),
                _ => unreachable!("expected a calendar submission"),
            };
            local_publication(label, saved)
        };
        let saved = match saved {
            Ok(message) => message,
            Err(WriteFailure::Unknown) => {
                self.overlay = Overlay::None;
                self.reload(root, vault);
                self.message = format!("{label} outcome unknown · Check UUID {id} before retrying");
                return;
            }
            Err(WriteFailure::Rejected(message)) => {
                self.message = format!("{label} failed · {message}");
                return;
            }
            Err(WriteFailure::StaleRevision) => {
                self.message = format!("{label} failed · Vault changed");
                return;
            }
        };
        // Close the form after publication, including when the reload fails.
        self.overlay = Overlay::None;
        self.reload(root, vault);
        if self.message == "Vault reloaded" {
            self.anchor = None;
            self.set_day(day);
            self.switch(View::Day, vault);
            self.sync_row(vault, Some(super::FocusIdentity::Document(id)));
            self.document_id = Some(id);
            self.message = saved;
        } else {
            self.message = format!("{saved} · {}", self.message);
        }
    }

    pub(super) fn create_reminder(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        request: Submission,
    ) {
        let Schedule::Reminder { at, target_id } = request.schedule else {
            unreachable!("create_reminder receives a reminder submission");
        };
        let is_default_vault = paths.is_default_vault(root);
        if !matches!(is_default_vault, Ok(true)) {
            self.message = match is_default_vault {
                Ok(false) => {
                    "Background reminders are only supported for the default Vault".to_owned()
                }
                Err(error) => format!("Reminder failed · {error:#}"),
                Ok(true) => unreachable!(),
            };
            return;
        }
        let id = Id::new_v4();
        let saved = if cfg!(target_os = "linux") {
            daemon_client::create_reminder(paths, id, target_id, request.title, at.fixed_offset())
                .map(|synced| publication_message("Reminder", id, synced))
        } else {
            local_publication(
                "Reminder",
                LocalMarkdown::new(root, vault.timezone())
                    .commands()
                    .create_reminder(
                        id,
                        target_id,
                        ReminderSchedule::Once { at },
                        request.title,
                        String::new(),
                    ),
            )
        };
        let saved = match saved {
            Ok(message) => message,
            Err(WriteFailure::Unknown) => {
                self.overlay = Overlay::None;
                self.reload(root, vault);
                self.message =
                    format!("Reminder outcome unknown · Check UUID {id} before retrying");
                return;
            }
            Err(WriteFailure::Rejected(message)) => {
                self.message = format!("Reminder failed · {message}");
                return;
            }
            Err(WriteFailure::StaleRevision) => {
                self.message = "Reminder failed · Vault changed".into();
                return;
            }
        };
        self.overlay = Overlay::None;
        self.reload(root, vault);
        self.message = if self.message == "Vault reloaded" {
            saved
        } else {
            format!("{saved} · {}", self.message)
        };
    }

    pub(super) fn create_time_block(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        block: time_block::Submission,
    ) {
        let (unit, when) = (block.unit, block.when);
        let use_daemon = match owns_vault(paths, root) {
            Ok(value) => value,
            Err(error) => {
                self.message = format!("Time block failed · {error:#}");
                return;
            }
        };
        let saved = if use_daemon {
            daemon_client::create_time_block(paths, unit, block.revision, when)
                .map(|synced| publication_message("Time block", unit, synced))
        } else if let Workspace::Local(local) = vault
            && let Some(revision) =
                mcbtodo_client::markdown_local::document_revision_in_snapshot(local, unit)
                    .filter(|revision| revision.digest() == block.revision)
        {
            let result = LocalMarkdown::new(root, vault.timezone())
                .commands()
                .create_time_block(unit, when.start(), when.end(), Availability::Busy, revision);
            match result {
                Err(WriteError::StaleRevision { .. } | WriteError::WorkUnitNotFound { .. }) => {
                    Err(WriteFailure::StaleRevision)
                }
                result => local_publication("Time block", result),
            }
        } else {
            Err(WriteFailure::StaleRevision)
        };
        let saved = match saved {
            Ok(message) => message,
            Err(WriteFailure::StaleRevision) => {
                self.message = "WorkUnit changed · Esc twice, r to reload, then retry".into();
                return;
            }
            Err(WriteFailure::Rejected(message)) => {
                self.message = format!("Time block failed · {message}");
                return;
            }
            Err(WriteFailure::Unknown) => {
                self.overlay = Overlay::None;
                self.reload(root, vault);
                self.message = format!(
                    "Save outcome unknown · Check {}–{} · {unit}",
                    when.start().format("%H:%M"),
                    when.end().format("%H:%M"),
                );
                return;
            }
        };
        self.overlay = Overlay::None;
        self.reload(root, vault);
        self.message = if self.message == "Vault reloaded" {
            let created_focus = super::FocusIdentity::Calendar {
                id: unit,
                kind: mcbtodo_domain::CalendarKind::TimeBlock,
                occurrence: Occurrence::Span(Span::DateTimeSpan(when)),
            };
            self.switch(View::Day, vault);
            self.calendar_focus = Some(created_focus);
            self.document_id = Some(unit);
            self.sync_row(vault, Some(created_focus));
            saved
        } else {
            format!("{saved} · {}", self.message)
        };
    }

    pub(super) fn create_task(
        &mut self,
        root: &Path,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
        request: Submission,
    ) {
        let Schedule::Task {
            project_id,
            expected_revision,
        } = request.schedule
        else {
            unreachable!("create_task receives a task submission");
        };
        let id = Id::new_v4();
        let use_daemon = match owns_vault(paths, root) {
            Ok(value) => value,
            Err(error) => {
                self.message = format!("Task capture failed · {error:#}");
                return;
            }
        };
        let saved = if use_daemon {
            daemon_client::capture_task(
                paths,
                id,
                project_id,
                expected_revision.digest(),
                request.title,
            )
            .map(|synced| publication_message("Task", id, synced))
        } else if let ProjectRevision::Local(expected_revision) = expected_revision {
            match LocalMarkdown::new(root, vault.timezone())
                .commands()
                .capture_task(
                    Task::new(id, project_id),
                    request.title,
                    String::new(),
                    expected_revision,
                ) {
                Ok(_) => Ok("Task saved".to_owned()),
                Err(WriteError::StaleRevision { .. } | WriteError::ProjectNotFound { .. }) => {
                    Err(WriteFailure::StaleRevision)
                }
                Err(WriteError::PublishedButNotSynced { source, .. }) => {
                    Ok(format!("Task published · directory sync failed: {source}"))
                }
                Err(error) => Err(WriteFailure::Rejected(error.to_string())),
            }
        } else {
            Err(WriteFailure::Rejected(
                "Task form belongs to the daemon's Vault".into(),
            ))
        };
        let saved = match saved {
            Ok(message) => message,
            Err(WriteFailure::StaleRevision) => {
                self.message =
                    "Project changed · Esc, reload the Vault, then reopen Task capture".into();
                return;
            }
            Err(WriteFailure::Rejected(message)) => {
                self.message = format!("Task capture failed · {message}");
                return;
            }
            Err(WriteFailure::Unknown) => {
                self.overlay = Overlay::None;
                self.reload(root, vault);
                self.message = format!("Task outcome unknown · Check UUID {id} before retrying");
                return;
            }
        };
        self.overlay = Overlay::None;
        self.reload(root, vault);
        if self.message == "Vault reloaded" {
            self.switch(View::Outline, vault);
            self.sync_row(vault, Some(super::FocusIdentity::Document(id)));
            self.document_id = Some(id);
            self.message = saved;
        } else {
            self.message = format!("{saved} · {}", self.message);
        }
    }
}

fn publication_message(label: &str, id: Id, synced: bool) -> String {
    if synced {
        format!("{label} saved")
    } else {
        format!("{label} {id} published · directory sync could not be confirmed")
    }
}

fn local_publication(
    label: &str,
    result: Result<mcbtodo_client::markdown_local::PersistedDocument, WriteError>,
) -> Result<String, WriteFailure> {
    match result {
        Ok(_) => Ok(format!("{label} saved")),
        Err(WriteError::PublishedButNotSynced { source, .. }) => Ok(format!(
            "{label} published · directory sync failed: {source}"
        )),
        Err(error) => Err(WriteFailure::Rejected(format!("{error:#}"))),
    }
}
