//! Compile the file's layered bindings into the same effective maps used by
//! the resolver and the command surfaces.
use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use crossterm::event::KeyCode;

use super::Keymap;
use crate::tui::{
    View,
    registry::{CommandContext, CommandId, ContextKind, EntryPoint, Mode},
};

pub(in crate::tui) type Sequence = Vec<KeyCode>;
pub(super) type Map = Vec<(Sequence, CommandId)>;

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

impl KeyScope {
    pub(in crate::tui) fn supports(self, mode: Mode) -> bool {
        match mode {
            Mode::Normal => true,
            Mode::Select => match self {
                Self::View(view) => view.uses_dates() || view == View::Graph,
                Self::Main | Self::Space | Self::Views | Self::Create | Self::Time => true,
                Self::ProposalList | Self::ProposalDetail | Self::WorkQuery | Self::SavedViews => {
                    false
                }
            },
            Mode::Insert | Mode::Command => false,
        }
    }

    pub(in crate::tui) fn for_mode(mode: Mode) -> impl Iterator<Item = Self> {
        std::iter::once(Self::Main)
            .chain(View::ALL.into_iter().map(Self::View))
            .chain([
                Self::Space,
                Self::Views,
                Self::Create,
                Self::Time,
                Self::ProposalList,
                Self::ProposalDetail,
                Self::WorkQuery,
                Self::SavedViews,
            ])
            .filter(move |scope| scope.supports(mode))
    }

    pub(in crate::tui) fn from_context(context: &CommandContext) -> Option<Self> {
        Self::from_kind(context.context, context.view)
    }

    pub(in crate::tui) fn from_kind(context: ContextKind, view: View) -> Option<Self> {
        Some(match context {
            ContextKind::Main => Self::View(view),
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

    pub(in crate::tui) fn name(self) -> &'static str {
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

    pub(in crate::tui) fn permits(self, mode: Mode, id: CommandId) -> bool {
        let descriptor = id.descriptor();
        self.supports(mode)
            && descriptor.contexts.contains(self.context())
            && descriptor.entry_points.contains(self.entry_point())
            && descriptor.modes.contains(mode)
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

fn defaults(scope: KeyScope) -> Map {
    use CommandId as Id;
    use KeyCode::{BackTab, Char, Enter, Tab};
    let collect = |pairs: &[(KeyCode, Id)]| -> Map {
        pairs.iter().map(|&(key, id)| (vec![key], id)).collect()
    };
    match scope {
        KeyScope::Main | KeyScope::View(_) => {
            let mut map = collect(&[
                (Char('q'), Id::Quit),
                (Char('r'), Id::Reload),
                (Char('e'), Id::Edit),
                (Char('h'), Id::Left),
                (Char('l'), Id::Right),
                (Char('k'), Id::Up),
                (Char('j'), Id::Down),
                (Char('v'), Id::Select),
                (Char(' '), Id::MainMenu),
                (Char(':'), Id::Prompt),
                (Char('/'), Id::Picker),
                (Char('?'), Id::Help),
            ]);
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
            map.extend(collect(extra));
            map
        }
        KeyScope::Space => collect(&[
            (Enter, Id::Settings),
            (Char('c'), Id::MenuCreate),
            (Char('n'), Id::DailyAdd),
            (Char('w'), Id::Workbench),
            (Char('p'), Id::Plans),
            (Char('b'), Id::DailyReview),
            (Char('i'), Id::DailyCapture),
            (Char('x'), Id::DailyDone),
            (Char('d'), Id::Deadline),
            (Char('u'), Id::MenuViews),
            (Char('t'), Id::MenuTime),
            (Char('a'), Id::ProposalOpen),
            (Char('r'), Id::Reload),
            (Char('?'), Id::Help),
        ]),
        KeyScope::Views => collect(&[
            (Char('m'), Id::ViewMonth),
            (Char('w'), Id::ViewWeek),
            (Char('d'), Id::ViewDay),
            (Char('a'), Id::ViewAgenda),
            (Char('l'), Id::ViewOutline),
            (Char('g'), Id::ViewGraph),
            (Char('t'), Id::ViewTimeline),
            (Char('f'), Id::ViewWorkflow),
            (Char('i'), Id::ViewInbox),
            (Char('s'), Id::ViewTasks),
            (Char('p'), Id::ViewProjects),
        ]),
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

/// Only explicit overrides belong on disk. Defaults and inheritance are
/// resolved for each view, including the preview in Keyboard settings.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::tui) struct Bindings(BTreeMap<(Mode, KeyScope), Map>);

impl Bindings {
    pub(in crate::tui) fn custom_first(&self, mode: Mode, scope: KeyScope, key: KeyCode) -> bool {
        [scope, KeyScope::Main].iter().any(|&scope| {
            self.0
                .get(&(mode, scope))
                .is_some_and(|map| map.iter().any(|(seq, _)| seq.first() == Some(&key)))
        })
    }

    pub(super) fn parse(tables: BTreeMap<String, toml::Value>) -> Result<Self> {
        let mut layers = BTreeMap::<(Mode, KeyScope), Map>::new();
        for (name, table) in tables {
            let table = table.as_table().with_context(|| format!(
                "Invalid keymap: keys.{name} must be in a mode table. Use [keys.normal] with Q = 'app.quit' (see docs/settings.md)"
            ))?;
            let mode = match name.as_str() {
                "normal" => Mode::Normal,
                "select" => Mode::Select,
                "insert" | "command" => bail!("keys.{name} is owned by the text input component"),
                _ => bail!("Unknown keymap mode {name:?}"),
            };
            for (stroke, target) in table {
                if let Some(bindings) = target.as_table() {
                    let scope = KeyScope::named(stroke).with_context(|| {
                        format!("Unknown keymap context {stroke:?} in keys.{name}")
                    })?;
                    if !scope.supports(mode) {
                        bail!("keys.{name}.{stroke} is unreachable in {mode:?} mode");
                    }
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
        for layer in layers.values_mut() {
            layer.sort_by_key(|(_, id)| *id);
        }
        Ok(Self(layers))
    }

    pub(super) fn tables(&self) -> BTreeMap<String, toml::Value> {
        use toml::Value;
        let mut tables = BTreeMap::new();
        for (&(mode, scope), layer) in &self.0 {
            let name = match mode {
                Mode::Normal => "normal",
                Mode::Select => "select",
                _ => unreachable!("only editable modes have bindings"),
            };
            let table = || Value::Table(Default::default());
            let group = tables
                .entry(name.to_owned())
                .or_insert_with(table)
                .as_table_mut()
                .unwrap();
            let bindings = if scope == KeyScope::Main {
                group
            } else {
                group
                    .entry(scope.name())
                    .or_insert_with(table)
                    .as_table_mut()
                    .unwrap()
            };
            for (sequence, id) in layer {
                bindings.insert(
                    sequence_label(sequence),
                    Value::String(id.descriptor().stable_id.into()),
                );
            }
        }
        tables
    }

    pub(in crate::tui) fn set(
        &mut self,
        mode: Mode,
        scope: KeyScope,
        id: CommandId,
        sequence: Option<Sequence>,
    ) {
        let layer = self.0.entry((mode, scope)).or_default();
        layer.retain(|(_, current)| *current != id);
        if let Some(keys) = sequence {
            layer.push((keys, id));
            layer.sort_by_key(|(_, id)| *id);
        }
        if layer.is_empty() {
            self.0.remove(&(mode, scope));
        }
    }

    pub(in crate::tui) fn preview(&self, mode: Mode, scope: KeyScope) -> Map {
        let mut map = defaults(scope);
        for current in [Mode::Normal, Mode::Select] {
            if matches!(scope, KeyScope::View(_)) {
                merge(&mut map, self.0.get(&(current, KeyScope::Main)));
            }
            merge(&mut map, self.0.get(&(current, scope)));
            if current == mode {
                break;
            }
        }
        map
    }

    pub(in crate::tui) fn compile(self, palette: bool) -> Result<Keymap> {
        let mut effective = BTreeMap::new();
        for mode in [Mode::Normal, Mode::Select] {
            for scope in KeyScope::for_mode(mode) {
                let map = self.preview(mode, scope);
                validate(&map, mode, scope)?;
                effective.insert((mode, scope), map);
            }
        }
        Ok(Keymap {
            bindings: self,
            effective,
            palette,
        })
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
    if !scope.permits(mode, id) {
        bail!("{name} is unavailable in {mode:?}/{}", scope.name());
    }
    let sequence = parse_sequence(spec)?;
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

pub(in crate::tui) fn parse_sequence(spec: &str) -> Result<Sequence> {
    let sequence = spec
        .split_whitespace()
        .map(parse_key)
        .collect::<Result<Vec<_>>>()?;
    if !(1..=8).contains(&sequence.len()) {
        bail!("Use one to eight whitespace-separated strokes (write Space for a space)");
    }
    Ok(sequence)
}

fn parse_key(token: &str) -> Result<KeyCode> {
    use KeyCode::*;
    Ok(match token.to_ascii_lowercase().as_str() {
        "space" => Char(' '),
        "enter" => Enter,
        "esc" | "escape" => Esc,
        "tab" => Tab,
        "backtab" => BackTab,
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
            if sequence == other {
                bail!(
                    "{} assigned to {} and {} in {mode:?}/{}",
                    sequence_label(sequence),
                    id.descriptor().stable_id,
                    second_id.descriptor().stable_id,
                    scope.name()
                );
            }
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
    pub(in crate::tui) fn resolve(
        &self,
        mode: Mode,
        scope: KeyScope,
        input: &[KeyCode],
    ) -> Resolution {
        self.resolve_where(mode, scope, input, |_| true)
    }

    pub(in crate::tui) fn resolve_where(
        &self,
        mode: Mode,
        scope: KeyScope,
        input: &[KeyCode],
        allowed: impl Fn(CommandId) -> bool,
    ) -> Resolution {
        let Some(map) = self.effective.get(&(mode, scope)) else {
            return Resolution::Miss;
        };
        if let Some((_, id)) = map
            .iter()
            .find(|(sequence, id)| sequence == input && allowed(*id))
        {
            return Resolution::Match(*id);
        }
        let next = map
            .iter()
            .filter(|(sequence, id)| sequence.starts_with(input) && allowed(*id))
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
    }

    pub(in crate::tui) fn command_label(
        &self,
        mode: Mode,
        scope: KeyScope,
        id: CommandId,
    ) -> Option<String> {
        self.command_sequence(mode, scope, id).map(sequence_label)
    }

    pub(super) fn command_sequence(
        &self,
        mode: Mode,
        scope: KeyScope,
        id: CommandId,
    ) -> Option<&[KeyCode]> {
        self.effective
            .get(&(mode, scope))?
            .iter()
            .find(|(_, candidate)| *candidate == id)
            .map(|(sequence, _)| sequence.as_slice())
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
