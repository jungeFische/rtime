use std::io;
use std::time::Duration;

use ratatui::{
    DefaultTerminal,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
};

use crate::watcher::WatchEvent;

use super::{
    App, AppMessageKind, DateFilter, EditWidget, FieldNavDirection, Panel, TableView, draw,
};

pub(super) fn run_loop(terminal: &mut DefaultTerminal, mut app: App) -> io::Result<()> {
    const POLL_MS: u64 = 200;

    loop {
        terminal.draw(|f| draw::draw(f, &mut app))?;

        if event::poll(Duration::from_millis(POLL_MS))?
            && let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }

                if app.edit.is_some() {
                    handle_edit_key(&mut app, &key, &Event::Key(key));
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

                // `q` and Ctrl-C always quit (with unsaved-changes guard)
                if key.code == KeyCode::Char('q')
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))
                {
                    if app.dirty && !app.quit_pending {
                        app.quit_pending = true;
                        app.push_app_message(
                            AppMessageKind::Warning,
                            "Unsaved changes — press q again to quit",
                        );
                        continue;
                    }
                    return Ok(());
                }

                match key.code {
                KeyCode::Esc => match &app.view {
                    TableView::DrillIn(_) => {
                        app.view = TableView::Collapsed;
                    }
                    TableView::Collapsed => return Ok(()),
                },

                KeyCode::Backspace => {
                    if matches!(app.view, TableView::DrillIn(_)) {
                        app.view = TableView::Collapsed;
                    }
                }

                KeyCode::Tab | KeyCode::BackTab => {
                    app.focus = app.next_focus(key.code == KeyCode::BackTab);
                }

                KeyCode::Up | KeyCode::Char('k') => match app.focus {
                    Panel::Entries => {
                        let state = match &app.view {
                            TableView::Collapsed => &mut app.collapsed_table_state,
                            TableView::DrillIn(_) => &mut app.table_state,
                        };
                        if let Some(sel) = state.selected()
                            && sel > 0 {
                                state.select(Some(sel - 1));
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
                    Panel::Entries => match &app.view {
                        TableView::Collapsed => {
                            if let Some(sel) = app.collapsed_table_state.selected()
                                && sel + 1 < app.collapsed_row_count() {
                                    app.collapsed_table_state.select(Some(sel + 1));
                                }
                        }
                        TableView::DrillIn(date) => {
                            let count = app.drill_in_rows(*date).len();
                            if let Some(sel) = app.table_state.selected()
                                && sel + 1 < count {
                                    app.table_state.select(Some(sel + 1));
                                }
                        }
                    },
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
                    Panel::Entries => match &app.view {
                        TableView::Collapsed => {
                            if let Some(date) = app.selected_day() {
                                app.view = TableView::DrillIn(date);
                                app.table_state.select(Some(0));
                            }
                        }
                        TableView::DrillIn(date) => {
                            if let Some(sel) = app.table_state.selected() {
                                app.start_edit(*date, sel);
                            }
                        }
                    },
                    Panel::Messages => {}
                },

                KeyCode::Char(' ') => match app.focus {
                    Panel::Filters => app.toggle_current_filter(),
                    Panel::Entries => {
                        if matches!(app.view, TableView::Collapsed)
                            && let Some(date) = app.selected_day() {
                                if app.expanded_days.contains(&date) {
                                    app.expanded_days.remove(&date);
                                } else {
                                    app.expanded_days.insert(date);
                                }
                                app.rebuild_display_rows();
                                app.clamp_selections();
                            }
                    }
                    Panel::Messages => {}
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
                        if app.dirty {
                            app.push_app_message(
                                AppMessageKind::Warning,
                                "Unsaved changes — save first (s) or quit without saving (q)",
                            );
                        } else {
                            app.open_external_editor(terminal);
                        }
                    }
                }

                KeyCode::Char('s') => {
                    match app.save() {
                        Ok(()) => app.push_app_message(AppMessageKind::Info, "Saved"),
                        Err(e) => app.push_app_message(AppMessageKind::Error, format!("Save failed: {e}")),
                    }
                }

                KeyCode::Char('n') => {
                    if app.focus == Panel::Entries {
                        match app.view {
                            TableView::DrillIn(date) => app.add_entry_and_start_edit(date),
                            TableView::Collapsed => {
                                let today = chrono::Local::now().date_naive();
                                app.add_entry_and_start_edit(today);
                            }
                        }
                    }
                }

                KeyCode::Char('x') => {
                    if app.focus == Panel::Entries
                        && let TableView::DrillIn(date) = app.view
                            && let Some(sel) = app.table_state.selected() {
                                app.delete_selected_entry(date, sel);
                            }
                }

                KeyCode::Char('W') => {
                    app.toggle_watch();
                }

                _ => {}
            }
            }

        if app.watch.enabled()
            && let WatchEvent::Changed = app.watch.poll(&app.path) {
                app.try_auto_reload();
            }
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

    if key.code == KeyCode::Enter {
        if let Some(edit) = &mut app.edit
            && matches!(edit.widget, EditWidget::TagSelect { add_input: Some(_), .. }) {
                edit.widget.handle_key(key, event);
                return;
            }
        app.commit_edit_field(FieldNavDirection::Stay);
        return;
    }

    if matches!(
        key.code,
        KeyCode::Tab | KeyCode::BackTab
    )
        && let Some(edit) = &mut app.edit {
            edit.widget.flush_submode_input();
        }

    match key.code {
        KeyCode::Tab => {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                app.commit_edit_field(FieldNavDirection::Prev);
            } else {
                app.commit_edit_field(FieldNavDirection::Next);
            }
            return;
        }
        KeyCode::BackTab => {
            app.commit_edit_field(FieldNavDirection::Prev);
            return;
        }
        _ => {}
    }

    if let Some(edit) = &mut app.edit {
        edit.widget.handle_key(key, event);
    }
}
