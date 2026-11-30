//! Semantic presentation tokens for the GUI.
//!
//! The slot vocabulary mirrors `crates/tui/src/tui/theme.rs` so both front
//! ends speak the same design language. Terminal palettes use named ANSI
//! colors (and `Reset`, which has no RGB equivalent), so this module maps
//! each semantic slot to a hex value chosen to match the TUI's hue per
//! theme rather than sharing raw values.

use mcbtodo_platform::TuiTheme;

/// One RGBA color with components in 0.0..=1.0.
#[derive(Clone, Copy, Debug)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    pub fn gpui(self) -> gpui_kit::Rgba {
        gpui_kit::Rgba {
            r: self.r,
            g: self.g,
            b: self.b,
            a: self.a,
        }
    }

    /// The same color with an explicit alpha for tinted backgrounds.
    pub fn gpui_alpha(self, alpha: f32) -> gpui_kit::Rgba {
        gpui_kit::Rgba {
            r: self.r,
            g: self.g,
            b: self.b,
            a: alpha,
        }
    }
}

/// Semantic slots shared with the TUI theme vocabulary.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub accent: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub error: Rgba,
    pub muted: Rgba,
    /// Calendar kind markers and the active-period slot.
    pub event: Rgba,
    pub task: Rgba,
    pub block: Rgba,
}

impl Palette {
    pub fn for_choice(choice: TuiTheme) -> Self {
        match choice {
            // Mirrors the TUI default palette: cyan accent, green success,
            // yellow warning, red error.
            TuiTheme::Default => Self {
                accent: Rgba::rgb(0x22, 0xd3, 0xee),
                success: Rgba::rgb(0x4a, 0xde, 0x80),
                warning: Rgba::rgb(0xe5, 0xc7, 0x4c),
                error: Rgba::rgb(0xf8, 0x71, 0x71),
                muted: Rgba::rgb(0x9c, 0xa3, 0xb0),
                event: Rgba::rgb(0x22, 0xd3, 0xee),
                task: Rgba::rgb(0x4a, 0xde, 0x80),
                block: Rgba::rgb(0xa7, 0x8b, 0xfa),
            },
            // High contrast keeps the same hues at full saturation.
            TuiTheme::HighContrast => Self {
                accent: Rgba::rgb(0x00, 0xff, 0xff),
                success: Rgba::rgb(0x00, 0xff, 0x66),
                warning: Rgba::rgb(0xff, 0xdd, 0x00),
                error: Rgba::rgb(0xff, 0x4d, 0x4d),
                muted: Rgba::rgb(0xb8, 0xbf, 0xcc),
                event: Rgba::rgb(0x00, 0xff, 0xff),
                task: Rgba::rgb(0x00, 0xff, 0x66),
                block: Rgba::rgb(0xbb, 0x99, 0xff),
            },
            // Monochrome drops hue entirely, like the terminal theme.
            TuiTheme::Monochrome => Self {
                accent: Rgba::rgb(0xe4, 0xe4, 0xe4),
                success: Rgba::rgb(0xc8, 0xc8, 0xc8),
                warning: Rgba::rgb(0xd8, 0xd8, 0xd8),
                error: Rgba::rgb(0xf2, 0xf2, 0xf2),
                muted: Rgba::rgb(0x8a, 0x8a, 0x8a),
                event: Rgba::rgb(0xc8, 0xc8, 0xc8),
                task: Rgba::rgb(0xa8, 0xa8, 0xa8),
                block: Rgba::rgb(0xe4, 0xe4, 0xe4),
            },
        }
    }
}
