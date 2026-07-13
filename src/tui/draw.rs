use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, ListState, Paragraph, Row, Table, Wrap},
};

use crate::model::{format_hm, Note};
use crate::tui::edit::{form_hints, render::draw_edit_form, EDIT_FORM_HEIGHT};

use super::{
    App, AppMessageKind, DisplayRow, Panel, flatten_message_log, MESSAGES_PANEL_HEIGHT,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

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
        Constraint::Length(2),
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

fn description_cell(description: &str, tags: &[String]) -> Line<'static> {
    let mut spans = vec![Span::raw(description.to_string())];
    if !tags.is_empty() {
        if !description.is_empty() {
            spans.push(Span::raw(" "));
        }
        spans.push(Span::styled(
            format!("[{}]", tags.join(",")),
            Style::default().fg(Color::DarkGray),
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
                let desc = description_cell(&row.description, &row.tags);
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

    let mut status_spans = vec![];
    if app.persist_failed {
        status_spans.push(Span::styled(" ! ", Style::default().fg(Color::Red)));
    } else {
        status_spans.push(Span::raw("   "));
    }
    if app.watch.enabled() {
        status_spans.push(Span::styled("W● ", Style::default().fg(Color::Cyan)));
    }
    if app.live_entry.is_some() {
        status_spans.push(Span::styled("L● ", Style::default().fg(Color::Yellow)));
    }
    status_spans.extend([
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
    ]);

    if let Some(summary) = &app.validation_summary {
        status_spans.push(Span::raw("  │  "));
        status_spans.push(Span::styled(
            format!("⚠ {summary}"),
            Style::default().fg(Color::Yellow),
        ));
    }

    let line1 = Line::from(status_spans);
    let line2 = Line::from(vec![
        Span::raw("  "),
        Span::styled(hints, Style::default().fg(Color::Gray)),
    ]);
    let bar = Paragraph::new(vec![line1, line2]).style(Style::default().bg(Color::Black));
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
