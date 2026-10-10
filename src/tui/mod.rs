use std::collections::{BTreeSet, HashSet};
use std::io;
use std::path::PathBuf;
use std::time::Instant;

use chrono::Local;
#[cfg(target_os = "macos")]
use ratatui::crossterm::{
    event::{KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags},
    execute,
};
use ratatui::widgets::TableState;

use crate::config::FavoritesSource;
use crate::edit::collect_entry_metadata;
use crate::model::TimesheetFile;
use crate::watcher::FileWatch;

pub(crate) mod draw;
pub(crate) mod edit;
pub(crate) mod input;
pub(crate) mod state;
pub(crate) mod theme;

pub(crate) use edit::FieldWidget;
pub(crate) use state::{
    App, AppMessageKind, DateFilter, DisplayRow, flatten_message_log, MESSAGES_PANEL_HEIGHT,
    MESSAGES_VIEWPORT_LINES, Panel,
    all_active, month_start, week_start, BillableFilter,
};
pub(crate) use theme::{Theme, ThemeMode};

impl App {
    pub(crate) fn new(
        file: TimesheetFile,
        path: PathBuf,
        watch_enabled: bool,
        seeded: bool,
        theme_mode: ThemeMode,
        favorites: FavoritesSource,
    ) -> Self {
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&file);
        let watch = FileWatch::new(&path, watch_enabled);
        let today = Local::now().date_naive();

        let mut app = App {
            file,
            path,
            date_filter: DateFilter::All,
            filter_month: month_start(today),
            filter_week: week_start(today),
            active_tags: all_active(&all_tags),
            active_projects: all_active(&all_projects),
            active_accounts: all_active(&all_accounts),
            billable_filter: BillableFilter::All,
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
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            favorites,
            edit: None,
            undo_slot: None,
            persist_failed: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch,
            live_entry: None,
            last_auto_save: Instant::now(),
        };
        // Report a broken favorites file at startup, not only once the
        // Description field is first opened.
        app.refresh_favorites();
        app.recompute();
        if seeded {
            let today = Local::now().date_naive();
            app.select_collapsed_entry(today, 0);
            app.persist_and_report();
        } else if !app.display_rows.is_empty() {
            app.collapsed_table_state.select(Some(0));
        }
        app
    }
}

// ---------------------------------------------------------------------------
// Entry point & event loop
// ---------------------------------------------------------------------------

pub fn run(
    file: TimesheetFile,
    path: PathBuf,
    watch: bool,
    seeded: bool,
    theme_mode: ThemeMode,
    favorites: FavoritesSource,
) -> io::Result<()> {
    let mut terminal = ratatui::init();
    #[cfg(target_os = "macos")]
    let _ = execute!(
        std::io::stdout(),
        PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
    );
    let result = input::run_loop(
        &mut terminal,
        App::new(file, path, watch, seeded, theme_mode, favorites),
    );
    #[cfg(target_os = "macos")]
    let _ = execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    ratatui::restore();
    result
}

#[cfg(test)]
mod tests {
    use crate::model::TimesheetFile;

    use super::*;

    #[test]
    fn app_new_with_seeded_persists_and_shows_today() {
        let today = Local::now().date_naive();
        let mut file = TimesheetFile {
            days: Default::default(),
        };
        let now = Local::now().time();
        crate::edit::seed_today_if_empty(&mut file, today, now);

        // Use a temp path: App::new persists the seed to disk.
        let path = std::env::temp_dir().join("rtime_seed_persist_test.yaml");
        let app = App::new(
            file,
            path.clone(),
            false,
            true,
            ThemeMode::default(),
            FavoritesSource::default(),
        );
        assert!(app.expanded_days.contains(&today));
        assert!(!app.display_rows.is_empty());
        assert!(!app.persist_failed);
        let _ = std::fs::remove_file(&path);
    }
}
