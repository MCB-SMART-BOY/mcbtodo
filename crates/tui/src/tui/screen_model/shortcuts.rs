use ratatui::text::Line;

use super::super::{
    View,
    keymap::{Action::*, Keymap},
    registry::{self, CommandId},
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
    pub(in crate::tui) fn project(
        keys: &Keymap,
        view: View,
        back: Option<View>,
        has_anchor: bool,
        detail_origin: Option<View>,
    ) -> Self {
        let help = keys.label(Help);
        let menu_key = keys.label(Space);
        let menu = format!("{menu_key} menu  {help} help");
        if let Some(origin) = detail_origin {
            let esc = format!("Esc {}", origin.label());
            let vertical = keys.vertical_label();
            let edit = keys.label(Edit);
            return Self {
                menu: menu.clone(),
                help: help.clone(),
                back_menu: Some(format!("{esc}  {menu}")),
                back_only: Some(esc.clone()),
                compact_narrow: Some(format!("{esc}  {help}")),
                compact: format!("{esc}  {vertical} scroll  {help}"),
                medium: Some(format!("{esc}  {vertical} scroll  {menu_key} menu")),
                wide: format!("{esc}  {vertical} scroll  {edit} edit  {menu_key} menu"),
                full_week: None,
            };
        }
        let esc_action = back.filter(|_| view.uses_dates()).map(|parent| {
            if has_anchor {
                "Esc clear".to_owned()
            } else {
                format!("Esc {}", parent.label())
            }
        });
        let (back_menu, back_only, compact_narrow, medium) = match esc_action.as_deref() {
            Some(esc) => (
                Some(format!("{esc}  {menu}")),
                Some(esc.to_owned()),
                compact_narrow_hint(keys, view, esc),
                medium_hint(keys, view, esc),
            ),
            None => (None, None, None, None),
        };
        Self {
            menu,
            help,
            back_menu,
            back_only,
            compact_narrow,
            compact: main(keys, view, esc_action.as_deref(), true, false),
            medium,
            wide: main(keys, view, esc_action.as_deref(), false, false),
            full_week: (view == View::Week).then(|| main(keys, view, None, false, true)),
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

fn main(keys: &Keymap, view: View, esc: Option<&str>, compact: bool, full_week: bool) -> String {
    let menu = keys.label(Space);
    let help = keys.label(Help);
    let horizontal = keys.horizontal_label();
    let vertical = keys.vertical_label();
    let left = keys.label(MoveLeft);
    let right = keys.label(MoveRight);
    let all = format!("{left}{vertical}{right}");
    let select = keys.label(Select);
    let prefix = esc.map(|label| format!("{label}  ")).unwrap_or_default();
    if compact {
        return match view {
            View::Month => format!("{all} move  {select} select  {help}"),
            View::Week => format!("{horizontal} day  Enter day  {help}"),
            View::Day | View::Agenda => format!("{prefix}{vertical} entry  g Graph  {help}"),
            View::Outline => format!("{vertical} move  g Graph  {help}"),
            View::Graph => format!("{vertical} nodes  {horizontal} edges  {help}"),
            View::Timeline => format!("{horizontal} date  {vertical} plan  {help}"),
            View::Inbox => format!("{vertical} select  t assign  {help}"),
            View::Workflow => String::new(),
        };
    }

    let edit = keys.label(Edit);
    let search = keys.label(Picker);
    match view {
        View::Month => {
            format!("{all} move  {select} select  Enter agenda  {search} search  {menu} menu")
        }
        View::Week if !full_week => {
            format!("{horizontal} day  PgUp/Dn week  Enter day  {select} select  {menu} menu")
        }
        View::Week => {
            format!("{horizontal} day  {vertical} hours  PgUp/Dn week  Enter day  {menu} menu")
        }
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
        View::Outline => {
            format!("{vertical} move  g Graph  {edit} edit  {search} search  {menu} menu")
        }
        View::Graph => {
            format!(
                "{vertical} nodes  {horizontal} edges  {select}/x select  {edit} edit  {menu} menu"
            )
        }
        View::Timeline => format!("{horizontal} date  {vertical} plan  {edit} edit  {menu} menu"),
        View::Workflow => String::new(),
        View::Inbox => format!("{vertical} select  t assign to Project  {edit} edit  {menu} menu"),
    }
}

pub(in crate::tui) fn space(
    keys: &Keymap,
    can_create: bool,
    context: &registry::CommandContext,
) -> String {
    let create = if can_create { "c create\n" } else { "" };
    let proposals = registry::space_menu_entry(keys, context);
    let reload = keys.label(Reload);
    let help = keys.label(Help);
    format!(
        "{create}Enter settings\nd deadline\nu switch view\nt time operations\n{proposals}{reload} reload\n{help} help"
    )
}

pub(in crate::tui) fn views(keys: &Keymap, current: View) -> String {
    [
        (View::Month, keys.label(ViewMonth)),
        (View::Week, keys.label(ViewWeek)),
        (View::Day, keys.label(ViewDay)),
        (View::Agenda, keys.label(ViewAgenda)),
        (View::Timeline, keys.label(ViewTimeline)),
        (View::Outline, keys.label(ViewOutline)),
        (View::Graph, keys.label(ViewGraph)),
        (View::Inbox, "i".into()),
        (View::Workflow, keys.label(ViewWorkflow)),
    ]
    .map(|(view, key)| {
        let suffix = if view == current { " · current" } else { "" };
        format!("{key} {}{suffix}", view.label())
    })
    .join("\n")
}

pub(in crate::tui) fn help(keys: &Keymap) -> Vec<String> {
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
    vec![
        format!("{search}   Search Projects and WorkItems; Enter focuses in Outline"),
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
        format!(
            "{command}   view, search, timer, workflow, {}, date, today, reload, quit",
            CommandId::ProposalOpen.primary_alias()
        ),
        registry::proposal_actions_help_line(keys),
        "F4   Actions on the current proposal list or detail".into(),
        "Proposal detail: ↑↓/jk scroll, PgUp/PgDn page, Home/End jump, w wrap, ←→/hl pan".into(),
        format!("Inbox: {vertical} select, t assign entry to a Project"),
        format!("{select}   Select an inclusive date range (Esc clears selection)"),
        "Week: Enter opens Day, PgUp/PgDn moves by week".into(),
        "Month / Day: Enter opens selection in Agenda; Esc returns to previous view".into(),
        "Agenda: Enter opens item detail; t jumps to today in calendar views".into(),
        "Day / Agenda / Outline: g opens Graph on the focused WorkUnit".into(),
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
        format!("{reload}   Reload vault"),
        format!("{command}create <kind>   {command}graph add-dependency|remove-dependency"),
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
    ]
}
