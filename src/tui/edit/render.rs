use chrono::{Datelike, Local, NaiveDate, Timelike};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph},
};
use tui_input::Input;

use rtime_core::edit::TimeSegment;
use rtime_core::suggest::Suggestion;
use crate::tui::state::App;
use crate::tui::theme::Theme;

use super::field::EditField;
use super::session::{all_fields, EditSession};
use super::widgets::{DescriptionCombo, FieldWidget, DESCRIPTION_HINTS};

pub(crate) fn draw_edit_form(f: &mut Frame, app: &App, form_area: Rect, popup_anchor: Rect) {
    let Some(session) = &app.edit else {
        return;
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
        .border_style(app.theme.border_edit);

    f.render_widget(Clear, form_area);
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
            draw_focused_field(f, &app.theme, session, *field, row_area, marker, &label);
        } else {
            let value = session.field_display_value(*field, app);
            let line = Line::from(vec![
                Span::raw(format!(" {marker} ")),
                Span::styled(label, app.theme.muted),
                Span::raw(value),
            ]);
            f.render_widget(Paragraph::new(line), row_area);
        }
    }

    let footer_area = rows[all_fields().len()];
    let overlap = session.overlap_warning(app);
    let (footer, style) = if session.discard_pending {
        ("Esc again to discard changes".to_string(), app.theme.muted)
    } else if let Some(warning) = overlap {
        (warning, app.theme.error)
    } else {
        ("Ctrl+S save · Esc discard".to_string(), app.theme.muted)
    };
    let footer_line = Line::from(Span::styled(format!(" {footer}"), style));
    f.render_widget(Paragraph::new(footer_line), footer_area);

    if session.active {
        match &session.widget {
            FieldWidget::ListSelect { .. } => {
                draw_list_popup(
                    f,
                    &app.theme,
                    popup_anchor,
                    session.focus.label(),
                    &session.widget,
                );
            }
            FieldWidget::TagSelect { .. } => {
                draw_tag_popup(
                    f,
                    &app.theme,
                    popup_anchor,
                    session.focus.label(),
                    &session.widget,
                );
            }
            FieldWidget::DescriptionCombo(combo) => {
                draw_description_popup(
                    f,
                    &app.theme,
                    popup_anchor,
                    combo,
                    Local::now().date_naive(),
                );
            }
            _ => {}
        }
    }
}

fn draw_focused_field(
    f: &mut Frame,
    theme: &Theme,
    session: &EditSession,
    _field: EditField,
    area: Rect,
    marker: &str,
    label: &str,
) {
    let label_style = if session.active {
        theme.accent
    } else {
        theme.warn
    };
    let label_span = Span::styled(format!(" {marker} {label}"), label_style.bold());

    match &session.widget {
        FieldWidget::DateInput { input } => draw_text_input(f, area, label_span, input),
        FieldWidget::Time {
            time,
            segment,
            ..
        } => {
            let h = format!("{:02}", time.hour());
            let m = format!("{:02}", time.minute());
            let highlight = theme.warn.bold();
            let normal = theme.text;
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
                Span::styled(format!("[{minutes}] min"), theme.warn.bold()),
            ]);
            f.render_widget(Paragraph::new(line), area);
        }
        FieldWidget::BillableToggle { billable } => {
            let yes_style = if *billable {
                theme.ok.bold()
            } else {
                theme.muted
            };
            let no_style = if *billable {
                theme.muted
            } else {
                theme.error.bold()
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
        FieldWidget::DescriptionCombo(combo) => {
            let current = combo.selected_text();
            let display = if current.is_empty() { "(none)" } else { current };
            let line = Line::from(vec![label_span, Span::raw(display.to_string()), Span::raw(" ▾")]);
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
fn draw_list_popup(
    f: &mut Frame,
    theme: &Theme,
    area: Rect,
    title: &str,
    widget: &FieldWidget,
) {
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
        .border_style(theme.border_focused);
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
        let list = List::new(list_items).highlight_style(theme.selection);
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
        Paragraph::new(Span::styled(footer_text, theme.muted)),
        footer_area,
    );
}

/// Longest account name shown next to a suggestion from another account.
const OTHER_ACCOUNT_COLS: usize = 20;

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// "05.10." within the current year, "05.10.25" before it.
fn format_last_used(date: NaiveDate, today: NaiveDate) -> String {
    if date.year() == today.year() {
        date.format("%d.%m.").to_string()
    } else {
        date.format("%d.%m.%y").to_string()
    }
}

/// Dimmed details right of a suggestion: other account, last use, count.
fn suggestion_meta(suggestion: &Suggestion, today: NaiveDate) -> String {
    let mut parts = Vec::new();
    if let Some(account) = &suggestion.other_account {
        parts.push(truncate(account, OTHER_ACCOUNT_COLS));
    }
    if let Some(date) = suggestion.last_used {
        parts.push(format_last_used(date, today));
    }
    if suggestion.count > 0 {
        parts.push(format!("{}×", suggestion.count));
    }
    parts.join("  ")
}

/// Popup shown while the Description field is active: an input line on top,
/// suggestions for the draft's account below.
fn draw_description_popup(
    f: &mut Frame,
    theme: &Theme,
    area: Rect,
    combo: &DescriptionCombo,
    today: NaiveDate,
) {
    let metas: Vec<String> = combo
        .visible_suggestions()
        .map(|s| suggestion_meta(s, today))
        .collect();
    let meta_cols = metas.iter().map(|m| m.chars().count()).max().unwrap_or(0);
    let meta_gap = if meta_cols > 0 { 2 } else { 0 };
    let longest_text = combo
        .visible_suggestions()
        .map(|s| s.text.chars().count())
        .chain(std::iter::once(combo.input.value().chars().count()))
        .max()
        .unwrap_or(0);

    // Borders, "▶ ", "★ ", text, gap, meta.
    let wanted = (2 + 4 + longest_text + meta_gap + meta_cols) as u16;
    let max_width = area.width.saturating_sub(4);
    let min_width = (DESCRIPTION_HINTS.chars().count() as u16 + 2).min(max_width);
    let width = wanted.clamp(min_width, max_width);
    let rows = combo.visible.len().max(1) as u16;
    let height = (rows + 4).clamp(5, area.height.saturating_sub(2).max(5));
    let popup_area = centered_rect(width, height, area);

    f.render_widget(Clear, popup_area);
    let title = if combo.account.is_empty() {
        " Description ".to_string()
    } else {
        format!(" Description — {} ", combo.account)
    };
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(theme.border_focused);
    let inner = block.inner(popup_area);
    f.render_widget(block, popup_area);

    let [input_area, list_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .areas(inner);

    // Input line. The prefilled value looks selected because typing replaces it.
    let input_selected = combo.cursor.is_none();
    let [marker_area, text_area] =
        Layout::horizontal([Constraint::Length(2), Constraint::Min(1)]).areas(input_area);
    f.render_widget(
        Paragraph::new(if input_selected { "▶ " } else { "  " }),
        marker_area,
    );
    let value = combo.input.value();
    let scroll = combo.input.visual_scroll(text_area.width.max(1) as usize);
    let text = if value.is_empty() {
        Paragraph::new(Span::styled("(none)", theme.muted))
    } else {
        let style = if combo.replace_on_type {
            theme.selection
        } else {
            theme.text
        };
        Paragraph::new(Span::styled(value.to_string(), style)).scroll((0, scroll as u16))
    };
    f.render_widget(text, text_area);
    if input_selected && text_area.height > 0 {
        let x = text_area.x + (combo.input.visual_cursor().max(scroll) - scroll) as u16;
        f.set_cursor_position((x, text_area.y));
    }

    if combo.visible.is_empty() {
        let note = if combo.suggestions.is_empty() {
            "  No descriptions used yet"
        } else {
            "  No matches — Enter keeps what you typed"
        };
        f.render_widget(Paragraph::new(Span::styled(note, theme.muted)), list_area);
    } else {
        let text_cols = (inner.width as usize)
            .saturating_sub(4 + meta_gap + meta_cols)
            .max(8);
        let list_items: Vec<ListItem> = combo
            .visible_suggestions()
            .zip(&metas)
            .enumerate()
            .map(|(i, (suggestion, meta))| {
                let prefix = if combo.cursor == Some(i) { "▶ " } else { "  " };
                let star = if suggestion.favorite {
                    Span::styled("★ ", theme.warn)
                } else {
                    Span::raw("  ")
                };
                let text = truncate(&suggestion.text, text_cols);
                let mut spans = vec![Span::raw(prefix), star];
                if meta.is_empty() {
                    spans.push(Span::raw(text));
                } else {
                    // Right-aligned, so dates and counts line up in columns.
                    spans.push(Span::raw(format!("{text:<text_cols$}")));
                    spans.push(Span::raw(" ".repeat(meta_gap)));
                    spans.push(Span::styled(format!("{meta:>meta_cols$}"), theme.muted));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();
        let list = List::new(list_items).highlight_style(theme.selection);
        let mut state = ListState::default().with_selected(combo.cursor);
        f.render_stateful_widget(list, list_area, &mut state);
    }

    f.render_widget(
        Paragraph::new(Span::styled(DESCRIPTION_HINTS, theme.muted)),
        footer_area,
    );
}

fn draw_tag_popup(
    f: &mut Frame,
    theme: &Theme,
    area: Rect,
    title: &str,
    widget: &FieldWidget,
) {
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
        .border_style(theme.border_focused);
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
        let list = List::new(list_items).highlight_style(theme.selection);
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
        Paragraph::new(Span::styled(footer_text, theme.muted)),
        footer_area,
    );
}
