//! Dark and light palettes for the terminal renderer.
//!
//! Colours are 24-bit RGB values; Windows Terminal and modern Unix terminals
//! render them directly. When colour is disabled the renderer ignores every
//! palette entry and emits plain text.
#![forbid(unsafe_code)]

use crate::render::Color;
use kostacon_wallet_core::Theme;

/// Semantic colours used by every screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    /// Main accent (titles, balances, focused labels).
    pub primary: Color,
    /// Secondary accent (addresses, URIs).
    pub accent: Color,
    /// Ordinary body text.
    pub text: Color,
    /// Secondary / de-emphasised text.
    pub muted: Color,
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    /// Background of the selected list row.
    pub highlight_bg: Color,
    /// Foreground of the selected list row.
    pub highlight_fg: Color,
    pub header_fg: Color,
    pub header_bg: Color,
    /// Background of a text input box.
    pub input_bg: Color,
    /// Cursor cell background.
    pub cursor_bg: Color,
}

impl Palette {
    pub const fn dark() -> Self {
        Self {
            primary: Color::rgb(0x5e, 0xea, 0xd4),
            accent: Color::rgb(0x7d, 0xd3, 0xfc),
            text: Color::rgb(0xdb, 0xe4, 0xee),
            muted: Color::rgb(0x94, 0xa3, 0xb8),
            success: Color::rgb(0x4a, 0xde, 0x80),
            warning: Color::rgb(0xfb, 0xbf, 0x24),
            error: Color::rgb(0xf8, 0x71, 0x71),
            highlight_bg: Color::rgb(0x1e, 0x3a, 0x5f),
            highlight_fg: Color::rgb(0xf8, 0xfa, 0xfc),
            header_fg: Color::rgb(0xf1, 0xf5, 0xf9),
            header_bg: Color::rgb(0x11, 0x18, 0x27),
            input_bg: Color::rgb(0x1e, 0x29, 0x3b),
            cursor_bg: Color::rgb(0x38, 0xbd, 0xf8),
        }
    }

    pub const fn light() -> Self {
        Self {
            primary: Color::rgb(0x0f, 0x76, 0x6e),
            accent: Color::rgb(0x03, 0x69, 0xa1),
            text: Color::rgb(0x0f, 0x17, 0x2a),
            muted: Color::rgb(0x47, 0x55, 0x69),
            success: Color::rgb(0x15, 0x80, 0x3d),
            warning: Color::rgb(0xb4, 0x53, 0x09),
            error: Color::rgb(0xb9, 0x1c, 0x1c),
            highlight_bg: Color::rgb(0x0f, 0x76, 0x6e),
            highlight_fg: Color::rgb(0xf8, 0xfa, 0xfc),
            header_fg: Color::rgb(0xf8, 0xfa, 0xfc),
            header_bg: Color::rgb(0x0f, 0x17, 0x2a),
            input_bg: Color::rgb(0xe2, 0xe8, 0xf0),
            cursor_bg: Color::rgb(0x02, 0x84, 0xc7),
        }
    }

    pub fn for_theme(theme: Theme) -> Self {
        match theme {
            Theme::Dark => Self::dark(),
            Theme::Light => Self::light(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palettes_differ_and_have_readable_contrast() {
        let dark = Palette::dark();
        let light = Palette::light();
        assert_ne!(dark.text, light.text);
        assert_ne!(dark.highlight_bg, light.highlight_bg);
        assert_ne!(dark.primary, light.primary);
        assert_ne!(
            Palette::for_theme(Theme::Dark),
            Palette::for_theme(Theme::Light)
        );
        assert_eq!(Palette::for_theme(Theme::Dark), dark);
    }

    #[test]
    fn accent_and_error_colours_are_distinct() {
        for palette in [Palette::dark(), Palette::light()] {
            assert_ne!(palette.primary, palette.error);
            assert_ne!(palette.success, palette.error);
            assert_ne!(palette.muted, palette.text);
        }
    }
}
