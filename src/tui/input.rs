use std::io;
use std::time::Duration;

use chrono::Local;
use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
};

use crate::watcher::WatchEvent;

use super::{edit::EditField, App, AppMessageKind, DateFilter, DisplayRow, Panel, draw};

pub(super) fn run_loop(terminal: &mut DefaultTerminal, mut app: App) -> io::Result<()> {
    const POLL_MS: u64 = 200;

    loop {
        terminal.draw(|f| draw::draw(f, &mut app))?;

        if event::poll(Duration::from_millis(POLL_MS))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }

                if app.edit.is_some() {
                    handle_edit_key(&mut app, &key, &Event::Key(key));
                    continue;
                }

                // Any key closes the help overlay, without acting on it.
                if app.show_help {
                    app.show_help = false;
                    continue;
                }

                if app.focus == Panel::Messages && !app.message_log.is_empty() {
                    match key.code {
                        KeyCode::Char('[') | KeyCode::PageUp | KeyCode::Up | KeyCode::Char('k') => {
                            app.scroll_messages_panel(-1);
                            continue;
                        }
                        KeyCode::Char(']') | KeyCode::PageDown | KeyCode::Down | KeyCode::Char('j') => {
                            app.scroll_messages_panel(1);
                            continue;
                        }
                        _ => {}
                    }
                }

                if key.code == KeyCode::Char('q')
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))
                {
                    if app.persist_failed {
                        app.push_app_message(
                            AppMessageKind::Warning,
                            "Last save failed — fix and press s before quitting",
                        );
                        continue;
                    }
                    return Ok(());
                }

                if app.group_by_account
                    && app.focus == Panel::Entries
                    && handle_account_view_key(&mut app, key.code)
                {
                    continue;
                }

                match key.code {
                KeyCode::Tab | KeyCode::BackTab => {
                    app.focus = app.next_focus(key.code == KeyCode::BackTab);
                }

                KeyCode::Up | KeyCode::Char('k') => match app.focus {
                    Panel::Entries => {
                        if let Some(sel) = app.collapsed_table_state.selected()
                            && sel > 0 {
                                app.collapsed_table_state.select(Some(sel - 1));
                            }
                    }
                    Panel::Filters => {
                        if app.filter_cursor > 0 {
                            app.filter_cursor -= 1;
                        }
                    }
                    Panel::Messages => {
                        app.scroll_messages_panel(-1);
                    }
                },

                KeyCode::Down | KeyCode::Char('j') => match app.focus {
                    Panel::Entries => {
                        if let Some(sel) = app.collapsed_table_state.selected()
                            && sel + 1 < app.collapsed_row_count() {
                                app.collapsed_table_state.select(Some(sel + 1));
                            }
                    }
                    Panel::Filters => {
                        let max = app.selectable_indices().len();
                        if app.filter_cursor + 1 < max {
                            app.filter_cursor += 1;
                        }
                    }
                    Panel::Messages => {
                        app.scroll_messages_panel(1);
                    }
                },

                KeyCode::Enter => match app.focus {
                    Panel::Filters => app.toggle_current_filter(),
                    Panel::Entries => {
                        let sel = app.collapsed_table_state.selected();
                        match sel.and_then(|s| app.display_rows.get(s)) {
                            Some(DisplayRow::Day(si)) => {
                                let date = app.day_summaries[*si].date;
                                app.toggle_day_expansion(date);
                            }
                            Some(DisplayRow::Entry(ri)) => {
                                let row = &app.filtered_rows[*ri];
                                app.start_edit_by_index(row.date, row.entry_index);
                            }
                            None => {}
                        }
                    }
                    Panel::Messages => {}
                },

                KeyCode::Char(' ') => match app.focus {
                    Panel::Filters => app.toggle_current_filter(),
                    Panel::Entries => {
                        if let Some(date) = app.selected_day() {
                            app.toggle_day_expansion(date);
                        }
                    }
                    Panel::Messages => {}
                },

                KeyCode::Char('a') => {
                    app.date_filter = DateFilter::All;
                    app.recompute();
                }
                KeyCode::Char('m') => app.set_month_filter(Local::now().date_naive()),
                KeyCode::Char('w') => app.set_week_filter(Local::now().date_naive()),
                KeyCode::Char('d') => {
                    app.date_filter = DateFilter::Today;
                    app.recompute();
                }
                KeyCode::Char('<') => app.step_period(-1),
                KeyCode::Char('>') => app.step_period(1),
                KeyCode::Left if app.focus == Panel::Filters => app.step_period_at_cursor(-1),
                KeyCode::Right if app.focus == Panel::Filters => app.step_period_at_cursor(1),
                KeyCode::Char('b') => app.cycle_billable(),
                KeyCode::Char('R') => app.reset_filters(),
                KeyCode::Char('?') => app.show_help = true,
                KeyCode::Char('i') if app.focus == Panel::Filters => app.isolate_current_filter(),
                KeyCode::Char('i') if app.focus == Panel::Entries => {
                    app.isolate_selected_entry_account()
                }
                KeyCode::Char('g') => app.toggle_account_view(),

                KeyCode::Char('e') => {
                    if app.focus == Panel::Entries {
                        app.expand_all_days();
                    }
                }

                KeyCode::Char('E') => {
                    if app.focus == Panel::Entries {
                        app.open_external_editor(terminal);
                    }
                }

                KeyCode::Char('c') => {
                    if app.focus == Panel::Entries {
                        app.collapse_all_days();
                    }
                }

                KeyCode::Char('s') => {
                    match app.save() {
                        Ok(()) => {
                            app.push_app_message(AppMessageKind::Info, "Saved");
                            app.persist_failed = false;
                        }
                        Err(e) => {
                            app.push_app_message(AppMessageKind::Error, format!("Save failed: {e}"));
                            app.persist_failed = true;
                        }
                    }
                }

                KeyCode::Char('n') => {
                    if app.focus == Panel::Entries {
                        let date = app
                            .selected_day()
                            .unwrap_or_else(|| chrono::Local::now().date_naive());
                        app.add_entry_and_start_edit(date);
                    }
                }

                KeyCode::Char('p') => {
                    if app.focus == Panel::Entries {
                        app.switch_project();
                    }
                }

                KeyCode::Char('u') => {
                    if app.focus == Panel::Entries {
                        app.undo_delete();
                    }
                }

                KeyCode::Char('x') => {
                    if app.focus == Panel::Entries {
                        app.delete_selected_collapsed_entry();
                    }
                }

                KeyCode::Char('W') => {
                    app.toggle_watch();
                }

                KeyCode::Char('o') => {
                    app.toggle_entries_sort();
                }

                KeyCode::Char('L') => {
                    if app.focus == Panel::Entries {
                        let sel = app.collapsed_table_state.selected();
                        if let Some(DisplayRow::Entry(ri)) =
                            sel.and_then(|s| app.display_rows.get(s))
                        {
                            let row = &app.filtered_rows[*ri];
                            app.toggle_live_tracking(row.date, row.entry_index);
                        }
                    }
                }

                _ => {}
            }
            }
        } else {
            app.tick_live();
        }

        if app.watch.enabled()
            && let WatchEvent::Changed = app.watch.poll(&app.path) {
                app.try_auto_reload();
            }

        app.maybe_auto_save();
    }
}

fn is_edit_save_shortcut(key: &event::KeyEvent) -> bool {
    if key.code != KeyCode::Char('s') {
        return false;
    }

    #[cfg(target_os = "macos")]
    {
        key.modifiers.contains(KeyModifiers::CONTROL)
            || key.modifiers.contains(KeyModifiers::SUPER)
            || key.modifiers.contains(KeyModifiers::META)
    }

    #[cfg(not(target_os = "macos"))]
    {
        key.modifiers.contains(KeyModifiers::CONTROL)
    }
}

/// Keys for the account view while it has focus. Returns `true` when the key was
/// consumed. Keys that act on the selected day or entry are swallowed: their
/// target row is not on screen, and `x` must never delete an invisible entry.
fn handle_account_view_key(app: &mut App, code: KeyCode) -> bool {
    match code {
        KeyCode::Up | KeyCode::Char('k') => app.move_account_cursor(false),
        KeyCode::Down | KeyCode::Char('j') => app.move_account_cursor(true),
        KeyCode::Enter => app.drill_into_selected_account(),
        KeyCode::Char('i') => app.isolate_selected_account(),
        KeyCode::Char(' ' | 'e' | 'c' | 'n' | 'p' | 'x' | 'L') => {}
        _ => return false,
    }
    true
}

fn handle_edit_key(app: &mut App, key: &event::KeyEvent, event: &Event) {
    if key.code == KeyCode::Esc {
        if let Some(edit) = &mut app.edit {
            if edit.widget.in_submode() {
                edit.widget.cancel_submode();
                return;
            }
            if edit.active {
                app.deactivate_edit_field();
                return;
            }
        }
        app.cancel_edit();
        return;
    }

    // Any other key aborts a pending discard confirmation.
    if let Some(edit) = &mut app.edit {
        edit.discard_pending = false;
    }

    if is_edit_save_shortcut(key) {
        app.save_edit();
        return;
    }

    if key.code == KeyCode::Enter {
        // Committing a typed tag name is a nested action that stays within
        // the (already active) Tags field rather than advancing focus.
        if let Some(edit) = &mut app.edit
            && matches!(edit.widget, super::FieldWidget::TagSelect { add_input: Some(_), .. }) {
                edit.widget.handle_key(key, event);
                return;
            }
        if let Some(edit) = &app.edit {
            if edit.active {
                if edit.focus == EditField::Tags {
                    // Tags accepts in-place and stays focused.
                    app.edit_move_focus(0);
                } else {
                    // Accept the current value/selection and move on; move_focus
                    // syncs the widget into the draft and clears `active`.
                    app.edit_move_focus(1);
                }
            } else if edit.widget.supports_activation() {
                if let Some(edit) = &mut app.edit {
                    edit.active = true;
                }
            } else {
                // Date field: no activation concept, Enter just advances.
                app.edit_move_focus(1);
            }
        }
        return;
    }

    if matches!(key.code, KeyCode::Tab | KeyCode::BackTab)
        && let Some(edit) = &mut app.edit {
            edit.widget.flush_submode_input();
        }

    match key.code {
        KeyCode::Tab => {
            let delta = if key.modifiers.contains(KeyModifiers::SHIFT) {
                -1
            } else {
                1
            };
            app.edit_move_focus(delta);
            return;
        }
        KeyCode::BackTab => {
            app.edit_move_focus(-1);
            return;
        }
        KeyCode::Up | KeyCode::Down => {
            let active = app.edit.as_ref().is_some_and(|e| e.active);
            if active {
                if let Some(edit) = &mut app.edit {
                    edit.widget.handle_key(key, event);
                }
                return;
            }
            let delta = if key.code == KeyCode::Up { -1 } else { 1 };
            app.edit_move_focus(delta);
            return;
        }
        _ => {}
    }

    if let Some(edit) = &mut app.edit {
        if !edit.active && edit.widget.activates_on(key) {
            edit.active = true;
        }
        // An inactive field ignores keys that do not activate it, so e.g.
        // Ctrl+U cannot clear a description whose picker is closed.
        if edit.active || !edit.widget.supports_activation() {
            edit.widget.handle_key(key, event);
        }
    }
}

#[cfg(test)]
mod edit_navigation_tests {
    use std::collections::{BTreeSet, HashSet};
    use std::time::Instant;

    use chrono::NaiveDate;
    use ratatui::widgets::TableState;

    use crate::model::{TimeEntry, TimesheetFile};
    use crate::tui::edit::{EditField, FieldWidget};
    use crate::tui::theme::Theme;
    use crate::watcher::FileWatch;

    use super::*;

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    fn sample_entry() -> TimeEntry {
        TimeEntry {
            id: crate::model::EntryId::fresh(),
            project: "Alpha".into(),
            account: "A".into(),
            start: "09:00".into(),
            end_time: Some("12:00".into()),
            break_mins: 0,
            billable: true,
            description: "Work".into(),
            tags: vec!["ops".into()],
        }
    }

    pub(super) fn app_with_entry_pub() -> App {
        app_with_entry()
    }

    fn app_with_entry() -> App {
        let mut file = TimesheetFile {
            days: Default::default(),
        };
        file.days.insert(DATE, vec![sample_entry()]);
        // A second, unrelated entry so the Project list has more than one
        // known value to navigate through (refresh_metadata derives
        // `all_projects` from the file, so this must be real entry data).
        let other_date = DATE - chrono::Duration::days(1);
        file.days.insert(
            other_date,
            vec![TimeEntry {
                project: "Beta".into(),
                ..sample_entry()
            }],
        );
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            crate::edit::collect_entry_metadata(&file);
        let temp_path = std::env::temp_dir().join("rtime_input_nav_test.yaml");
        let mut app = App {
            file,
            path: temp_path.clone(),
            date_filter: DateFilter::All,
            filter_month: chrono::NaiveDate::default(),
            filter_week: crate::tui::state::week_start(chrono::NaiveDate::default()),
            active_tags: crate::tui::state::all_active(&all_tags),
            active_projects: crate::tui::state::all_active(&all_projects),
            active_accounts: crate::tui::state::all_active(&all_accounts),
            billable_filter: crate::tui::state::BillableFilter::All,
            theme: Theme::default(),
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
            favorites: crate::config::FavoritesSource::default(),
            edit: None,
            undo_slot: None,
            persist_failed: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: crate::tui::MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&temp_path, false),
            live_entry: None,
            last_auto_save: Instant::now(),
        };
        app.recompute();
        app
    }

    fn send(app: &mut App, code: KeyCode) {
        send_with_modifiers(app, code, KeyModifiers::NONE);
    }

    fn send_with_modifiers(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
        let ke = event::KeyEvent::new(code, modifiers);
        handle_edit_key(app, &ke, &Event::Key(ke));
    }

    fn list_cursor(app: &App) -> usize {
        match &app.edit.as_ref().unwrap().widget {
            FieldWidget::ListSelect { cursor, .. } => *cursor,
            _ => panic!("expected ListSelect widget"),
        }
    }

    #[test]
    fn up_down_move_focus_when_inactive() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);
        assert_eq!(app.edit.as_ref().unwrap().focus, EditField::Start);

        send(&mut app, KeyCode::Down);

        let edit = app.edit.as_ref().unwrap();
        assert_eq!(edit.focus, EditField::End);
        assert!(!edit.active);
    }

    #[test]
    fn enter_activates_list_select_popup_without_moving_focus() {
        let mut app = app_with_entry();
        app.add_entry_and_start_edit(DATE);
        assert_eq!(app.edit.as_ref().unwrap().focus, EditField::Project);

        send(&mut app, KeyCode::Enter);

        let edit = app.edit.as_ref().unwrap();
        assert!(edit.active);
        assert_eq!(edit.focus, EditField::Project);
    }

    #[test]
    fn up_down_change_list_cursor_instead_of_focus_when_active() {
        let mut app = app_with_entry();
        app.add_entry_and_start_edit(DATE);
        send(&mut app, KeyCode::Enter);
        let before = list_cursor(&app);

        send(&mut app, KeyCode::Down);

        assert_ne!(before, list_cursor(&app));
        assert_eq!(app.edit.as_ref().unwrap().focus, EditField::Project);
    }

    #[test]
    fn enter_while_active_accepts_selection_and_advances_focus() {
        let mut app = app_with_entry();
        app.add_entry_and_start_edit(DATE);
        send(&mut app, KeyCode::Enter);
        send(&mut app, KeyCode::Down);

        send(&mut app, KeyCode::Enter);

        let edit = app.edit.as_ref().unwrap();
        assert!(!edit.active);
        assert_eq!(edit.focus, EditField::Account);
    }

    #[test]
    fn esc_while_active_deactivates_without_discarding() {
        let mut app = app_with_entry();
        app.add_entry_and_start_edit(DATE);
        send(&mut app, KeyCode::Enter);
        assert!(app.edit.as_ref().unwrap().active);

        send(&mut app, KeyCode::Esc);

        let edit = app.edit.as_ref().unwrap();
        assert!(!edit.active);
        assert_eq!(edit.focus, EditField::Project);
    }

    #[test]
    fn esc_while_inactive_triggers_discard_confirmation() {
        let mut app = app_with_entry();
        app.add_entry_and_start_edit(DATE);
        if let Some(edit) = &mut app.edit {
            edit.modified = true;
        }

        send(&mut app, KeyCode::Esc);

        assert!(app.edit.as_ref().unwrap().discard_pending);
    }

    #[test]
    fn digit_on_time_field_autoactivates_so_arrows_adjust_it() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);

        send(&mut app, KeyCode::Char('9'));
        assert!(app.edit.as_ref().unwrap().active);

        send(&mut app, KeyCode::Up);

        // Up adjusted the time in place rather than moving off Start.
        assert_eq!(app.edit.as_ref().unwrap().focus, EditField::Start);
    }

    #[test]
    fn tab_always_moves_focus_and_deactivates() {
        let mut app = app_with_entry();
        app.add_entry_and_start_edit(DATE);
        send(&mut app, KeyCode::Enter);
        assert!(app.edit.as_ref().unwrap().active);

        send(&mut app, KeyCode::Tab);

        let edit = app.edit.as_ref().unwrap();
        assert!(!edit.active);
        assert_eq!(edit.focus, EditField::Account);
    }

    #[test]
    fn enter_on_tags_field_activates_picker() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);
        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Tags;
        session.reload_widget(&app);
        app.edit = Some(session);

        send(&mut app, KeyCode::Enter);
        let edit = app.edit.as_ref().expect("edit remains open");
        assert!(edit.active, "Enter on Tags should activate the picker");
        assert_eq!(edit.focus, EditField::Tags);
    }

    #[test]
    fn enter_on_active_tags_accepts_without_saving() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);
        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Tags;
        session.reload_widget(&app);
        session.active = true;
        app.edit = Some(session);

        send(&mut app, KeyCode::Enter);

        let edit = app.edit.as_ref().expect("edit remains open");
        assert!(!edit.active, "Enter should accept and deactivate");
        assert_eq!(edit.focus, EditField::Tags);
    }

    #[test]
    fn space_on_billable_autoactivates_then_arrows_toggle_again() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);
        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Billable;
        session.reload_widget(&app);
        app.edit = Some(session);

        let initial = match &app.edit.as_ref().unwrap().widget {
            FieldWidget::BillableToggle { billable } => *billable,
            _ => panic!("expected BillableToggle widget"),
        };

        send(&mut app, KeyCode::Char(' '));
        let after_space = match &app.edit.as_ref().unwrap().widget {
            FieldWidget::BillableToggle { billable } => *billable,
            _ => panic!("expected BillableToggle widget"),
        };
        assert_ne!(initial, after_space);
        assert!(app.edit.as_ref().unwrap().active);

        send(&mut app, KeyCode::Up);
        let after_up = match &app.edit.as_ref().unwrap().widget {
            FieldWidget::BillableToggle { billable } => *billable,
            _ => panic!("expected BillableToggle widget"),
        };
        assert_ne!(after_space, after_up);
        assert_eq!(app.edit.as_ref().unwrap().focus, EditField::Billable);
    }

    #[test]
    fn ctrl_s_saves_edit_session() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);

        send_with_modifiers(&mut app, KeyCode::Char('s'), KeyModifiers::CONTROL);

        assert!(app.edit.is_none(), "save should close the edit session");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn cmd_s_saves_edit_session_on_macos() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);

        send_with_modifiers(&mut app, KeyCode::Char('s'), KeyModifiers::SUPER);

        assert!(app.edit.is_none(), "save should close the edit session");
    }
}

#[cfg(test)]
mod description_picker_tests {
    use chrono::{Duration, NaiveDate};

    use crate::config::{Favorites, FavoritesSource};
    use crate::model::{EntryId, TimeEntry};
    use crate::tui::edit::widgets::DescriptionCombo;
    use crate::tui::edit::{EditField, FieldWidget};

    use super::*;

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    fn used(app: &mut App, days_back: i64, account: &str, description: &str) {
        let template = app.file.days[&DATE][0].clone();
        app.file.days.entry(DATE - Duration::days(days_back)).or_default().push(TimeEntry {
            id: EntryId::fresh(),
            account: account.into(),
            description: description.into(),
            ..template
        });
    }

    /// Editing the entry on `DATE` (account "A", description "Work"), with the
    /// Description field focused but its picker still closed.
    fn picker_app() -> App {
        let mut app = edit_navigation_tests::app_with_entry_pub();
        used(&mut app, 2, "A", "Datenmigration");
        used(&mut app, 3, "A", "Code Review");
        used(&mut app, 4, "B", "Sprint Review");
        app.refresh_metadata();
        app.favorites = FavoritesSource::fixed(Favorites::from_pairs(&[
            ("A", &["Daily"]),
            ("B", &["Retro"]),
        ]));
        app.start_edit_by_index(DATE, 0);
        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Description;
        session.reload_widget(&app);
        app.edit = Some(session);
        app
    }

    fn send(app: &mut App, code: KeyCode) {
        send_with_modifiers(app, code, KeyModifiers::NONE);
    }

    fn send_with_modifiers(app: &mut App, code: KeyCode, modifiers: KeyModifiers) {
        let ke = event::KeyEvent::new(code, modifiers);
        handle_edit_key(app, &ke, &Event::Key(ke));
    }

    fn type_text(app: &mut App, text: &str) {
        for c in text.chars() {
            send(app, KeyCode::Char(c));
        }
    }

    fn combo(app: &App) -> &DescriptionCombo {
        match &app.edit.as_ref().unwrap().widget {
            FieldWidget::DescriptionCombo(combo) => combo,
            _ => panic!("expected the description picker"),
        }
    }

    fn visible(app: &App) -> Vec<&str> {
        combo(app).visible_suggestions().map(|s| s.text.as_str()).collect()
    }

    fn draft_description(app: &App) -> &str {
        &app.edit.as_ref().unwrap().draft.description
    }

    #[test]
    fn untouched_picker_shows_favorites_and_own_account_only() {
        let app = picker_app();
        assert_eq!(
            visible(&app),
            vec!["Daily", "Work", "Datenmigration", "Code Review"],
            "neither B's favorite Retro nor B's Sprint Review belong to account A"
        );
    }

    #[test]
    fn typing_replaces_the_prefilled_value_filters_and_enter_keeps_it() {
        let mut app = picker_app();
        type_text(&mut app, "review");
        assert!(app.edit.as_ref().unwrap().active, "typing opens the picker");
        assert_eq!(combo(&app).input.value(), "review");
        assert_eq!(visible(&app), vec!["Code Review", "Sprint Review"]);

        send(&mut app, KeyCode::Enter);

        assert_eq!(draft_description(&app), "review");
        assert_eq!(app.edit.as_ref().unwrap().focus, EditField::Tags);
    }

    #[test]
    fn typed_description_is_trimmed() {
        let mut app = picker_app();
        type_text(&mut app, "  Neu  ");
        send(&mut app, KeyCode::Enter);
        assert_eq!(draft_description(&app), "Neu");
    }

    #[test]
    fn down_and_enter_take_a_suggestion() {
        let mut app = picker_app();
        send(&mut app, KeyCode::Enter);
        send(&mut app, KeyCode::Down);
        send(&mut app, KeyCode::Down);
        send(&mut app, KeyCode::Up);
        send(&mut app, KeyCode::Enter);
        assert_eq!(draft_description(&app), "Daily");
    }

    #[test]
    fn right_arrow_takes_a_suggestion_into_the_input_for_editing() {
        let mut app = picker_app();
        type_text(&mut app, "migr");
        send(&mut app, KeyCode::Down);
        send(&mut app, KeyCode::Right);
        assert_eq!(combo(&app).input.value(), "Datenmigration");
        assert_eq!(combo(&app).cursor, None, "the input line is selected again");

        type_text(&mut app, " Teil 3");
        send(&mut app, KeyCode::Enter);

        assert_eq!(draft_description(&app), "Datenmigration Teil 3");
    }

    #[test]
    fn enter_on_the_untouched_picker_keeps_the_current_value() {
        let mut app = picker_app();
        send(&mut app, KeyCode::Enter);
        send(&mut app, KeyCode::Enter);
        assert_eq!(draft_description(&app), "Work");
    }

    #[test]
    fn backspace_on_the_prefilled_value_clears_the_description() {
        let mut app = picker_app();
        send(&mut app, KeyCode::Backspace);
        send(&mut app, KeyCode::Enter);
        assert_eq!(draft_description(&app), "");
    }

    #[test]
    fn esc_cancels_what_was_typed_in_the_picker() {
        let mut app = picker_app();
        type_text(&mut app, "xyz");

        send(&mut app, KeyCode::Esc);
        assert!(!app.edit.as_ref().unwrap().active);
        send(&mut app, KeyCode::Down);

        assert_eq!(app.edit.as_ref().unwrap().focus, EditField::Tags);
        assert_eq!(draft_description(&app), "Work");
    }

    #[test]
    fn closed_picker_ignores_editing_shortcuts() {
        let mut app = picker_app();
        send_with_modifiers(&mut app, KeyCode::Char('u'), KeyModifiers::CONTROL);
        assert!(!app.edit.as_ref().unwrap().active);
        send(&mut app, KeyCode::Down);
        assert_eq!(draft_description(&app), "Work");
    }

    /// `Esc:Cancel` holds for the other popup pickers too: moving the cursor
    /// in the Project list and pressing Esc must not change the project.
    #[test]
    fn esc_on_project_picker_drops_the_moved_selection() {
        let mut app = edit_navigation_tests::app_with_entry_pub();
        app.start_edit_by_index(DATE, 0);
        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Project;
        session.reload_widget(&app);
        app.edit = Some(session);

        send(&mut app, KeyCode::Enter);
        send(&mut app, KeyCode::Down);
        send(&mut app, KeyCode::Esc);
        send(&mut app, KeyCode::Down);

        let edit = app.edit.as_ref().unwrap();
        assert_eq!(edit.focus, EditField::Account);
        assert_eq!(edit.draft.project, "Alpha");
    }
}

#[cfg(test)]
mod account_view_key_tests {
    use super::*;

    /// In the account view the day table's selection is off screen, so keys that
    /// act on it must do nothing — above all `x`, which would delete an entry the
    /// user cannot see.
    #[test]
    fn entry_keys_are_swallowed_in_account_view() {
        let mut app = edit_navigation_tests::app_with_entry_pub();
        let entries = |app: &App| app.file.days.values().map(Vec::len).sum::<usize>();
        let before = entries(&app);
        app.toggle_account_view();

        for code in ['x', 'n', 'p', 'L', 'e', 'c', ' '].map(KeyCode::Char) {
            assert!(handle_account_view_key(&mut app, code), "{code:?} must be consumed");
        }
        assert_eq!(entries(&app), before);
        assert!(app.edit.is_none());
        assert!(app.live_entry.is_none());

        // Global keys fall through to the main handler.
        assert!(!handle_account_view_key(&mut app, KeyCode::Char('b')));
        assert!(!handle_account_view_key(&mut app, KeyCode::Char('g')));
    }
}
