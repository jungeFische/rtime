use std::collections::{BTreeSet, HashSet};
use std::io;
use std::path::PathBuf;
use std::time::Instant;

use ratatui::widgets::TableState;

use crate::edit::collect_entry_metadata;
use crate::model::TimesheetFile;
use crate::watcher::FileWatch;

pub(crate) mod draw;
pub(crate) mod input;
pub(crate) mod state;

pub(crate) use state::{
    App, AppMessageKind, DateFilter, DisplayRow, EditField, EditState,
    EditWidget, FieldNavDirection,
    Panel, flatten_message_log, MESSAGES_PANEL_HEIGHT, MESSAGES_VIEWPORT_LINES,
};

impl App {
    pub(crate) fn new(file: TimesheetFile, path: PathBuf, watch_enabled: bool) -> Self {
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&file);
        let watch = FileWatch::new(&path, watch_enabled);

        let mut app = App {
            file,
            path,
            date_filter: DateFilter::All,
            active_tags: all_tags.iter().cloned().collect(),
            active_projects: all_projects.iter().cloned().collect(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            notes_cursor: 0,
            notes_editing: false,
            notes_edit_buffer: String::new(),
            dirty: false,
            edit: None,
            quit_pending: false,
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

pub fn run(file: TimesheetFile, path: PathBuf, watch: bool) -> io::Result<()> {
    let mut terminal = ratatui::init();
    let result = input::run_loop(&mut terminal, App::new(file, path, watch));
    ratatui::restore();
    result
}
