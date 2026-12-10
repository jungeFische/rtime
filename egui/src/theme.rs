//! Colour roles, named like the TUI's (`src/tui/theme.rs`): drawing code asks
//! for a role, never for a colour literal. Light and dark follow egui's visuals,
//! which follow the system.

use eframe::egui::{Color32, Ui};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Today's date, the running entry.
    pub emphasis: Color32,
    pub ok: Color32,
    pub error: Color32,
    /// Overlapping entries.
    pub warn: Color32,
    /// Filters that hide entries.
    pub filtered: Color32,
    pub muted: Color32,
}

impl Palette {
    pub fn of(ui: &Ui) -> Self {
        if ui.visuals().dark_mode { DARK } else { LIGHT }
    }
}

const DARK: Palette = Palette {
    emphasis: Color32::from_rgb(0x6c, 0xb6, 0xff),
    ok: Color32::from_rgb(0x6f, 0xcf, 0x7f),
    error: Color32::from_rgb(0xff, 0x7b, 0x72),
    warn: Color32::from_rgb(0xe3, 0xb3, 0x41),
    filtered: Color32::from_rgb(0xd2, 0x8a, 0xf0),
    muted: Color32::from_gray(0x8b),
};

const LIGHT: Palette = Palette {
    emphasis: Color32::from_rgb(0x09, 0x69, 0xda),
    ok: Color32::from_rgb(0x1a, 0x7f, 0x37),
    error: Color32::from_rgb(0xcf, 0x22, 0x2e),
    warn: Color32::from_rgb(0x9a, 0x67, 0x00),
    filtered: Color32::from_rgb(0x82, 0x50, 0xdf),
    muted: Color32::from_gray(0x6e),
};

/// Symbols the UI draws. egui's bundled fonts lack many (▸, ●, ✓), and egui
/// draws a box for a missing glyph, so they are kept here, where a test checks
/// them with every other non-ASCII character the UI writes.
pub mod symbol {
    pub const COLLAPSED: &str = "⏵";
    pub const EXPANDED: &str = "⏷";
    pub const LIVE: &str = "⏺";
    pub const WARN: &str = "⚠";
    pub const FAVORITE: &str = "★";
    pub const PREVIOUS: &str = "‹";
    pub const NEXT: &str = "›";
    pub const MENU: &str = "⏷";
}
