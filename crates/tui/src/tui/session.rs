//! Terminal lifecycle and dispatch for an interactive workspace session.

use std::{
    env,
    io::{self, IsTerminal},
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use chrono_tz::Tz;
use crossterm::{
    cursor::Show,
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind,
        KeyModifiers,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use mcbtodo_local::proposal::Proposal;
use mcbtodo_platform::{AppConfig, AppConfigSnapshot, HomeViewPolicy, TuiTheme, WorkspacePaths};
use ratatui::{DefaultTerminal, Terminal, backend::CrosstermBackend};

use super::{
    Action, Overlay, State, View, Workspace, initial_view, keymap, proposal_review, render,
    screen_data, screen_model, settings, theme, watch, workflow,
};

enum TerminalHandoff {
    Quit,
    Edit(PathBuf),
    ApplyProposal(Rc<Proposal>),
}

pub fn repair_config(
    paths: &WorkspacePaths,
    snapshot: AppConfigSnapshot,
) -> Result<Option<AppConfig>> {
    require_terminal().with_context(|| format!("Invalid {}", paths.config_path().display()))?;
    let mut preferences = settings::Preferences::from_snapshot(snapshot);
    let theme = theme::Theme::for_session(TuiTheme::Default, no_color_requested());
    let mut feedback = "Invalid config.toml".to_owned();
    let (_screen, mut terminal) = Screen::enter()?;
    loop {
        let model = screen_model::ScreenModel::repair_settings(&preferences, &feedback);
        terminal.draw(|frame| render::draw(frame, &model, theme))?;
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if key.code == KeyCode::Char('c') {
                return Ok(None);
            }
            continue;
        }
        match settings::Input::editor_key(key.code) {
            Some(settings::Input::Close) => return Ok(None),
            Some(settings::Input::Command(settings::Command::Reload)) => {
                feedback = settings::reload_feedback(preferences.reload(paths));
            }
            Some(settings::Input::Command(settings::Command::Save)) => {
                match preferences.save(paths) {
                    Ok((config, _)) => return Ok(Some(config)),
                    Err(error) => feedback = settings::save_error(&error),
                }
            }
            _ => preferences.edit(key.code),
        }
    }
}

pub(super) fn require_terminal() -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "the TUI requires an interactive terminal"
    );
    Ok(())
}

pub(super) fn no_color_requested() -> bool {
    env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
}

pub(super) fn present<'a>(state: &'a State, vault: &Workspace) -> screen_model::ScreenModel<'a> {
    let data = screen_data::ScreenData::load(state, vault);
    screen_model::ScreenModel::project(state, vault.timezone(), data)
}

pub(super) fn open_workspace(
    root: &Path,
    timezone: Tz,
    state: &mut State,
    paths: &WorkspacePaths,
) -> Result<(Workspace, Option<watch::Watcher>)> {
    if !mcbtodo_client::daemon_client::owns_vault(paths, root)? {
        // Arm the local watcher before reading any documents. An edit made
        // during the initial load stays queued for the first event loop.
        let watcher = watch::Watcher::new(root)
            .inspect_err(|error| {
                state.vault_warning =
                    Some(format!("Auto-reload unavailable · {error:#} · r reload"));
            })
            .ok();
        return Ok((Workspace::load(root, timezone)?, watcher));
    }
    let mut vault = Workspace::daemon(timezone, paths.clone());
    if let Workspace::Daemon { views, .. } = &mut vault {
        views.enable_views(state.calendar_window(View::Month));
    }
    Ok((vault, None))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuiStart {
    Default,
    Review,
    Workbench,
}

/// Session-only launch choices. A missing light override follows the local
/// preferences. An agenda loads a six-week window and shows its selected week.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TuiOptions {
    pub start: TuiStart,
    pub agenda: bool,
    pub light: Option<bool>,
}

impl From<TuiStart> for TuiOptions {
    fn from(start: TuiStart) -> Self {
        Self {
            start,
            agenda: false,
            light: None,
        }
    }
}

// A draft keeps the date it was opened on. Leaving the editor catches up
// with today unless the user explicitly pinned a date or range.
fn roll_day(
    state: &mut State,
    vault: &mut Workspace,
    paths: &WorkspacePaths,
    clock: impl FnOnce() -> chrono::DateTime<chrono::Utc>,
) -> bool {
    if !state.follow_today || state.anchor.is_some() || state.markdown_pasting() {
        return false;
    }
    let review = matches!(state.overlay, Overlay::Resume(_));
    let board = matches!(&state.overlay, Overlay::Workbench(panel) if panel.on_board());
    let zone = if board || review {
        state.workspace_zone.unwrap_or(vault.timezone())
    } else if state.view.uses_dates() && matches!(state.overlay, Overlay::None) {
        vault.timezone()
    } else {
        return false;
    };
    let today = clock().with_timezone(&zone).date_naive();
    if today == state.day {
        return false;
    }
    state.follow_today(today);
    if board {
        state.workbench(super::workbench::Step::Reload, vault, paths);
    } else if review {
        state.daily(super::daily::Step::Review, vault, paths);
        if let Overlay::Resume(panel) = &mut state.overlay
            && panel.day != today
        {
            panel.changed = true;
        }
    }
    true
}

pub fn run(
    root: &Path,
    timezone: Tz,
    date: Option<NaiveDate>,
    paths: &WorkspacePaths,
    config: AppConfig,
    has_timezone_override: bool,
    start: TuiStart,
) -> Result<()> {
    run_with_options(
        root,
        timezone,
        date,
        paths,
        config,
        has_timezone_override,
        start.into(),
    )
}

/// Run the standalone Markdown client with initial calendar and theme overrides.
pub fn run_with_options(
    root: &Path,
    timezone: Tz,
    date: Option<NaiveDate>,
    paths: &WorkspacePaths,
    config: AppConfig,
    has_timezone_override: bool,
    options: TuiOptions,
) -> Result<()> {
    let TuiOptions {
        start,
        agenda,
        light,
    } = options;
    ensure!(
        !agenda || start == TuiStart::Default,
        "Choose one initial view"
    );
    let review = start == TuiStart::Review;
    let zone = if start != TuiStart::Default {
        config.timezone
    } else {
        timezone
    };
    let today = chrono::Utc::now().with_timezone(&zone).date_naive();
    let day = date.unwrap_or(today);
    let mut state = State::new(day);
    state.six_weeks = agenda;
    state.markdown.light = light.unwrap_or_default();
    let (mut vault, mut local_watcher) = open_workspace(root, timezone, &mut state, paths)?;
    let connected = matches!(vault, Workspace::Daemon { .. });
    require_terminal()?;
    state.follow_today = date.is_none();
    state.workspace_zone = connected.then_some(config.timezone);
    state.today = chrono::Utc::now().with_timezone(&timezone).date_naive();
    state.has_timezone_override = has_timezone_override;
    state.no_color = no_color_requested();
    let mut theme = theme::Theme::terminal(config.tui_theme, state.no_color);
    state.home_view = config.home_view;
    let restored_view = initial_view(paths, config.home_view);
    if let Ok(view) = &restored_view {
        state.view = *view;
    }
    if agenda {
        state.view = View::Week;
        state.week_hour = 9;
    } else if review {
        ensure!(connected, "Review requires the default daemon Vault");
        state.view = View::Day;
        state.daily(super::daily::Step::Review, &mut vault, paths);
    } else if start == TuiStart::Workbench {
        ensure!(connected, "Workbench requires the default daemon Vault");
        state.view = View::Day;
        state.workbench(
            super::workbench::Step::Open { plans: false },
            &mut vault,
            paths,
        );
    }
    if state.view == View::Workflow
        && let Action::Workflow(request) = state.workflow.open()
    {
        state.message = state.workflow.execute(paths, request);
    }
    let mut daemon_watcher = if connected {
        watch::DaemonWatcher::new(paths.clone())
            .inspect_err(|error| {
                state.vault_warning =
                    Some(format!("Auto-reload unavailable · {error:#} · r reload"));
            })
            .ok()
    } else {
        None
    };
    match keymap::Keymap::load_config(paths) {
        Ok(keymap) => state.keymap = keymap,
        Err(_) => state.message = "Cannot load keymap · Default keys active · Settings F2".into(),
    }
    if !agenda && start == TuiStart::Default && restored_view.is_err() {
        if !state.message.is_empty() {
            state.message.push_str(" · ");
        }
        state
            .message
            .push_str("Saved view unavailable · Showing Month");
    }
    // The first watcher sample establishes a baseline. Re-read an open
    // review once to close the startup gap without a false "changed" warning.
    let mut baseline = review;
    loop {
        let (mut screen, mut terminal) = Screen::enter()?;
        if connected {
            screen.enable_mouse()?;
        }
        let mut redraw = true;
        let handoff = loop {
            if let Some(active) = local_watcher.as_mut() {
                match active.changed() {
                    Ok(true) => redraw |= state.refresh_external(root, &mut vault),
                    Ok(false) => {}
                    Err(error) => {
                        state.message = format!("Auto-reload unavailable · {error:#} · r reload");
                        local_watcher = None;
                        redraw = true;
                    }
                }
            }
            if let Some(active) = daemon_watcher.as_mut()
                && active.changed()
            {
                state.vault_warning = active
                    .auto_refresh_unavailable()
                    .then(|| "Auto-reload unavailable · r reload".into());
                state.markdown.pointer.cancel();
                redraw |= state.refresh_external(root, &mut vault);
                if let super::Overlay::Workbench(panel) = &mut state.overlay {
                    panel.changed = true;
                    if panel.on_board() {
                        state.workbench(super::workbench::Step::Reload, &mut vault, paths);
                    }
                    redraw = true;
                }
                if std::mem::take(&mut baseline)
                    && matches!(state.overlay, super::Overlay::Resume(_))
                {
                    state.daily(super::daily::Step::Review, &mut vault, paths);
                }
            }
            redraw |= roll_day(&mut state, &mut vault, paths, chrono::Utc::now);
            redraw |= state.poll_outline(&mut vault);
            if let super::Overlay::Inspect(panel) = &mut state.overlay {
                redraw |= panel.poll(&vault, paths);
            }
            redraw |= state.sync_calendar_demand(&mut vault);
            redraw |= state.poll_calendar(&mut vault);
            redraw |= state.poll_calendar_preview(&mut vault, paths);
            redraw |= state.poll_work_query(&vault, paths);
            redraw |= state.poll_task_workspace(&vault, paths);
            redraw |= state.poll_markdown(paths);
            screen.set_command_paste(
                state.markdown_pasting()
                    || matches!(state.overlay, Overlay::Command { .. })
                    || matches!(state.overlay, Overlay::WorkItemEdit(_))
                    || matches!(&state.overlay, Overlay::WorkQuery(panel) if panel.edit.is_some()),
            )?;
            redraw |= state
                .workflow
                .poll(paths, state.view == View::Workflow, &mut state.message);
            if redraw {
                let model = present(&state, &vault);
                terminal.draw(|frame| {
                    render::draw(
                        frame,
                        &model,
                        theme.with_light_surface(state.markdown.light),
                    )
                })?;
                redraw = false;
            }
            let pending_query = vault.has_pending_read()
                || (state.view.uses_task_workspace() && state.pane_workspace().has_pending_query())
                || (matches!(state.overlay.under_command(), Overlay::WorkQuery(_))
                    && state.work_queries.is_pending());
            let poll_interval = if pending_query {
                Duration::from_millis(4)
            } else {
                Duration::from_millis(50)
            };
            // Check workspace changes and query replies even when no keys are pressed.
            if (local_watcher.is_some()
                || connected
                || state.workflow.has_pending_operation()
                || state.view.uses_task_workspace()
                || matches!(state.overlay.under_command(), Overlay::WorkQuery(_)))
                && !event::poll(poll_interval)?
            {
                continue;
            }
            redraw = true;
            let action = match event::read()? {
                Event::Mouse(event) if connected => {
                    if event.kind == event::MouseEventKind::Moved {
                        redraw = false;
                        continue;
                    }
                    state.cancel_calendar_preview();
                    state.markdown_mouse(event, &vault)
                }
                Event::Key(key) if key.kind != KeyEventKind::Release => {
                    state.markdown.pointer.cancel();
                    state.handle(key, &vault)
                }
                Event::Resize(..) => {
                    state.markdown.pointer.cancel();
                    continue;
                }
                Event::Paste(text) => {
                    state.cancel_calendar_preview();
                    state.paste_command(&text);
                    continue;
                }
                _ => continue,
            };
            match action {
                Action::Continue => {}
                Action::Quit => break TerminalHandoff::Quit,
                Action::Reload => {
                    if let Workspace::Daemon { views, .. } = &mut vault {
                        views.forget_base();
                    }
                    state.reload(root, &mut vault);
                }
                Action::OpenSettings => state.open_settings(paths),
                Action::Daily(step) => state.daily(step, &mut vault, paths),
                Action::Workbench(step) => state.workbench(step, &mut vault, paths),
                Action::Settings(command) => {
                    if let Some(palette) = state.apply_settings(command, paths, vault.timezone()) {
                        theme = theme::Theme::terminal(palette, state.no_color);
                    }
                }
                Action::Timer(operation) => state.control_timer(operation, paths),
                Action::Markdown(step) => state.run_markdown(step, &mut vault, paths),
                Action::CreateCalendar(request) => {
                    state.create_calendar(root, &mut vault, paths, request);
                }
                Action::CreateReminder(request) => {
                    state.create_reminder(root, &mut vault, paths, request);
                }
                Action::CreateTask(request) => {
                    state.create_task(root, &mut vault, paths, request);
                }
                Action::CreateWorkItem(request) => {
                    state.create_work_item(root, &mut vault, paths, request);
                }
                Action::SetWorkItemStatus {
                    id,
                    revision,
                    status,
                } => {
                    state.set_work_item_status(root, &mut vault, paths, id, revision, status);
                }
                Action::EditWorkItemPlanning { id, revision, edit } => {
                    state.edit_work_item_planning(root, &mut vault, paths, id, revision, edit);
                }
                Action::PatchWorkItem(submission) => {
                    state.patch_work_item(root, &mut vault, paths, submission);
                }
                Action::Undo(entry) => state.execute_undo(root, &mut vault, paths, entry),
                Action::OpenWorkspaceViews => state.open_workspace_views(paths),
                Action::WorkspaceSavedView(id) => {
                    state.message = match state
                        .pane_workspace_mut()
                        .open_saved_view(paths, id.as_deref())
                    {
                        Ok(message) => message,
                        Err(error) => format!("Saved View unavailable · {error:#}"),
                    };
                }
                Action::EditWorkItemDependency { id, revision, edit } => {
                    state.edit_work_item_dependency(root, &mut vault, paths, id, revision, edit);
                }
                Action::PreviewWorkItemBatch(selection) => {
                    state.preview_work_item_batch(root, &vault, paths, selection);
                }
                Action::CommitWorkItemBatch(confirmation) => {
                    state.commit_work_item_batch(root, &mut vault, paths, confirmation);
                }
                Action::WorkItemEvidence(id) => state.open_work_item_evidence(&vault, paths, id),
                Action::WorkItemHistory(id) => state.open_work_item_history(&vault, paths, id),
                Action::SavedView(command) => state.apply_saved_view(paths, command),
                Action::CreateTimeBlock(block) => {
                    state.create_time_block(root, &mut vault, paths, block);
                }
                Action::OpenDeadline(id) => state.open_deadline(&vault, id),
                Action::RefreshDeadline => state.refresh_deadline(root, &vault),
                Action::SetDeadline(request) => {
                    state.set_deadline(root, &mut vault, request);
                }
                Action::SetGraphDependencies(request) => {
                    state.set_graph_dependencies(root, &mut vault, request);
                }
                Action::Proposals(request) => {
                    state.message =
                        match state
                            .proposals
                            .execute(root, vault.timezone(), paths, &request)
                        {
                            Ok(()) if let proposal_review::Request::Reject(reviewed) = request => {
                                format!("Rejected proposal {}", reviewed.id)
                            }
                            Ok(()) => String::new(),
                            Err(error) => state.proposals.failure_message("review", &error),
                        };
                }
                Action::ApplyProposal(reviewed) => break TerminalHandoff::ApplyProposal(reviewed),
                Action::Workflow(command) => {
                    state.message = state.workflow.execute(paths, command);
                }
                Action::TriageInbox {
                    inbox_id,
                    project_id,
                    revision,
                } => state.triage_inbox(root, &mut vault, paths, inbox_id, project_id, revision),
                Action::Edit => match state.source(&vault) {
                    Ok(Some(path)) => break TerminalHandoff::Edit(path),
                    Ok(None) => state.message = "Select a document to edit".into(),
                    Err(error) => state.message = format!("Cannot locate document · {error:#}"),
                },
            }
        };
        drop(terminal);
        drop(screen);
        match handoff {
            TerminalHandoff::Quit => {
                if let Some(run_id) = state.workflow.pending_decision_id() {
                    eprintln!("mcbtodo: {}", workflow::unknown_decision(run_id));
                }
                if state.home_view == HomeViewPolicy::RestoreLastView
                    && let Err(error) = mcbtodo_client::preferences::terminal::save_last_view(
                        paths,
                        state.view.saved_name(),
                    )
                {
                    eprintln!("mcbtodo: could not save the last view: {error:#}");
                }
                return Ok(());
            }
            TerminalHandoff::ApplyProposal(reviewed) => {
                state.apply_proposal(root, &mut vault, paths, &reviewed);
            }
            TerminalHandoff::Edit(path) => {
                let edit_result = edit(&path);
                state.reload(root, &mut vault);
                if let Err(error) = edit_result {
                    state.message = format!("Editor failed · {error:#} · {}", state.message);
                }
            }
        }
    }
}

pub(super) struct Screen {
    command_paste: bool,
    mouse: bool,
}

impl Screen {
    pub(super) fn enter() -> io::Result<(Self, DefaultTerminal)> {
        enable_raw_mode()?;
        let screen = Self {
            command_paste: false,
            mouse: false,
        };
        execute!(io::stdout(), EnterAlternateScreen)?;
        let terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        Ok((screen, terminal))
    }

    pub(super) fn enable_mouse(&mut self) -> io::Result<()> {
        self.mouse = true;
        execute!(io::stdout(), event::EnableMouseCapture)
    }

    pub(super) fn set_command_paste(&mut self, enabled: bool) -> io::Result<()> {
        if self.command_paste != enabled {
            self.command_paste = enabled;
            if enabled {
                execute!(io::stdout(), EnableBracketedPaste)?;
            } else {
                execute!(io::stdout(), DisableBracketedPaste)?;
            }
        }
        Ok(())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        if self.mouse {
            let _ = execute!(io::stdout(), event::DisableMouseCapture);
        }
        let _ = self.set_command_paste(false);
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, Show);
    }
}

fn edit(path: &Path) -> Result<()> {
    let editor = env::var_os("VISUAL")
        .filter(|value| !value.is_empty())
        .or_else(|| env::var_os("EDITOR").filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "hx".into());
    let status = Command::new(&editor)
        .arg(path)
        .status()
        .with_context(|| format!("starting {}", editor.to_string_lossy()))?;
    ensure!(status.success(), "editor exited with {status}");
    Ok(())
}

#[cfg(test)]
#[test]
fn midnight_keeps_pinned_views_and_defers_a_live_draft_until_dismissed() -> Result<()> {
    use super::{Command, calendar_tests::screen, daily};
    let home = tempfile::tempdir()?;
    let paths = WorkspacePaths::from_home(home.path().to_owned());
    let zone = chrono_tz::Asia::Shanghai;
    let mut vault = Workspace::daemon(zone, paths.clone());
    let old: NaiveDate = "2026-12-18".parse()?;
    let new: NaiveDate = "2026-12-19".parse()?;
    let before = "2026-12-18T15:58:00Z".parse()?;
    let after = "2026-12-18T16:03:00Z".parse()?;
    let mut state = State::new(old);
    state.view = View::Day;
    state.workspace_zone = Some(zone);
    state.follow_today(old);
    assert!(!roll_day(&mut state, &mut vault, &paths, || before));
    state.daily(
        daily::Step::Open(daily::Kind::Add, String::new()),
        &mut vault,
        &paths,
    );
    for c in "Late draft".chars() {
        state.handle(KeyCode::Char(c).into(), &vault);
    }
    assert!(!roll_day(&mut state, &mut vault, &paths, || after));
    assert_eq!(state.day, old);
    assert!(screen(&state, &vault, 100, 16).contains("Late draft"));
    state.handle(KeyCode::Esc.into(), &vault);
    assert!(roll_day(&mut state, &mut vault, &paths, || after));
    assert_eq!((state.day, state.today), (new, new));
    assert!(!roll_day(&mut state, &mut vault, &paths, || after));
    state.execute(Command::Date(old), &vault);
    assert!(!roll_day(&mut state, &mut vault, &paths, || after));
    assert_eq!(state.day, old);
    state.follow_today(old);
    state.anchor = Some(old);
    assert!(!roll_day(&mut state, &mut vault, &paths, || after));
    assert_eq!(state.day, old);
    Ok(())
}

#[cfg(test)]
#[test]
fn explicit_agenda_shares_a_six_week_window_without_leaking_events_between_days() {
    let local = super::tests::fixture();
    let mut state = State::new("2026-11-25".parse().unwrap());
    let visible = state.day_entries(&local).unwrap();
    assert!(!visible.is_empty());
    state.six_weeks = true;
    let window = state.calendar_window(View::Week);
    assert_eq!(window.start().to_string(), "2026-10-26");
    assert_eq!(window.through().to_string(), "2026-12-06");
    assert_eq!(state.calendar_window(View::Day), window);
    assert_eq!(state.calendar_window(View::Month), window);
    assert_eq!(state.day_entries(&local).unwrap(), visible);
    state.set_day("9999-12-31".parse().unwrap());
    assert_eq!(state.calendar_window(View::Week).through(), state.day);
}
