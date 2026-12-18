use ratatui::text::Line;

use super::super::{
    View,
    keymap::{Action::*, KeyScope, Keymap},
    registry::{self, CommandId, Mode},
};

pub(in crate::tui) struct MainHints {
    help: String,
    menu: String,
    back_menu: Option<String>,
    back_only: Option<String>,
    compact_narrow: Option<String>,
    compact: String,
    medium: Option<String>,
    wide: String,
    full_week: Option<String>,
}

impl MainHints {
    #[allow(clippy::too_many_arguments)]
    pub(in crate::tui) fn project(
        keys: &Keymap,
        view: View,
        connected: bool,
        back: Option<View>,
        has_anchor: bool,
        mode: Mode,
        can_complete: bool,
        detail_origin: Option<View>,
    ) -> Self {
        let esc_action = back.filter(|_| view.uses_dates()).map(|parent| {
            if has_anchor {
                "Esc clear".to_owned()
            } else {
                format!("Esc {}", parent.label())
            }
        });
        let lookup = |id| keys.command_label(mode, KeyScope::View(view), id);
        let hint = |id, label| lookup(id).map(|key| format!("{key} {label}"));
        let help = hint(CommandId::Help, "help").unwrap_or_default();
        let menu = [hint(CommandId::MainMenu, "menu"), Some(help.clone())]
            .into_iter()
            .flatten()
            .filter(|label| !label.is_empty())
            .collect::<Vec<_>>()
            .join("  ");
        if let Some(origin) = detail_origin {
            let esc = format!("Esc {}", origin.label());
            let vertical = if keys.is_modal() {
                "↑/↓".to_owned()
            } else {
                keys.vertical_label()
            };
            return Self {
                back_menu: Some(format!("{esc}  {menu}")),
                back_only: Some(esc.clone()),
                compact_narrow: None,
                compact: format!(
                    "{esc}  {vertical} scroll  {}",
                    lookup(CommandId::Help).unwrap_or_default()
                )
                .trim_end()
                .to_owned(),
                medium: None,
                wide: format!("{esc}  {vertical} scroll  PgUp/PgDn page  {menu}"),
                menu,
                help,
                full_week: None,
            };
        }
        if keys.is_modal() {
            let graph = matches!(view, View::Day | View::Agenda | View::Outline)
                .then_some("g Graph".to_owned());
            let compact = [
                esc_action.clone(),
                can_complete
                    .then(|| hint(CommandId::WorkComplete, "complete"))
                    .flatten(),
                graph,
                match view {
                    View::Month | View::Day => hint(CommandId::CalendarOpen, "agenda"),
                    View::Week => hint(CommandId::CalendarOpen, "day"),
                    View::Agenda => hint(CommandId::CalendarOpen, "detail"),
                    _ => None,
                },
                Some(menu.clone()),
            ]
            .into_iter()
            .flatten()
            .filter(|label| !label.is_empty())
            .collect::<Vec<_>>()
            .join("  ");
            let wide = [
                Some(compact.clone()),
                hint(CommandId::Prompt, "command"),
                keys.palette.then_some("F5 Palette".into()),
            ]
            .into_iter()
            .flatten()
            .filter(|label| !label.is_empty())
            .collect::<Vec<_>>()
            .join("  ");
            return Self {
                help,
                menu,
                back_menu: None,
                back_only: esc_action,
                compact_narrow: None,
                compact,
                medium: None,
                wide,
                full_week: None,
            };
        }
        let (back_menu, back_only, compact_narrow, medium) = match esc_action.as_deref() {
            Some(esc) => (
                Some(format!("{esc}  {menu}")),
                Some(esc.to_owned()),
                compact_narrow_hint(keys, view, esc),
                medium_hint(keys, view, esc),
            ),
            None => (None, None, None, None),
        };
        let complete_hint = can_complete
            .then(|| hint(CommandId::WorkComplete, "complete"))
            .flatten();
        Self {
            menu,
            help,
            back_menu,
            back_only,
            compact_narrow,
            compact: main(
                keys,
                view,
                connected,
                esc_action.as_deref(),
                true,
                false,
                None,
            ),
            medium,
            wide: main(
                keys,
                view,
                connected,
                esc_action.as_deref(),
                false,
                false,
                complete_hint.as_deref(),
            ),
            full_week: (view == View::Week)
                .then(|| main(keys, view, connected, None, false, true, None)),
        }
    }

    pub(in crate::tui) fn visible(&self, width: u16, height: u16, hide_view_actions: bool) -> &str {
        let show_view_actions = !hide_view_actions && width >= 24;
        [
            self.full_week
                .as_deref()
                .filter(|_| show_view_actions && width >= 72 && height >= 8),
            (show_view_actions && width >= 52).then_some(self.wide.as_str()),
            self.medium
                .as_deref()
                .filter(|_| show_view_actions && width >= 52),
            show_view_actions.then_some(self.compact.as_str()),
            self.compact_narrow.as_deref().filter(|_| show_view_actions),
            self.back_menu.as_deref(),
            self.back_only.as_deref(),
            Some(self.menu.as_str()),
            Some(self.help.as_str()),
        ]
        .into_iter()
        .flatten()
        // The renderer leaves one column of padding before the hint.
        .find(|hint| !hint.is_empty() && Line::raw(*hint).width() < usize::from(width))
        .unwrap_or_default()
    }
}

fn compact_narrow_hint(keys: &Keymap, view: View, esc: &str) -> Option<String> {
    let help = keys.label(Help);
    match view {
        View::Day | View::Agenda => Some(format!("{esc}  g Graph  {help}")),
        _ => None,
    }
}

fn medium_hint(keys: &Keymap, view: View, esc: &str) -> Option<String> {
    let menu = keys.label(Space);
    let vertical = keys.vertical_label();
    let edit = keys.label(Edit);
    match view {
        View::Day => Some(format!(
            "{esc}  {vertical} entry  g Graph  Enter agenda  {menu} menu"
        )),
        View::Agenda => Some(format!(
            "{esc}  {vertical} entry  g Graph  {edit} edit  {menu} menu"
        )),
        _ => None,
    }
}

fn main(
    keys: &Keymap,
    view: View,
    connected: bool,
    esc: Option<&str>,
    compact: bool,
    full_week: bool,
    complete: Option<&str>,
) -> String {
    let menu = keys.label(Space);
    let help = keys.label(Help);
    let horizontal = keys.horizontal_label();
    let vertical = keys.vertical_label();
    let left = keys.label(MoveLeft);
    let right = keys.label(MoveRight);
    let all = format!("{left}{vertical}{right}");
    let select = keys.label(Select);
    let command = keys.label(Command);
    let prefix = esc.map(|label| format!("{label}  ")).unwrap_or_default();
    if compact {
        return match view {
            View::Month if connected => format!("{all} move  {command}add  {help}"),
            View::Day | View::Agenda if connected => {
                format!("{vertical}  {command}move  {command}done  {help}")
            }
            View::Graph if connected => format!("{vertical}  Enter why  {command}done  {help}"),
            View::Inbox if connected => format!("{vertical} select  {command}file  {help}"),
            View::Month => format!("{all} move  {select} select  {help}"),
            View::Week => format!("{horizontal} day  Enter day  {help}"),
            View::Day | View::Agenda => format!("{prefix}{vertical} entry  g Graph  {help}"),
            View::Outline => format!("{vertical} move  g Graph  {help}"),
            View::Graph => format!("{vertical} nodes  Enter why  {help}"),
            View::Timeline => format!("{horizontal} date  {vertical} plan  {help}"),
            View::Inbox => format!("{vertical} select  t assign  {help}"),
            View::Workflow | View::Tasks | View::Projects => String::new(),
        };
    }

    let edit = keys.label(Edit);
    let search = keys.label(Picker);
    match view {
        View::Month if connected => {
            format!(
                "{all} move  {select} select  Enter agenda  {command}add  {command}workbench  {command}review  {search} search  {menu} menu"
            )
        }
        View::Month => {
            format!("{all} move  {select} select  Enter agenda  {search} search  {menu} menu")
        }
        View::Week if !full_week => {
            format!("{horizontal} day  PgUp/Dn week  Enter day  {select} select  {menu} menu")
        }
        View::Week => {
            format!("{horizontal} day  {vertical} hours  PgUp/Dn week  Enter day  {menu} menu")
        }
        View::Day | View::Agenda if connected => format!(
            "{horizontal} date  {vertical} entry  g Graph  {command}move  {command}done  {menu} menu"
        ),
        View::Day => {
            format!(
                "{prefix}{horizontal} date  {vertical} entry  g Graph  Enter agenda  {menu} menu"
            )
        }
        View::Agenda => {
            format!(
                "{prefix}{horizontal} date  {vertical} entry  Enter detail  g Graph  {edit} edit  {menu} menu"
            )
        }
        View::Outline => match complete {
            Some(complete) => {
                format!("{vertical} move  g Graph  {complete}  {edit} edit  {menu} menu")
            }
            None => format!("{vertical} move  g Graph  {edit} edit  {search} search  {menu} menu"),
        },
        View::Graph if connected => {
            format!(
                "{vertical} nodes  {horizontal} edges  Enter why  {command}schedule  {command}done  {menu} menu"
            )
        }
        View::Graph => format!(
            "{vertical} nodes  {horizontal} edges  Enter why  {select}/x select  {menu} menu"
        ),
        View::Timeline => format!("{horizontal} date  {vertical} plan  {edit} edit  {menu} menu"),
        View::Workflow | View::Tasks | View::Projects => String::new(),
        View::Inbox if connected => {
            format!("{vertical} select  {command}file to work  t assign to Project  {menu} menu")
        }
        View::Inbox => format!("{vertical} select  t assign to Project  {edit} edit  {menu} menu"),
    }
}

fn menu(
    keys: &Keymap,
    ctx: &registry::CommandContext,
    order: &[CommandId],
    format: impl Fn(&registry::MenuEntry, &str) -> String,
) -> String {
    let entries = registry::available_entries(registry::EntryPoint::SpaceMenu, ctx, keys);
    let mut lines = Vec::new();
    for id in order {
        if let Some(entry) = entries.iter().find(|entry| entry.id == *id)
            && let Some(key) = &entry.binding
        {
            lines.push(format(entry, key));
        }
    }
    for entry in entries.iter().filter(|entry| !order.contains(&entry.id)) {
        if let Some(key) = &entry.binding {
            lines.push(format(entry, key));
        }
    }
    lines.retain(|line| !line.is_empty());
    lines.join("\n")
}

pub(in crate::tui) fn space(keys: &Keymap, context: &registry::CommandContext) -> String {
    use CommandId as Id;
    menu(
        keys,
        context,
        &[
            Id::MenuCreate,
            Id::Settings,
            Id::DailyAdd,
            Id::Workbench,
            Id::Plans,
            Id::DailyReview,
            Id::DailyCapture,
            Id::DailyDone,
            Id::Deadline,
            Id::MenuViews,
            Id::MenuTime,
            Id::ProposalOpen,
            Id::Reload,
            Id::Help,
        ],
        |entry, key| {
            let label = if entry.id == Id::ProposalOpen {
                entry.title
            } else {
                entry.short_label
            };
            let label = match entry.id {
                Id::MenuViews | Id::MenuTime => entry.title,
                _ => label,
            };
            format!("{key} {label}")
        },
    )
}

pub(in crate::tui) fn views(keys: &Keymap, context: &registry::CommandContext) -> String {
    use CommandId as Id;
    menu(
        keys,
        context,
        &[
            Id::ViewMonth,
            Id::ViewWeek,
            Id::ViewDay,
            Id::ViewAgenda,
            Id::ViewTimeline,
            Id::ViewOutline,
            Id::ViewGraph,
            Id::ViewInbox,
            Id::ViewTasks,
            Id::ViewProjects,
            Id::ViewWorkflow,
        ],
        |entry, key| {
            let suffix = if entry.title == context.view.label() {
                " · current"
            } else {
                ""
            };
            format!("{key} {}{suffix}", entry.title)
        },
    )
}

pub(in crate::tui) fn create(
    keys: &Keymap,
    context: &registry::CommandContext,
    can_create_task: bool,
) -> String {
    use CommandId as Id;
    menu(
        keys,
        context,
        &[
            Id::CreateProject,
            Id::CreateTask,
            Id::CreateWorkItem,
            Id::CreateEvent,
            Id::CreateDeadline,
            Id::CreateReminder,
            Id::CreateTimeBlock,
        ],
        |entry, key| {
            if entry.id == Id::CreateTask && !can_create_task {
                String::new()
            } else {
                format!("{key}  {}", entry.title)
            }
        },
    )
}

pub(in crate::tui) fn help(keys: &Keymap, ctx: &registry::CommandContext) -> Vec<String> {
    use registry::EntryPoint;
    let extra = || {
        let mode = format!("{:?}", ctx.mode);
        let mut lines = vec![format!("{mode} · {} · {:?}", ctx.view.label(), ctx.context)];
        if keys.palette {
            lines.push("F5   Command Palette".into());
        }
        for descriptor in registry::descriptors() {
            let shortcut =
                crate::tui::keymap::entry_label(keys, ctx, EntryPoint::Shortcut, descriptor.id);
            let binding = if shortcut.is_some() {
                shortcut
            } else {
                crate::tui::keymap::entry_label(keys, ctx, EntryPoint::Palette, descriptor.id)
            };
            let eval_ctx;
            let eval_target = if ctx.context == registry::ContextKind::Main
                && matches!(
                    descriptor.id,
                    CommandId::MenuViews | CommandId::MenuCreate | CommandId::MenuTime
                ) {
                eval_ctx = registry::CommandContext {
                    context: registry::ContextKind::SpaceMenu,
                    ..ctx.clone()
                };
                &eval_ctx
            } else {
                ctx
            };
            let result = registry::evaluate(descriptor.id, eval_target);
            // Report local bindings even when the currently selected record disables them.
            if let Some(binding) = binding {
                let suffix = match result {
                    registry::Evaluation::Disabled(reason) => format!(" · {}", reason.message()),
                    _ => String::new(),
                };
                lines.push(format!("{binding}   {}{suffix}", descriptor.description));
            }
        }
        lines
    };
    if keys.is_modal() {
        let mut lines = extra();
        lines.extend([
            "Esc   Cancel a sequence, clear selection or return".into(),
            "F4   Actions on the current WorkItem or proposal".into(),
            "↑↓   Navigate panels and pickers".into(),
            "Command: work-item plan START END (RFC 3339)".into(),
        ]);
        lines.extend(registry::descriptors().iter().filter_map(|descriptor| {
            let alias = descriptor.aliases.first()?;
            registry::evaluate(descriptor.id, ctx)
                .is_enabled()
                .then(|| format!(":{alias}   {}", descriptor.description))
        }));
        return lines;
    }
    let [
        search,
        menu,
        select,
        edit,
        reload,
        command,
        quit,
        month,
        week,
        day,
        agenda,
        outline,
        graph,
        timeline,
        workflow,
    ] = [
        Picker,
        Space,
        Select,
        Edit,
        Reload,
        Command,
        Quit,
        ViewMonth,
        ViewWeek,
        ViewDay,
        ViewAgenda,
        ViewOutline,
        ViewGraph,
        ViewTimeline,
        ViewWorkflow,
    ]
    .map(|action| keys.label(action));
    let vertical = keys.vertical_label();
    let horizontal = keys.horizontal_label();
    let mut lines = vec![format!(
        "{search}   Search Projects and WorkItems; Enter focuses in Outline"
    )];
    if ctx.workspace.source == registry::WorkspaceSource::Daemon {
        lines.extend([
            format!(
                "{command}add [title]   New work · {command}after [title]   New work after the focused item"
            ),
            format!(
                "{command}inbox [title]   View or collect · {command}capture   Collect · {command}file   Turn into work"
            ),
            format!("{command}review or {menu} b   Overdue, yesterday, unscheduled on the selected date"),
            format!("{command}workbench or {menu} w   Pending, ready and timeline · s draft block · m move"),
            "Workbench   a add · x done · Enter graph · d draft due · n draft unschedule · [ ] change date".into(),
            format!("{command}plan or {menu} p   Shared plans · Space include/skip · e adjust · Enter review · u undo"),
            format!("{command}edit TITLE   Rename work · {command}reopen   Reopen completed or cancelled work"),
            format!("{command}depend NAME / {command}undepend NAME   Add or remove a prerequisite"),
            format!("{command}unschedule   Remove selected block · {command}undo   Undo last edit to selected work"),
            format!("{command}due YYYY-MM-DD or clear   Set or clear the selected deadline"),
            format!(
                "{command}schedule [date] HH:MM HH:MM   Add a block · {command}move   Replace selected block"
            ),
            format!(
                "{command}done   Finish and see unlocks · {menu} n/i/x   Add/capture/finish (daemon Vault)"
            ),
            format!("{command}why   s to schedule a selected neighbor"),
        ]);
    }
    lines.extend([
        format!(
            "{menu} u {month}/{week}/{day}/{agenda}/{outline}/{graph}/{workflow}/i   Switch views"
        ),
        format!("{menu} u {timeline}   Timeline"),
        format!("{menu} c p/e/d/b   Create project / all-day event / deadline / time block"),
        format!("Outline: select a Project, then {menu} c t to capture a Task"),
        format!("{menu} d   Edit deadline on the selected Project, Task or WorkUnit"),
        format!("{menu} t   Time operations"),
        format!("{menu} t b   Add a time block on the calendar date"),
        registry::proposal_open_help_line(keys),
        format!("{menu} Enter   Settings"),
        format!("{reload}   Reload vault"),
        format!(
            "{command}   view, search, timer, workflow, {}, date, today, reload, quit",
            CommandId::ProposalOpen
                .primary_alias()
                .expect("proposal command alias")
        ),
        registry::proposal_actions_help_line(keys),
        "F4   Actions on the current proposal list or detail".into(),
        "Proposal detail: ↑↓/jk scroll, PgUp/PgDn page, Home/End jump, w wrap, ←→/hl pan".into(),
        format!("Inbox: {vertical} select, t assign entry to a Project"),
        format!("{select}   Select an inclusive date range (Esc clears selection)"),
        "Week: Enter opens Day, PgUp/PgDn moves by week".into(),
        "Month / Day: Enter opens selection in Agenda; Esc returns to previous view".into(),
        "Day / Agenda / Outline: g opens Graph on the focused WorkUnit".into(),
        format!(
            "{command}why or Graph Enter   {horizontal} side, {vertical} select, Enter follow, Esc back, {reload} refresh"
        ),
        format!(
            "Graph: {vertical} nodes, {horizontal} edges, {select}/x select sources, a add edges, d remove edges"
        ),
        "Graph dependency review: ↑↓/jk scroll, PgUp/PgDn page, Home/End jump, y apply, Esc cancel"
            .into(),
        format!("Workflow runs: {vertical} select, n older, {reload} refresh, Enter trace"),
        "Workflow decisions: a approve, d reject, y confirm".into(),
        format!(
            "Workflow confirmation: {vertical} scroll, PgUp/PgDn page, Home/End jump, Esc cancel"
        ),
        format!(
            "Workflow trace: {horizontal} step, {vertical} scroll, PgUp/PgDn page, \
             Home/End jump, w wrap, HL pan, Esc back"
        ),
        format!("{edit} / {command}edit   Open source in $VISUAL / $EDITOR / hx"),
        "Agenda: Enter opens details. Tab switches Month and its agenda. t jumps to today.".into(),
        format!("{command}create <kind>   {command}graph add-dependency|remove-dependency"),
        format!("{command}work-item capture   Quick capture in Tasks and Projects"),
        format!("{command}work-item undo   Review last reversible session WorkItem change"),
        format!("{command}work-item complete / reopen / cancel   Update selected native WorkItem"),
        format!(
            "{command}work-item add-dependency UUID   Add prerequisite to selected native WorkItem"
        ),
        format!(
            "{command}work-item remove-dependency UUID   Remove prerequisite from selected native WorkItem"
        ),
        format!("{command}work-item estimate MINUTES / clear   Edit selected native estimate"),
        format!("{command}work-item plan START END / clear   Edit selected native plan (RFC 3339)"),
        format!("{command}work-item evidence   Read selected WorkItem's recorded Evidence"),
        format!("{command}work-item history   Read selected native WorkItem's completion history"),
        format!("{command}work-query [at RFC3339] today|overdue|next|waiting|completed|json SPEC"),
        "Work query: ↑↓/jk move, r refresh, Esc close".into(),
        format!(
            "Space marks rows across filters; c clears marks. {command}work-batch patch JSON|status STATUS|restore|move DESTINATION|clear"
        ),
        format!("{command}saved-view   List built-in and saved WorkItem queries"),
        format!("{command}saved-view open ID [RFC3339]   Reopen with a live or fixed clock"),
        format!("{command}saved-view create ID NAME | JSON   Create a named query"),
        format!("{command}saved-view save ID NAME   Save a copy of the current query"),
        format!("{command}saved-view update NAME [| JSON]   Edit the open saved query"),
        format!("{command}saved-view remove   Remove the open saved query"),
        format!("{quit}   Quit"),
    ]);
    if ctx.view == View::Outline || ctx.view.uses_task_workspace() {
        lines.splice(0..0, extra());
    } else if keys.palette {
        lines.insert(13, "F5   Command Palette".into());
    }
    lines
}
