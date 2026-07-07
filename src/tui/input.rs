use std::io;
use std::time::Duration;

use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
};

use crate::watcher::WatchEvent;

use super::{
    edit::EditField,
    App, AppMessageKind, DateFilter, DisplayRow, Panel, draw,
};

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

                if app.notes_editing {
                    handle_notes_edit_key(&mut app, key.code);
                    continue;
                }

                if app.focus == Panel::Notes {
                    match key.code {
                        KeyCode::Up | KeyCode::Char('k') => {
                            if app.notes_cursor > 0 {
                                app.notes_cursor -= 1;
                            }
                        }
                        KeyCode::Down | KeyCode::Char('j') => {
                            let max = app.file.notes.len().saturating_sub(1);
                            if app.notes_cursor < max {
                                app.notes_cursor += 1;
                            }
                        }
                        KeyCode::Char('i') | KeyCode::Enter => {
                            app.start_notes_edit();
                        }
                        KeyCode::Char('a') => {
                            app.notes_cursor = app.file.notes.len();
                            app.start_notes_edit();
                        }
                        _ => {}
                    }
                    if matches!(
                        key.code,
                        KeyCode::Up
                            | KeyCode::Down
                            | KeyCode::Char('k')
                            | KeyCode::Char('j')
                            | KeyCode::Char('i')
                            | KeyCode::Enter
                            | KeyCode::Char('a')
                    ) {
                        continue;
                    }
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
                    Panel::Notes => {}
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
                    Panel::Notes => {}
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
                    Panel::Messages | Panel::Notes => {}
                },

                KeyCode::Char(' ') => match app.focus {
                    Panel::Filters => app.toggle_current_filter(),
                    Panel::Entries => {
                        if let Some(date) = app.selected_day() {
                            app.toggle_day_expansion(date);
                        }
                    }
                    Panel::Messages | Panel::Notes => {}
                },

                KeyCode::Char('a') => {
                    app.date_filter = DateFilter::All;
                    app.recompute();
                }
                KeyCode::Char('w') => {
                    app.date_filter = DateFilter::ThisWeek;
                    app.recompute();
                }
                KeyCode::Char('d') => {
                    app.date_filter = DateFilter::Today;
                    app.recompute();
                }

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

fn handle_edit_key(app: &mut App, key: &event::KeyEvent, event: &Event) {
    if key.code == KeyCode::Esc {
        if let Some(edit) = &mut app.edit
            && edit.widget.in_submode() {
                edit.widget.cancel_submode();
                return;
            }
        app.cancel_edit();
        return;
    }

    // Any other key aborts a pending discard confirmation.
    if let Some(edit) = &mut app.edit {
        edit.discard_pending = false;
    }

    if key.code == KeyCode::Char('s') && key.modifiers.contains(KeyModifiers::CONTROL) {
        app.save_edit();
        return;
    }

    if key.code == KeyCode::Enter {
        if let Some(edit) = &mut app.edit
            && matches!(edit.widget, super::FieldWidget::TagSelect { add_input: Some(_), .. }) {
                edit.widget.handle_key(key, event);
                return;
            }
        if let Some(edit) = &app.edit {
            if edit.focus == EditField::Tags {
                app.save_edit();
            } else if let Some(mut session) = app.edit.take() {
                session.move_focus(app, 1);
                app.edit = Some(session);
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
            if let Some(mut session) = app.edit.take() {
                session.move_focus(app, delta);
                app.edit = Some(session);
            }
            return;
        }
        KeyCode::BackTab => {
            if let Some(mut session) = app.edit.take() {
                session.move_focus(app, -1);
                app.edit = Some(session);
            }
            return;
        }
        KeyCode::Up => {
            if let Some(edit) = &app.edit
                && edit.widget.in_submode() {
                    if let Some(edit) = &mut app.edit {
                        edit.widget.handle_key(key, event);
                    }
                    return;
                }
            if let Some(mut session) = app.edit.take() {
                session.move_focus(app, -1);
                app.edit = Some(session);
            }
            return;
        }
        KeyCode::Down => {
            if let Some(edit) = &app.edit
                && edit.widget.in_submode() {
                    if let Some(edit) = &mut app.edit {
                        edit.widget.handle_key(key, event);
                    }
                    return;
                }
            if let Some(mut session) = app.edit.take() {
                session.move_focus(app, 1);
                app.edit = Some(session);
            }
            return;
        }
        _ => {}
    }

    if let Some(edit) = &mut app.edit {
        edit.widget.handle_key(key, event);
    }
}

fn handle_notes_edit_key(app: &mut App, code: KeyCode) {
    match code {
        KeyCode::Char(c) => {
            app.notes_edit_buffer.push(c);
        }
        KeyCode::Backspace => {
            app.notes_edit_buffer.pop();
        }
        KeyCode::Enter => {
            app.commit_notes_edit();
        }
        KeyCode::Esc => {
            app.cancel_notes_edit();
        }
        _ => {}
    }
}
