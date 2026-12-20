use ratatui::text::Line;

use super::super::{
    View,
    keymap::{KeyScope, Keymap, Labels, entry_label, join_labels},
    registry::{self, CommandId, CommandId::*, Mode},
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
        let keys = &keys.labels(mode, KeyScope::View(view));
        if let Some(origin) = detail_origin {
            let esc = format!("Esc {}", origin.label());
            let vertical = keys.vertical_label();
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

fn compact_narrow_hint(keys: &Labels<'_>, view: View, esc: &str) -> Option<String> {
    let help = keys.label(Help);
    match view {
        View::Day | View::Agenda => Some(format!("{esc}  g Graph  {help}")),
        _ => None,
    }
}

fn medium_hint(keys: &Labels<'_>, view: View, esc: &str) -> Option<String> {
    let menu = keys.label(MainMenu);
    let open = keys.label(CalendarOpen);
    let vertical = keys.vertical_label();
    let edit = keys.label(Edit);
    match view {
        View::Day => Some(format!(
            "{esc}  {vertical} entry  g Graph  {open} agenda  {menu} menu"
        )),
        View::Agenda => Some(format!(
            "{esc}  {vertical} entry  g Graph  {edit} edit  {menu} menu"
        )),
        _ => None,
    }
}

fn main(
    keys: &Labels<'_>,
    view: View,
    connected: bool,
    esc: Option<&str>,
    compact: bool,
    full_week: bool,
    complete: Option<&str>,
) -> String {
    let menu = keys.label(MainMenu);
    let open = keys.label(CalendarOpen);
    let help = keys.label(Help);
    let horizontal = keys.horizontal_label();
    let vertical = keys.vertical_label();
    let why = keys.label(Why);
    let all = join_labels(&[Left, Down, Up, Right].map(|id| keys.label(id)));
    let select = keys.label(Select);
    let command = keys.label(Prompt);
    let prefix = esc.map(|label| format!("{label}  ")).unwrap_or_default();
    if compact {
        return match view {
            View::Month if connected => format!("{all} move  {command}add  {help}"),
            View::Day | View::Agenda if connected => {
                format!("{vertical}  {command}move  {command}done  {help}")
            }
            View::Graph if connected => format!("{vertical}  {why} why  {command}done  {help}"),
            View::Inbox if connected => format!("{vertical} select  {command}file  {help}"),
            View::Month => format!("{all} move  {select} select  {help}"),
            View::Week => format!("{horizontal} day  {open} day  {help}"),
            View::Day | View::Agenda => format!("{prefix}{vertical} entry  g Graph  {help}"),
            View::Outline => format!("{vertical} move  g Graph  {help}"),
            View::Graph => format!("{vertical} nodes  {why} why  {help}"),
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
                "{all} move  {select} select  {open} agenda  {command}add  {command}workbench  {command}review  {search} search  {menu} menu"
            )
        }
        View::Month => {
            format!("{all} move  {select} select  {open} agenda  {search} search  {menu} menu")
        }
        View::Week if !full_week => {
            format!("{horizontal} day  PgUp/Dn week  {open} day  {select} select  {menu} menu")
        }
        View::Week => {
            format!("{horizontal} day  {vertical} hours  PgUp/Dn week  {open} day  {menu} menu")
        }
        View::Day | View::Agenda if connected => format!(
            "{horizontal} date  {vertical} entry  g Graph  {command}move  {command}done  {menu} menu"
        ),
        View::Day => {
            format!(
                "{prefix}{horizontal} date  {vertical} entry  g Graph  {open} agenda  {menu} menu"
            )
        }
        View::Agenda => {
            format!(
                "{prefix}{horizontal} date  {vertical} entry  {open} detail  g Graph  {edit} edit  {menu} menu"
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
                "{vertical} nodes  {horizontal} edges  {why} why  {command}schedule  {command}done  {menu} menu"
            )
        }
        View::Graph => format!(
            "{vertical} nodes  {horizontal} edges  {why} why  {select}/x select  {menu} menu"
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
    let mode = ctx.mode;
    let main = keys.labels(mode, KeyScope::View(ctx.view));
    let [search, menu, edit, reload, command, quit] =
        [Picker, MainMenu, Edit, Reload, Prompt, Quit].map(|id| main.label(id));
    let space = keys.labels(mode, KeyScope::Space);
    let [
        views,
        create,
        time,
        proposals,
        settings,
        deadline,
        review,
        workbench,
        plans,
        add,
        capture,
        done,
    ] = [
        MenuViews,
        MenuCreate,
        MenuTime,
        ProposalOpen,
        Settings,
        Deadline,
        DailyReview,
        Workbench,
        Plans,
        DailyAdd,
        DailyCapture,
        DailyDone,
    ]
    .map(|id| space.label(id));
    let [
        month,
        week,
        day,
        agenda,
        outline,
        graph,
        timeline,
        workflow,
        inbox,
    ] = [
        ViewMonth,
        ViewWeek,
        ViewDay,
        ViewAgenda,
        ViewOutline,
        ViewGraph,
        ViewTimeline,
        ViewWorkflow,
        ViewInbox,
    ]
    .map(|id| keys.labels(mode, KeyScope::Views).label(id));
    let [project, task, event, due, block] = [
        CreateProject,
        CreateTask,
        CreateEvent,
        CreateDeadline,
        CreateTimeBlock,
    ]
    .map(|id| keys.labels(mode, KeyScope::Create).label(id));
    let time_block = keys.labels(mode, KeyScope::Time).label(CreateTimeBlock);
    let mut lines = vec![format!(
        "{search}   Search Projects and WorkItems; Enter focuses in Outline"
    )];
    lines.push(format!(
        "{mode:?} · {} · {:?}",
        ctx.view.label(),
        ctx.context
    ));
    if keys.palette {
        lines.push("F5   Command Palette".into());
    }
    if let Some(binding) = entry_label(keys, ctx, EntryPoint::Palette, MenuViews) {
        lines.push(format!(
            "{binding}   {}",
            MenuViews.descriptor().description
        ));
    }
    // Show the effective shortcuts for the current context, including
    // sequences, inherited keys and commands disabled for this selection.
    for descriptor in registry::descriptors() {
        if matches!(
            descriptor.id,
            Picker | MainMenu | Select | Edit | Reload | Prompt | Quit | Left | Right | Up | Down
        ) {
            continue;
        }
        if let Some(binding) = entry_label(keys, ctx, EntryPoint::Shortcut, descriptor.id) {
            let suffix = match registry::evaluate(descriptor.id, ctx) {
                registry::Evaluation::Disabled(reason) => format!(" · {}", reason.message()),
                _ => String::new(),
            };
            lines.push(format!("{binding}   {}{suffix}", descriptor.description));
        }
    }
    if ctx.workspace.source == registry::WorkspaceSource::Daemon {
        lines.extend([
            format!(
                "{command}add [title]   New work · {command}after [title]   New work after the focused item"
            ),
            format!(
                "{command}inbox [title]   View or collect · {command}capture   Collect · {command}file   Turn into work"
            ),
            format!("{command}review or {menu} {review}   Overdue, yesterday, unscheduled on the selected date"),
            format!("{command}workbench or {menu} {workbench}   Pending, ready and timeline · s draft block · m move"),
            "Workbench   a add · x done · Enter graph · d draft due · n draft unschedule · [ ] change date".into(),
            format!("{command}plan or {menu} {plans}   Shared plans · Space include/skip · e adjust · Enter review · u undo"),
            format!("{command}edit TITLE   Rename work · {command}reopen   Reopen completed or cancelled work"),
            format!("{command}depend NAME / {command}undepend NAME   Add or remove a prerequisite"),
            format!("{command}unschedule   Remove selected block · {command}undo   Undo last edit to selected work"),
            format!("{command}due YYYY-MM-DD or clear   Set or clear the selected deadline"),
            format!(
                "{command}schedule [date] HH:MM HH:MM   Add a block · {command}move   Replace selected block"
            ),
            format!(
                "{command}done   Finish and see unlocks · {menu} {add}/{capture}/{done}   Add/capture/finish (daemon Vault)"
            ),
            format!("{command}why   s to schedule a selected neighbor"),
        ]);
    }
    lines.extend([
        format!(
            "{menu} {views} {month}/{week}/{day}/{agenda}/{outline}/{graph}/{workflow}/{inbox}   Switch views"
        ),
        format!("{menu} {views} {timeline}   Timeline"),
        format!("{menu} {create} {project}/{event}/{due}/{block}   Create project / all-day event / deadline / time block"),
        format!("Outline: select a Project, then {menu} {create} {task} to capture a Task"),
        format!("{menu} {deadline}   Edit deadline on the selected Project, Task or WorkUnit"),
        format!("{menu} {time}   Time operations"),
        format!("{menu} {time} {time_block}   Add a time block on the calendar date"),
        format!("{menu} {proposals}   {}", ProposalOpen.descriptor().description),
        format!("{menu} {settings}   Settings"),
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
        format!("{edit} / {command}edit   Open source in $VISUAL / $EDITOR / hx"),
    ]);
    lines.extend(view_help(keys, ctx));
    lines.extend([
        "Esc   Cancel a sequence, clear selection or return".into(),
        "F4   Actions on the current WorkItem or proposal".into(),
        "↑↓   Navigate panels and pickers".into(),
    ]);
    lines.extend(registry::descriptors().iter().filter_map(|descriptor| {
        let alias = descriptor.aliases.first()?;
        registry::evaluate(descriptor.id, ctx)
            .is_enabled()
            .then(|| format!("{command}{alias}   {}", descriptor.description))
    }));
    lines.extend([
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
    lines
}

fn view_help(keys: &Keymap, ctx: &registry::CommandContext) -> Vec<String> {
    let labels = |view: View| {
        // Date views share the same selected range. Graph has its own selection.
        let mode = if view == ctx.view || (ctx.view.uses_dates() && view.uses_dates()) {
            ctx.mode
        } else {
            Mode::Normal
        };
        keys.labels(mode, KeyScope::View(view))
    };
    let mut lines = vec![format!(
        "Inbox: {} select, t assign entry to a Project",
        labels(View::Inbox).vertical_label()
    )];
    for (view, target) in [
        (View::Month, "Agenda"),
        (View::Week, "Day"),
        (View::Day, "Agenda"),
        (View::Agenda, "details"),
    ] {
        let calendar = labels(view);
        let mut actions = Vec::new();
        for (id, action) in [
            (CalendarOpen, format!("opens {target}")),
            (CalendarPane, "switches Month and its agenda".to_owned()),
            (Today, "today".to_owned()),
            (Select, "select range".to_owned()),
        ] {
            if let Some(sequence) = calendar.sequence(id) {
                actions.push(format!(
                    "{} {action}",
                    crate::tui::keymap::sequence_label(sequence)
                ));
            }
        }
        if view == View::Week {
            actions.push("PgUp/PgDn moves by week".into());
        }
        if !actions.is_empty() {
            lines.push(format!("{}: {}", view.label(), actions.join(", ")));
        }
    }
    let graph = labels(View::Graph);
    let workflow = labels(View::Workflow);
    let vertical = workflow.vertical_label();
    let horizontal = workflow.horizontal_label();
    let reload = workflow.label(Reload);
    let confirm = if keys.workflow_confirmation_key() == crossterm::event::KeyCode::Enter {
        "Enter"
    } else {
        "y"
    };
    lines.extend([
        "Calendar: Esc clears selection, then Esc returns to previous view".into(),
        "Day / Agenda / Outline: g opens Graph on the focused WorkUnit".into(),
        format!("Graph: {} why, {} nodes, {} edges, {}/x select sources, a add edges, d remove edges",
            graph.label(Why), graph.vertical_label(), graph.horizontal_label(), graph.label(Select)),
        format!("{}why   ←→ side, ↑↓ select, Enter follow, Esc back, Home/End first/last",
            labels(ctx.view).label(Prompt)),
        "Graph dependency review: ↑↓/jk scroll, PgUp/PgDn page, Home/End jump, y apply, Esc cancel".into(),
        format!("Workflow runs: {vertical} select, n older, {reload} refresh, Enter trace"),
        format!("Workflow decisions: a approve, d reject, {confirm} confirm"),
        format!("Workflow confirmation: {vertical} scroll, PgUp/PgDn page, Home/End jump, Esc cancel"),
        format!("Workflow trace: {horizontal} step, {vertical} scroll, PgUp/PgDn page, Home/End jump, w wrap, HL pan, Esc back"),
    ]);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::{State, tests::fixture};

    #[test]
    fn help_and_footer_use_the_target_views_own_keys_and_separate_sequences() {
        let vault = fixture();
        let mut state = State::new("2026-11-25".parse().unwrap());
        state.keymap = Keymap::from_test_config(
            r#"
[keys.normal.month]
o = "calendar.open"
P = "calendar.pane"
T = "date.today"
"z j" = "navigation.down"
F8 = "navigation.up"
[keys.normal.week]
W = "calendar.open"
[keys.normal.agenda]
A = "calendar.open"
[keys.normal.graph]
G = "graph.why"
[keys.normal.inbox]
I = "navigation.down"
[keys.normal.workflow]
R = "workspace.reload"
"z j" = "navigation.down"
"z l" = "navigation.right"
[keys.select.month]
O = "calendar.open"
"#,
        );
        let hints = help(&state.keymap, &state.command_context(&vault)).join("\n");
        for expected in [
            "Month: o opens Agenda, P switches Month and its agenda, T today",
            "Week: W opens Day",
            "Day: Enter opens Agenda",
            "Agenda: A opens details",
            "Inbox: Ik select",
            "Graph: G why, jk nodes, hl edges",
            "Workflow runs: z j/k select, n older, R refresh",
            "Workflow trace: h/z l step, z j/k scroll",
        ] {
            assert!(hints.contains(expected), "{expected} in {hints}");
        }
        assert!(!hints.contains("Month / Day: Enter"));
        let month = state
            .keymap
            .labels(Mode::Normal, KeyScope::View(View::Month));
        assert!(
            main(&month, View::Month, false, None, false, false, None).contains("h/z j/F8/l move")
        );
        state.anchor = Some(state.day);
        let select = help(&state.keymap, &state.command_context(&vault)).join("\n");
        assert!(select.contains("Month: O opens Agenda"));
        assert!(select.contains("Workflow runs: z j/k select, n older, R refresh"));
    }
}
