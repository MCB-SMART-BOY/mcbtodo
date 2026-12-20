use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, bail};
use crossterm::event::{KeyCode, KeyEvent};
use mcbtodo_client::preferences::terminal::KeymapSnapshot;
use mcbtodo_platform::WorkspacePaths;
use serde::{Deserialize, Serialize};

mod modal;
pub(super) use modal::{KeyScope, Resolution, Sequence, entry_label, sequence_label};

use super::registry::CommandId;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Action {
    Quit,
    Reload,
    Edit,
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    Select,
    Space,
    Command,
    Picker,
    Help,
    ViewMonth,
    ViewWeek,
    ViewDay,
    ViewAgenda,
    ViewOutline,
    ViewGraph,
    ViewTimeline,
    ViewWorkflow,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    keys: BTreeMap<String, toml::Value>,
    #[serde(default = "palette_default")]
    palette: bool,
}

const fn palette_default() -> bool {
    true
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Keymap {
    keys: BTreeMap<Action, char>,
    modal: Option<modal::Bindings>,
    pub(super) palette: bool,
}

type Binding = (Action, char, &'static str);

const MAIN_BINDINGS: &[Binding] = &[
    (Action::Quit, 'q', "Quit"),
    (Action::Reload, 'r', "Reload"),
    (Action::Edit, 'e', "Edit document"),
    (Action::MoveLeft, 'h', "Move left"),
    (Action::MoveRight, 'l', "Move right"),
    (Action::MoveUp, 'k', "Move up"),
    (Action::MoveDown, 'j', "Move down"),
    (Action::Select, 'v', "Select"),
    (Action::Space, ' ', "Actions menu"),
    (Action::Command, ':', "Command"),
    (Action::Picker, '/', "Search"),
    (Action::Help, '?', "Help"),
];

const VIEW_BINDINGS: &[Binding] = &[
    (Action::ViewMonth, 'm', "Month view"),
    (Action::ViewWeek, 'w', "Week view"),
    (Action::ViewDay, 'd', "Day view"),
    (Action::ViewAgenda, 'a', "Agenda view"),
    (Action::ViewOutline, 'l', "Outline view"),
    (Action::ViewGraph, 'g', "Graph view"),
    (Action::ViewTimeline, 't', "Timeline view"),
    (Action::ViewWorkflow, 'f', "Workflow view"),
];

const fn bindings(views_menu: bool) -> &'static [Binding] {
    if views_menu {
        VIEW_BINDINGS
    } else {
        MAIN_BINDINGS
    }
}

fn all_bindings() -> impl Iterator<Item = &'static Binding> {
    MAIN_BINDINGS.iter().chain(VIEW_BINDINGS)
}

impl Default for Keymap {
    fn default() -> Self {
        Self {
            keys: all_bindings()
                .map(|&(action, default, _)| (action, default))
                .collect(),
            modal: None,
            palette: true,
        }
    }
}

impl Keymap {
    pub(super) fn label(&self, action: Action) -> String {
        match self.keys[&action] {
            ' ' => "Space".into(),
            character => character.to_string(),
        }
    }

    pub(super) fn vertical_label(&self) -> String {
        format!(
            "{}{}",
            self.label(Action::MoveDown),
            self.label(Action::MoveUp)
        )
    }

    pub(super) fn horizontal_label(&self) -> String {
        format!(
            "{}{}",
            self.label(Action::MoveLeft),
            self.label(Action::MoveRight)
        )
    }

    pub(super) fn workflow_confirmation_key(&self) -> KeyCode {
        let modal_claims_y = self.is_modal()
            && !matches!(
                self.resolve(
                    super::registry::Mode::Normal,
                    KeyScope::View(super::View::Workflow),
                    &[KeyCode::Char('y')],
                ),
                Resolution::Miss
            );
        if self.canonical_char('y', false).is_some() || modal_claims_y {
            KeyCode::Enter
        } else {
            KeyCode::Char('y')
        }
    }

    pub(super) fn load_config(paths: &WorkspacePaths) -> Result<Self> {
        Self::read_snapshot(paths)?.into_value()
    }

    pub(super) fn read_snapshot(paths: &WorkspacePaths) -> Result<KeymapSnapshot<Self>> {
        KeymapSnapshot::read(paths, Self::parse)
    }

    #[cfg(test)]
    pub(super) fn from_test_config(contents: &str) -> Self {
        Self::parse(contents, Path::new("keymap.toml")).unwrap()
    }

    fn parse(contents: &str, path: &Path) -> Result<Self> {
        let file: File =
            toml::from_str(contents).with_context(|| format!("parsing {}", path.display()))?;
        let mut keymap = Self {
            palette: file.palette,
            ..Self::default()
        };
        let mut modal = BTreeMap::new();
        for (name, value) in file.keys {
            if value.is_table() {
                modal.insert(name, value);
            } else {
                let action = Action::deserialize(toml::Value::String(name.clone()))
                    .with_context(|| format!("unknown legacy shortcut {name:?}"))?;
                let character = char::deserialize(value)
                    .with_context(|| format!("keys.{name} needs one printable character"))?;
                keymap.keys.insert(action, character);
            }
        }
        keymap.validate()?;
        if !modal.is_empty() {
            keymap.modal = Some(modal::Bindings::parse(&keymap, modal)?);
        }
        Ok(keymap)
    }

    fn validate(&self) -> Result<()> {
        for context in [MAIN_BINDINGS, VIEW_BINDINGS] {
            let mut assigned = BTreeMap::new();
            for &(action, _, label) in context {
                let character = self.keys[&action];
                if character.is_control() {
                    bail!("{label} must be bound to a printable character");
                }
                if let Some(previous) = assigned.insert(character, label) {
                    bail!("{character:?} assigned to {previous} and {label}");
                }
            }
        }
        for &(action, _, label) in MAIN_BINDINGS {
            let character = self.keys[&action];
            if matches!(character, 'x' | 'a' | 'd' | 'v')
                && (character, action) != ('v', Action::Select)
            {
                bail!("{character:?} reserved for Graph ({label})");
            }
        }
        Ok(())
    }

    pub(super) const SHORTCUT_COUNT: usize = MAIN_BINDINGS.len() + VIEW_BINDINGS.len();

    pub(super) fn shortcut_labels(&self) -> impl Iterator<Item = (&'static str, String)> {
        all_bindings().map(|&(action, _, label)| (label, self.label(action)))
    }

    pub(super) fn set_shortcut(&mut self, row: usize, character: Option<char>) {
        let &(action, default, _) = all_bindings().nth(row).expect("shortcut row");
        self.keys.insert(action, character.unwrap_or(default));
    }

    pub(super) fn to_config(&self) -> Result<String> {
        self.validate()?;
        if self.modal.is_some() {
            bail!("Edit modal tables directly in keymap.toml");
        }
        let keys = all_bindings()
            .filter_map(|&(action, default, _)| {
                let character = self.keys[&action];
                (character != default).then(|| {
                    let name = toml::Value::try_from(action).expect("legacy key name");
                    (
                        name.as_str().expect("legacy key name").to_owned(),
                        toml::Value::String(character.to_string()),
                    )
                })
            })
            .collect();
        #[derive(Serialize)]
        struct LegacyFile {
            keys: BTreeMap<String, toml::Value>,
            #[serde(skip_serializing_if = "is_enabled")]
            palette: bool,
        }
        fn is_enabled(enabled: &bool) -> bool {
            *enabled
        }
        toml::to_string(&LegacyFile {
            keys,
            palette: self.palette,
        })
        .context("serializing keymap")
    }

    pub(super) fn is_modal(&self) -> bool {
        self.modal.is_some()
    }

    pub(super) fn proposal_label(&self, id: CommandId) -> Option<String> {
        use super::registry::Mode::Normal;
        let scope = if matches!(id, CommandId::ProposalRefresh | CommandId::ProposalReview) {
            KeyScope::ProposalList
        } else {
            KeyScope::ProposalDetail
        };
        self.command_label(Normal, scope, id)
    }

    pub(super) fn proposal_space_label(&self) -> Option<String> {
        self.command_label(
            super::registry::Mode::Normal,
            KeyScope::Space,
            CommandId::ProposalOpen,
        )
    }

    pub(super) fn proposal_command_label(&self, detail: bool) -> String {
        self.command_label(
            super::registry::Mode::Normal,
            if detail {
                KeyScope::ProposalDetail
            } else {
                KeyScope::ProposalList
            },
            CommandId::Prompt,
        )
        .unwrap_or_default()
    }

    fn canonical_char(&self, character: char, views_menu: bool) -> Option<char> {
        bindings(views_menu)
            .iter()
            .find_map(|&(action, canonical, _)| {
                (self.keys[&action] == character).then_some(canonical)
            })
    }

    pub(super) fn resolves_in_space(&self, canonical: char) -> Option<char> {
        if let Some(&(action, _, _)) = MAIN_BINDINGS
            .iter()
            .find(|&&(_, default, _)| default == canonical)
        {
            return Some(self.keys[&action]);
        }
        self.canonical_char(canonical, false)
            .is_none()
            .then_some(canonical)
    }

    pub(super) fn normalize(&self, key: KeyEvent, views_menu: bool) -> KeyEvent {
        let KeyCode::Char(character) = key.code else {
            return key;
        };
        KeyEvent {
            code: KeyCode::Char(
                self.canonical_char(character, views_menu)
                    .unwrap_or(character),
            ),
            ..key
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn workspace() -> (TempDir, WorkspacePaths) {
        let dir = TempDir::new().unwrap();
        let paths = WorkspacePaths::from_home(dir.path().to_owned());
        paths.initialize().unwrap();
        (dir, paths)
    }

    #[test]
    fn loads_partial_bindings_and_keeps_defaults() {
        let (_dir, paths) = workspace();
        fs::write(
            paths.keymap_path(),
            "[keys]\nquit = '0'\nview_month = '1'\n",
        )
        .unwrap();
        let keymap = Keymap::load_config(&paths).unwrap();

        assert_eq!(
            keymap
                .normalize(KeyEvent::from(KeyCode::Char('0')), false)
                .code,
            KeyCode::Char('q')
        );
        assert_eq!(
            keymap
                .normalize(KeyEvent::from(KeyCode::Char('1')), true)
                .code,
            KeyCode::Char('m')
        );
        assert_eq!(
            keymap
                .normalize(KeyEvent::from(KeyCode::Char('w')), true)
                .code,
            KeyCode::Char('w')
        );
    }

    #[test]
    fn rejects_unknown_actions_and_multi_character_bindings() {
        let (_dir, paths) = workspace();
        for contents in [
            "[keys]\nunknown = 'x'\n",
            "[keys]\nquit = 'xx'\n",
            "[keys]\nquit = ''\n",
            "[keys]\nquit = \"\\n\"\n",
        ] {
            fs::write(paths.keymap_path(), contents).unwrap();
            assert!(Keymap::load_config(&paths).is_err(), "{contents:?}");
        }
    }

    #[test]
    fn unicode_shortcut_uses_the_same_format_when_saved_and_loaded() -> Result<()> {
        let (_dir, paths) = workspace();
        let snapshot = Keymap::read_snapshot(&paths)?;
        let mut draft = snapshot.value().unwrap().clone();
        draft.set_shortcut(0, Some('退'));

        assert!(snapshot.save(&paths, &draft, Keymap::to_config)?);
        assert!(fs::read_to_string(paths.keymap_path())?.contains("quit = \"退\""));
        assert_eq!(Keymap::load_config(&paths)?, draft);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_symlinked_keymap() {
        use std::os::unix::fs::symlink;

        let (dir, paths) = workspace();
        let target = dir.path().join("outside.toml");
        fs::write(&target, "[keys]\nquit = '0'\n").unwrap();
        symlink(target, paths.keymap_path()).unwrap();

        assert!(Keymap::load_config(&paths).is_err());
    }

    #[test]
    fn rejects_collisions_within_the_same_input_context() {
        let (_dir, paths) = workspace();
        fs::write(paths.keymap_path(), "[keys]\nquit = '0'\nreload = '0'\n").unwrap();

        assert!(
            Keymap::load_config(&paths)
                .unwrap_err()
                .to_string()
                .contains("assigned")
        );
    }

    #[test]
    fn rejects_bindings_that_hide_graph_operations() {
        let (_dir, paths) = workspace();
        for (action, key) in [("move_left", 'x'), ("select", 'a'), ("quit", 'd')] {
            fs::write(paths.keymap_path(), format!("[keys]\n{action} = '{key}'\n")).unwrap();
            assert!(
                Keymap::load_config(&paths)
                    .unwrap_err()
                    .to_string()
                    .contains("Graph")
            );
        }
    }

    #[test]
    fn modal_keymap_supports_sequences_swaps_unicode_and_context_overrides() -> Result<()> {
        use super::super::{View, registry::Mode};

        let keymap = Keymap::from_test_config(
            r#"
palette = true

[keys.normal]
q = "workspace.reload"
r = "app.quit"
"z w" = "view.week"
"z d" = "view.day"
"帮" = "help.open"

[keys.normal.space]
o = "menu.views"

[keys.normal.outline]
C = "work.complete"

[keys.select.month]
"z w" = "view.agenda"
"#,
        );
        assert!(keymap.is_modal());
        assert!(keymap.palette);

        // Swapped commands in Normal/month.
        assert!(matches!(
            keymap.resolve(
                Mode::Normal,
                KeyScope::View(View::Month),
                &[KeyCode::Char('q')]
            ),
            Resolution::Match(CommandId::Reload)
        ));
        assert!(matches!(
            keymap.resolve(
                Mode::Normal,
                KeyScope::View(View::Month),
                &[KeyCode::Char('r')]
            ),
            Resolution::Match(CommandId::Quit)
        ));

        // Multi-key prefix pending + exact match + Select/month context override.
        match keymap.resolve(
            Mode::Normal,
            KeyScope::View(View::Month),
            &[KeyCode::Char('z')],
        ) {
            Resolution::Pending(next) => {
                assert!(next.iter().any(|item| item == "w week"), "{next:?}");
                assert!(next.iter().any(|item| item == "d day"), "{next:?}");
            }
            _ => panic!("expected pending prefix for 'z'"),
        }
        assert!(matches!(
            keymap.resolve(
                Mode::Normal,
                KeyScope::View(View::Month),
                &[KeyCode::Char('z'), KeyCode::Char('w')],
            ),
            Resolution::Match(CommandId::ViewWeek)
        ));
        assert!(matches!(
            keymap.resolve(
                Mode::Select,
                KeyScope::View(View::Month),
                &[KeyCode::Char('z'), KeyCode::Char('w')],
            ),
            Resolution::Match(CommandId::ViewAgenda)
        ));
        // Select in Week still inherits Normal's `z w` -> Week.
        assert!(matches!(
            keymap.resolve(
                Mode::Select,
                KeyScope::View(View::Week),
                &[KeyCode::Char('z'), KeyCode::Char('w')],
            ),
            Resolution::Match(CommandId::ViewWeek)
        ));

        // Unicode key, Space override, and Outline override.
        assert!(matches!(
            keymap.resolve(
                Mode::Normal,
                KeyScope::View(View::Month),
                &[KeyCode::Char('帮')]
            ),
            Resolution::Match(CommandId::Help)
        ));
        assert!(matches!(
            keymap.resolve(Mode::Normal, KeyScope::Space, &[KeyCode::Char('o')]),
            Resolution::Match(CommandId::MenuViews)
        ));
        assert!(matches!(
            keymap.resolve(
                Mode::Normal,
                KeyScope::View(View::Outline),
                &[KeyCode::Char('C')]
            ),
            Resolution::Match(CommandId::WorkComplete)
        ));
        // Modal keymap refuses destructive legacy serialization.
        assert!(keymap.to_config().is_err());
        Ok(())
    }

    #[test]
    fn modal_keymap_reports_prefix_reserved_duplicate_and_mode_diagnostics() {
        let (_dir, paths) = workspace();
        let cases = [
            (
                "[keys.normal]\nz = \"view.week\"\n\"z d\" = \"view.day\"\n",
                "Keymap prefix conflict",
            ),
            (
                "[keys.normal]\n\"q w\" = \"view.week\"\n",
                "Keymap prefix conflict",
            ),
            (
                "[keys.normal]\n\"g w\" = \"view.week\"\n",
                "is reserved in Normal/day",
            ),
            ("[keys.normal]\nEsc = \"app.quit\"\n", "is reserved"),
            ("[keys.normal]\nF5 = \"help.open\"\n", "is reserved"),
            (
                "[keys.normal]\nz = \"view.week\"\nx = \"view.week\"\n",
                "Duplicate key or command",
            ),
            (
                "[keys.insert]\na = \"app.quit\"\n",
                "owned by the text input component",
            ),
            (
                "[keys.command]\na = \"app.quit\"\n",
                "owned by the text input component",
            ),
            ("[keys.unknown]\na = \"app.quit\"\n", "Unknown keymap mode"),
            (
                "[keys.normal.bogus]\na = \"app.quit\"\n",
                "Unknown keymap context",
            ),
            (
                "[keys.normal]\nz = \"no.such.command\"\n",
                "Unknown command",
            ),
            (
                "[keys.normal.month]\nz = \"proposal.approve\"\n",
                "is unavailable in Normal/month",
            ),
            (
                "[keys.normal]\n\"\" = \"view.week\"\n",
                "one to eight whitespace-separated strokes",
            ),
            (
                "[keys.normal]\n\"a b c d e f g h i\" = \"view.week\"\n",
                "one to eight whitespace-separated strokes",
            ),
        ];
        for (contents, expected) in cases {
            fs::write(paths.keymap_path(), contents).unwrap();
            let err = format!("{:#}", Keymap::load_config(&paths).unwrap_err());
            assert!(
                err.contains(expected),
                "expected {expected:?} in error {err:?} for:\n{contents}"
            );
        }
    }

    #[test]
    fn legacy_palette_opt_out_and_modal_workflow_confirmation_key_stay_safe() -> Result<()> {
        let (_dir, paths) = workspace();
        fs::write(paths.keymap_path(), "palette = false\n[keys]\nquit = 'Q'\n")?;
        let snapshot = Keymap::read_snapshot(&paths)?;
        let loaded = snapshot.value().unwrap().clone();
        assert!(!loaded.is_modal());
        assert!(!loaded.palette);
        let serialized = loaded.to_config()?;
        assert!(serialized.contains("palette = false"), "{serialized}");
        assert!(serialized.contains("quit = \"Q\""), "{serialized}");

        let modal_with_y = Keymap::from_test_config("[keys.normal]\ny = \"view.week\"\n");
        assert_eq!(modal_with_y.workflow_confirmation_key(), KeyCode::Enter);
        let modal_without_y = Keymap::from_test_config("[keys.normal]\n\"z w\" = \"view.week\"\n");
        assert_eq!(
            modal_without_y.workflow_confirmation_key(),
            KeyCode::Char('y')
        );
        Ok(())
    }
}
