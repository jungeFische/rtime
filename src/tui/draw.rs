use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, ListState, Paragraph, Row, Table, Wrap},
};

use crate::model::{format_hm, Note};
use crate::tui::edit::{form_hints, render::draw_edit_form, EDIT_FORM_HEIGHT};

use super::{
    App, DisplayRow, Panel, Theme, flatten_message_log, MESSAGES_PANEL_HEIGHT,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

pub(crate) fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let outer = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(2),
    ])
    .split(area);
    let main = Layout::horizontal([Constraint::Length(22), Constraint::Min(1)]).split(outer[1]);

    draw_title_bar(f, &app.theme, outer[0]);
    draw_filters(f, app, main[0]);
    draw_right(f, app, main[1]);
    draw_summary(f, app, outer[2]);
}

fn draw_title_bar(f: &mut Frame, theme: &Theme, area: Rect) {
    let text = Line::from(vec![
        Span::styled(" rtime ", theme.emphasis),
        Span::styled(VERSION, theme.adapt(theme.bar, theme.muted)),
    ]);
    f.render_widget(Paragraph::new(text).style(theme.bar), area);
}

fn draw_filters(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Filters ")
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Filters {
            app.theme.border_focused
        } else {
            app.theme.border_idle
        });

    let items = app.build_filter_items();
    let selectable = app.selectable_indices();

    let list_items: Vec<ListItem> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let is_cursor = app.focus == Panel::Filters
                && selectable.get(app.filter_cursor).copied() == Some(i);
            let style = if is_cursor {
                app.theme.selection
            } else if item.label.starts_with(' ')
                && !item.label.starts_with("  ")
                && !item.label.is_empty()
            {
                app.theme.heading
            } else {
                Style::default()
            };
            ListItem::new(Line::from(item.label.clone())).style(style)
        })
        .collect();

    let list = List::new(list_items).block(block);
    f.render_widget(list, area);
}

fn popup_anchor(table_area: Option<Rect>, form_area: Rect) -> Rect {
    match table_area {
        Some(table) => Rect {
            x: table.x,
            y: table.y,
            width: table.width,
            height: table.height.saturating_add(form_area.height),
        },
        None => form_area,
    }
}

fn draw_right(f: &mut Frame, app: &mut App, area: Rect) {
    let has_notes = app.notes_panel_visible();
    let has_messages = app.messages_panel_visible();
    let edit_open = app.edit.is_some();

    let messages_height = if has_messages {
        MESSAGES_PANEL_HEIGHT
    } else {
        0
    };
    let mut notes_height = if has_notes {
        (app.file.notes.len() as u16 + 2).min(8)
    } else {
        0
    };

    let form_reserve = if edit_open { EDIT_FORM_HEIGHT } else { 0 };
    if notes_height > 0 && messages_height > 0 {
        notes_height = notes_height.min(
            area.height
                .saturating_sub(messages_height + form_reserve + 1),
        );
    } else if notes_height > 0 && edit_open {
        notes_height = notes_height.min(area.height.saturating_sub(form_reserve + 1));
    }

    let middle_height = area
        .height
        .saturating_sub(notes_height)
        .saturating_sub(messages_height);
    let form_replaces_table = edit_open && middle_height < EDIT_FORM_HEIGHT + 4;

    let mut constraints = Vec::new();
    if edit_open {
        if form_replaces_table {
            constraints.push(Constraint::Min(1));
        } else {
            constraints.push(Constraint::Min(1));
            constraints.push(Constraint::Length(EDIT_FORM_HEIGHT));
        }
    } else {
        constraints.push(Constraint::Min(1));
    }
    if notes_height > 0 {
        constraints.push(Constraint::Length(notes_height));
    }
    if messages_height > 0 {
        constraints.push(Constraint::Length(messages_height));
    }
    let chunks = Layout::vertical(constraints).split(area);

    let mut idx = 0;
    let table_area = if edit_open && form_replaces_table {
        None
    } else {
        let chunk = chunks[idx];
        idx += 1;
        Some(chunk)
    };

    let form_area = if edit_open {
        let chunk = chunks[idx];
        idx += 1;
        Some(chunk)
    } else {
        None
    };

    if let Some(table_area) = table_area {
        draw_collapsed_table(f, app, table_area);
    }
    if let Some(form_area) = form_area {
        draw_edit_form(f, app, form_area, popup_anchor(table_area, form_area));
    }

    if notes_height > 0 {
        draw_notes(f, app, chunks[idx]);
        idx += 1;
    }
    if messages_height > 0 {
        draw_messages_panel(f, app, chunks[idx]);
    }
}

/// `base` is the style the row will be drawn over, so the muted tag suffix can be
/// adapted when that row is the selected (reverse-video) one.
fn description_cell(
    theme: &Theme,
    base: Style,
    description: &str,
    tags: &[String],
) -> Line<'static> {
    let mut spans = vec![Span::raw(description.to_string())];
    if !tags.is_empty() {
        if !description.is_empty() {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!("[{}]", tags.join(",")),
            theme.adapt(base, theme.muted),
        ));
    }
    Line::from(spans)
}

fn draw_collapsed_table(f: &mut Frame, app: &mut App, area: Rect) {
    let sort_hint = if app.newest_first { " ↓" } else { " ↑" };
    let block = Block::default()
        .title(format!(" Days{sort_hint} "))
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Entries {
            app.theme.border_focused
        } else {
            app.theme.border_idle
        });

    let header = Row::new(vec![
        Cell::from(""),
        Cell::from("Date"),
        Cell::from("Duration"),
        Cell::from("Break"),
        Cell::from("Bill."),
        Cell::from("Project"),
        Cell::from("Account"),
        Cell::from("Description"),
    ])
    .style(app.theme.heading)
    .bottom_margin(1);

    // Copied out so the row closure does not hold a borrow of `app` across the
    // `&mut app.collapsed_table_state` below.
    let theme = app.theme;
    // The selected row is drawn in reverse video, which inverts any color a cell
    // sets for itself. Cells on that row go through `theme.adapt` so their hue
    // survives the inversion as text instead of becoming a colored block.
    let selected = app.collapsed_table_state.selected();
    let rows: Vec<Row> = app
        .display_rows
        .iter()
        .enumerate()
        .map(|(row_index, dr)| {
            let base = if selected == Some(row_index) {
                theme.selection
            } else {
                Style::default()
            };
            match dr {
                DisplayRow::Day(si) => {
                    let s = &app.day_summaries[*si];
                    let expanded = app.expanded_days.contains(&s.date);
                    let marker = if expanded { "▼" } else { "▶" };
                    let date_label = format!(
                        "{}  ({})",
                        s.date.format("%a %d.%m"),
                        s.entry_count
                    );
                    Row::new(vec![
                        Cell::from(marker),
                        Cell::from(date_label),
                        Cell::from(format_hm(s.total_minutes)),
                        Cell::from(format_hm(s.break_minutes)),
                        Cell::from(format_hm(s.billable_minutes))
                            .style(theme.adapt(base, theme.ok)),
                        Cell::from(s.projects.clone()),
                        Cell::from(""),
                        Cell::from(""),
                    ])
                    .style(theme.emphasis)
                }
                DisplayRow::Entry(ri) => {
                    let row = &app.filtered_rows[*ri];
                    let bill = if row.billable { "✓" } else { "✗" };
                    let bill_style = theme.adapt(
                        base,
                        if row.billable { theme.ok } else { theme.error },
                    );
                    // `text` carries no hue to preserve, so reverse video already does
                    // the right thing with it; only the error tint needs adapting.
                    let row_style = if app.is_invalid_entry(row.date, row.entry_index) {
                        theme.adapt(base, theme.error)
                    } else {
                        theme.text
                    };
                    let time_range = if app.is_live_entry(row.date, row.entry_index) {
                        format!("  {} – live", row.start)
                    } else {
                        format!("  {} – {}", row.start, row.end_time)
                    };
                    let desc = description_cell(&theme, base, &row.description, &row.tags);
                    Row::new(vec![
                        Cell::from(""),
                        Cell::from(time_range),
                        Cell::from(format_hm(row.net_minutes)),
                        Cell::from(format_hm(row.break_mins as i64)),
                        Cell::from(bill).style(bill_style),
                        Cell::from(row.project.clone()),
                        Cell::from(row.account.clone()),
                        Cell::from(desc),
                    ])
                    .style(row_style)
                }
            }
        })
        .collect();

    let widths = [
        Constraint::Length(1),
        Constraint::Length(18),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Length(14),
        Constraint::Length(14),
        Constraint::Min(6),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(theme.selection)
        .highlight_symbol("▶ ");

    f.render_stateful_widget(table, area, &mut app.collapsed_table_state);
}

fn draw_notes(f: &mut Frame, app: &App, area: Rect) {
    let focused = app.focus == Panel::Notes;
    let editing = app.notes_editing;

    let border_style = if editing {
        app.theme.border_edit
    } else if focused {
        app.theme.border_focused
    } else {
        app.theme.border_idle
    };

    let title = if editing {
        " Notes [editing] "
    } else {
        " Notes "
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(border_style);

    if app.file.notes.is_empty() {
        let hint = if focused || editing {
            "  press i to add a note"
        } else {
            "  (no notes)"
        };
        let para = Paragraph::new(hint)
            .style(app.theme.muted)
            .block(block)
            .wrap(Wrap { trim: false });
        f.render_widget(para, area);
        return;
    }

    let items: Vec<ListItem> = app
        .file
        .notes
        .iter()
        .enumerate()
        .map(|(i, note)| {
            if editing && i == app.notes_cursor {
                let buf = format!("  {} █", app.notes_edit_buffer);
                ListItem::new(buf).style(app.theme.warn)
            } else {
                match note {
                    Note::Text(s) => {
                        let style = if focused && i == app.notes_cursor {
                            Style::default().add_modifier(Modifier::REVERSED)
                        } else {
                            Style::default()
                        };
                        ListItem::new(format!("  • {s}")).style(style)
                    }
                    Note::Todo { text, done } => {
                        let marker = if *done { "☑" } else { "☐" };
                        let base_style = if *done {
                            app.theme.muted
                        } else {
                            Style::default()
                        };
                        let style = if focused && i == app.notes_cursor {
                            base_style.add_modifier(Modifier::REVERSED)
                        } else {
                            base_style
                        };
                        ListItem::new(format!("  {marker} {text}")).style(style)
                    }
                }
            }
        })
        .collect();

    let mut list_state = ListState::default();
    if focused || editing {
        list_state.select(Some(app.notes_cursor));
    }

    let list = List::new(items).block(block);
    f.render_stateful_widget(list, area, &mut list_state);
}

fn draw_summary(f: &mut Frame, app: &App, area: Rect) {
    let (total, billable, non_billable) = app.summary();

    let edit_hints = app.edit.as_ref().map(form_hints);
    let notes_hints;
    let hints = if let Some(h) = &edit_hints {
        h.as_str()
    } else if app.notes_editing {
        "Esc/Enter:Done  Backspace:Delete char  (typing appends to note)"
    } else if app.focus == Panel::Notes {
        notes_hints = format!(
            "Tab:Focus  ↑↓:Nav  i/Enter:Edit  a:New Note  s:Save  q:Quit  ({} note{})",
            app.file.notes.len(),
            if app.file.notes.len() == 1 { "" } else { "s" }
        );
        notes_hints.as_str()
    } else {
        "q:Quit  Tab:Focus  ↑↓:Nav  Enter:Edit  n:New  p:Switch  u:Undo  x:Delete  s:Save  E:ExtEdit  L:Live  W:Watch  o:Sort  a/w/d:Date"
    };

    let theme = &app.theme;
    let mut status_spans = vec![];
    if app.persist_failed {
        status_spans.push(Span::styled(" ! ", theme.adapt(theme.bar, theme.error)));
    } else {
        status_spans.push(Span::raw("   "));
    }
    if app.watch.enabled() {
        status_spans.push(Span::styled("W● ", theme.adapt(theme.bar, theme.accent)));
    }
    if app.live_entry.is_some() {
        status_spans.push(Span::styled("L● ", theme.adapt(theme.bar, theme.warn)));
    }
    status_spans.extend([
        Span::raw(" Total: "),
        Span::styled(format_hm(total), theme.emphasis),
        Span::raw("  │  Billable: "),
        Span::styled(format_hm(billable), theme.adapt(theme.bar, theme.ok)),
        Span::raw("  │  Non-billable: "),
        Span::styled(format_hm(non_billable), theme.adapt(theme.bar, theme.error)),
        Span::raw("  │  "),
        Span::styled(
            format!("{} entries", app.filtered_rows.len()),
            theme.adapt(theme.bar, theme.muted),
        ),
    ]);

    if let Some(summary) = &app.validation_summary {
        status_spans.push(Span::raw("  │  "));
        status_spans.push(Span::styled(
            format!("⚠ {summary}"),
            theme.adapt(theme.bar, theme.warn),
        ));
    }

    let line1 = Line::from(status_spans);
    let line2 = Line::from(vec![
        Span::raw("  "),
        Span::styled(hints, theme.adapt(theme.bar, theme.muted)),
    ]);
    let bar = Paragraph::new(vec![line1, line2]).style(theme.bar);
    f.render_widget(bar, area);
}

fn draw_messages_panel(f: &mut Frame, app: &mut App, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }

    let inner_width = area.width.saturating_sub(2).max(1) as usize;
    app.messages_panel_width = inner_width as u16;
    let viewport = area.height.saturating_sub(2).max(1) as usize;
    app.messages_viewport_lines = viewport as u16;

    let lines = flatten_message_log(&app.message_log, inner_width);
    let overflow = lines.len() > viewport;

    if app.message_scroll_pending {
        app.message_scroll_offset = 0;
        app.message_scroll_pending = false;
    }

    let max_offset = lines.len().saturating_sub(viewport);
    if app.message_scroll_offset > max_offset {
        app.message_scroll_offset = max_offset;
    }

    let offset = app.message_scroll_offset;

    let title = if overflow {
        let start = offset + 1;
        let end = (offset + viewport).min(lines.len());
        format!(" Messages {start}-{end}/{} (↑↓) ", lines.len())
    } else if lines.is_empty() {
        " Messages ".to_string()
    } else {
        format!(" Messages 1-{}/{} ", lines.len(), lines.len())
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Messages {
            app.theme.border_focused
        } else {
            app.theme.border_idle
        });

    let items: Vec<ListItem> = lines
        .iter()
        .skip(offset)
        .take(viewport)
        .map(|line| ListItem::new(line.text.as_str()).style(app.theme.message_kind(line.kind)))
        .collect();

    let list = List::new(items).block(block);
    f.render_widget(list, area);
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashSet};
    use std::time::Instant;

    use chrono::NaiveDate;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;
    use ratatui::widgets::TableState;

    use crate::model::{EntryId, TimeEntry, TimesheetFile};
    use crate::tui::state::{AppMessage, DateFilter};
    use crate::tui::{AppMessageKind, MESSAGES_VIEWPORT_LINES, ThemeMode};
    use crate::watcher::FileWatch;

    use super::*;

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    fn entry(start: &str, end: &str, billable: bool) -> TimeEntry {
        TimeEntry {
            id: EntryId::fresh(),
            project: "Puzzle".into(),
            account: "ACME".into(),
            start: start.into(),
            end_time: Some(end.into()),
            break_mins: 30,
            billable,
            description: "Work".into(),
            tags: vec!["ops".into()],
        }
    }

    /// An app exercising as much of the palette as one frame can: a day with a
    /// billable and a non-billable entry, overlapping entries (so the validation
    /// indicator and an error message render), notes, and the messages panel.
    fn sample_app(mode: ThemeMode) -> App {
        let mut file = TimesheetFile {
            notes: vec![
                Note::Text("a plain note".into()),
                Note::Todo {
                    text: "a done todo".into(),
                    done: true,
                },
            ],
            days: Default::default(),
        };
        // A valid billable entry, a valid non-billable one, and a third that
        // overlaps the second so the invalid-entry style renders too.
        file.days.insert(
            DATE,
            vec![
                entry("09:00", "12:00", true),
                entry("13:00", "17:00", false),
                entry("16:00", "18:00", true),
            ],
        );

        let (all_tags, all_projects, all_accounts, all_descriptions) =
            crate::edit::collect_entry_metadata(&file);
        let mut app = App {
            file,
            path: std::env::temp_dir().join("rtime_draw_test.yaml"),
            date_filter: DateFilter::All,
            active_tags: all_tags.iter().cloned().collect(),
            active_projects: all_projects.iter().cloned().collect(),
            show_billable: true,
            show_non_billable: true,
            theme: Theme::new(mode),
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::from([DATE]),
            newest_first: true,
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
            edit: None,
            undo_slot: None,
            persist_failed: true,
            message_log: vec![
                AppMessage {
                    kind: AppMessageKind::Info,
                    text: "Saved".into(),
                },
                AppMessage {
                    kind: AppMessageKind::Error,
                    text: "Could not save".into(),
                },
            ],
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&std::env::temp_dir().join("rtime_draw_test.yaml"), false),
            live_entry: None,
            last_auto_save: Instant::now(),
        };
        app.recompute();
        app.collapsed_table_state.select(Some(1));
        // Guard the fixture itself: if these stop holding, the tests below quietly
        // stop covering the invalid-entry and validation-indicator styles.
        assert!(
            !app.invalid_entries.is_empty(),
            "fixture should produce an overlap"
        );
        assert!(
            app.validation_summary.is_some(),
            "fixture should produce a validation summary"
        );
        app
    }

    fn render(app: &mut App) -> ratatui::buffer::Buffer {
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).expect("terminal");
        terminal.draw(|f| draw(f, app)).expect("draw");
        terminal.backend().buffer().clone()
    }

    /// The whole point of the `auto` and `light` presets: nothing may assume a dark
    /// background. This is the regression guard against a hardcoded color creeping
    /// back into a draw function.
    #[test]
    fn light_backgrounds_are_never_assumed_dark() {
        for mode in [ThemeMode::Auto, ThemeMode::Light] {
            let mut app = sample_app(mode);
            for cell in render(&mut app).content() {
                assert_ne!(cell.bg, Color::Black, "black background in {mode:?} theme");
                assert_ne!(cell.fg, Color::White, "white foreground in {mode:?} theme");
            }
        }
    }

    /// Same guard with the entry edit form and its tag popup open, which is the
    /// only other module that names styles.
    #[test]
    fn edit_form_respects_the_theme() {
        for mode in [ThemeMode::Auto, ThemeMode::Light] {
            let mut app = sample_app(mode);
            app.start_edit_by_index(DATE, 0);
            if let Some(mut session) = app.edit.take() {
                session.focus = crate::tui::edit::EditField::Tags;
                session.reload_widget(&app);
                session.active = true;
                app.edit = Some(session);
            }
            for cell in render(&mut app).content() {
                assert_ne!(cell.bg, Color::Black, "black background in {mode:?} theme");
                assert_ne!(cell.fg, Color::White, "white foreground in {mode:?} theme");
            }
        }
    }


    /// The `dark` preset is the escape hatch that keeps the original look, so it
    /// still paints the bars black and the entry rows white. This doubles as proof
    /// that the guard above is not vacuous: the same render path does produce both
    /// of the things the other presets forbid.
    #[test]
    fn dark_preset_still_paints_the_bars() {
        let mut app = sample_app(ThemeMode::Dark);
        let buffer = render(&mut app);
        assert!(
            buffer.content().iter().any(|cell| cell.bg == Color::Black),
            "dark preset should still paint a black bar"
        );
        assert!(
            buffer.content().iter().any(|cell| cell.fg == Color::White),
            "dark preset should still paint white entry text"
        );
    }
}
