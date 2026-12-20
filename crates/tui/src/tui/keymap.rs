use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result};
use crossterm::event::KeyCode;
use mcbtodo_client::preferences::terminal::KeymapSnapshot;
use mcbtodo_platform::WorkspacePaths;
use serde::{Deserialize, Serialize};

mod modal;
pub(super) use modal::{
    Bindings, KeyScope, Resolution, Sequence, entry_label, parse_sequence, sequence_label,
};

use super::{
    View,
    registry::{CommandId, Mode},
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    keys: BTreeMap<String, toml::Value>,
    #[serde(default = "palette_default", skip_serializing_if = "is_enabled")]
    palette: bool,
}

fn is_enabled(enabled: &bool) -> bool {
    *enabled
}

const fn palette_default() -> bool {
    true
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct Keymap {
    pub(super) bindings: Bindings,
    effective: BTreeMap<(Mode, KeyScope), modal::Map>,
    pub(super) palette: bool,
}

impl Default for Keymap {
    fn default() -> Self {
        Bindings::default()
            .compile(true)
            .expect("valid built-in shortcuts")
    }
}

pub(super) struct Labels<'a> {
    keys: &'a Keymap,
    mode: Mode,
    scope: KeyScope,
}

impl Labels<'_> {
    pub(super) fn sequence(&self, id: CommandId) -> Option<&[KeyCode]> {
        self.keys.command_sequence(self.mode, self.scope, id)
    }

    pub(super) fn label(&self, id: CommandId) -> String {
        self.keys
            .command_label(self.mode, self.scope, id)
            .unwrap_or_else(|| "—".into())
    }

    pub(super) fn vertical_label(&self) -> String {
        join_labels(&[self.label(CommandId::Down), self.label(CommandId::Up)])
    }

    pub(super) fn horizontal_label(&self) -> String {
        join_labels(&[self.label(CommandId::Left), self.label(CommandId::Right)])
    }
}

/// Compact single characters (jk) but keep sequence boundaries (z j/F8).
pub(super) fn join_labels(labels: &[String]) -> String {
    if labels.iter().all(|label| label.chars().count() == 1) {
        labels.concat()
    } else {
        labels.join("/")
    }
}

impl Keymap {
    pub(super) fn labels(&self, mode: Mode, scope: KeyScope) -> Labels<'_> {
        Labels {
            keys: self,
            mode,
            scope,
        }
    }

    pub(super) fn workflow_confirmation_key(&self) -> KeyCode {
        match self.resolve(
            Mode::Normal,
            KeyScope::View(View::Workflow),
            &[KeyCode::Char('y')],
        ) {
            Resolution::Miss => KeyCode::Char('y'),
            _ => KeyCode::Enter,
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
        Bindings::parse(file.keys)?.compile(file.palette)
    }

    pub(super) fn to_config(&self) -> Result<String> {
        toml::to_string(&File {
            keys: self.bindings.tables(),
            palette: self.palette,
        })
        .context("serializing keymap")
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
        let keymap = Keymap::from_test_config(
            "[keys.normal]\n0 = 'app.quit'\n[keys.normal.views]\n1 = 'view.month'\n",
        );
        let mode = Mode::Normal;
        let main = KeyScope::View(View::Month);
        assert!(matches!(
            keymap.resolve(mode, main, &[KeyCode::Char('0')]),
            Resolution::Match(CommandId::Quit)
        ));
        assert!(matches!(
            keymap.resolve(mode, main, &[KeyCode::Char('q')]),
            Resolution::Miss
        ));
        assert!(matches!(
            keymap.resolve(mode, KeyScope::Views, &[KeyCode::Char('1')]),
            Resolution::Match(CommandId::ViewMonth)
        ));
        assert!(matches!(
            keymap.resolve(mode, KeyScope::Views, &[KeyCode::Char('w')]),
            Resolution::Match(CommandId::ViewWeek)
        ));
    }

    #[test]
    fn rejects_flat_and_mixed_tables_without_rewriting_the_file() {
        let (_dir, paths) = workspace();
        for contents in [
            "[keys]\nquit = 'Q'\n",
            "[keys]\nquit = 'Q'\n[keys.select]\nR = 'workspace.reload'\n",
        ] {
            fs::write(paths.keymap_path(), contents).unwrap();
            let error = Keymap::load_config(&paths).unwrap_err();
            assert!(format!("{error:#}").contains("[keys.normal]"));
            assert_eq!(fs::read_to_string(paths.keymap_path()).unwrap(), contents);
        }
    }

    #[test]
    fn unicode_shortcut_uses_the_same_format_when_saved_and_loaded() -> Result<()> {
        let (_dir, paths) = workspace();
        let snapshot = Keymap::read_snapshot(&paths)?;
        let mut draft = snapshot.value().unwrap().bindings.clone();
        draft.set(
            Mode::Normal,
            KeyScope::Main,
            CommandId::Quit,
            Some(vec![KeyCode::Char('退')]),
        );
        let draft = draft.compile(true)?;
        assert!(snapshot.save(&paths, &draft, Keymap::to_config)?);
        assert!(fs::read_to_string(paths.keymap_path())?.contains("\"退\" = \"app.quit\""));
        assert_eq!(Keymap::load_config(&paths)?, draft);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_a_symlinked_keymap() {
        use std::os::unix::fs::symlink;

        let (dir, paths) = workspace();
        let target = dir.path().join("outside.toml");
        fs::write(&target, "[keys.normal]\n'0' = 'app.quit'\n").unwrap();
        symlink(target, paths.keymap_path()).unwrap();

        assert!(Keymap::load_config(&paths).is_err());
    }

    #[test]
    fn rejects_collisions_within_the_same_input_context() {
        let (_dir, paths) = workspace();
        fs::write(
            paths.keymap_path(),
            "[keys.normal]\nSpace = 'app.quit'\nspace = 'workspace.reload'\n",
        )
        .unwrap();

        assert!(format!("{:#}", Keymap::load_config(&paths).unwrap_err()).contains("Duplicate"));
    }

    #[test]
    fn rejects_bindings_that_hide_graph_operations() {
        let (_dir, paths) = workspace();
        for (action, key) in [
            ("navigation.left", 'x'),
            ("mode.select", 'a'),
            ("app.quit", 'd'),
        ] {
            fs::write(
                paths.keymap_path(),
                format!("[keys.normal]\n{key} = '{action}'\n"),
            )
            .unwrap();
            assert!(
                Keymap::load_config(&paths)
                    .unwrap_err()
                    .to_string()
                    .contains("graph")
            );
        }
    }

    #[test]
    fn modal_keymap_supports_sequences_swaps_unicode_and_context_overrides() -> Result<()> {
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
        assert_eq!(Keymap::from_test_config(&keymap.to_config()?), keymap);
        Ok(())
    }

    #[test]
    fn select_validates_only_reachable_views_and_menus() {
        for name in [
            "workflow",
            "outline",
            "timeline",
            "inbox",
            "tasks",
            "projects",
            "proposal-list",
            "proposal-detail",
            "work-query",
            "saved-views",
        ] {
            let table = format!("keys.select.{name}");
            let contents = format!("[{table}]\nQ = 'app.quit'\n");
            let error = Keymap::parse(&contents, Path::new("keymap.toml")).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("{table} is unreachable"))
            );
        }
        let keys = Keymap::from_test_config("[keys.select]\nw = 'app.quit'\n");
        assert!(matches!(
            keys.resolve(
                Mode::Select,
                KeyScope::View(View::Graph),
                &[KeyCode::Char('w')]
            ),
            Resolution::Match(CommandId::Quit)
        ));
        assert_eq!(
            keys.command_label(
                Mode::Select,
                KeyScope::View(View::Workflow),
                CommandId::Quit
            ),
            None
        );
        assert!(
            Keymap::parse("[keys.select]\ng = 'app.quit'\n", Path::new("keymap.toml"))
                .unwrap_err()
                .to_string()
                .contains("reserved in Select/day")
        );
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
    fn palette_opt_out_and_workflow_confirmation_key_stay_safe() -> Result<()> {
        let (_dir, paths) = workspace();
        fs::write(
            paths.keymap_path(),
            "palette = false\n[keys.normal]\n'Q' = 'app.quit'\n",
        )?;
        let snapshot = Keymap::read_snapshot(&paths)?;
        let loaded = snapshot.value().unwrap().clone();
        assert!(!loaded.palette);
        let serialized = loaded.to_config()?;
        assert!(serialized.contains("palette = false"), "{serialized}");
        assert!(serialized.contains("Q = \"app.quit\""), "{serialized}");

        let modal_with_y = Keymap::from_test_config("[keys.normal]\ny = \"view.week\"\n");
        assert_eq!(modal_with_y.workflow_confirmation_key(), KeyCode::Enter);
        let prefix =
            Keymap::from_test_config("[keys.normal.workflow]\n'y y' = 'navigation.down'\n");
        assert_eq!(prefix.workflow_confirmation_key(), KeyCode::Enter);
        let modal_without_y = Keymap::from_test_config("[keys.normal]\n\"z w\" = \"view.week\"\n");
        assert_eq!(
            modal_without_y.workflow_confirmation_key(),
            KeyCode::Char('y')
        );
        Ok(())
    }
}
