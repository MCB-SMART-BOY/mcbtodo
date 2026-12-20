//! Keep native input fields, overlays and hand-drawn content on the same palette.
//! GPUI updates and paints all windows on the application thread.
use gpui_kit::{
    App, Window,
    component::{Theme, ThemeMode},
};
use std::cell::Cell;

mod preferences;
pub(crate) use preferences::{
    Preferences, layers, preferences, preferences_error, save_preferences,
};

#[derive(Clone, Copy, Debug, Default, clap::ValueEnum, PartialEq)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

thread_local! {
    static OVERRIDE: Cell<Option<Appearance>> = const { Cell::new(None) };
    static CURRENT: Cell<&'static Colors> = const { Cell::new(&LIGHT) };
}

impl Appearance {
    /// Load once for all GPUI windows. A command-line override is not saved
    /// when changing unrelated preferences.
    pub fn initialize(paths: &mcbtodo_client::model::WorkspacePaths, appearance: Option<Self>) {
        preferences::load(paths);
        OVERRIDE.set(appearance);
    }

    pub(crate) fn reload(window: &mut Window, cx: &mut App) {
        let previous = Self::preference();
        preferences::reload();
        if Self::preference() != previous {
            sync(window, cx);
        }
    }

    pub(crate) fn preference() -> Self {
        OVERRIDE.get().unwrap_or_else(|| preferences().appearance)
    }

    pub(crate) fn choose(self, window: &mut Window, cx: &mut App) -> Result<(), String> {
        save_preferences(Preferences {
            appearance: self,
            ..preferences()
        })?;
        OVERRIDE.set(None);
        sync(window, cx);
        Ok(())
    }

    pub(crate) fn cycle(window: &mut Window, cx: &mut App) -> &'static str {
        let choice = if std::ptr::eq(colors(), &DARK) {
            Self::Light
        } else {
            Self::Dark
        };
        match choice.choose(window, cx) {
            Ok(()) => choice.name(),
            Err(_) => "未保存，请检查桌面设置",
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Light => "浅色",
            Self::Dark => "深色",
        }
    }
    pub(crate) fn menu(
        mut menu: gpui_kit::component::menu::PopupMenu,
    ) -> gpui_kit::component::menu::PopupMenu {
        use gpui_kit::component::menu::PopupMenuItem;
        for option in [Self::System, Self::Light, Self::Dark] {
            menu = menu.item(
                PopupMenuItem::new(option.name())
                    .checked(Self::preference() == option)
                    .on_click(move |_, w, cx| {
                        if let Err(message) = option.choose(w, cx) {
                            drop(w.prompt(
                                gpui_kit::PromptLevel::Warning,
                                "无法保存外观",
                                Some(&message),
                                &["知道了"],
                                cx,
                            ));
                        }
                    }),
            );
        }
        menu
    }
}

fn sync(window: &mut Window, cx: &mut App) {
    let mode = match Appearance::preference() {
        Appearance::Light => ThemeMode::Light,
        Appearance::Dark => ThemeMode::Dark,
        Appearance::System => window.appearance().into(),
    };
    CURRENT.set(if mode == ThemeMode::Dark {
        &DARK
    } else {
        &LIGHT
    });
    Theme::change(mode, Some(window), cx);
    cx.refresh_windows();
}

pub(crate) fn observe(window: &mut Window, cx: &mut App) {
    sync(window, cx);
    window.observe_window_appearance(sync).detach();
}

pub(crate) fn colors() -> &'static Colors {
    CURRENT.get()
}

pub(crate) struct Colors {
    pub bg: u32,
    pub panel: u32,
    pub card: u32,
    pub border: u32,
    pub text: u32,
    pub hover: u32,
    pub mint: u32,
    pub amber: u32,
    pub sky: u32,
    pub blue: u32,
    pub muted: u32,
    pub red: u32,
    pub select: u32,
    pub rule: u32,
    pub violet: u32,
    pub jade: u32,
    pub scrim: u32,
    pub blue_fill: u32,
    pub purple_fill: u32,
    pub green_fill: u32,
    pub amber_fill: u32,
    pub cyan_fill: u32,
    pub disabled: u32,
    pub edge: u32,
    pub subtle: u32,
}

pub(crate) static LIGHT: Colors = Colors {
    bg: 0xffffff,
    panel: 0xf5f6f8,
    card: 0xf0f2f5,
    border: 0xd9dde4,
    text: 0x191b21,
    hover: 0xeceff4,
    mint: 0x137443,
    amber: 0x995005,
    sky: 0x005bbb,
    blue: 0x005fc8,
    muted: 0x595f6a,
    red: 0xb72434,
    select: 0xe0edff,
    rule: 0xe7e9ed,
    violet: 0x7740b7,
    jade: 0x007263,
    scrim: 0x101c323e,
    blue_fill: 0xedf5ff,
    purple_fill: 0xf5effe,
    green_fill: 0xeaf7ee,
    amber_fill: 0xfff4e2,
    cyan_fill: 0xe7f6fa,
    disabled: 0x969ca6,
    edge: 0x818c9d,
    subtle: 0x353a45,
};

pub(crate) static DARK: Colors = Colors {
    bg: 0x1c1c1e,
    panel: 0x232326,
    card: 0x2c2c2e,
    border: 0x424247,
    text: 0xf5f5f7,
    hover: 0x353539,
    mint: 0x70db99,
    amber: 0xffb75e,
    sky: 0x89c5ff,
    blue: 0x70b4ff,
    muted: 0xb4b5bd,
    red: 0xff8b85,
    select: 0x233e5b,
    rule: 0x343438,
    violet: 0xc9a6ff,
    jade: 0x61d9bf,
    scrim: 0x00000092,
    blue_fill: 0x223147,
    purple_fill: 0x392d46,
    green_fill: 0x213d31,
    amber_fill: 0x413322,
    cyan_fill: 0x223940,
    disabled: 0x737780,
    edge: 0x868d9c,
    subtle: 0xdddfe6,
};

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    pub(crate) fn luminance(hex: u32) -> f64 {
        let channel = |shift: u32| {
            let v = f64::from((hex >> shift) & 255) / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    #[test]
    fn readable_body_labels_and_primary_actions() {
        for c in [&LIGHT, &DARK] {
            for foreground in [
                c.text, c.subtle, c.muted, c.blue, c.red, c.jade, c.amber, c.mint, c.violet, c.sky,
            ] {
                for surface in [c.bg, c.panel, c.card] {
                    let (a, b) = (luminance(foreground), luminance(surface));
                    assert!(
                        (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5,
                        "{foreground:x} on {surface:x}"
                    );
                }
            }
        }
    }
}
