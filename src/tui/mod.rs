use std::collections::{BTreeSet, HashSet};
use std::io;

#[cfg(target_os = "macos")]
use ratatui::crossterm::{
    event::{KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags},
    execute,
};
use ratatui::widgets::TableState;

use rtime_core::session::Session;

pub(crate) mod draw;
pub(crate) mod edit;
pub(crate) mod input;
pub(crate) mod state;
pub(crate) mod theme;

pub(crate) use edit::FieldWidget;
pub(crate) use state::{
    App, AppMessageKind, DisplayRow, flatten_message_log, MESSAGES_PANEL_HEIGHT,
    MESSAGES_VIEWPORT_LINES, Panel,
};
pub(crate) use theme::{Theme, ThemeMode};

impl App {
    /// `watch`: reload as soon as the file changes on disk (`-w`).
    pub(crate) fn new(session: Session, watch: bool, theme_mode: ThemeMode) -> Self {
        let mut app = App {
            session,
            watch,
            theme: Theme::new(theme_mode),
            focus: Panel::Entries,
            filter_cursor: 0,
            show_help: false,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            group_by_account: false,
            account_table_state: TableState::default(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            account_summaries: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            edit: None,
            undo_slot: None,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
        };
        // Report a broken favorites file at startup, not only once the
        // Description field is first opened.
        app.refresh_favorites();
        app.recompute();
        if !app.display_rows.is_empty() {
            app.collapsed_table_state.select(Some(0));
        }
        app
    }
}

// ---------------------------------------------------------------------------
// Entry point & event loop
// ---------------------------------------------------------------------------

pub fn run(session: Session, watch: bool, theme_mode: ThemeMode) -> io::Result<()> {
    let mut app = App::new(session, watch, theme_mode);
    app.seed_if_empty();
    let mut terminal = ratatui::init();
    #[cfg(target_os = "macos")]
    let _ = execute!(
        std::io::stdout(),
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    let result = input::run_loop(&mut terminal, app);
    #[cfg(target_os = "macos")]
    let _ = execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use super::state::test_support::{empty_app, on_disk};

    #[test]
    fn an_empty_file_gets_an_entry_for_today_saved_at_once() {
        let mut app = empty_app();
        app.seed_if_empty();
        let today = app.today();
        assert!(app.expanded_days.contains(&today));
        assert!(!app.display_rows.is_empty());
        assert_eq!(on_disk(&app).days[&today].len(), 1);

        app.seed_if_empty();
        assert_eq!(app.file().days[&today].len(), 1, "only once");
    }
}
