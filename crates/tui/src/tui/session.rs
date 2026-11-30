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
use mcbtodo_client::proposal::Proposal;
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

fn require_terminal() -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stdout().is_terminal(),
        "the TUI requires an interactive terminal"
    );
    Ok(())
}

fn no_color_requested() -> bool {
    env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty())
}

pub(super) fn present<'a>(state: &'a State, vault: &Workspace) -> screen_model::ScreenModel<'a> {
    let data = screen_data::ScreenData::load(state, vault);
    screen_model::ScreenModel::project(state, vault.timezone(), data)
}

pub fn run(
    root: &Path,
    timezone: Tz,
    day: NaiveDate,
    paths: &WorkspacePaths,
    config: AppConfig,
    has_timezone_override: bool,
) -> Result<()> {
    let mut vault = Workspace::open(root, timezone, paths)?;
    let connected = if let Workspace::Daemon { views, .. } = &mut vault {
        views.enable_outline_loader();
        true
    } else {
        false
    };
    require_terminal()?;
    let mut state = State::new(day);
    state.today = chrono::Utc::now().with_timezone(&timezone).date_naive();
    state.has_timezone_override = has_timezone_override;
    state.no_color = no_color_requested();
    let mut theme = theme::Theme::for_session(config.tui_theme, state.no_color);
    state.home_view = config.home_view;
    let restored_view = initial_view(paths, config.home_view);
    if let Ok(view) = &restored_view {
        state.view = *view;
    }
    if state.view == View::Workflow
        && let Action::Workflow(request) = state.workflow.open()
    {
        state.message = state.workflow.execute(paths, request);
    }
    let (mut local_watcher, mut daemon_watcher) = match &vault {
        Workspace::Local(_) => match watch::Watcher::new(root) {
            Ok(watcher) => {
                // Close the gap between the local snapshot load and watch registration.
                state.refresh_external(root, &mut vault);
                (Some(watcher), None)
            }
            Err(error) => {
                state.message = format!("Auto-reload unavailable · {error:#} · r reload");
                (None, None)
            }
        },
        Workspace::Daemon { .. } => match watch::DaemonWatcher::new(paths.clone()) {
            Ok(watcher) => (None, Some(watcher)),
            Err(error) => {
                state.message = format!("Auto-reload unavailable · {error:#} · r reload");
                (None, None)
            }
        },
    };
    match keymap::Keymap::load_config(paths) {
        Ok(keymap) => state.keymap = keymap,
        Err(_) => state.message = "Cannot load keymap · Default keys active · Settings F2".into(),
    }
    if restored_view.is_err() {
        if !state.message.is_empty() {
            state.message.push_str(" · ");
        }
        state
            .message
            .push_str("Saved view unavailable · Showing Month");
    }
    loop {
        let (mut screen, mut terminal) = Screen::enter()?;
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
                redraw |= state.refresh_external(root, &mut vault);
            }
            redraw |= state.poll_outline(&mut vault);
            redraw |= state.sync_calendar_demand(&mut vault);
            redraw |= state.poll_calendar(&mut vault);
            redraw |= state.poll_work_query(&vault, paths);
            redraw |= state.poll_task_workspace(&vault, paths);
            screen.set_command_paste(
                matches!(state.overlay, Overlay::Command { .. })
                    || matches!(state.overlay, Overlay::WorkItemEdit(_))
                    || matches!(&state.overlay, Overlay::WorkQuery(panel) if panel.edit.is_some()),
            )?;
            redraw |= state
                .workflow
                .poll(paths, state.view == View::Workflow, &mut state.message);
            if redraw {
                let model = present(&state, &vault);
                terminal.draw(|frame| render::draw(frame, &model, theme))?;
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
            let key = match event::read()? {
                Event::Key(key) => key,
                Event::Paste(text) => {
                    state.paste_command(&text);
                    continue;
                }
                _ => continue,
            };
            if key.kind == KeyEventKind::Release {
                continue;
            }
            match state.handle(key, &vault) {
                Action::Continue => {}
                Action::Quit => break TerminalHandoff::Quit,
                Action::Reload => state.reload(root, &mut vault),
                Action::OpenSettings => state.open_settings(paths),
                Action::Settings(command) => {
                    if let Some(palette) = state.apply_settings(command, paths, vault.timezone()) {
                        theme = theme::Theme::for_session(palette, state.no_color);
                    }
                }
                Action::Timer(operation) => {
                    state.message = match mcbtodo_client::daemon_client::timer(paths, operation) {
                        Ok(status) => mcbtodo_client::timer_label(&status),
                        Err(error) => format!("Timer failed · {error:#}"),
                    };
                }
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
                    && let Err(error) = paths.write_state_file(
                        &paths.last_view_path(),
                        state.view.saved_name().as_bytes(),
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

struct Screen {
    command_paste: bool,
}

impl Screen {
    fn enter() -> io::Result<(Self, DefaultTerminal)> {
        enable_raw_mode()?;
        let screen = Self {
            command_paste: false,
        };
        execute!(io::stdout(), EnterAlternateScreen)?;
        let terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
        Ok((screen, terminal))
    }

    fn set_command_paste(&mut self, enabled: bool) -> io::Result<()> {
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
