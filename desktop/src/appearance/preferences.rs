//! Local to this desktop account. Never part of a Vault or a conversation.
use super::Appearance;
use anyhow::{Result, ensure};
use clap::ValueEnum as _;
use mcbtodo_client::model::WorkspacePaths;
use std::{cell::RefCell, io};
pub(crate) mod layers;

const FILE: &str = "desktop-preferences";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Preferences {
    pub(super) appearance: Appearance,
    pub ctrl_enter: bool,
    pub expand_tools: bool,
    pub show_context: bool,
}

impl Preferences {
    fn encode(self) -> String {
        format!(
            "appearance={}\nctrl_enter={}\nexpand_tools={}\nshow_context={}\n",
            self.appearance.to_possible_value().unwrap().get_name(),
            self.ctrl_enter,
            self.expand_tools,
            self.show_context,
        )
    }

    fn decode(text: &str) -> Option<Self> {
        let mut lines = text.lines();
        let mut next = |field: &str| lines.next()?.strip_prefix(field);
        let value = Self {
            appearance: Appearance::from_str(next("appearance=")?, false).ok()?,
            ctrl_enter: next("ctrl_enter=")?.parse().ok()?,
            expand_tools: next("expand_tools=")?.parse().ok()?,
            show_context: next("show_context=")?.parse().ok()?,
        };
        lines.next().is_none().then_some(value)
    }

    fn read(paths: &WorkspacePaths) -> Result<Option<String>> {
        match paths.read_state_file(&paths.state_dir().join(FILE)) {
            Ok(text) => Ok(Some(text)),
            Err(error)
                if error
                    .downcast_ref::<io::Error>()
                    .is_some_and(|e| e.kind() == io::ErrorKind::NotFound) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}

// GPUI renders every window on the same thread. Update the shared snapshot
// only after the platform has atomically published the complete file.
struct Settings {
    paths: WorkspacePaths,
    value: Preferences,
    raw: Option<String>,
    error: Option<String>,
}

impl Settings {
    fn save(&mut self, value: Preferences) -> Result<()> {
        let encoded = value.encode();
        ensure!(
            self.raw
                .as_ref()
                .is_none_or(|s| Preferences::decode(s).is_some()),
            "桌面设置格式不正确"
        );
        self.paths.compare_write_state(
            &self.paths.state_dir().join(FILE),
            self.raw.as_deref(),
            encoded.as_bytes(),
        )?;
        self.raw = Some(encoded);
        self.value = value;
        Ok(())
    }
}

thread_local! {
    static SETTINGS: RefCell<Option<Settings>> = const { RefCell::new(None) };
}

pub(super) fn load(paths: &WorkspacePaths) {
    let (raw, value, error) = match Preferences::read(paths) {
        Ok(None) => (None, Preferences::default(), None),
        Ok(Some(text)) => match Preferences::decode(&text) {
            Some(value) => (Some(text), value, None),
            None => (
                Some(text),
                Preferences::default(),
                Some("桌面设置格式不正确，暂用默认设置。".into()),
            ),
        },
        Err(error) => (
            None,
            Preferences::default(),
            Some(format!("无法读取 {FILE}，暂用默认设置。{error}")),
        ),
    };
    SETTINGS.replace(Some(Settings {
        paths: paths.clone(),
        value,
        raw,
        error,
    }));
}

pub(super) fn reload() {
    if let Some(paths) = SETTINGS.with_borrow(|s| s.as_ref().map(|s| s.paths.clone())) {
        load(&paths);
    }
}

pub(crate) fn preferences() -> Preferences {
    SETTINGS.with_borrow(|s| s.as_ref().map(|s| s.value).unwrap_or_default())
}

pub(crate) fn preferences_error() -> Option<String> {
    SETTINGS.with_borrow(|s| s.as_ref()?.error.clone())
}

pub(crate) fn save_preferences(value: Preferences) -> Result<(), String> {
    SETTINGS.with_borrow_mut(|s| {
        let settings = s.as_mut().ok_or("尚未读取桌面设置")?;
        let result = settings
            .save(value)
            .map_err(|error| format!("未保存 {FILE}。{error}"));
        settings.error = result.as_ref().err().cloned();
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcbtodo_client::model::Id;

    fn temporary_home() -> WorkspacePaths {
        let home = std::env::temp_dir().join(format!("desktop-{}", Id::new_v4()));
        std::fs::create_dir(&home).unwrap();
        WorkspacePaths::from_home(home)
    }

    #[test]
    fn temporary_appearance_does_not_leak_into_chat_preferences() {
        let paths = temporary_home();
        Appearance::initialize(&paths, None);
        assert_eq!(preferences(), Preferences::default());
        assert_eq!(preferences_error(), None);
        assert!(!paths.data_dir().exists());
        let mut settings = Preferences {
            appearance: Appearance::Dark,
            ..Preferences::default()
        };
        save_preferences(settings).unwrap();
        Appearance::initialize(&paths, Some(Appearance::System));
        assert_eq!(Appearance::preference(), Appearance::System);
        settings.ctrl_enter = true;
        settings.expand_tools = true;
        settings.show_context = true;
        save_preferences(settings).unwrap();
        assert_eq!(Appearance::preference(), Appearance::System);
        Appearance::initialize(&paths, None);
        assert_eq!(Appearance::preference(), Appearance::Dark);
        assert_eq!(preferences(), settings);
        assert!(!paths.vault_root().exists());
        std::fs::remove_dir_all(paths.home_dir()).unwrap();
    }

    #[test]
    fn invalid_or_externally_changed_state_is_not_replaced() {
        let paths = temporary_home();
        let file = paths.state_dir().join(FILE);
        paths.write_state_file(&file, b"appearance=dark\n").unwrap();
        Appearance::initialize(&paths, None);
        assert_eq!(preferences(), Preferences::default());
        assert!(preferences_error().is_some());
        let settings = Preferences {
            ctrl_enter: true,
            ..Preferences::default()
        };
        assert!(save_preferences(settings).is_err());
        assert_eq!(paths.read_state_file(&file).unwrap(), "appearance=dark\n");
        assert_eq!(preferences(), Preferences::default());
        paths
            .write_state_file(&file, settings.encode().as_bytes())
            .unwrap();
        assert!(save_preferences(Preferences::default()).is_err());
        reload();
        assert_eq!(preferences(), settings);
        assert_eq!(preferences_error(), None);
        std::fs::remove_dir_all(paths.home_dir()).unwrap();
    }
}
