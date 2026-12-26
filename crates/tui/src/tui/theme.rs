use mcbtodo_platform::TuiTheme;
use ratatui::{
    style::{Color, Modifier, Style},
    text::Line,
    widgets::{Block, BorderType},
};

/// Shared visual tokens for every TUI renderer.
///
/// Use RGB for the workstation, with ANSI and monochrome fallbacks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Theme {
    pub(super) background: Color,
    pub(super) surface: Color,
    pub(super) surface_active: Color,
    pub(super) border: Color,
    pub(super) border_focus: Color,
    pub(super) text_primary: Color,
    pub(super) text_secondary: Color,
    pub(super) text_muted: Color,
    pub(super) accent: Color,
    pub(super) success: Color,
    pub(super) warning: Color,
    pub(super) error: Color,
    pub(super) selection: Color,
    pub(super) disabled: Color,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            background: Color::Reset,
            surface: Color::Reset,
            surface_active: Color::DarkGray,
            border: Color::DarkGray,
            border_focus: Color::Cyan,
            text_primary: Color::Reset,
            text_secondary: Color::White,
            text_muted: Color::Gray,
            accent: Color::Cyan,
            success: Color::Green,
            warning: Color::Yellow,
            error: Color::Red,
            selection: Color::Cyan,
            disabled: Color::DarkGray,
        }
    }
}

impl Theme {
    /// The workbench uses the desktop's graphite surfaces on true-colour
    /// terminals. Keep the user's ANSI palette on consoles and multiplexers.
    pub(super) fn workstation(no_color: bool) -> Self {
        if no_color
            || !matches!(
                std::env::var("COLORTERM").as_deref(),
                Ok("truecolor" | "24bit")
            )
        {
            return Self::for_session(TuiTheme::Default, no_color);
        }
        Self {
            background: Color::Rgb(30, 31, 30),
            surface: Color::Rgb(23, 24, 23),
            surface_active: Color::Rgb(51, 54, 52),
            border: Color::Rgb(72, 76, 73),
            border_focus: Color::Rgb(163, 202, 177),
            text_primary: Color::Rgb(236, 238, 233),
            text_secondary: Color::Rgb(201, 206, 199),
            text_muted: Color::Rgb(169, 177, 168),
            accent: Color::Rgb(166, 212, 184),
            success: Color::Rgb(139, 209, 160),
            warning: Color::Rgb(245, 195, 120),
            error: Color::Rgb(250, 147, 140),
            selection: Color::Rgb(218, 229, 220),
            disabled: Color::Rgb(121, 129, 122),
        }
    }

    /// Keep ANSI and monochrome sessions on their chosen palette.
    pub(super) fn with_light_surface(self, light: bool) -> Self {
        if !light || !matches!(self.background, Color::Rgb(..)) {
            return self;
        }
        Self {
            background: Color::Rgb(250, 250, 248),
            surface: Color::Rgb(239, 241, 237),
            surface_active: Color::Rgb(224, 232, 224),
            border: Color::Rgb(183, 192, 184),
            border_focus: Color::Rgb(41, 110, 76),
            text_primary: Color::Rgb(31, 37, 33),
            text_secondary: Color::Rgb(63, 72, 65),
            text_muted: Color::Rgb(86, 99, 91),
            accent: Color::Rgb(23, 103, 68),
            success: Color::Rgb(21, 105, 61),
            warning: Color::Rgb(141, 77, 9),
            error: Color::Rgb(181, 54, 48),
            selection: Color::Rgb(166, 211, 183),
            disabled: Color::Rgb(106, 119, 110),
        }
    }

    pub(super) fn terminal(preference: TuiTheme, no_color: bool) -> Self {
        if preference == TuiTheme::Default {
            Self::workstation(no_color)
        } else {
            Self::for_session(preference, no_color)
        }
    }

    pub(super) fn for_session(preference: TuiTheme, no_color: bool) -> Self {
        Self::with_palette(if no_color {
            TuiTheme::Monochrome
        } else {
            preference
        })
    }

    pub(super) fn with_palette(preference: TuiTheme) -> Self {
        match preference {
            TuiTheme::Default => Self::default(),
            TuiTheme::HighContrast => Self {
                border: Color::White,
                border_focus: Color::LightCyan,
                text_secondary: Color::Reset,
                text_muted: Color::Reset,
                disabled: Color::Gray,
                ..Self::default()
            },
            TuiTheme::Monochrome => Self {
                background: Color::Reset,
                surface: Color::Reset,
                surface_active: Color::Reset,
                border: Color::Reset,
                border_focus: Color::Reset,
                text_primary: Color::Reset,
                text_secondary: Color::Reset,
                text_muted: Color::Reset,
                accent: Color::Reset,
                success: Color::Reset,
                warning: Color::Reset,
                error: Color::Reset,
                selection: Color::Reset,
                disabled: Color::Reset,
            },
        }
    }

    pub(super) fn panel<'a>(self, title: impl Into<Line<'a>>) -> Block<'a> {
        Block::bordered()
            .border_style(Style::new().fg(self.border))
            .title(title)
            .title_style(self.title())
    }

    pub(super) fn focused_panel<'a>(self, title: impl Into<Line<'a>>) -> Block<'a> {
        Block::bordered()
            .border_type(BorderType::Thick)
            .border_style(Style::new().fg(self.border_focus).bold())
            .title(title)
            .title_style(self.focus())
    }

    pub(super) fn today_cell(self) -> Style {
        Style::new()
            .fg(self.accent)
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    }

    pub(super) fn selected_today(self) -> Style {
        self.selected().add_modifier(Modifier::UNDERLINED)
    }

    pub(super) fn title(self) -> Style {
        Style::new().fg(self.text_primary).bold()
    }

    pub(super) fn accent(self) -> Style {
        Style::new().fg(self.accent).bold()
    }

    pub(super) fn secondary(self) -> Style {
        Style::new().fg(self.text_secondary)
    }

    pub(super) fn muted(self) -> Style {
        let style = Style::new().fg(self.text_muted);
        if matches!(self.text_muted, Color::Reset | Color::Rgb(..)) {
            style
        } else {
            style.add_modifier(Modifier::DIM)
        }
    }

    pub(super) fn selected(self) -> Style {
        if self.selection == Color::Reset {
            return self.selected_cell().bold();
        }
        Style::new()
            .fg(Color::Black)
            .bg(self.selection)
            .add_modifier(Modifier::BOLD)
    }

    pub(super) fn selected_cell(self) -> Style {
        Style::new()
            .fg(self.selection)
            .add_modifier(Modifier::REVERSED)
    }

    pub(super) fn focus(self) -> Style {
        Style::new().fg(self.border_focus).bold()
    }

    pub(super) fn warning(self) -> Style {
        Style::new().fg(self.warning).bold()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_surfaces_respect_ansi_and_monochrome() {
        for theme in [Theme::default(), Theme::workstation(true)] {
            assert_eq!(theme.with_light_surface(true), theme);
        }
        let dark = Theme {
            background: Color::Rgb(30, 31, 30),
            ..Theme::default()
        };
        assert_eq!(dark.with_light_surface(false), dark);
        let light = dark.with_light_surface(true);
        assert_ne!(light.background, dark.background);
        assert_ne!(light.surface, light.surface_active);
        assert_ne!(light.accent, light.warning);
    }

    #[test]
    fn default_theme_has_distinct_semantic_tokens() {
        let theme = Theme::default();

        assert_ne!(theme.accent, theme.warning);
        assert_ne!(theme.warning, theme.error);
        assert_ne!(theme.border, theme.border_focus);
        assert_eq!(theme.selected().fg, Some(Color::Black));
        assert_eq!(theme.selected().bg, Some(theme.selection));
    }

    #[test]
    fn session_palette_respects_no_color() {
        for palette in [
            TuiTheme::Default,
            TuiTheme::HighContrast,
            TuiTheme::Monochrome,
        ] {
            assert_eq!(
                Theme::for_session(palette, false),
                Theme::with_palette(palette)
            );
            assert_eq!(
                Theme::for_session(palette, true),
                Theme::with_palette(TuiTheme::Monochrome)
            );
        }
    }
}
