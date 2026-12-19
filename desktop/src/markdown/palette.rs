//! Markdown roles follow the active window appearance.
use crate::appearance::{Colors, colors};
use mcbtodo_client::model::TuiTheme;

/// One RGBA color with components in 0.0..=1.0.
#[derive(Clone, Copy, Debug)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    const fn token(hex: u32) -> Self {
        Self::rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
    }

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
        Self::on(choice, colors())
    }

    fn on(choice: TuiTheme, c: &Colors) -> Self {
        // Pull foreground tokens toward black on light surfaces or white on
        // dark ones. Keep the desktop's hue assignments in both appearances.
        let ink = if c.text < c.bg { 0.0 } else { 1.0 };
        let role = |token, neutral| {
            let mut color = Rgba::token(if choice == TuiTheme::Monochrome {
                neutral
            } else {
                token
            });
            if choice == TuiTheme::Monochrome {
                color.r = color.g;
                color.b = color.g;
            }
            if choice != TuiTheme::Default {
                for channel in [&mut color.r, &mut color.g, &mut color.b] {
                    *channel = 0.70 * *channel + 0.30 * ink;
                }
            }
            color
        };
        let accent = role(c.blue, c.text);
        let success = role(c.mint, c.subtle);
        Self {
            accent,
            success,
            warning: role(c.amber, c.subtle),
            error: role(c.red, c.text),
            muted: role(c.muted, c.muted),
            event: accent,
            task: success,
            block: role(c.violet, c.muted),
        }
    }
}

#[test]
fn overrides_stay_readable_on_both_appearances() {
    use crate::appearance::{DARK, LIGHT, tests::luminance};
    for c in [&LIGHT, &DARK] {
        for choice in [TuiTheme::HighContrast, TuiTheme::Monochrome] {
            let p = Palette::on(choice, c);
            for color in [
                p.accent, p.success, p.warning, p.error, p.muted, p.event, p.task, p.block,
            ] {
                let [r, g, b] = [color.r, color.g, color.b].map(|v| (255.0 * v).round() as u32);
                if choice == TuiTheme::Monochrome {
                    assert_eq!([r, g, b], [g; 3]);
                }
                let a = luminance((r << 16) | (g << 8) | b);
                for bg in [c.bg, c.panel, c.card] {
                    let b = luminance(bg);
                    assert!(
                        (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 7.0,
                        "{choice:?} {color:?} on {bg:x}"
                    );
                }
            }
        }
    }
}
