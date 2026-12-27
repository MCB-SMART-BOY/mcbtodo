//! Daily work on the connected workspace. Freeze the target at form open and
//! send exactly the reviewed values, even if a watcher reorders the main view.
use anyhow::{Context, Result, bail, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use mcbtodo_client::daemon_client::{self, Edit, EditReceipt, RemoteError};
use mcbtodo_domain::{
    CalendarKind, DoneReceipt, Id, Occurrence, ProjectionWarning, TimeBlock, WorkUnitStatus,
    edit::parse_block,
    time::{DateTimeSpan, Deadline, Span},
};
use mcbtodo_platform::WorkspacePaths;

use super::{
    Action, FocusIdentity, Overlay, State, View, Workspace,
    review::{ReviewViewport, append_review_line},
};

mod fields;
use fields::Fields;
mod resume;
pub(super) use resume::{Resume, ResumeScreen};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Kind {
    Add,
    After,
    Capture,
    File,
    Due,
    Schedule,
    Move,
    Rename,
    Depend,
    Undepend,
    Unschedule,
    Reopen,
    Undo,
    Done,
}

impl Kind {
    pub(super) fn parse(verb: &str) -> Option<Self> {
        Some(match verb {
            "add" => Self::Add,
            "after" => Self::After,
            "capture" => Self::Capture,
            "file" => Self::File,
            "due" => Self::Due,
            "schedule" => Self::Schedule,
            "move" => Self::Move,
            "depend" => Self::Depend,
            "undepend" => Self::Undepend,
            "unschedule" => Self::Unschedule,
            "reopen" => Self::Reopen,
            "undo" => Self::Undo,
            "done" => Self::Done,
            _ => return None,
        })
    }

    pub(super) fn has_value(self) -> bool {
        !matches!(
            self,
            Self::File | Self::Done | Self::Unschedule | Self::Reopen | Self::Undo
        )
    }

    fn title(self) -> &'static str {
        match self {
            Self::Add => "Add work",
            Self::After => "Add after",
            Self::Capture => "Capture",
            Self::File => "File inbox",
            Self::Due => "Due date",
            Self::Schedule => "Schedule",
            Self::Move => "Move block",
            Self::Rename => "Rename",
            Self::Depend => "Add prerequisite",
            Self::Undepend => "Remove prerequisite",
            Self::Unschedule => "Remove block",
            Self::Reopen => "Reopen",
            Self::Undo => "Undo edit",
            Self::Done => "Complete",
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Step {
    Review,
    Show,
    Open(Kind, String),
    Desktop(Kind),
    Drag(FocusIdentity, DateTimeSpan),
    ClearDue,
    Prepare,
    Confirm,
    Follow(Id),
}

// A watcher may invalidate the calendar between rendering the selected
// appointment and receiving Enter. Only unconfirmed previews can wait.
pub(super) struct PendingPreview {
    focus: FocusIdentity,
    day: NaiveDate,
    anchor: Option<NaiveDate>,
    view: View,
    zone: Tz,
    workspace_zone: Option<Tz>,
    kind: Kind,
    value: String,
}

struct Target {
    id: Id,
    title: String,
    revision: String,
    due: Option<Deadline>,
    replace: Option<DateTimeSpan>,
}

struct Draft {
    fields: Fields,
    kind: Kind,
    day: NaiveDate,
    timezone: Tz,
    value: String,
    target: Option<Target>,
}

enum Stage {
    Input,
    Review(Edit, String),
    Complete,
    Failure(String),
    Unlocked(DoneReceipt),
}

pub(super) struct Panel {
    draft: Draft,
    stage: Stage,
    viewport: ReviewViewport,
    previous: Overlay,
}

fn selected_span(focus: FocusIdentity, blocks: &[TimeBlock]) -> Result<DateTimeSpan> {
    match focus {
        FocusIdentity::Calendar {
            kind: CalendarKind::TimeBlock,
            occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
            ..
        } => Ok(span),
        FocusIdentity::Calendar { .. } => bail!("Select a time block in Day or Agenda"),
        FocusIdentity::Document(_) => match blocks {
            [block] => Ok(block.when),
            [] => bail!("No time block yet. Use :schedule"),
            _ => bail!("Multiple blocks. Select one in Day or Agenda"),
        },
    }
}

pub(super) fn escaped(text: &str) -> String {
    let mut result = String::new();
    append_review_line(&mut result, text);
    result
}

fn refresh_notice(warning: ProjectionWarning) -> &'static str {
    match warning {
        ProjectionWarning::Pending => "Refresh pending",
        ProjectionWarning::RefreshFailed => "View refresh failed",
        ProjectionWarning::InvalidGraph => "Dependency view invalid",
        ProjectionWarning::StoreUnavailable => "View store unavailable",
    }
}

// Only for receipt-bearing Markdown operations. The wire layer wraps any
// transport failure after it starts writing in OutcomeUnknown. An unrelated
// reply or failed receipt validation has no transport code and is uncertain.
pub(super) fn write_failure(error: &anyhow::Error) -> &'static str {
    use daemon_client::{ErrorCode, TransportFailure};
    if let Some(remote) = error.downcast_ref::<RemoteError>() {
        return match remote.code {
            ErrorCode::StalePlanProof => {
                "Rejected. Plan proof expired. Reload the plan and review the changes."
            }
            ErrorCode::StaleRevision => "Rejected. Revision changed. Reload and review.",
            ErrorCode::PermissionDenied => "Rejected. Check your access.",
            ErrorCode::Conflict => "Rejected. Reload and check for conflicts.",
            _ if remote.outcome_unknown() => {
                "Outcome unknown. Check the Vault before any new submission."
            }
            _ => "Rejected. Check the request and reload.",
        };
    }
    match daemon_client::transport_failure(error) {
        Some(TransportFailure::PermissionDenied(_)) => "Not sent. Check local service access.",
        Some(TransportFailure::TooLarge(_)) => "Not sent. Reduce the request size.",
        Some(TransportFailure::Unavailable(_)) => "Not sent. Check mcbtodo serve.",
        Some(TransportFailure::OutcomeUnknown(_)) | None => {
            "Outcome unknown. Check the Vault before any new submission."
        }
    }
}

pub(super) fn read_failure(error: &anyhow::Error) -> String {
    if error.is::<RemoteError>() || daemon_client::transport_failure(error).is_some() {
        "Read failed. Check access and mcbtodo serve, then refresh.".into()
    } else {
        escaped(&error.to_string())
    }
}

pub(super) fn span_label(span: DateTimeSpan, zone: Tz) -> String {
    let start = span.start().with_timezone(&zone);
    let end = span.end().with_timezone(&zone);
    let end_format = if start.date_naive() == end.date_naive() {
        "%H:%M:%S%.f %:z"
    } else {
        "%F %H:%M:%S%.f %:z"
    };
    format!(
        "{} → {}",
        start.format("%F %H:%M:%S%.f %:z"),
        end.format(end_format)
    )
}

impl Draft {
    fn open(
        state: &State,
        vault: &Workspace,
        paths: &WorkspacePaths,
        kind: Kind,
        value: String,
        desktop: bool,
    ) -> Result<Self> {
        ensure!(
            matches!(vault, Workspace::Daemon { .. }),
            "Open the default daemon Vault"
        );
        let timezone = state
            .workspace_zone
            .context("Workspace timezone unavailable")?;
        let mut day = state.day;
        let mut fields = Fields {
            desktop,
            ..Default::default()
        };
        let target = match (kind, &state.overlay) {
            (Kind::Add | Kind::Capture, _) => None,
            (Kind::File, _) => {
                ensure!(state.view == View::Inbox, "Select a row in :inbox");
                let rows = state.inbox_rows(vault)?;
                let item = rows
                    .iter()
                    .filter(|item| item.project_id.is_none())
                    .nth(state.row)
                    .context("Inbox is empty")?;
                ensure!(
                    !item.revision.is_empty(),
                    "Inbox entry changed. Reload first"
                );
                Some(Target {
                    id: item.id,
                    title: item.title.clone(),
                    revision: item.revision.clone(),
                    due: None,
                    replace: None,
                })
            }
            (_, Overlay::Resume(panel)) => Some(panel.target(kind)?),
            _ => {
                let focus = state
                    .markdown_focus(vault)
                    .context("Select work in Graph, Outline, Day or Agenda")?;
                let id = focus.document_id();
                let (item, revision, blocks) = daemon_client::edit_target(paths, id)?;
                if let Overlay::Workbench(panel) = &state.overlay {
                    ensure!(revision == panel.work()?.1, "Work changed · r refresh");
                }
                if kind == Kind::Reopen {
                    ensure!(
                        matches!(
                            item.status,
                            WorkUnitStatus::Completed | WorkUnitStatus::Cancelled
                        ),
                        "Select completed or cancelled work"
                    );
                }
                if matches!(
                    kind,
                    Kind::Done
                        | Kind::Schedule
                        | Kind::Move
                        | Kind::Unschedule
                        | Kind::Depend
                        | Kind::Undepend
                ) {
                    ensure!(
                        item.status != WorkUnitStatus::Completed,
                        "Already completed · {}",
                        item.title
                    );
                    ensure!(
                        item.status != WorkUnitStatus::Cancelled,
                        "Cancelled · {}",
                        item.title
                    );
                    ensure!(
                        kind != Kind::Done || !item.blocked,
                        "Blocked · :why shows prerequisites"
                    );
                }
                let replace = if matches!(kind, Kind::Move | Kind::Unschedule) {
                    if desktop && matches!(focus, FocusIdentity::Document(_)) && blocks.len() > 1 {
                        fields.choices = blocks.iter().map(|b| b.when).collect();
                        None
                    } else {
                        let span = selected_span(focus, &blocks)?;
                        ensure!(blocks.iter().any(|b| b.when == span), "时段已更新，请刷新");
                        day = span.start().with_timezone(&timezone).date_naive();
                        Some(span)
                    }
                } else {
                    None
                };
                Some(Target {
                    id,
                    title: item.title,
                    revision,
                    due: item.deadline,
                    replace,
                })
            }
        };
        Ok(Self {
            fields,
            kind,
            day,
            timezone,
            value,
            target,
        })
    }

    fn block(&self) -> Result<DateTimeSpan> {
        if self.fields.desktop && !self.fields.end.is_empty() {
            let start = self.value.trim();
            let from = if start.contains(['T', ' ']) {
                start.to_owned()
            } else {
                format!("{} {start}", self.day)
            };
            parse_block(&from, self.fields.end.trim(), self.timezone).map_err(anyhow::Error::msg)
        } else {
            input_block(&self.value, self.day, self.timezone)
        }
    }
}

pub(super) fn input_block(value: &str, day: NaiveDate, zone: Tz) -> Result<DateTimeSpan> {
    let fields = value.split_whitespace().collect::<Vec<_>>();
    let (start, end) = match fields.as_slice() {
        [start, end] if start.contains('T') => (start.to_string(), end.to_string()),
        [start, end] => (format!("{day} {start}"), end.to_string()),
        [day, start, end] => (format!("{day} {start}"), end.to_string()),
        [day, start, last, end] => (format!("{day} {start}"), format!("{last} {end}")),
        _ => bail!("Use [YYYY-MM-DD] HH:MM HH:MM"),
    };
    parse_block(&start, &end, zone).map_err(anyhow::Error::msg)
}

impl Draft {
    fn prepare(&self, paths: &WorkspacePaths) -> Result<Stage> {
        let value = self.value.trim();
        ensure!(!self.kind.has_value() || !value.is_empty(), "Enter a value");
        let selected = || self.target.as_ref().context("No target");
        let (edit, review) = match self.kind {
            Kind::Capture => (
                Edit::Capture {
                    title: value.to_owned(),
                },
                escaped(value),
            ),
            Kind::Add | Kind::After => (
                Edit::Add {
                    title: value.to_owned(),
                    to: (!self.fields.to.trim().is_empty())
                        .then(|| self.fields.to.trim().to_owned()),
                    after: self
                        .target
                        .iter()
                        .map(|t| t.id.to_string())
                        .chain(
                            self.fields
                                .after
                                .split([',', '，'])
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_owned),
                        )
                        .collect(),
                },
                format!("New work  {}", escaped(value)),
            ),
            Kind::File => {
                let t = selected()?;
                (
                    Edit::File {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                    },
                    "Move from Inbox into daily work".into(),
                )
            }
            Kind::Rename => {
                let t = selected()?;
                (
                    Edit::Rename {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                        title: value.to_owned(),
                    },
                    format!("New title  {}", escaped(value)),
                )
            }
            Kind::Depend | Kind::Undepend => {
                let t = selected()?;
                let other = daemon_client::resolve_work(paths, value)?;
                ensure!(t.id != other.id, "Work cannot depend on itself");
                let add = self.kind == Kind::Depend;
                let operation = if add { "Add" } else { "Remove" };
                (
                    Edit::Dependency {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                        prerequisite: other.id.to_string(),
                        add,
                    },
                    format!(
                        "{operation} prerequisite  {}\n{}\n{} → {}",
                        escaped(&other.title),
                        other.id,
                        escaped(&other.title),
                        escaped(&t.title)
                    ),
                )
            }
            Kind::Unschedule => {
                let t = selected()?;
                (
                    Edit::Unschedule {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                        remove: t.replace.context("Select a block")?,
                    },
                    "Remove only this time block. Keep the work and deadline.".into(),
                )
            }
            Kind::Reopen => {
                let t = selected()?;
                (
                    Edit::Reopen {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                    },
                    "Return to To do. Dependents can become blocked again. History stays.".into(),
                )
            }
            Kind::Undo => {
                let t = selected()?;
                let change = daemon_client::preview_undo(paths, t.id, t.revision.clone())?;
                let summary = escaped(&change.summary());
                (
                    Edit::Undo {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                        proof: Some(change.proof),
                    },
                    format!("{summary}\nHistory and external effects remain."),
                )
            }
            Kind::Due => {
                let t = selected()?;
                let date = if matches!(value, "clear" | "--clear") {
                    None
                } else {
                    Some(mcbtodo_client::parse_day(value).map_err(anyhow::Error::msg)?)
                };
                (
                    Edit::Due {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                        date,
                    },
                    format!(
                        "New due  {}",
                        date.map(|d| d.to_string()).unwrap_or_else(|| "none".into())
                    ),
                )
            }
            Kind::Schedule | Kind::Move => {
                let t = selected()?;
                let span = self.block()?;
                let preview = daemon_client::edit(
                    paths,
                    Edit::Schedule {
                        target: t.id.to_string(),
                        revision: Some(t.revision.clone()),
                        start: span.start().to_rfc3339(),
                        end: span.end().to_rfc3339(),
                        replace: t.replace,
                        preview: true,
                    },
                )?;
                return self.review_schedule(span, preview);
            }
            Kind::Done => return Ok(Stage::Complete),
        };
        Ok(Stage::Review(edit, review))
    }

    fn review_schedule(&self, requested: DateTimeSpan, preview: EditReceipt) -> Result<Stage> {
        let t = self.target.as_ref().context("No target")?;
        ensure!(
            preview.preview
                && preview.id == t.id
                && preview.revision == t.revision
                && preview.before == t.replace,
            "Changed since opening. Reopen to review"
        );
        let span = preview.after.context("Missing preview interval")?;
        ensure!(
            span.start() == requested.start() && span.end() == requested.end(),
            "Preview interval changed"
        );
        let mut review = format!(
            "New  {}\nConflicts  {}",
            span_label(span, self.timezone),
            preview.conflicts.len()
        );
        for item in preview.conflicts {
            review.push_str("\n! ");
            append_review_line(
                &mut review,
                &mcbtodo_client::calendar_format::item_label(&item, self.timezone),
            );
            review.push_str(&format!("  {}", item.id));
        }
        Ok(Stage::Review(
            Edit::Schedule {
                target: t.id.to_string(),
                revision: Some(preview.revision),
                start: span.start().to_rfc3339(),
                end: span.end().to_rfc3339(),
                replace: preview.before,
                preview: false,
            },
            review,
        ))
    }
}

impl Panel {
    pub(super) fn close(&mut self) -> Overlay {
        if let Overlay::Inspect(panel) = &mut self.previous {
            panel.invalidate();
        }
        if let Overlay::Resume(panel) = &mut self.previous
            && matches!(self.stage, Stage::Failure(..) | Stage::Unlocked(..))
        {
            panel.changed = true;
        }
        std::mem::take(&mut self.previous)
    }

    pub(super) fn control(&mut self, key: KeyCode) -> Action {
        use KeyCode::*;
        match (&self.stage, key) {
            (Stage::Review(..), Char('e')) if self.draft.kind.has_value() => {
                self.change(Stage::Input)
            }
            (Stage::Input, Char('u')) => self.draft.active_mut().clear(),
            (Stage::Input, Char('d')) if self.draft.kind == Kind::Due => {
                self.draft.value = "clear".into();
                return Action::Daily(Step::Prepare);
            }
            (Stage::Unlocked(_), Char('l')) => return Action::Continue,
            _ => {}
        }
        Action::Continue
    }
    pub(super) fn handle(&mut self, key: KeyEvent) -> Option<Action> {
        let pressed = key.kind == KeyEventKind::Press;
        if key.code == KeyCode::Esc {
            return None;
        }
        if !self.draft.fields.choices.is_empty() {
            if key.code == KeyCode::Enter && pressed {
                let draft = &mut self.draft;
                let span = draft.fields.choices[draft.fields.chosen];
                draft.day = span.start().with_timezone(&draft.timezone).date_naive();
                draft.target.as_mut().unwrap().replace = Some(span);
                draft.fields.choices.clear();
                if draft.kind == Kind::Unschedule {
                    return Some(Action::Daily(Step::Prepare));
                }
                draft.fill_time();
            } else {
                super::workbench::move_cursor(
                    &mut self.draft.fields.chosen,
                    self.draft.fields.choices.len(),
                    key.code,
                );
            }
            return Some(Action::Continue);
        }
        match &self.stage {
            Stage::Input if self.draft.field_key(key.code) => {}
            Stage::Input => match key.code {
                KeyCode::Enter if pressed => return Some(Action::Daily(Step::Prepare)),
                KeyCode::Backspace => {
                    self.draft.value.pop();
                }
                KeyCode::Char(c) if !c.is_control() => self.draft.value.push(c),
                code => self.viewport.scroll(code),
            },
            Stage::Review(..) | Stage::Complete => match key.code {
                KeyCode::Char('y') | KeyCode::Enter
                    if pressed && (key.code != KeyCode::Enter || self.draft.fields.desktop) =>
                {
                    return Some(Action::Daily(Step::Confirm));
                }
                KeyCode::Char('n') => return None,
                KeyCode::Backspace if self.draft.kind.has_value() => self.change(Stage::Input),
                code => self.viewport.scroll(code),
            },
            Stage::Unlocked(receipt)
                if matches!(key.code, KeyCode::Enter | KeyCode::Char('u' | 'U')) && pressed =>
            {
                return receipt
                    .unlocked
                    .first()
                    .map(|item| Action::Daily(Step::Follow(item.id)));
            }
            Stage::Failure(_)
                if key.code == KeyCode::Char('r')
                    && matches!(self.previous, Overlay::Resume(_)) =>
            {
                return Some(Action::Daily(Step::Review));
            }
            _ => self.viewport.scroll(key.code),
        }
        Some(Action::Continue)
    }

    fn change(&mut self, stage: Stage) {
        self.stage = stage;
        self.viewport = ReviewViewport::default();
    }
}

impl State {
    pub(super) fn cancel_calendar_preview(&mut self) -> bool {
        if self.pending_calendar_preview.take().is_none() {
            return false;
        }
        self.message.clear();
        true
    }

    pub(super) fn poll_calendar_preview(
        &mut self,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
    ) -> bool {
        let Some(pending) = &self.pending_calendar_preview else {
            return false;
        };
        let same_view = matches!(self.overlay, Overlay::None)
            && self.calendar_detail.is_none()
            && self.day == pending.day
            && self.anchor == pending.anchor
            && self.view == pending.view
            && vault.timezone() == pending.zone
            && self.workspace_zone == pending.workspace_zone;
        if same_view && self.calendar_loading(vault) {
            return false;
        }
        let pending = self.pending_calendar_preview.take().unwrap();
        if same_view && self.selected_focus(vault) == Some(pending.focus) {
            self.daily(Step::Open(pending.kind, pending.value), vault, paths);
        } else {
            self.message = "Calendar selection changed · select the time block again".into();
        }
        true
    }

    pub(super) fn daily(&mut self, step: Step, vault: &mut Workspace, paths: &WorkspacePaths) {
        self.message.clear();
        if let Step::Open(kind @ (Kind::Schedule | Kind::Move | Kind::Unschedule), value) = &step
            && matches!(self.view, View::Day | View::Agenda)
            && matches!(self.overlay, Overlay::None)
            && self.calendar_detail.is_none()
            && let Some(
                focus @ FocusIdentity::Calendar {
                    kind: CalendarKind::TimeBlock,
                    ..
                },
            ) = self.pending_calendar_focus
            && self.calendar_loading(vault)
        {
            self.pending_calendar_preview = Some(PendingPreview {
                focus,
                day: self.day,
                anchor: self.anchor,
                view: self.view,
                zone: vault.timezone(),
                workspace_zone: self.workspace_zone,
                kind: *kind,
                value: value.clone(),
            });
            self.message = "Refreshing Calendar · any key cancels preview".into();
            return;
        }
        if let Err(error) = self.run_daily(step, vault, paths) {
            self.message = read_failure(&error);
        }
    }

    fn run_daily(
        &mut self,
        mut step: Step,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
    ) -> Result<()> {
        ensure!(
            matches!(vault, Workspace::Daemon { .. }),
            "Open the default daemon Vault"
        );
        if step == Step::Review {
            if let Overlay::Daily(panel) = &mut self.overlay {
                self.overlay = panel.close();
            }
            self.overlay = Overlay::Resume(Resume::load(self, paths)?);
            return Ok(());
        }
        if step == Step::Show {
            let (id, back) = match &self.overlay {
                Overlay::Resume(panel) => (
                    panel.current().context("No work selected")?.item.id,
                    ":review",
                ),
                Overlay::Workbench(panel) => (panel.work()?.0, ":workbench"),
                _ => bail!("Open :review or :workbench"),
            };
            vault.invalidate_daemon_views();
            ensure!(
                self.graph_nodes(vault)?.iter().any(|node| node.id == id),
                "Work changed · r refresh"
            );
            self.overlay = Overlay::None;
            self.graph_selection = None;
            self.switch(View::Graph, vault);
            self.restore_focus(vault, Some(FocusIdentity::Document(id)));
            self.message = format!("Enter for dependencies · {back} to return");
            return Ok(());
        }
        let desktop = matches!(step, Step::Desktop(_) | Step::ClearDue | Step::Drag(..));
        let mut proposal = None;
        if let Step::Drag(source, span) = step {
            ensure!(
                self.markdown_focus(vault) == Some(source),
                "所选时段已变化，请重新拖动"
            );
            step = Step::Open(Kind::Move, span.start().to_rfc3339());
            proposal = Some(span);
        }
        if step == Step::ClearDue {
            step = Step::Open(Kind::Due, "clear".into());
        }

        if let Step::Desktop(kind) = step {
            step = Step::Open(kind, String::new());
        }
        if let Step::Open(kind, value) = step {
            let has_input = !value.is_empty();
            let mut draft = Draft::open(self, vault, paths, kind, value, desktop)?;
            if desktop {
                draft.initialize(paths)?;
                if let Some(span) = proposal {
                    draft.value = span.start().to_rfc3339();
                    draft.fields.end = span.end().to_rfc3339();
                }
            }
            let stage = if kind.has_value() || !draft.fields.choices.is_empty() {
                Stage::Input
            } else {
                draft.prepare(paths)?
            };
            let previous = std::mem::take(&mut self.overlay);
            self.overlay = Overlay::Daily(Box::new(Panel {
                draft,
                previous,
                stage,
                viewport: ReviewViewport::default(),
            }));
            if !has_input {
                return Ok(());
            }
            step = Step::Prepare;
        }
        let Overlay::Daily(panel) = &mut self.overlay else {
            bail!("No daily edit")
        };
        let kind = panel.draft.kind;
        match (step, &panel.stage) {
            (Step::Prepare, Stage::Input) => {
                let stage = panel.draft.prepare(paths)?;
                let direct = panel.draft.fields.desktop
                    && matches!(kind, Kind::Add | Kind::After | Kind::Capture);
                panel.change(stage);
                if direct {
                    return self.run_daily(Step::Confirm, vault, paths);
                }
            }
            (Step::Confirm, Stage::Review(edit, _)) => {
                match daemon_client::edit(paths, edit.clone()) {
                    Ok(receipt) => self.edited(vault, kind, receipt),
                    Err(error) => panel.failed(error),
                }
            }
            (Step::Confirm, Stage::Complete) => {
                let t = panel.draft.target.as_ref().context("No work selected")?;
                match daemon_client::complete(paths, t.id, t.revision.clone()) {
                    Ok(receipt) => {
                        panel.change(Stage::Unlocked(receipt));
                        self.refresh_daemon_views(vault);
                    }
                    Err(error) => panel.failed(error),
                }
            }
            (Step::Follow(id), Stage::Unlocked(_)) => {
                self.overlay = Overlay::None;
                self.switch(View::Graph, vault);
                self.restore_focus(vault, Some(FocusIdentity::Document(id)));
            }
            _ => bail!("Reopen to review changes"),
        }
        Ok(())
    }

    fn edited(&mut self, vault: &mut Workspace, kind: Kind, receipt: EditReceipt) {
        let id = receipt.id;
        let mut focus = FocusIdentity::Document(id);
        let mut view = View::Graph;
        let label = match kind {
            Kind::Capture => {
                view = View::Inbox;
                "Captured · :file to turn into work".to_string()
            }
            Kind::Schedule | Kind::Move => {
                if let Some(span) = receipt.after {
                    focus = FocusIdentity::Calendar {
                        id,
                        kind: CalendarKind::TimeBlock,
                        occurrence: Occurrence::Span(Span::DateTimeSpan(span)),
                    };
                    view = View::Day;
                    self.anchor = None;
                    self.set_day(span.start().with_timezone(&vault.timezone()).date_naive());
                }
                let mut label = if kind == Kind::Move {
                    "Moved"
                } else {
                    "Scheduled"
                }
                .to_owned();
                if !receipt.conflicts.is_empty() {
                    label.push_str(&format!(" · {} conflicts", receipt.conflicts.len()))
                }
                label
            }
            Kind::Rename => "Renamed".into(),
            Kind::Depend => "Prerequisite added".into(),
            Kind::Undepend => "Prerequisite removed".into(),
            Kind::Unschedule => "Time block removed".into(),
            Kind::Reopen => "Reopened".into(),
            Kind::Undo => "Edit undone".into(),
            Kind::Due => {
                if !matches!(&self.overlay, Overlay::Daily(p) if matches!(p.previous, Overlay::Resume(_)))
                    && let Some(selected) = self.selected_focus(vault)
                    && selected.document_id() == id
                {
                    view = self.view;
                    focus = selected;
                }
                if matches!(
                    focus,
                    FocusIdentity::Calendar {
                        kind: CalendarKind::Deadline,
                        ..
                    }
                ) {
                    if let Some(value) = receipt.date {
                        self.set_day(value);
                        self.anchor = None;
                        focus = FocusIdentity::Calendar {
                            id,
                            kind: CalendarKind::Deadline,
                            occurrence: Occurrence::Deadline(Deadline::Date { value }),
                        };
                    } else {
                        view = View::Graph;
                        focus = FocusIdentity::Document(id);
                    }
                }
                receipt
                    .date
                    .map_or_else(|| "Due date cleared".into(), |date| format!("Due {date}"))
            }
            _ => "Added · :due / :schedule / :after".into(),
        };
        self.overlay = Overlay::None;
        if self.view == View::Workflow {
            self.workflow.close();
        }
        self.view = view;
        self.graph_selection = None;
        self.calendar_focus = matches!(focus, FocusIdentity::Calendar { .. }).then_some(focus);
        vault.invalidate_daemon_views();
        self.restore_focus(vault, Some(focus));
        let label = if receipt.changed { &label } else { "Unchanged" };
        self.message = if let Some(warning) = receipt.projection_warning {
            let result = if receipt.changed {
                "Saved"
            } else {
                "Unchanged"
            };
            format!(
                "{result} · {} · Refresh only, do not resubmit",
                refresh_notice(warning)
            )
        } else {
            format!("{label} · {}", escaped(&receipt.title))
        };
    }
}

impl Panel {
    fn failed(&mut self, error: anyhow::Error) {
        self.change(Stage::Failure(write_failure(&error).into()));
    }

    pub(super) fn title(&self) -> &'static str {
        self.draft.kind.title()
    }

    pub(super) fn subtitle(&self, display: Tz) -> String {
        let input = self.draft.timezone;
        if display == input {
            input.to_string()
        } else {
            format!("Workspace {input} · Calendar {display}")
        }
    }

    pub(super) fn mode(&self) -> &'static str {
        match self.stage {
            Stage::Input => "INPUT",
            Stage::Review(..) | Stage::Complete => "REVIEW",
            Stage::Failure(_) => "CHECK",
            Stage::Unlocked(_) => "RESULT",
        }
    }

    pub(super) fn project(&self) -> Screen<'_> {
        let mut text = String::new();
        let draft = &self.draft;
        let mut input = None;
        let mut heading = " Work ";
        if matches!(draft.kind, Kind::Schedule | Kind::Move) && matches!(self.stage, Stage::Input) {
            text.push_str(&format!("{} · {}\n", draft.day, draft.timezone));
        }
        if let Some(t) = &draft.target
            && !matches!(self.stage, Stage::Unlocked(_) | Stage::Failure(_))
        {
            if draft.kind == Kind::After {
                text.push_str("After  ");
            }
            append_review_line(&mut text, &t.title);
            text.push('\n');
            if let Some(span) = t.replace {
                text.push_str(&format!("Old  {}\n", span_label(span, draft.timezone)));
            }
            if matches!(
                draft.kind,
                Kind::Due | Kind::Move | Kind::Schedule | Kind::Unschedule
            ) {
                let due = match t.due {
                    Some(Deadline::Date { value }) => value.to_string(),
                    Some(Deadline::DateTime(at)) => {
                        at.instant().with_timezone(&draft.timezone).to_rfc3339()
                    }
                    None => "none".into(),
                };
                text.push_str(&format!("Due  {due}\n"));
            }
        }
        let hints = match &self.stage {
            Stage::Input => {
                heading = " Edit ";
                input = Some(draft.active());
                match draft.kind {
                    Kind::Add | Kind::After => text.push_str("Work title"),
                    Kind::Rename => text.push_str("New title"),
                    Kind::Depend | Kind::Undepend => text.push_str("Prerequisite title or UUID"),
                    Kind::Capture => text.push_str("Inbox title"),
                    Kind::Due => text.push_str("YYYY-MM-DD or clear"),
                    _ => text.push_str("[YYYY-MM-DD] HH:MM HH:MM"),
                }
                if draft.fields.desktop {
                    draft.describe(&mut text);
                    if draft.schedule() {
                        [
                            "Tab 切换 · ←→ 15 分 · PgUp/PgDn 1 小时 · Enter 预览 · Esc",
                            "Tab 切换 · Enter 预览",
                        ]
                    } else if matches!(draft.kind, Kind::Add | Kind::After | Kind::Capture) {
                        ["Tab 切换 · Enter 保存 · Esc 取消", "Enter 保存 · Esc"]
                    } else {
                        ["Enter 复核 · Esc 取消", "Enter 复核 · Esc"]
                    }
                } else {
                    ["Enter review  Esc cancel", "Enter review  Esc"]
                }
            }
            Stage::Review(_, review) => {
                heading = " Review ";
                text.push_str(review);
                if draft.fields.desktop {
                    ["Enter 保存 · Ctrl+E 修改 · Esc 取消", "Enter 保存 · Esc"]
                } else if !draft.kind.has_value() {
                    ["y save  ↑↓ scroll  Esc cancel", "y save  ↑↓  Esc"]
                } else {
                    [
                        "y save  Backspace edit  ↑↓ scroll  Esc cancel",
                        "y save  ↑↓  Esc",
                    ]
                }
            }
            Stage::Complete => {
                text.push_str("Mark complete?");
                ["y complete  Esc cancel", "y complete  Esc"]
            }
            Stage::Failure(error) => {
                heading = " Check ";
                text.push_str(error);
                if matches!(self.previous, Overlay::Resume(_)) {
                    ["r refresh review  ↑↓ scroll  Esc back", "r refresh  Esc"]
                } else {
                    ["↑↓ scroll  Esc close", "↑↓  Esc"]
                }
            }
            Stage::Unlocked(receipt) => {
                heading = " Result ";
                let status = if receipt.completed {
                    "Completed"
                } else {
                    "Already done"
                };
                text.push_str(status);
                if let Some(warning) = receipt.projection_warning {
                    text.push_str(&format!(
                        " · {}\nRefresh only, do not resubmit",
                        refresh_notice(warning)
                    ));
                }
                text.push_str(&format!(
                    "\n{}\nUnlocked  {}",
                    escaped(&receipt.title),
                    receipt.unlocked.len()
                ));
                for next in &receipt.unlocked {
                    text.push_str("\n→ ");
                    append_review_line(&mut text, &next.title);
                }
                if receipt.unlocked.is_empty() {
                    ["Enter close  Esc back", "Enter  Esc"]
                } else {
                    [
                        "Enter first unlocked  ↑↓ scroll  Esc back",
                        "Enter first  ↑↓  Esc",
                    ]
                }
            }
        };
        if let Some(t) = &draft.target
            && matches!(self.stage, Stage::Review(..) | Stage::Complete)
        {
            text.push_str(&format!("\nID  {}", t.id));
        }
        Screen {
            viewport: &self.viewport,
            heading,
            text,
            input,
            hints,
        }
    }
}

pub(super) struct Screen<'a> {
    pub(super) viewport: &'a ReviewViewport,
    pub(super) heading: &'static str,
    pub(super) text: String,
    pub(super) input: Option<&'a str>,
    hints: [&'static str; 2],
}

impl Screen<'_> {
    pub(super) fn hint(&self, width: u16) -> &'static str {
        self.hints
            .into_iter()
            .find(|hint| ratatui::text::Line::raw(*hint).width() < width.into())
            .unwrap_or("Esc")
    }
}
