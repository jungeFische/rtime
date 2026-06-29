use chrono::Timelike;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, ListState, Paragraph, Row, Table, Wrap},
};

use crate::edit::TimeSegment;
use crate::model::{format_hm, Note};

use super::{
    App, AppMessageKind, DisplayRow, EditField, EditState, EditWidget, Panel,
    flatten_message_log, MESSAGES_PANEL_HEIGHT,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn edit_overlay_title(edit: &EditState) -> String {
    if edit.creating {
        " Creating Entry ".to_string()
    } else {
        format!(" Edit: {} ", edit.field.label())
    }
}

fn edit_overlay_subtitle(edit: &EditState, suffix: &str) -> String {
    if edit.creating {
        format!(" Creating Entry{suffix} ")
    } else {
        format!(" Edit: {field}{suffix} ", field = edit.field.label())
    }
}

fn edit_summary_hints(edit: &EditState) -> String {
    let base = edit.widget.edit_hints();
    if !edit.creating {
        return base.to_string();
    }
    let mut hints = base
        .replace("Esc:Cancel", "Esc:Discard & cancel")
        .replace("Esc:Back", "Esc:Discard & cancel");
    if matches!(edit.field, EditField::Tags) && !edit.widget.in_submode() {
        hints = hints.replace("Tab:Next", "Tab:Finish & save");
    }
    hints
}

fn message_kind_color(kind: AppMessageKind) -> Color {
    match kind {
        AppMessageKind::Error => Color::Red,
        AppMessageKind::Warning | AppMessageKind::Validation => Color::Yellow,
        AppMessageKind::Info => Color::Cyan,
    }
}

pub(crate) fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let outer = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(area);
    let main = Layout::horizontal([Constraint::Length(22), Constraint::Min(1)]).split(outer[1]);

    draw_title_bar(f, outer[0]);
    draw_filters(f, app, main[0]);
    draw_right(f, app, main[1]);
    draw_summary(f, app, outer[2]);
}

fn draw_title_bar(f: &mut Frame, area: Rect) {
    let text = Line::from(vec![
        Span::styled(" rtime ", Style::default().add_modifier(Modifier::BOLD)),
        Span::styled(VERSION, Style::default().fg(Color::DarkGray)),
    ]);
    f.render_widget(
        Paragraph::new(text).style(Style::default().bg(Color::Black)),
        area,
    );
}

fn draw_filters(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Filters ")
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Filters {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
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
                Style::default().bg(Color::DarkGray).fg(Color::White)
            } else if item.label.starts_with(' ')
                && !item.label.starts_with("  ")
                && !item.label.is_empty()
            {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(item.label.clone())).style(style)
        })
        .collect();

    let list = List::new(list_items).block(block);
    f.render_widget(list, area);
}

fn draw_right(f: &mut Frame, app: &mut App, area: Rect) {
    let has_notes = app.notes_panel_visible();
    let has_messages = app.messages_panel_visible();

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
    if notes_height > 0 && messages_height > 0 {
        notes_height = notes_height.min(area.height.saturating_sub(messages_height + 1));
    }

    let mut constraints = vec![Constraint::Min(1)];
    if notes_height > 0 {
        constraints.push(Constraint::Length(notes_height));
    }
    if messages_height > 0 {
        constraints.push(Constraint::Length(messages_height));
    }
    let chunks = Layout::vertical(constraints).split(area);

    draw_collapsed_table(f, app, chunks[0]);
    if app.edit.is_some() {
        draw_edit_overlay(f, app, chunks[0]);
    }

    let mut idx = 1;
    if notes_height > 0 {
        draw_notes(f, app, chunks[idx]);
        idx += 1;
    }
    if messages_height > 0 {
        draw_messages_panel(f, app, chunks[idx]);
    }
}

fn draw_collapsed_table(f: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::default()
        .title(" Days ")
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Entries {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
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
    .style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )
    .bottom_margin(1);

    let rows: Vec<Row> = app
        .display_rows
        .iter()
        .map(|dr| match dr {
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
                        .style(Style::default().fg(Color::Green)),
                    Cell::from(s.projects.clone()),
                    Cell::from(""),
                    Cell::from(""),
                ])
                .style(Style::default().add_modifier(Modifier::BOLD))
            }
            DisplayRow::Entry(ri) => {
                let row = &app.filtered_rows[*ri];
                let bill = if row.billable { "✓" } else { "✗" };
                let bill_style = if row.billable {
                    Style::default().fg(Color::Green)
                } else {
                    Style::default().fg(Color::Red)
                };
                let row_style = if app.is_invalid_entry(row.date, row.entry_index) {
                    Style::default().fg(Color::Red)
                } else {
                    Style::default().fg(Color::White)
                };
                let time_range = if app.is_live_entry(row.date, row.entry_index) {
                    format!("  {} – live", row.start)
                } else {
                    format!("  {} – {}", row.start, row.end_time)
                };
                Row::new(vec![
                    Cell::from(""),
                    Cell::from(time_range),
                    Cell::from(format_hm(row.net_minutes)),
                    Cell::from(format_hm(row.break_mins as i64)),
                    Cell::from(bill).style(bill_style),
                    Cell::from(row.project.clone()),
                    Cell::from(row.account.clone()),
                    Cell::from(row.description.clone()),
                ])
                .style(row_style)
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
        Constraint::Length(10),
        Constraint::Min(10),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    f.render_stateful_widget(table, area, &mut app.collapsed_table_state);
}

fn draw_edit_overlay(f: &mut Frame, app: &App, area: Rect) {
    let Some(edit) = &app.edit else {
        return;
    };

    let height = edit.widget.overlay_height();
    let overlay_area =
        Layout::vertical([Constraint::Min(1), Constraint::Length(height)]).split(area)[1];
    let block = Block::default()
        .title(edit_overlay_title(edit))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow));

    match &edit.widget {
        EditWidget::DateInput { input } => {
            let width = overlay_area.width.saturating_sub(2) as usize;
            let scroll = input.visual_scroll(width);
            let paragraph = Paragraph::new(input.value())
                .style(Style::default().fg(Color::White))
                .scroll((0, scroll as u16))
                .block(block);
            f.render_widget(paragraph, overlay_area);
            let x = input.visual_cursor().max(scroll) - scroll + 1;
            f.set_cursor_position((overlay_area.x + x as u16, overlay_area.y + 1));
        }
        EditWidget::Time {
            time,
            segment,
            ..
        } => {
            let h = format!("{:02}", time.hour());
            let m = format!("{:02}", time.minute());
            let highlight = Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD);
            let normal = Style::default().fg(Color::White);
            let line = match segment {
                TimeSegment::Hour => Line::from(vec![
                    Span::styled(format!("[{h}]"), highlight),
                    Span::styled(":", normal),
                    Span::styled(m, normal),
                ]),
                TimeSegment::Minute => Line::from(vec![
                    Span::styled(h, normal),
                    Span::styled(":", normal),
                    Span::styled(format!("[{m}]"), highlight),
                ]),
            };
            let paragraph = Paragraph::new(line).block(block);
            f.render_widget(paragraph, overlay_area);
        }
        EditWidget::BreakMinutes { minutes, .. } => {
            let highlight = Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD);
            let line = Line::from(vec![
                Span::raw("Break: "),
                Span::styled(format!("[{minutes}]"), highlight),
                Span::raw(" min"),
            ]);
            let paragraph = Paragraph::new(line).block(block);
            f.render_widget(paragraph, overlay_area);
        }
        EditWidget::BillableToggle { billable } => {
            let yes_style = if *billable {
                Style::default()
                    .fg(Color::Green)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            let no_style = if *billable {
                Style::default().fg(Color::DarkGray)
            } else {
                Style::default()
                    .fg(Color::Red)
                    .add_modifier(Modifier::BOLD)
            };
            let line = Line::from(vec![
                Span::styled(if *billable { "[Yes]" } else { " Yes " }, yes_style),
                Span::raw("  "),
                Span::styled(if *billable { " No " } else { "[No]" }, no_style),
            ]);
            let paragraph = Paragraph::new(line).block(block);
            f.render_widget(paragraph, overlay_area);
        }
        EditWidget::ListSelect {
            items,
            cursor,
            custom,
            list_state,
        } => {
            if let Some(input) = custom {
                let width = overlay_area.width.saturating_sub(2) as usize;
                let scroll = input.visual_scroll(width);
                let paragraph = Paragraph::new(input.value())
                    .style(Style::default().fg(Color::White))
                    .scroll((0, scroll as u16))
                    .block(block.title(edit_overlay_subtitle(edit, " (new)")));
                f.render_widget(paragraph, overlay_area);
                let x = input.visual_cursor().max(scroll) - scroll + 1;
                f.set_cursor_position((overlay_area.x + x as u16, overlay_area.y + 1));
            } else {
                let list_items: Vec<ListItem> = items
                    .iter()
                    .enumerate()
                    .map(|(i, item)| {
                        let prefix = if i == *cursor { "▶ " } else { "  " };
                        let label = if item.is_empty() { "(none)" } else { item.as_str() };
                        ListItem::new(format!("{prefix}{label}"))
                    })
                    .collect();
                let list = List::new(list_items)
                    .block(block)
                    .highlight_style(
                        Style::default()
                            .bg(Color::DarkGray)
                            .add_modifier(Modifier::BOLD),
                    );
                let mut state = *list_state;
                state.select(Some(*cursor));
                f.render_stateful_widget(list, overlay_area, &mut state);
            }
        }
        EditWidget::TagSelect {
            items,
            selected,
            cursor,
            add_input,
            list_state,
            ..
        } => {
            if let Some(input) = add_input {
                let width = overlay_area.width.saturating_sub(2) as usize;
                let scroll = input.visual_scroll(width);
                let paragraph = Paragraph::new(input.value())
                    .style(Style::default().fg(Color::White))
                    .scroll((0, scroll as u16))
                    .block(block.title(if edit.creating {
                        " Creating Entry (add) ".to_string()
                    } else {
                        " Edit: Tags (add) ".to_string()
                    }));
                f.render_widget(paragraph, overlay_area);
                let x = input.visual_cursor().max(scroll) - scroll + 1;
                f.set_cursor_position((overlay_area.x + x as u16, overlay_area.y + 1));
            } else {
                let list_items: Vec<ListItem> = items
                    .iter()
                    .enumerate()
                    .map(|(i, tag)| {
                        let marker = if selected.contains(tag) { "☑" } else { "☐" };
                        let prefix = if i == *cursor { "▶" } else { " " };
                        ListItem::new(format!(" {prefix} {marker} {tag}"))
                    })
                    .collect();
                let list = List::new(list_items)
                    .block(block.title(if edit.creating {
                        " Creating Entry: Tags ".to_string()
                    } else {
                        " Edit: Tags ".to_string()
                    }))
                    .highlight_style(
                        Style::default()
                            .bg(Color::DarkGray)
                            .add_modifier(Modifier::BOLD),
                    );
                let mut state = *list_state;
                state.select(Some(*cursor));
                f.render_stateful_widget(list, overlay_area, &mut state);
            }
        }
    }
}

fn draw_notes(f: &mut Frame, app: &App, area: Rect) {
    let focused = app.focus == Panel::Notes;
    let editing = app.notes_editing;

    let border_style = if editing {
        Style::default().fg(Color::Yellow)
    } else if focused {
        Style::default().fg(Color::Cyan)
    } else {
        Style::default().fg(Color::DarkGray)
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
        // Empty state: show a hint paragraph so the panel has visible content.
        let hint = if focused || editing {
            "  press i to add a note"
        } else {
            "  (no notes)"
        };
        let para = Paragraph::new(hint)
            .style(Style::default().fg(Color::DarkGray))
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
                // Show the live edit buffer with a block cursor indicator.
                let buf = format!("  {} █", app.notes_edit_buffer);
                ListItem::new(buf).style(Style::default().fg(Color::Yellow))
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
                            Style::default().fg(Color::DarkGray)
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

    let edit_hints = app.edit.as_ref().map(edit_summary_hints);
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
        "q:Quit  Tab:Focus  ↑↓:Nav  Enter/Space:Expand  e:Expand All  c:Collapse All  E:ExtEdit  n:New  x:Delete  s:Save  a/w/d:Date  L:Live  W:Watch"
    };

    let mut spans = vec![
        Span::raw(if app.dirty { " *" } else { "  " }),
    ];
    if app.watch.enabled() {
        spans.push(Span::styled("W● ", Style::default().fg(Color::Cyan)));
    }
    if app.live_entry.is_some() {
        spans.push(Span::styled("L● ", Style::default().fg(Color::Yellow)));
    }
    spans.extend([
        Span::raw(" Total: "),
        Span::styled(
            format_hm(total),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  │  Billable: "),
        Span::styled(format_hm(billable), Style::default().fg(Color::Green)),
        Span::raw("  │  Non-billable: "),
        Span::styled(format_hm(non_billable), Style::default().fg(Color::Red)),
        Span::raw("  │  "),
        Span::styled(
            format!("{} entries", app.filtered_rows.len()),
            Style::default().fg(Color::Gray),
        ),
        Span::raw("  │  "),
        Span::styled(hints, Style::default().fg(Color::Gray)),
    ]);

    if let Some(summary) = &app.validation_summary {
        spans.push(Span::raw("  │  "));
        spans.push(Span::styled(
            format!("⚠ {summary}"),
            Style::default().fg(Color::Yellow),
        ));
    }

    let text = Line::from(spans);
    let bar = Paragraph::new(text).style(Style::default().bg(Color::Black));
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
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let items: Vec<ListItem> = lines
        .iter()
        .skip(offset)
        .take(viewport)
        .map(|line| {
            ListItem::new(line.text.as_str())
                .style(Style::default().fg(message_kind_color(line.kind)))
        })
        .collect();

    let list = List::new(items).block(block);
    f.render_widget(list, area);
}
