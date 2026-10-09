//! Terminal theming.
//!
//! Colors are named in exactly one place: the presets below. Rendering code pulls
//! semantic roles (`theme.muted`, `theme.error`, …) off [`Theme`] rather than
//! constructing styles from `Color` literals.
//!
//! Every role is a full [`Style`], not a bare `Color`, so a theme controls modifiers
//! as well as hue. That keeps the door open for user-supplied themes later without
//! touching the call sites again.

use clap::ValueEnum;
use ratatui::style::{Color, Modifier, Style};

use super::AppMessageKind;

/// Which preset to render with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub(crate) enum ThemeMode {
    /// Terminal-agnostic: only the terminal's own default foreground, the ANSI
    /// palette, and reverse video. Readable on light and dark backgrounds alike.
    #[default]
    Auto,
    /// Tuned for a dark background.
    Dark,
    /// Tuned for a light background.
    Light,
}

impl ThemeMode {
    /// Case-insensitive parse for the `RTIME_THEME` env var. `None` on an unknown
    /// value; the CLI flag is validated by clap instead.
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "dark" => Some(Self::Dark),
            "light" => Some(Self::Light),
            _ => None,
        }
    }
}

/// Semantic style roles. Construct with [`Theme::new`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct Theme {
    /// Normal body text.
    pub(crate) text: Style,
    /// Hints, secondary info, tag suffixes.
    pub(crate) muted: Style,
    /// Section and table headers.
    pub(crate) heading: Style,
    /// Bold at the terminal's own color, for rows that carry no hue of their own.
    pub(crate) emphasis: Style,
    /// Focus and informational accents.
    pub(crate) accent: Style,
    pub(crate) warn: Style,
    pub(crate) error: Style,
    pub(crate) ok: Style,
    /// Marks views that hide entries because a filter is active.
    pub(crate) filtered: Style,
    pub(crate) border_focused: Style,
    pub(crate) border_idle: Style,
    /// Border of the entry edit form.
    pub(crate) border_edit: Style,
    /// Selected row / cursor line.
    pub(crate) selection: Style,
    /// Title bar and summary bar backdrop. Content drawn on top of it goes
    /// through [`Self::adapt`].
    pub(crate) bar: Style,
}

impl Theme {
    pub(crate) fn new(mode: ThemeMode) -> Self {
        // The accents are the non-bright ANSI colors (Color::Yellow is ANSI 3, not
        // 11), which read acceptably on either background, so all three presets
        // share them. Only the bars, which are the one place rtime paints its own
        // background, actually differ between presets.
        let shared = Self {
            // No explicit fg: body text is whatever the terminal already uses. It
            // also has to stay `None` so `selection` below can supply a foreground
            // that contrasts with the selection bar.
            text: Style::default(),
            muted: Style::default().fg(Color::DarkGray),
            heading: Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
            emphasis: Style::default().add_modifier(Modifier::BOLD),
            accent: Style::default().fg(Color::Cyan),
            warn: Style::default().fg(Color::Yellow),
            error: Style::default().fg(Color::Red),
            ok: Style::default().fg(Color::Green),
            filtered: Style::default().fg(Color::Magenta),
            border_focused: Style::default().fg(Color::Cyan),
            border_idle: Style::default().fg(Color::DarkGray),
            border_edit: Style::default().fg(Color::Yellow),
            // Reverse video is the only construct that guarantees contrast without
            // knowing the terminal background: a fixed background color cannot,
            // because body text has no explicit foreground to contrast against it.
            // Content drawn on top must go through `adapt`.
            selection: Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD),
            bar: Style::default().add_modifier(Modifier::REVERSED),
        };

        match mode {
            ThemeMode::Auto => shared,
            ThemeMode::Dark => Self {
                text: Style::default().fg(Color::White),
                bar: Style::default().bg(Color::Black),
                ..shared
            },
            ThemeMode::Light => Self {
                bar: Style::default().bg(Color::Gray).fg(Color::Black),
                ..shared
            },
        }
    }

    /// Adapt an accent role for drawing on top of `base`.
    ///
    /// A `base` using reverse video ([`Self::bar`], [`Self::selection`]) swaps
    /// foreground and background for every cell it covers, so an accent that merely
    /// sets `fg` would come out as a colored block instead of colored text.
    /// Pre-swapping the accent onto `bg` cancels the inversion and lands the hue
    /// back on the glyphs. Any other base — including a plain unstyled row — gets
    /// the accent back untouched.
    pub(crate) fn adapt(&self, base: Style, accent: Style) -> Style {
        if !base.add_modifier.contains(Modifier::REVERSED) {
            return accent;
        }
        if accent.fg == self.muted.fg {
            // `muted` is a grey picked to recede against the terminal background.
            // Inverted it would land grey-on-dark, which is exactly where grey stops
            // being readable, so recede relative to the inverted surface instead.
            return Style {
                fg: None,
                bg: None,
                ..accent
            }
            .add_modifier(Modifier::DIM);
        }
        Style {
            fg: None,
            bg: accent.fg,
            ..accent
        }
    }

    pub(crate) fn message_kind(&self, kind: AppMessageKind) -> Style {
        match kind {
            AppMessageKind::Error => self.error,
            AppMessageKind::Warning | AppMessageKind::Validation => self.warn,
            AppMessageKind::Info => self.accent,
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(ThemeMode::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_accepts_known_names_case_insensitively() {
        assert_eq!(ThemeMode::parse("light"), Some(ThemeMode::Light));
        assert_eq!(ThemeMode::parse("DARK"), Some(ThemeMode::Dark));
        assert_eq!(ThemeMode::parse("Auto"), Some(ThemeMode::Auto));
        assert_eq!(ThemeMode::parse("  light  "), Some(ThemeMode::Light));
    }

    #[test]
    fn parse_rejects_unknown_names() {
        assert_eq!(ThemeMode::parse("solarized"), None);
        assert_eq!(ThemeMode::parse(""), None);
    }

    #[test]
    fn default_mode_is_auto() {
        assert_eq!(ThemeMode::default(), ThemeMode::Auto);
    }

    #[test]
    fn auto_preset_avoids_absolute_background_assumptions() {
        let theme = Theme::new(ThemeMode::Auto);
        for style in [theme.text, theme.muted, theme.bar, theme.selection] {
            assert_ne!(style.bg, Some(Color::Black));
            assert_ne!(style.fg, Some(Color::White));
        }
    }

    #[test]
    fn dark_preset_keeps_the_original_bar() {
        let theme = Theme::new(ThemeMode::Dark);
        assert_eq!(theme.text.fg, Some(Color::White));
        assert_eq!(theme.bar.bg, Some(Color::Black));
    }

    #[test]
    fn light_preset_has_no_white_on_white() {
        let theme = Theme::new(ThemeMode::Light);
        assert_ne!(theme.text.fg, Some(Color::White));
        assert_ne!(theme.bar.bg, Some(Color::Black));
        assert_eq!(theme.bar.bg, Some(Color::Gray));
    }

    #[test]
    fn adapt_is_a_no_op_on_a_plain_base() {
        let theme = Theme::new(ThemeMode::Auto);
        assert_eq!(theme.adapt(Style::default(), theme.ok), theme.ok);
        assert_eq!(theme.adapt(theme.text, theme.muted), theme.muted);
    }

    #[test]
    fn adapt_moves_a_hue_to_the_background_under_reverse_video() {
        let theme = Theme::new(ThemeMode::Auto);
        // Reverse video swaps fg and bg at render time, so the hue has to start on
        // `bg` to come out as colored text.
        let adapted = theme.adapt(theme.selection, theme.ok);
        assert_eq!(adapted.bg, theme.ok.fg);
        assert_eq!(adapted.fg, None);
    }

    #[test]
    fn adapt_dims_muted_instead_of_inverting_it() {
        let theme = Theme::new(ThemeMode::Auto);
        let adapted = theme.adapt(theme.bar, theme.muted);
        assert_eq!(adapted.fg, None, "grey must not survive the inversion");
        assert_eq!(adapted.bg, None);
        assert!(adapted.add_modifier.contains(Modifier::DIM));
    }

    #[test]
    fn adapt_leaves_muted_alone_on_a_solid_bar() {
        // Dark and light bars have a real background, so grey reads fine on them.
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let theme = Theme::new(mode);
            assert_eq!(theme.adapt(theme.bar, theme.muted), theme.muted);
        }
    }

    #[test]
    fn message_kinds_map_to_distinct_roles() {
        let theme = Theme::new(ThemeMode::Auto);
        assert_eq!(theme.message_kind(AppMessageKind::Error), theme.error);
        assert_eq!(theme.message_kind(AppMessageKind::Warning), theme.warn);
        assert_eq!(theme.message_kind(AppMessageKind::Validation), theme.warn);
        assert_eq!(theme.message_kind(AppMessageKind::Info), theme.accent);
    }
}
