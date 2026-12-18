//! Compile the file's layered bindings into the same effective maps used by
//! the resolver and the command surfaces.
use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use crossterm::event::KeyCode;

use super::{Action, Keymap, MAIN_BINDINGS, VIEW_BINDINGS};
use crate::tui::{
    View,
    registry::{CommandContext, CommandId, ContextKind, EntryPoint, Mode},
};

pub(in crate::tui) type Sequence = Vec<KeyCode>;
type Map = Vec<(Sequence, CommandId)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::tui) enum KeyScope {
    Main,
    View(View),
    Space,
    Views,
    Create,
    Time,
    ProposalList,
    ProposalDetail,
    WorkQuery,
    SavedViews,
}

const SCOPES: &[KeyScope] = &[
    KeyScope::View(View::Month),
    KeyScope::View(View::Week),
    KeyScope::View(View::Day),
    KeyScope::View(View::Agenda),
    KeyScope::View(View::Outline),
    KeyScope::View(View::Graph),
    KeyScope::View(View::Timeline),
    KeyScope::View(View::Workflow),
    KeyScope::View(View::Inbox),
    KeyScope::View(View::Tasks),
    KeyScope::View(View::Projects),
    KeyScope::Space,
    KeyScope::Views,
    KeyScope::Create,
    KeyScope::Time,
    KeyScope::ProposalList,
    KeyScope::ProposalDetail,
    KeyScope::WorkQuery,
    KeyScope::SavedViews,
];

impl KeyScope {
    pub(in crate::tui) fn from_context(context: &CommandContext) -> Option<Self> {
        Some(match context.context {
            ContextKind::Main => Self::View(context.view),
            ContextKind::SpaceMenu => Self::Space,
            ContextKind::ViewsMenu => Self::Views,
            ContextKind::CreateMenu => Self::Create,
            ContextKind::TimeMenu => Self::Time,
            ContextKind::ProposalList => Self::ProposalList,
            ContextKind::ProposalDetail => Self::ProposalDetail,
            ContextKind::WorkQuery => Self::WorkQuery,
            ContextKind::SavedViews => Self::SavedViews,
            _ => return None,
        })
    }

    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "space" => Self::Space,
            "views" => Self::Views,
            "create" => Self::Create,
            "time" => Self::Time,
            "proposal-list" => Self::ProposalList,
            "proposal-detail" => Self::ProposalDetail,
            "work-query" => Self::WorkQuery,
            "saved-views" => Self::SavedViews,
            _ => Self::View(View::from_name(name)?),
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::View(view) => view.saved_name(),
            Self::Space => "space",
            Self::Views => "views",
            Self::Create => "create",
            Self::Time => "time",
            Self::ProposalList => "proposal-list",
            Self::ProposalDetail => "proposal-detail",
            Self::WorkQuery => "work-query",
            Self::SavedViews => "saved-views",
        }
    }

    fn context(self) -> ContextKind {
        match self {
            Self::Main | Self::View(_) => ContextKind::Main,
            Self::Space => ContextKind::SpaceMenu,
            Self::Views => ContextKind::ViewsMenu,
            Self::Create => ContextKind::CreateMenu,
            Self::Time => ContextKind::TimeMenu,
            Self::ProposalList => ContextKind::ProposalList,
            Self::ProposalDetail => ContextKind::ProposalDetail,
            Self::WorkQuery => ContextKind::WorkQuery,
            Self::SavedViews => ContextKind::SavedViews,
        }
    }

    pub(in crate::tui) fn entry_point(self) -> EntryPoint {
        match self {
            Self::Space | Self::Views | Self::Create | Self::Time => EntryPoint::SpaceMenu,
            _ => EntryPoint::Shortcut,
        }
    }

    fn reserved(self, code: KeyCode) -> bool {
        use KeyCode::*;
        matches!(code, Esc | F(4 | 5))
            || match self {
                Self::View(view) => match code {
                    Left | Right | Up | Down | PageUp | PageDown => true,
                    Enter => !view.uses_dates() && view != View::Graph,
                    Char('g') => matches!(view, View::Day | View::Agenda | View::Outline),
                    Char('x') => view == View::Graph,
                    Char('a' | 'd') => matches!(view, View::Graph | View::Workflow),
                    Char('t') => view == View::Inbox,
                    Char('n' | 'w' | 'H' | 'L') => view == View::Workflow,
                    _ => false,
                },
                Self::ProposalList => matches!(code, Up | Down | Char('j' | 'k')),
                Self::ProposalDetail => matches!(
                    code,
                    Up | Down
                        | Left
                        | Right
                        | PageUp
                        | PageDown
                        | Home
                        | End
                        | Char('h' | 'j' | 'k' | 'l' | 'w')
                ),
                Self::WorkQuery => matches!(
                    code,
                    Enter | Char(' ' | 'c' | '/' | 'r') | Up | Down | Char('j' | 'k')
                ),
                Self::SavedViews => matches!(code, Enter | Char('r') | Up | Down | Char('j' | 'k')),
                Self::Space | Self::Views | Self::Create => {
                    matches!(code, Up | Down | PageUp | PageDown | Home | End)
                }
                _ => false,
            }
    }
}

fn main_id(action: Action) -> CommandId {
    use CommandId as Id;
    match action {
        Action::Quit => Id::Quit,
        Action::Reload => Id::Reload,
        Action::Edit => Id::Edit,
        Action::MoveLeft => Id::Left,
        Action::MoveRight => Id::Right,
        Action::MoveUp => Id::Up,
        Action::MoveDown => Id::Down,
        Action::Select => Id::Select,
        Action::Space => Id::MainMenu,
        Action::Command => Id::Prompt,
        Action::Picker => Id::Picker,
        Action::Help => Id::Help,
        Action::ViewMonth => Id::ViewMonth,
        Action::ViewWeek => Id::ViewWeek,
        Action::ViewDay => Id::ViewDay,
        Action::ViewAgenda => Id::ViewAgenda,
        Action::ViewOutline => Id::ViewOutline,
        Action::ViewGraph => Id::ViewGraph,
        Action::ViewTimeline => Id::ViewTimeline,
        Action::ViewWorkflow => Id::ViewWorkflow,
    }
}

fn defaults(keys: &Keymap, scope: KeyScope, keep_aliases: bool) -> Map {
    use CommandId as Id;
    use KeyCode::{BackTab, Char, Enter, Tab};
    let configured = |bindings: &[super::Binding]| {
        let mut map: Map = bindings
            .iter()
            .map(|&(action, _, _)| (vec![Char(keys.keys[&action])], main_id(action)))
            .collect();
        if keep_aliases {
            for &(action, original, _) in bindings {
                let key = Char(original);
                if !map.iter().any(|(sequence, _)| sequence == &[key]) {
                    map.push((vec![key], main_id(action)));
                }
            }
        }
        map
    };
    let collect =
        |pairs: &[(KeyCode, Id)]| pairs.iter().map(|&(key, id)| (vec![key], id)).collect();
    match scope {
        KeyScope::Main | KeyScope::View(_) => {
            let mut map = configured(MAIN_BINDINGS);
            let extra: &[(KeyCode, Id)] = match scope {
                KeyScope::View(View::Graph) => &[(Enter, Id::Why)],
                KeyScope::View(View::Outline) => &[(Char('c'), Id::WorkComplete)],
                KeyScope::View(View::Month | View::Agenda) => &[
                    (Enter, Id::CalendarOpen),
                    (Char('t'), Id::Today),
                    (Tab, Id::CalendarPane),
                    (BackTab, Id::CalendarPane),
                ],
                KeyScope::View(view) if view.uses_dates() => {
                    &[(Enter, Id::CalendarOpen), (Char('t'), Id::Today)]
                }
                KeyScope::View(View::Tasks | View::Projects) => &[
                    (Char('1'), Id::PaneList),
                    (Char('2'), Id::PaneTree),
                    (Char('3'), Id::PaneBoard),
                    (Char('i'), Id::PaneInspector),
                    (KeyCode::Tab, Id::PaneNext),
                    (KeyCode::BackTab, Id::PanePrevious),
                    (Char('s'), Id::WorkspaceViews),
                    (Char('f'), Id::WorkspaceScope),
                    (Char('n'), Id::QuickCapture),
                    (Char('p'), Id::WorkProperties),
                    (Char('c'), Id::WorkComplete),
                    (Char('o'), Id::WorkReopen),
                    (Char('u'), Id::WorkUndo),
                    (Char(']'), Id::WorkAdvance),
                    (Char('['), Id::WorkRetreat),
                ],
                _ => &[],
            };
            for &(key, id) in extra {
                if !map.iter().any(|(keys, _)| keys == &[key]) {
                    map.push((vec![key], id));
                }
            }
            map
        }
        KeyScope::Space => {
            let mut map: Map = collect(&[(Enter, Id::Settings)]);
            for (key, id) in [
                ('c', Id::MenuCreate),
                ('n', Id::DailyAdd),
                ('w', Id::Workbench),
                ('p', Id::Plans),
                ('b', Id::DailyReview),
                ('i', Id::DailyCapture),
                ('x', Id::DailyDone),
                ('d', Id::Deadline),
                ('u', Id::MenuViews),
                ('t', Id::MenuTime),
                ('a', Id::ProposalOpen),
                ('r', Id::Reload),
                ('?', Id::Help),
            ] {
                if let Some(mapped) = keys.resolves_in_space(key) {
                    map.push((vec![Char(mapped)], id));
                }
                // Legacy normalization also passed through a vacated canonical key.
                if keep_aliases
                    && keys.canonical_char(key, false).is_none()
                    && !map.iter().any(|(sequence, _)| sequence == &[Char(key)])
                {
                    map.push((vec![Char(key)], id));
                }
            }
            map
        }
        KeyScope::Views => {
            let mut map = configured(VIEW_BINDINGS);
            for (key, id) in [
                ('i', Id::ViewInbox),
                ('s', Id::ViewTasks),
                ('p', Id::ViewProjects),
            ] {
                if !map.iter().any(|(sequence, _)| sequence == &[Char(key)]) {
                    map.push((vec![Char(key)], id));
                }
            }
            map
        }
        KeyScope::Create => collect(&[
            (Char('p'), Id::CreateProject),
            (Char('t'), Id::CreateTask),
            (Char('w'), Id::CreateWorkItem),
            (Char('e'), Id::CreateEvent),
            (Char('d'), Id::CreateDeadline),
            (Char('r'), Id::CreateReminder),
            (Char('b'), Id::CreateTimeBlock),
        ]),
        KeyScope::Time => collect(&[
            (Char('b'), Id::CreateTimeBlock),
            (Char('i'), Id::TimerStatus),
            (Char('s'), Id::TimerStart),
            (Char('p'), Id::TimerPause),
            (Char('x'), Id::TimerStop),
        ]),
        KeyScope::ProposalList => collect(&[
            (Char(':'), Id::Prompt),
            (Char('r'), Id::ProposalRefresh),
            (Enter, Id::ProposalReview),
        ]),
        KeyScope::ProposalDetail => collect(&[
            (Char(':'), Id::Prompt),
            (Char('a'), Id::ProposalApprove),
            (Char('x'), Id::ProposalReject),
        ]),
        KeyScope::WorkQuery | KeyScope::SavedViews => collect(&[(Char(':'), Id::Prompt)]),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Bindings(BTreeMap<(Mode, KeyScope), Map>);

impl Bindings {
    pub(super) fn parse(keys: &Keymap, tables: BTreeMap<String, toml::Value>) -> Result<Self> {
        let mut layers = BTreeMap::<(Mode, KeyScope), Map>::new();
        for (name, table) in tables {
            let mode = match name.as_str() {
                "normal" => Mode::Normal,
                "select" => Mode::Select,
                "insert" | "command" => bail!("keys.{name} is owned by the text input component"),
                _ => bail!("Unknown keymap mode {name:?}"),
            };
            for (stroke, target) in table.as_table().expect("table") {
                if let Some(bindings) = target.as_table() {
                    let scope = KeyScope::named(stroke).with_context(|| {
                        format!("Unknown keymap context {stroke:?} in keys.{name}")
                    })?;
                    for (sequence, id) in bindings {
                        insert(&mut layers, mode, scope, sequence, id)
                            .with_context(|| format!("keys.{name}.{stroke}.{sequence}"))?;
                    }
                } else {
                    insert(&mut layers, mode, KeyScope::Main, stroke, target)
                        .with_context(|| format!("keys.{name}.{stroke}"))?;
                }
            }
        }
        let mut effective = BTreeMap::new();
        for &scope in SCOPES {
            let mut normal = defaults(keys, scope, false);
            let is_view = matches!(scope, KeyScope::View(_));
            if is_view {
                merge(&mut normal, layers.get(&(Mode::Normal, KeyScope::Main)));
            }
            merge(&mut normal, layers.get(&(Mode::Normal, scope)));
            validate(&normal, Mode::Normal, scope)?;
            let mut select = normal.clone();
            if is_view {
                merge(&mut select, layers.get(&(Mode::Select, KeyScope::Main)));
            }
            merge(&mut select, layers.get(&(Mode::Select, scope)));
            validate(&select, Mode::Select, scope)?;
            effective.insert((Mode::Normal, scope), normal);
            effective.insert((Mode::Select, scope), select);
        }
        Ok(Self(effective))
    }
}

fn insert(
    layers: &mut BTreeMap<(Mode, KeyScope), Map>,
    mode: Mode,
    scope: KeyScope,
    spec: &str,
    target: &toml::Value,
) -> Result<()> {
    let name = target.as_str().context("Expected a command ID string")?;
    let id =
        CommandId::from_stable_id(name).with_context(|| format!("Unknown command {name:?}"))?;
    let descriptor = id.descriptor();
    if !descriptor.contexts.contains(scope.context())
        || !descriptor.entry_points.contains(scope.entry_point())
        || !descriptor.modes.contains(mode)
    {
        bail!("{name} is unavailable in {mode:?}/{}", scope.name());
    }
    let sequence = spec
        .split_whitespace()
        .map(parse_key)
        .collect::<Result<Vec<_>>>()?;
    if !(1..=8).contains(&sequence.len()) {
        bail!("Use one to eight whitespace-separated strokes (write Space for a space)");
    }
    let layer = layers.entry((mode, scope)).or_default();
    if layer
        .iter()
        .any(|(other, existing)| *other == sequence || *existing == id)
    {
        bail!("Duplicate key or command {name} in the same layer");
    }
    layer.push((sequence, id));
    Ok(())
}

fn parse_key(token: &str) -> Result<KeyCode> {
    use KeyCode::*;
    Ok(match token.to_ascii_lowercase().as_str() {
        "space" => Char(' '),
        "enter" => Enter,
        "esc" | "escape" => Esc,
        "tab" => Tab,
        "up" => Up,
        "down" => Down,
        "left" => Left,
        "right" => Right,
        "home" => Home,
        "end" => End,
        "pageup" => PageUp,
        "pagedown" => PageDown,
        _ => {
            if let Some(number) = token
                .strip_prefix(['f', 'F'])
                .and_then(|value| value.parse().ok())
                .filter(|number| (1..=12).contains(number))
            {
                return Ok(F(number));
            }
            let mut characters = token.chars();
            let character = characters
                .next()
                .filter(|c| !c.is_control())
                .context("Expected a printable key")?;
            if characters.next().is_some() {
                bail!("Unknown key {token:?} (separate strokes with spaces)");
            }
            Char(character)
        }
    })
}

fn merge(map: &mut Map, layer: Option<&Map>) {
    if let Some(layer) = layer {
        map.retain(|(keys, id)| {
            !layer
                .iter()
                .any(|(new_keys, new_id)| keys == new_keys || id == new_id)
        });
        map.extend(layer.iter().cloned());
    }
}

fn validate(map: &Map, mode: Mode, scope: KeyScope) -> Result<()> {
    for (index, (sequence, id)) in map.iter().enumerate() {
        if sequence.iter().any(|key| matches!(key, KeyCode::Esc)) || scope.reserved(sequence[0]) {
            bail!(
                "Key {} for {} is reserved in {mode:?}/{}",
                sequence_label(sequence),
                id.descriptor().stable_id,
                scope.name()
            );
        }
        for (other, second_id) in &map[index + 1..] {
            if sequence.starts_with(other) || other.starts_with(sequence) {
                bail!(
                    "Keymap prefix conflict in {mode:?}/{}: {} ({}) and {} ({})",
                    scope.name(),
                    sequence_label(sequence),
                    id.descriptor().stable_id,
                    sequence_label(other),
                    second_id.descriptor().stable_id
                );
            }
        }
    }
    Ok(())
}

pub(in crate::tui) enum Resolution {
    Match(CommandId),
    Pending(Vec<String>),
    Miss,
}

impl Keymap {
    fn with_bindings<T>(&self, mode: Mode, scope: KeyScope, visit: impl FnOnce(&Map) -> T) -> T {
        if let Some(modal) = &self.modal {
            if let Some(map) = modal.0.get(&(mode, scope)) {
                return visit(map);
            }
            return visit(&Vec::new());
        }
        visit(&defaults(self, scope, true))
    }

    pub(in crate::tui) fn resolve(
        &self,
        mode: Mode,
        scope: KeyScope,
        input: &[KeyCode],
    ) -> Resolution {
        self.with_bindings(mode, scope, |map| {
            if let Some((_, id)) = map.iter().find(|(sequence, _)| sequence == input) {
                return Resolution::Match(*id);
            }
            let next = map
                .iter()
                .filter(|(sequence, _)| sequence.starts_with(input))
                .map(|(sequence, id)| {
                    format!(
                        "{} {}",
                        sequence_label(&sequence[input.len()..]),
                        id.descriptor().short_label
                    )
                })
                .collect::<Vec<_>>();
            if next.is_empty() {
                Resolution::Miss
            } else {
                Resolution::Pending(next)
            }
        })
    }

    pub(in crate::tui) fn command_label(
        &self,
        mode: Mode,
        scope: KeyScope,
        id: CommandId,
    ) -> Option<String> {
        self.with_bindings(mode, scope, |map| {
            map.iter()
                .find(|(_, candidate)| *candidate == id)
                .map(|(sequence, _)| sequence_label(sequence))
        })
    }
}

pub(in crate::tui) fn sequence_label(sequence: &[KeyCode]) -> String {
    sequence
        .iter()
        .map(|key| match key {
            KeyCode::Char(' ') => "Space".into(),
            KeyCode::Char(ch) => ch.to_string(),
            KeyCode::F(number) => format!("F{number}"),
            key => format!("{key:?}"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(in crate::tui) fn entry_label(
    keys: &Keymap,
    ctx: &CommandContext,
    entry: EntryPoint,
    id: CommandId,
) -> Option<String> {
    let scope = KeyScope::from_context(ctx)?;
    let mode = if ctx.mode == Mode::Command {
        Mode::Normal
    } else {
        ctx.mode
    };
    let direct = || keys.command_label(mode, scope, id);
    match entry {
        EntryPoint::Shortcut | EntryPoint::SpaceMenu => direct(),
        EntryPoint::Palette | EntryPoint::ContextMenu => direct().or_else(|| {
            if !matches!(scope, KeyScope::View(_)) {
                return None;
            }
            let space = keys.command_label(mode, scope, CommandId::MainMenu)?;
            for (menu, child) in [
                (None, KeyScope::Space),
                (Some(CommandId::MenuViews), KeyScope::Views),
                (Some(CommandId::MenuCreate), KeyScope::Create),
                (Some(CommandId::MenuTime), KeyScope::Time),
            ] {
                if let Some(key) = keys.command_label(mode, child, id) {
                    if let Some(menu) = menu {
                        if let Some(prefix) = keys.command_label(mode, KeyScope::Space, menu) {
                            return Some(format!("{space} {prefix} {key}"));
                        }
                    } else {
                        return Some(format!("{space} {key}"));
                    }
                }
            }
            None
        }),
        EntryPoint::CommandLine => Some(format!(
            "{}{}",
            keys.command_label(mode, scope, CommandId::Prompt)?,
            id.primary_alias()?
        )),
    }
}
