use chrono::Timelike;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, Paragraph},
};
use tui_input::Input;

use crate::edit::TimeSegment;
use crate::tui::state::App;

use super::field::EditField;
use super::session::{all_fields, EditSession, EDIT_FORM_HEIGHT};
use super::widgets::FieldWidget;

pub(crate) fn draw_edit_form(f: &mut Frame, app: &App, area: Rect) {
    let Some(session) = &app.edit else {
        return;
    };

    let form_height = EDIT_FORM_HEIGHT.min(area.height);
    let form_area = if area.height >= EDIT_FORM_HEIGHT + 4 {
        Layout::vertical([Constraint::Min(1), Constraint::Length(form_height)]).split(area)[1]
    } else {
        area
    };

    let title = if session.is_creating() {
        format!(
            " New Entry — {} {}",
            session.date.format("%a %d.%m"),
            session.title_suffix()
        )
    } else {
        format!(
            " Edit Entry — {} {}",
            session.date.format("%a %d.%m"),
            session.title_suffix()
        )
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow));

    let inner = block.inner(form_area);
    f.render_widget(block, form_area);

    let mut constraints: Vec<Constraint> = all_fields()
        .iter()
        .map(|field| {
            if *field == session.focus {
                Constraint::Length(session.widget.form_height().max(1))
            } else {
                Constraint::Length(1)
            }
        })
        .collect();
    constraints.push(Constraint::Length(1));
    let rows = Layout::vertical(constraints).split(inner);

    for (i, field) in all_fields().iter().enumerate() {
        let row_area = rows[i];
        let focused = *field == session.focus;
        let label = format!("{:12}", field.label());
        let marker = if focused { "▶" } else { " " };

        if focused {
            draw_focused_field(f, session, *field, row_area, marker, &label);
        } else {
            let value = session.field_display_value(*field, app);
            let line = Line::from(vec![
                Span::raw(format!(" {marker} ")),
                Span::styled(label, Style::default().fg(Color::DarkGray)),
                Span::raw(value),
            ]);
            f.render_widget(Paragraph::new(line), row_area);
        }
    }

    let footer_area = rows[all_fields().len()];
    let overlap = session.overlap_warning(app);
    let (footer, color) = if session.discard_pending {
        ("Esc again to discard changes".to_string(), Color::DarkGray)
    } else if let Some(warning) = overlap {
        (warning, Color::Red)
    } else {
        ("Ctrl+S save · Esc discard".to_string(), Color::DarkGray)
    };
    let footer_line = Line::from(Span::styled(
        format!(" {footer}"),
        Style::default().fg(color),
    ));
    f.render_widget(Paragraph::new(footer_line), footer_area);

    if session.active {
        match &session.widget {
            FieldWidget::ListSelect { .. } => {
                draw_list_popup(f, area, session.focus.label(), &session.widget);
            }
            FieldWidget::TagSelect { .. } => {
                draw_tag_popup(f, area, session.focus.label(), &session.widget);
            }
            _ => {}
        }
    }
}

fn draw_focused_field(
    f: &mut Frame,
    session: &EditSession,
    _field: EditField,
    area: Rect,
    marker: &str,
    label: &str,
) {
    let label_color = if session.active {
        Color::Cyan
    } else {
        Color::Yellow
    };
    let label_span = Span::styled(
        format!(" {marker} {label}"),
        Style::default().fg(label_color).add_modifier(Modifier::BOLD),
    );

    match &session.widget {
        FieldWidget::DateInput { input } => draw_text_input(f, area, label_span, input),
        FieldWidget::Time {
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
            let time_spans = match segment {
                TimeSegment::Hour => vec![
                    Span::styled(format!("[{h}]"), highlight),
                    Span::styled(":", normal),
                    Span::styled(m, normal),
                ],
                TimeSegment::Minute => vec![
                    Span::styled(h, normal),
                    Span::styled(":", normal),
                    Span::styled(format!("[{m}]"), highlight),
                ],
            };
            let mut spans = vec![label_span];
            spans.extend(time_spans);
            f.render_widget(Paragraph::new(Line::from(spans)), area);
        }
        FieldWidget::BreakMinutes { minutes, .. } => {
            let line = Line::from(vec![
                label_span,
                Span::styled(
                    format!("[{minutes}] min"),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
            ]);
            f.render_widget(Paragraph::new(line), area);
        }
        FieldWidget::BillableToggle { billable } => {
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
                label_span,
                Span::styled(if *billable { "[Yes]" } else { " Yes " }, yes_style),
                Span::raw("  "),
                Span::styled(if *billable { " No " } else { "[No]" }, no_style),
            ]);
            f.render_widget(Paragraph::new(line), area);
        }
        FieldWidget::ListSelect {
            items,
            cursor,
            custom,
            ..
        } => {
            // The interactive picker lives in a popup while active (see
            // draw_list_popup); this row only ever shows the current value.
            let current = match custom {
                Some(input) => input.value().to_string(),
                None => items.get(*cursor).cloned().unwrap_or_default(),
            };
            let display = if current.is_empty() {
                "(none)".to_string()
            } else {
                current
            };
            let line = Line::from(vec![label_span, Span::raw(display), Span::raw(" ▾")]);
            f.render_widget(Paragraph::new(line), area);
        }
        FieldWidget::TagSelect { items, selected, .. } => {
            let tags = if selected.is_empty() {
                "(none)".to_string()
            } else {
                items
                    .iter()
                    .filter(|tag| selected.contains(*tag))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let line = Line::from(vec![label_span, Span::raw(tags), Span::raw(" ▾")]);
            f.render_widget(Paragraph::new(line), area);
        }
    }
}

fn draw_text_input(f: &mut Frame, area: Rect, label: Span<'_>, input: &Input) {
    // " ▶ " prefix (3 cols) + 12-column padded label.
    const LABEL_COLS: u16 = 15;
    let [label_area, input_area] =
        Layout::horizontal([Constraint::Length(LABEL_COLS), Constraint::Min(1)]).areas(area);
    f.render_widget(Paragraph::new(Line::from(label)), label_area);

    let width = input_area.width.max(1) as usize;
    let scroll = input.visual_scroll(width);
    let paragraph = Paragraph::new(input.value()).scroll((0, scroll as u16));
    f.render_widget(paragraph, input_area);
    let x = input_area.x + (input.visual_cursor().max(scroll) - scroll) as u16;
    if area.height > 0 {
        f.set_cursor_position((x, area.y));
    }
}

/// Centers a `width` x `height` rect inside `area`, clamping to fit.
fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// Popup shown while a `ListSelect` field is active. This is the single
/// place ↑/↓ are ever ambiguous with field navigation: once the popup is
/// open, it exclusively owns key input until `Enter`/`Esc` closes it.
fn draw_list_popup(f: &mut Frame, area: Rect, title: &str, widget: &FieldWidget) {
    let FieldWidget::ListSelect {
        items,
        cursor,
        custom,
        list_state,
    } = widget
    else {
        return;
    };

    let longest = items
        .iter()
        .map(|item| if item.is_empty() { 6 } else { item.chars().count() })
        .max()
        .unwrap_or(6);
    let width = ((longest as u16) + 8).clamp(24, area.width.saturating_sub(4).max(24));
    let content_rows = if custom.is_some() {
        1
    } else {
        (items.len() as u16).max(1)
    };
    let height = (content_rows + 4).clamp(5, area.height.saturating_sub(2).max(5));
    let popup_area = centered_rect(width, height, area);

    f.render_widget(Clear, popup_area);
    let block = Block::default()
        .title(format!(" Select {title} "))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let inner = block.inner(popup_area);
    f.render_widget(block, popup_area);

    let [content_area, footer_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);

    if let Some(input) = custom {
        draw_text_input(f, content_area, Span::raw("New value: "), input);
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
        let list = List::new(list_items).highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        );
        let mut state = *list_state;
        state.select(Some(*cursor));
        f.render_stateful_widget(list, content_area, &mut state);
    }

    let footer_text = if custom.is_some() {
        "Esc:Back  Enter:Accept"
    } else {
        "↑↓:Select  a:New  Enter:Accept  Esc:Cancel"
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            footer_text,
            Style::default().fg(Color::DarkGray),
        )),
        footer_area,
    );
}

fn draw_tag_popup(f: &mut Frame, area: Rect, title: &str, widget: &FieldWidget) {
    let FieldWidget::TagSelect {
        items,
        selected,
        cursor,
        add_input,
        list_state,
        ..
    } = widget
    else {
        return;
    };

    let longest = items.iter().map(|item| item.chars().count()).max().unwrap_or(6);
    let width = ((longest as u16) + 12).clamp(30, area.width.saturating_sub(4).max(30));
    let content_rows = if add_input.is_some() {
        1
    } else {
        (items.len() as u16).max(1)
    };
    let height = (content_rows + 4).clamp(5, area.height.saturating_sub(2).max(5));
    let popup_area = centered_rect(width, height, area);

    f.render_widget(Clear, popup_area);
    let block = Block::default()
        .title(format!(" Select {title} "))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan));
    let inner = block.inner(popup_area);
    f.render_widget(block, popup_area);

    let [content_area, footer_area] =
        Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).areas(inner);

    if let Some(input) = add_input {
        draw_text_input(f, content_area, Span::raw("New tag: "), input);
    } else {
        let list_items: Vec<ListItem> = items
            .iter()
            .enumerate()
            .map(|(i, tag)| {
                let prefix = if i == *cursor { "▶ " } else { "  " };
                let marker = if selected.contains(tag) { "[x]" } else { "[ ]" };
                ListItem::new(format!("{prefix}{marker} {tag}"))
            })
            .collect();
        let list = List::new(list_items).highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        );
        let mut state = *list_state;
        state.select(Some(*cursor));
        f.render_stateful_widget(list, content_area, &mut state);
    }

    let footer_text = if add_input.is_some() {
        "Esc:Back  Enter:Add"
    } else {
        "↑↓:Select  Space:Toggle  a:New  Enter:Accept  Esc:Cancel"
    };
    f.render_widget(
        Paragraph::new(Span::styled(
            footer_text,
            Style::default().fg(Color::DarkGray),
        )),
        footer_area,
    );
}
