//! One observed day and a separate, versioned shared plan. A confirmation
//! holds the same proof and rows even as other clients change the workspace.
use anyhow::{Context, Result, bail, ensure};
use chrono::{Datelike, NaiveDate};
use chrono_tz::Tz;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use mcbtodo_client::daemon_client;
use mcbtodo_domain::{
    CalendarKind, Edit, Id, Occurrence,
    planning::{DayPlan, PlanChoice, PlanRequest, PlanStatus, PlanSummary, Workbench},
    time::Span,
};
use mcbtodo_platform::WorkspacePaths;

use super::{
    Action, FocusIdentity, Overlay, State, Workspace, calendar, calendar_focus,
    daily::{escaped, input_block},
    review::{ReviewViewport, ReviewedPlan},
};

mod screen;
mod targets;
#[cfg(test)]
mod tests;
pub(super) use screen::{Screen, View};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Open { plans: bool },
    Reload,
    List,
    Board,
    Append,
    AppendTarget(String),
    Draft(Id),
    ChangeDay(i32),
    Send(Box<PlanRequest>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Board,
    List,
    Detail,
    Confirm,
}

struct Input {
    title: String,
    edit: Edit,
    value: String,
}

impl Input {
    fn date(&self, fallback: NaiveDate, zone: Tz) -> NaiveDate {
        if let Edit::Schedule { start, .. } = &self.edit
            && let Ok(at) = mcbtodo_domain::edit::parse_start(start, zone)
        {
            return at.date_naive();
        }
        fallback
    }
}

pub(super) struct Panel {
    zone: Tz,
    board: Workbench,
    column: usize,
    rows: [usize; 3],
    plans: Vec<PlanSummary>,
    list_row: usize,
    plan: Option<DayPlan>,
    reviewed: ReviewedPlan,
    row: usize,
    page: Page,
    input: Option<Input>,
    target: Option<String>,
    refresh: targets::Summaries,
    viewport: ReviewViewport,
    pub(super) changed: bool,
    failure: Option<String>,
}

pub(super) fn move_cursor(row: &mut usize, len: usize, key: KeyCode) {
    let last = len.saturating_sub(1);
    *row = match key {
        KeyCode::Char('j') | KeyCode::Down => (*row + 1).min(last),
        KeyCode::Char('k') | KeyCode::Up => row.saturating_sub(1),
        KeyCode::Home => 0,
        KeyCode::End => last,
        KeyCode::PageDown => (*row + 10).min(last),
        KeyCode::PageUp => row.saturating_sub(10),
        _ => *row,
    };
}

fn send(request: PlanRequest) -> Action {
    Action::Workbench(Step::Send(Box::new(request)))
}

impl Panel {
    fn new(board: Workbench, zone: Tz) -> Self {
        Self {
            zone,
            board,
            column: 0,
            rows: [0; 3],
            plans: vec![],
            list_row: 0,
            plan: None,
            reviewed: ReviewedPlan::default(),
            row: 0,
            page: Page::Board,
            input: None,
            target: None,
            refresh: Default::default(),
            viewport: ReviewViewport::default(),
            changed: false,
            failure: None,
        }
    }

    pub(super) fn focus(&self) -> Option<FocusIdentity> {
        self.identity(self.column, self.rows[self.column])
    }
    pub(super) fn position(&mut self, focus: Option<FocusIdentity>) {
        let Some(focus) = focus else {
            return;
        };
        for i in 0..3 {
            if let Some(row) = (0..self.len(i)).find(|&n| self.identity(i, n) == Some(focus)) {
                self.column = i;
                self.rows[i] = row;
                break;
            }
        }
    }
    pub(super) fn confirm_key(&self) -> Action {
        if self.page != Page::Confirm || self.failure.is_some() || self.input.is_some() {
            return Action::Continue;
        }
        let Some(plan) = self.plan.as_ref().filter(|p| self.reviewed.permits(p)) else {
            return Action::Continue;
        };
        let id = plan.id;
        let proof = plan.proof.clone();
        match plan.status {
            PlanStatus::Draft => send(PlanRequest::Apply { id, proof }),
            PlanStatus::Applied => send(PlanRequest::Undo { id, proof }),
            PlanStatus::Undone => Action::Continue,
        }
    }
    pub(super) fn on_board(&self) -> bool {
        self.page == Page::Board
            && self.plan.is_none()
            && self.input.is_none()
            && self.failure.is_none()
    }

    fn len(&self, column: usize) -> usize {
        match column {
            0 => self.board.pending.len(),
            1 => self.board.ready.len(),
            _ => self.board.timeline.len(),
        }
    }

    fn identity(&self, column: usize, row: usize) -> Option<FocusIdentity> {
        match column {
            0 => self
                .board
                .pending
                .get(row)
                .map(|r| FocusIdentity::Document(r.item.id)),
            1 => self
                .board
                .ready
                .get(row)
                .map(|r| FocusIdentity::Document(r.id)),
            _ => self.board.timeline.get(row).map(calendar_focus),
        }
    }

    fn replace_board(&mut self, board: Workbench) {
        let mut selected = [None; 3];
        for (column, slot) in selected.iter_mut().enumerate() {
            *slot = self.identity(column, self.rows[column]);
        }
        self.board = board;
        for (column, slot) in selected.into_iter().enumerate() {
            self.rows[column] = (0..self.len(column))
                .find(|&i| self.identity(column, i) == slot)
                .unwrap_or_else(|| self.rows[column].min(self.len(column).saturating_sub(1)));
        }
        self.changed = false;
    }

    pub(super) fn work(&self) -> Result<(Id, &str)> {
        let id = self
            .identity(self.column, self.rows[self.column])
            .context("Pick a work item")?
            .document_id();
        let revision = self
            .board
            .revisions
            .get(&id)
            .context("Select a work item")?;
        Ok((id, revision))
    }

    fn start_row(&mut self, code: KeyCode) -> Result<Action> {
        let index = self.rows[self.column];
        let (id, rev) = self.work()?;
        let revision = Some(rev.to_owned());
        let (title, block) = match self.column {
            0 => {
                let item = &self.board.pending[index];
                (&item.item.title, item.previous)
            }
            1 => (&self.board.ready[index].title, None),
            _ => {
                let item = &self.board.timeline[index];
                let block = match (item.kind, item.occurrence) {
                    (CalendarKind::TimeBlock, Occurrence::Span(Span::DateTimeSpan(span))) => {
                        Some(span)
                    }
                    _ => None,
                };
                (&item.title, block)
            }
        };
        let target = id.to_string();
        let selected_block = || block.context("Pick a time block or yesterday's work");
        let edit = match code {
            KeyCode::Char('n') => {
                return self.revise(Edit::Unschedule {
                    target,
                    revision,
                    remove: selected_block()?,
                });
            }
            KeyCode::Char('d') => Edit::Due {
                target,
                revision,
                date: None,
            },
            _ => Edit::Schedule {
                target,
                revision,
                start: String::new(),
                end: String::new(),
                replace: if code == KeyCode::Char('m') {
                    Some(selected_block()?)
                } else {
                    None
                },
                preview: false,
            },
        };
        self.input = Some(Input {
            title: title.clone(),
            edit,
            value: String::new(),
        });
        Ok(Action::Continue)
    }

    fn revision(&self, rows: Vec<PlanChoice>) -> Result<Action> {
        let plan = self.plan.as_ref().context("Open a plan")?;
        ensure!(plan.status == PlanStatus::Draft, "Already submitted");
        Ok(send(PlanRequest::Revise {
            id: plan.id,
            proof: plan.proof.clone(),
            rows,
        }))
    }

    fn revise(&self, edit: Edit) -> Result<Action> {
        if let Some(plan) = &self.plan {
            let mut rows = plan.choices();
            if self.page == Page::Board {
                rows.push(PlanChoice {
                    selected: true,
                    edit,
                });
            } else {
                rows[self.row].edit = edit;
            }
            self.revision(rows)
        } else {
            Ok(send(PlanRequest::Draft {
                source: "TUI".into(),
                edits: vec![edit],
            }))
        }
    }

    fn save_input(&self) -> Result<Action> {
        let input = self.input.as_ref().context("Enter a value")?;
        let mut edit = input.edit.clone();
        let value = input.value.trim();
        match &mut edit {
            Edit::Schedule { start, end, .. } => {
                let block = input_block(value, input.date(self.board.date, self.zone), self.zone)?;
                *start = block.start().to_rfc3339();
                *end = block.end().to_rfc3339();
            }
            Edit::Due { date, .. } => {
                *date = if value == "clear" {
                    None
                } else {
                    Some(mcbtodo_client::parse_day(value).map_err(anyhow::Error::msg)?)
                };
            }
            Edit::Rename { title, .. } => {
                ensure!(!value.is_empty(), "Enter a title");
                *title = value.into();
            }
            _ => bail!("This change cannot be edited here"),
        }
        self.revise(edit)
    }

    pub(super) fn handle(&mut self, key: KeyEvent, message: &mut String) -> Option<Action> {
        match self.key(key) {
            Ok(step) => step,
            Err(error) => {
                *message = format!("{error:#}");
                Some(Action::Continue)
            }
        }
    }

    fn key(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        let code = key.code;
        let pressed = key.kind == KeyEventKind::Press;
        if self.failure.is_some() {
            match code {
                KeyCode::Char('r' | 'R') | KeyCode::F(5) => {
                    return Ok(Some(Action::Workbench(Step::Reload)));
                }
                KeyCode::Esc => return Ok(None),
                _ => self.viewport.scroll(code),
            }
        } else if let Some(target) = &mut self.target {
            match code {
                KeyCode::Esc => self.target = None,
                KeyCode::Enter if pressed => {
                    return Ok(Some(Action::Workbench(Step::AppendTarget(
                        target.trim().to_owned(),
                    ))));
                }
                KeyCode::Backspace => {
                    target.pop();
                }
                KeyCode::Char(c) if !c.is_control() && target.len() < 2048 => target.push(c),
                _ => {}
            }
        } else if let Some(input) = &mut self.input {
            match code {
                KeyCode::Esc => {
                    self.input = None;
                    if self.page == Page::Board && self.plan.is_some() {
                        self.page = Page::Detail;
                    }
                }
                KeyCode::Tab
                    if matches!(input.edit, Edit::Schedule { .. })
                        && !input.value.ends_with(' ') =>
                {
                    input.value.push(' ')
                }
                KeyCode::Enter if pressed => {
                    return self.save_input().map(Some);
                }
                KeyCode::Backspace => {
                    input.value.pop();
                }
                KeyCode::Char(ch) if !ch.is_control() => input.value.push(ch),
                _ => self.viewport.scroll(code),
            }
        } else if self.page == Page::Confirm {
            match code {
                KeyCode::Esc | KeyCode::Char('n') => {
                    self.page = Page::Detail;
                    self.reviewed = ReviewedPlan::default();
                    self.viewport = ReviewViewport::default();
                }
                KeyCode::Char('y') if pressed => return Ok(Some(self.confirm_key())),
                _ => self.viewport.scroll(code),
            }
        } else if matches!(code, KeyCode::Char('r' | 'R') | KeyCode::F(5)) {
            return Ok(Some(Action::Workbench(Step::Reload)));
        } else {
            match self.page {
                Page::Board => match code {
                    KeyCode::Esc if self.plan.is_some() => self.page = Page::Detail,
                    KeyCode::Esc => return Ok(None),
                    KeyCode::Char('p') if self.on_board() => {
                        return Ok(Some(Action::Workbench(Step::List)));
                    }
                    KeyCode::Enter if pressed && self.on_board() => {
                        return Ok(Some(Action::Daily(super::daily::Step::Show)));
                    }
                    KeyCode::Char('a' | 'x') if pressed && self.on_board() => {
                        use super::daily::{Kind, Step};
                        let kind = if code == KeyCode::Char('a') {
                            Kind::Add
                        } else {
                            Kind::Done
                        };
                        return Ok(Some(Action::Daily(Step::Open(kind, String::new()))));
                    }
                    KeyCode::Char('[' | ']') if self.on_board() => {
                        return Ok(Some(Action::Workbench(Step::ChangeDay(
                            if code == KeyCode::Char('[') { -1 } else { 1 },
                        ))));
                    }
                    KeyCode::Char('z' | 'Z') if self.on_board() && pressed => {
                        return self.start_row(KeyCode::Char('s')).map(Some);
                    }
                    KeyCode::Tab | KeyCode::BackTab if self.on_board() => {
                        let delta = if code == KeyCode::Tab { 1 } else { 2 };
                        for _ in 0..3 {
                            self.column = (self.column + delta) % 3;
                            if self.len(self.column) > 0 {
                                break;
                            }
                        }
                    }
                    KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => {
                        self.column = (self.column + 1) % 3
                    }
                    KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => {
                        self.column = (self.column + 2) % 3
                    }
                    KeyCode::Enter | KeyCode::Char('s' | 'm' | 'n' | 'd') if pressed => {
                        return self.start_row(code).map(Some);
                    }
                    _ => {
                        let len = self.len(self.column);
                        move_cursor(&mut self.rows[self.column], len, code);
                    }
                },
                Page::List => match code {
                    KeyCode::Esc => return Ok(Some(Action::Workbench(Step::Board))),
                    KeyCode::Left | KeyCode::Right => move_cursor(
                        &mut self.list_row,
                        self.plans.len(),
                        if code == KeyCode::Right {
                            KeyCode::Down
                        } else {
                            KeyCode::Up
                        },
                    ),
                    KeyCode::Enter if pressed => {
                        let id = self
                            .plans
                            .get(self.list_row)
                            .context("Use s on the workbench to start a plan")?
                            .id;
                        return Ok(Some(send(PlanRequest::Show { id })));
                    }
                    _ => move_cursor(&mut self.list_row, self.plans.len(), code),
                },
                Page::Detail => return self.detail_key(code, pressed).map(Some),
                Page::Confirm => unreachable!(),
            }
        }
        Ok(Some(Action::Continue))
    }

    fn detail_key(&mut self, code: KeyCode, pressed: bool) -> Result<Action> {
        let plan = self.plan.as_ref().context("Open a plan")?;
        let draft = plan.status == PlanStatus::Draft;
        match code {
            KeyCode::Esc => return Ok(Action::Workbench(Step::List)),
            KeyCode::Char('b') => return Ok(Action::Workbench(Step::Board)),
            KeyCode::Char('+') if draft => return Ok(Action::Workbench(Step::Append)),
            KeyCode::Char('A' | 'a') if draft => self.target = Some(String::new()),
            KeyCode::Left | KeyCode::Right if pressed => {
                if let Some(id) = self.adjacent(code == KeyCode::Right) {
                    return Ok(send(PlanRequest::Show { id }));
                }
            }
            KeyCode::Char(' ') if draft && pressed => {
                let mut choices = plan.choices();
                let row = choices.get_mut(self.row).context("Select a change")?;
                row.selected = !row.selected;
                return self.revision(choices);
            }
            KeyCode::Char('e' | 'E') if draft => {
                let row = plan.rows.get(self.row).context("Select a change")?;
                ensure!(
                    matches!(
                        row.edit,
                        Edit::Schedule { .. } | Edit::Due { .. } | Edit::Rename { .. }
                    ),
                    "Space to skip this change"
                );
                self.input = Some(Input {
                    title: row.title.clone(),
                    edit: row.edit.clone(),
                    value: String::new(),
                });
                self.viewport = ReviewViewport::default();
            }
            KeyCode::Enter if draft && pressed => self.confirm()?,
            KeyCode::Char('u' | 'U') if plan.status == PlanStatus::Applied && pressed => {
                self.confirm()?
            }
            KeyCode::PageUp | KeyCode::PageDown => self.viewport.scroll(code),
            _ => {
                let previous = self.row;
                move_cursor(&mut self.row, plan.rows.len(), code);
                if previous != self.row {
                    self.viewport = ReviewViewport::default();
                }
            }
        }
        Ok(Action::Continue)
    }

    fn confirm(&mut self) -> Result<()> {
        let plan = self.plan.as_ref().context("Open a plan")?;
        ensure!(
            plan.issues.is_empty(),
            "Resolve issues first · PgDn to inspect"
        );
        ensure!(
            plan.rows.iter().any(|r| r.selected),
            "Include at least one row"
        );
        self.reviewed = ReviewedPlan::open(plan);
        self.page = Page::Confirm;
        self.viewport = ReviewViewport::default();
        Ok(())
    }

    fn receive(&mut self, plan: DayPlan) {
        self.reviewed = ReviewedPlan::default();
        self.row = if plan.status != PlanStatus::Draft {
            plan.rows.iter().position(|row| row.selected).unwrap_or(0)
        } else if self.page == Page::Board {
            plan.rows.len().saturating_sub(1)
        } else if self.plan.as_ref().is_some_and(|old| old.id == plan.id) {
            self.row.min(plan.rows.len().saturating_sub(1))
        } else {
            0
        };
        if let Some(summary) = self.plans.iter_mut().find(|p| p.id == plan.id) {
            *summary = plan.summary();
        } else {
            self.plans.insert(0, plan.summary());
        }
        self.plan = Some(plan);
        self.target = None;
        self.page = Page::Detail;
        self.input = None;
        self.viewport = ReviewViewport::default();
    }
}

impl State {
    pub(super) fn workbench(&mut self, step: Step, vault: &mut Workspace, paths: &WorkspacePaths) {
        self.message.clear();
        let result = self.run_workbench(step, vault, paths);
        if let Err(error) = result {
            let reason = super::daily::read_failure(&error);
            if let Overlay::Workbench(panel) = &mut self.overlay {
                panel.failure = Some(reason);
                panel.viewport = ReviewViewport::default();
            } else {
                self.message = reason;
            }
        }
    }

    fn run_workbench(
        &mut self,
        step: Step,
        vault: &mut Workspace,
        paths: &WorkspacePaths,
    ) -> Result<()> {
        let zone = self
            .workspace_zone
            .context("Workbench requires the default daemon Vault")?;
        let read = |date| -> Result<Workbench> {
            let mut board = daemon_client::workbench(paths, date)?;
            calendar::sort_day(&mut board.timeline, zone);
            Ok(board)
        };
        if let Step::Draft(id) = step {
            let revision = if let Overlay::Resume(review) = &self.overlay {
                review.current().map(|row| row.revision.as_str())
            } else {
                None
            };
            let mut panel = Panel::new(read(self.day)?, zone);
            panel.plans = daemon_client::plans(paths)?;
            panel.target(paths, id, revision)?;
            self.overlay = Overlay::Workbench(Box::new(panel));
            return Ok(());
        }
        if let Step::Open { plans } = step {
            // Opening a shared plan does not need to load the full day's work.
            let board = if plans {
                Workbench {
                    date: self.day,
                    pending: vec![],
                    ready: vec![],
                    timeline: vec![],
                    revisions: Default::default(),
                }
            } else {
                read(self.day)?
            };
            let mut panel = Panel::new(board, zone);
            panel.plans = daemon_client::plans(paths)?;
            if plans {
                panel.page = Page::List;
            }
            self.overlay = Overlay::Workbench(Box::new(panel));
            return Ok(());
        }
        let Overlay::Workbench(panel) = &mut self.overlay else {
            bail!("Reopen the workbench");
        };
        panel.failure = None;
        panel.refresh = Default::default();
        if let Step::AppendTarget(query) = step {
            let result = daemon_client::resolve_work(paths, query.trim_start_matches('#'))
                .and_then(|item| panel.target(paths, item.id, None));
            if let Err(error) = result {
                self.message = format!("无法定位工作 · {}", super::daily::read_failure(&error));
            }
            return Ok(());
        }
        let step = match (step, panel.page) {
            (Step::Reload, Page::List) => Step::List,
            (Step::Reload, Page::Board) if panel.plan.is_none() => Step::Board,
            (step, _) => step,
        };
        match step {
            Step::ChangeDay(delta) => {
                let date = panel
                    .board
                    .date
                    .checked_add_signed(chrono::Duration::days(i64::from(delta)))
                    .filter(|d| (1..=9999).contains(&d.year()))
                    .context("Date out of range")?;
                panel.replace_board(read(date)?);
                self.follow_today = false;
                self.set_day(date);
            }
            Step::Reload => {
                let id = panel.plan.as_ref().context("Select a plan")?.id;
                panel.receive(daemon_client::plan(paths, PlanRequest::Show { id })?);
                panel.changed = false;
            }
            Step::List => {
                let id = panel
                    .plan
                    .as_ref()
                    .map(|plan| plan.id)
                    .or_else(|| panel.plans.get(panel.list_row).map(|item| item.id));
                panel.plans = daemon_client::plans(paths)?;
                panel.list_row = panel
                    .plans
                    .iter()
                    .position(|row| Some(row.id) == id)
                    .unwrap_or(0);
                panel.plan = None;
                panel.input = None;
                panel.target = None;
                panel.page = Page::List;
            }
            Step::Append => {
                panel.replace_board(read(self.day)?);
                panel.page = Page::Board;
                panel.viewport = ReviewViewport::default();
            }
            Step::Board => {
                panel.replace_board(read(self.day)?);
                panel.plans = daemon_client::plans(paths)?;
                panel.page = Page::Board;
                panel.plan = None;
                panel.input = None;
            }
            Step::Send(request) => {
                let publish = matches!(
                    *request,
                    PlanRequest::Apply { .. } | PlanRequest::Undo { .. }
                );
                let show = matches!(*request, PlanRequest::Show { .. });
                let plan = match daemon_client::plan(paths, *request) {
                    Ok(plan) => plan,
                    Err(error) if show => return Err(error),
                    Err(error) => {
                        // A draft has no known ID. Refresh must read the list,
                        // never replay the draft to discover its identity.
                        if panel.plan.is_none() {
                            panel.page = Page::List;
                        }
                        panel.reviewed = ReviewedPlan::default();
                        panel.failure = Some(format!(
                            "{}\nPress r to check the latest plan.",
                            super::daily::write_failure(&error)
                        ));
                        panel.viewport = ReviewViewport::default();
                        return Ok(());
                    }
                };
                if publish {
                    self.message = match plan.status {
                        PlanStatus::Applied => "Batch applied · u review undo · b workbench",
                        PlanStatus::Undone => "Batch undone · b workbench",
                        PlanStatus::Draft => bail!("Check the current plan"),
                    }
                    .into();
                } else if !show {
                    self.message = "Draft saved · Vault unchanged".into();
                }
                panel.receive(plan);
                panel.changed = false;
                if publish {
                    self.refresh_daemon_views(vault);
                }
            }
            Step::Open { .. } | Step::Draft(_) | Step::AppendTarget(_) => unreachable!(),
        }
        Ok(())
    }
}
