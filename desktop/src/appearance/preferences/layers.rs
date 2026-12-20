//! Presentation choices only. A value at a narrower scope overrides just
//! that field. No credential, authority or route is a presentation choice.
use super::{Preferences, SETTINGS};
use anyhow::{Context as _, Result, ensure};
use mcbtodo_client::{
    desk::Desk,
    model::{Id, WorkspacePaths},
};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, io, path::PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Level {
    #[default]
    Device,
    User,
    Vault,
    Scope,
    Conversation,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Self::Device => "设备",
            Self::User => "用户",
            Self::Vault => "工作区",
            Self::Scope => "范围",
            Self::Conversation => "此会话",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OptionKey {
    Send,
    Tools,
    Context,
}

impl OptionKey {
    pub fn field(self, preferences: &mut Preferences) -> &mut bool {
        match self {
            Self::Send => &mut preferences.ctrl_enter,
            Self::Tools => &mut preferences.expand_tools,
            Self::Context => &mut preferences.show_context,
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Overrides {
    ctrl_enter: Option<bool>,
    expand_tools: Option<bool>,
    show_context: Option<bool>,
}

impl Overrides {
    fn field(&mut self, option: OptionKey) -> &mut Option<bool> {
        match option {
            OptionKey::Send => &mut self.ctrl_enter,
            OptionKey::Tools => &mut self.expand_tools,
            OptionKey::Context => &mut self.show_context,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    root: Id,
    epoch: Id,
    user: Id,
    scope: Id,
    chat: Id,
}

impl Identity {
    fn from_desk(desk: &Desk) -> Self {
        let cursor = &desk.view.cursor;
        Self {
            root: cursor.root,
            epoch: cursor.epoch,
            user: desk.user_id(),
            scope: desk.scope,
            chat: desk.conversation_id(),
        }
    }
    // A User is minted by a root. Its presentation preferences can follow
    // that User across a restore, never a display name or another root.
    fn path(&self, paths: &WorkspacePaths, level: Level, scope: Id) -> PathBuf {
        let name = match level {
            Level::Device => unreachable!("device defaults are stored with the theme"),
            Level::User => format!("user-{}-{}", self.root, self.user),
            Level::Vault => format!("vault-{}-{}-{}", self.root, self.epoch, self.user),
            Level::Scope => format!("scope-{}-{}-{}-{scope}", self.root, self.epoch, self.user),
            Level::Conversation => format!(
                "chat-{}-{}-{}-{scope}-{}",
                self.root, self.epoch, self.user, self.chat
            ),
        };
        paths.state_dir().join(format!("prefs-{name}.json"))
    }
}

struct Layer {
    level: Level,
    path: PathBuf,
    label: String,
    raw: Option<String>,
    patch: Overrides,
}
impl Layer {
    fn read(paths: &WorkspacePaths, level: Level, path: PathBuf, label: String) -> Result<Self> {
        let raw = match paths.read_state_file(&path) {
            Ok(s) => Some(s),
            Err(e)
                if e.downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                None
            }
            Err(e) => return Err(e),
        };
        let patch = raw
            .as_deref()
            .map(serde_json::from_str)
            .transpose()
            .with_context(|| format!("{label}的会话设置无法读取"))?
            .unwrap_or_default();
        Ok(Self {
            level,
            path,
            label,
            raw,
            patch,
        })
    }
    fn write(&mut self, paths: &WorkspacePaths, key: OptionKey, value: Option<bool>) -> Result<()> {
        let mut patch = self.patch;
        *patch.field(key) = value;
        if patch == self.patch {
            return Ok(());
        }
        let raw = serde_json::to_string(&patch)?;
        paths.compare_write_state(&self.path, self.raw.as_deref(), raw.as_bytes())?;
        self.raw = Some(raw);
        self.patch = patch;
        Ok(())
    }
}

thread_local! { static REVISION: Cell<u64> = const { Cell::new(0) }; }

#[derive(Default)]
pub(crate) struct ChatPreferences {
    key: Option<Identity>,
    revision: u64,
    layers: Vec<Layer>,
    pub error: Option<String>,
}

impl ChatPreferences {
    fn load(desk: &Desk, id: Identity, paths: &WorkspacePaths) -> Result<Vec<Layer>> {
        let mut layers = Vec::new();
        let mut add = |level: Level, scope, name| -> Result<()> {
            layers.push(Layer::read(
                paths,
                level,
                id.path(paths, level, scope),
                name,
            )?);
            Ok(())
        };
        add(Level::User, id.scope, "用户".to_owned())?;
        add(Level::Vault, id.scope, "工作区".to_owned())?;
        // Traverse containment only. Cross-scope references and collection
        // membership cannot import preferences from an unrelated branch.
        let mut path = Vec::new();
        let mut at = Some(id.scope);
        while let Some(scope) = desk.scopes.iter().find(|s| Some(s.id) == at) {
            ensure!(path.len() < desk.scopes.len(), "工作范围存在循环");
            path.push(scope);
            at = scope.home;
        }
        for scope in path.into_iter().rev().filter(|s| s.id != id.scope) {
            add(Level::Scope, scope.id, format!("上级范围 · {}", scope.name))?;
        }
        add(Level::Scope, id.scope, "当前范围".to_owned())?;
        add(Level::Conversation, id.scope, "此会话".to_owned())?;
        Ok(layers)
    }
    pub fn sync(&mut self, desk: &Desk) -> Preferences {
        let key = Identity::from_desk(desk);
        let revision = REVISION.get();
        if self.key != Some(key) || self.revision != revision {
            self.key = Some(key);
            self.revision = revision;
            self.layers.clear();
            self.error = None;
            if !key.user.is_nil() {
                SETTINGS.with_borrow(|s| {
                    if let Some(settings) = s {
                        match Self::load(desk, key, &settings.paths) {
                            Ok(rows) => self.layers = rows,
                            Err(e) => {
                                self.error = Some(format!("{e}。暂用设备偏好，原文件保持不变。"))
                            }
                        }
                    }
                });
            }
        }
        self.resolve(Level::Conversation).0
    }
    pub fn reload(&mut self) {
        self.key = None;
    }
    fn through(&self, level: Level) -> &[Layer] {
        self.layers
            .iter()
            .rposition(|l| l.level == level)
            .map_or(&[], |i| &self.layers[..=i])
    }
    pub fn resolve(&self, level: Level) -> (Preferences, [&str; 3]) {
        let mut prefs = super::preferences();
        let mut sources = ["设备"; 3];
        for layer in self.through(level) {
            for (i, key) in [OptionKey::Send, OptionKey::Tools, OptionKey::Context]
                .into_iter()
                .enumerate()
            {
                let mut patch = layer.patch;
                if let Some(value) = *patch.field(key) {
                    *key.field(&mut prefs) = value;
                    sources[i] = &layer.label;
                }
            }
        }
        (prefs, sources)
    }
    pub fn overrides(&self, level: Level, key: OptionKey) -> bool {
        self.through(level).last().is_some_and(|layer| {
            let mut patch = layer.patch;
            patch.field(key).is_some()
        })
    }
    pub fn change(&mut self, desk: &Desk, level: Level, key: OptionKey, value: Option<bool>) {
        let result = self.save(desk, level, key, value);
        self.error = result.err().map(|e| format!("未保存。{e}"));
        if self.error.is_none() {
            REVISION.set(REVISION.get().wrapping_add(1));
        }
    }
    fn save(
        &mut self,
        desk: &Desk,
        level: Level,
        key: OptionKey,
        value: Option<bool>,
    ) -> Result<()> {
        ensure!(
            self.key == Some(Identity::from_desk(desk)),
            "工作环境已改变，请重新打开设置"
        );
        if level == Level::Device {
            ensure!(desk.is_owner(), "请在个人层级修改偏好");
            let mut prefs = super::preferences();
            *key.field(&mut prefs) = value.context("设备设置需要明确选择")?;
            return super::save_preferences(prefs).map_err(anyhow::Error::msg);
        }
        let layer = self
            .layers
            .iter_mut()
            .rev()
            .find(|l| l.level == level)
            .context("无法识别设置范围")?;
        SETTINGS.with_borrow(|s| {
            let paths = &s.as_ref().context("桌面设置未初始化")?.paths;
            layer.write(paths, key, value)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_client::model::workspace::{Cursor, Scope, View};

    fn fixture() -> (WorkspacePaths, Desk, Identity) {
        let home = std::env::temp_dir().join(format!("desktop-layers-{}", Id::new_v4()));
        std::fs::create_dir(&home).unwrap();
        let paths = WorkspacePaths::from_home(home);
        super::super::load(&paths);
        let root = Id::from_u128(1);
        let view = View {
            cursor: Cursor {
                root,
                epoch: Id::new_v4(),
                seq: 3,
                digest: String::new(),
            },
            date: "2026-12-19".parse().unwrap(),
            timezone: "UTC".into(),
            rows: vec![],
        };
        let mut desk = Desk::from_view("socket".into(), "vault".into(), chrono_tz::UTC, None, view);
        desk.scopes = [
            (1, None, "根"),
            (2, Some(1), "策划"),
            (3, Some(2), "评审"),
            (4, Some(1), "开发"),
        ]
        .into_iter()
        .map(|(n, parent, name)| Scope {
            id: Id::from_u128(n),
            home: parent.map(Id::from_u128),
            name: name.into(),
            rev: 1,
            project: None,
        })
        .collect();
        let id = Identity {
            user: Id::new_v4(),
            scope: Id::from_u128(3),
            chat: Id::new_v4(),
            ..Identity::from_desk(&desk)
        };
        (paths, desk, id)
    }

    fn snapshot(paths: &WorkspacePaths, desk: &Desk, id: Identity) -> ChatPreferences {
        ChatPreferences {
            layers: ChatPreferences::load(desk, id, paths).unwrap(),
            ..Default::default()
        }
    }

    #[test]
    fn nearest_explicit_value_wins_per_key_and_reset_reveals_the_parent() {
        let (paths, mut desk, id) = fixture();
        let mut prefs = snapshot(&paths, &desk, id);
        let [user, vault, root, parent, scope, chat] = prefs.layers.as_mut_slice() else {
            panic!("missing level")
        };
        user.write(&paths, OptionKey::Context, Some(true)).unwrap();
        vault.write(&paths, OptionKey::Send, Some(true)).unwrap();
        root.write(&paths, OptionKey::Tools, Some(false)).unwrap();
        parent.write(&paths, OptionKey::Tools, Some(true)).unwrap();
        scope.write(&paths, OptionKey::Send, Some(false)).unwrap();
        chat.write(&paths, OptionKey::Tools, Some(false)).unwrap();
        let (p, src) = prefs.resolve(Level::Conversation);
        assert_eq!(src, ["当前范围", "此会话", "用户"]);
        assert!(!p.ctrl_enter && !p.expand_tools && p.show_context);
        assert!(prefs.resolve(Level::Scope).0.expand_tools);
        prefs
            .layers
            .last_mut()
            .unwrap()
            .write(&paths, OptionKey::Tools, None)
            .unwrap();
        let reloaded = snapshot(&paths, &desk, id);
        assert_eq!(
            reloaded.resolve(Level::Conversation).1,
            ["当前范围", "上级范围 · 策划", "用户"]
        );
        desk.scopes[2].home = Some(Id::from_u128(4));
        let moved = snapshot(&paths, &desk, id);
        assert_eq!(
            moved.resolve(Level::Conversation).1,
            ["当前范围", "上级范围 · 根", "用户"]
        );
        assert!(!moved.resolve(Level::Conversation).0.expand_tools);
        desk.scopes[3].home = Some(id.scope);
        assert!(ChatPreferences::load(&desk, id, &paths).is_err());
        std::fs::remove_dir_all(paths.home_dir()).unwrap();
    }

    #[test]
    fn session_user_and_epoch_boundaries_do_not_import_other_choices() {
        let (paths, desk, id) = fixture();
        let mut prefs = snapshot(&paths, &desk, id);
        for (i, k) in [
            (0, OptionKey::Context),
            (1, OptionKey::Send),
            (5, OptionKey::Tools),
        ] {
            prefs.layers[i].write(&paths, k, Some(true)).unwrap();
        }
        let check = |id, expected| {
            let prefs = snapshot(&paths, &desk, id);
            assert_eq!(prefs.resolve(Level::Conversation).1, expected);
        };
        check(id, ["工作区", "此会话", "用户"]);
        check(
            Identity {
                chat: Id::new_v4(),
                ..id
            },
            ["工作区", "设备", "用户"],
        );
        check(
            Identity {
                scope: Id::from_u128(4),
                ..id
            },
            ["工作区", "设备", "用户"],
        );
        check(
            Identity {
                epoch: Id::new_v4(),
                ..id
            },
            ["设备", "设备", "用户"],
        );
        check(
            Identity {
                user: Id::new_v4(),
                ..id
            },
            ["设备"; 3],
        );
        check(
            Identity {
                root: Id::new_v4(),
                ..id
            },
            ["设备"; 3],
        );
        std::fs::remove_dir_all(paths.home_dir()).unwrap();
    }

    #[test]
    fn stale_and_broken_layers_cannot_be_silently_overwritten() {
        let (paths, desk, id) = fixture();
        let mut a = snapshot(&paths, &desk, id);
        let mut b = snapshot(&paths, &desk, id);
        let file = &a.layers[0].path.clone();
        a.layers[0]
            .write(&paths, OptionKey::Tools, Some(true))
            .unwrap();
        assert!(
            b.layers[0]
                .write(&paths, OptionKey::Send, Some(true))
                .is_err()
        );
        assert!(!b.overrides(Level::User, OptionKey::Send));
        assert!(
            snapshot(&paths, &desk, id)
                .resolve(Level::User)
                .0
                .expand_tools
        );
        paths.write_state_file(file, b"{").unwrap();
        assert!(ChatPreferences::load(&desk, id, &paths).is_err());
        assert!(a.layers[0].write(&paths, OptionKey::Tools, None).is_err());
        assert_eq!(paths.read_state_file(file).unwrap(), "{");
        std::fs::remove_dir_all(paths.home_dir()).unwrap();
    }
}
