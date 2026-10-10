use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Table},
};

use crate::model::format_hm;
use crate::tui::state::FilterKind;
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
    if app.show_help {
        draw_help(f, &app.theme, area);
    }
}

/// Every key binding outside the entry form, grouped for the `?` overlay.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Navigation",
        &[
            ("Tab / Shift+Tab", "Switch panel: Filters, Days, Messages"),
            ("↑ ↓ / k j", "Move cursor, scroll messages"),
            ("Enter / Space", "Expand day, edit entry, toggle filter"),
            ("e / c", "Expand / collapse all days"),
            ("o", "Toggle sort order"),
            ("g", "Days ↔ accounts view (Enter: drill in)"),
            ("?", "Show this help"),
            ("q", "Quit"),
        ],
    ),
    (
        "Entries",
        &[
            ("n", "New entry"),
            ("x / u", "Delete entry / undo delete"),
            ("p", "Switch project (starts a new live entry)"),
            ("L", "Toggle live tracking"),
            ("s", "Save to disk"),
            ("E", "Open file in $EDITOR"),
            ("W", "Toggle file watch"),
        ],
    ),
    (
        "Filters",
        &[
            ("a / m / w / d", "Dates: all, this month, this week, today"),
            ("< / >", "Previous / next month or week"),
            ("b", "Billable: all → billable → non-billable"),
            ("i", "Only this value, or the entry's account"),
            ("← / →", "Prev / next period (sidebar, month/week)"),
            ("R", "Reset all filters"),
        ],
    ),
];

const HELP_WIDTH: u16 = 64;

fn help_key_width() -> usize {
    HELP.iter()
        .flat_map(|(_, keys)| keys.iter())
        .map(|(key, _)| key.chars().count())
        .max()
        .unwrap_or(0)
}

fn draw_help(f: &mut Frame, theme: &Theme, area: Rect) {
    let key_width = help_key_width();
    // Drop the blank lines between sections when the terminal is too short.
    let full_height = HELP.iter().map(|(_, keys)| keys.len() + 2).sum::<usize>() + 1;
    let spaced = full_height <= area.height as usize;
    let mut lines = Vec::new();
    for (section, keys) in HELP {
        if spaced && !lines.is_empty() {
            lines.push(Line::from(""));
        }
        lines.push(Line::from(Span::styled(format!(" {section}"), theme.heading)));
        for (key, action) in *keys {
            lines.push(Line::from(vec![
                Span::styled(format!("  {key:<key_width$}  "), theme.accent),
                Span::raw(*action),
            ]));
        }
    }

    let width = area.width.min(HELP_WIDTH);
    let height = area.height.min(lines.len() as u16 + 2);
    let popup = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    let block = Block::default()
        .title(" Keys — press any key to close ")
        .borders(Borders::ALL)
        .border_style(theme.border_focused);
    f.render_widget(Clear, popup);
    f.render_widget(Paragraph::new(lines).block(block), popup);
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
    let cursor = if app.focus == Panel::Filters {
        app.selectable_indices().get(app.filter_cursor).copied()
    } else {
        None
    };

    let list_items: Vec<ListItem> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let style = if cursor == Some(i) {
                app.theme.selection
            } else if item.restricting {
                app.theme.filtered.add_modifier(Modifier::BOLD)
            } else if matches!(item.kind, FilterKind::Label) {
                app.theme.heading
            } else {
                Style::default()
            };
            ListItem::new(Line::from(item.label.clone())).style(style)
        })
        .collect();

    // Selecting the cursor row lets the list scroll it into view; the row
    // highlight itself comes from the item styles above.
    let mut state = ListState::default().with_selected(cursor);
    let list = List::new(list_items).block(block);
    f.render_stateful_widget(list, area, &mut state);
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
    let has_messages = app.messages_panel_visible();
    let edit_open = app.edit.is_some();

    let messages_height = if has_messages {
        MESSAGES_PANEL_HEIGHT
    } else {
        0
    };

    let middle_height = area.height.saturating_sub(messages_height);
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
        if app.group_by_account {
            draw_account_table(f, app, table_area);
        } else {
            draw_collapsed_table(f, app, table_area);
        }
    }
    if let Some(form_area) = form_area {
        draw_edit_form(f, app, form_area, popup_anchor(table_area, form_area));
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

/// Bordered block for the right-hand table, titled `name` plus the filter badge.
fn table_block<'a>(app: &App, name: String) -> Block<'a> {
    let mut title = vec![Span::raw(name)];
    if let Some(summary) = app.filter_summary() {
        title.push(Span::styled(
            format!(" {summary} · {} hidden ", app.hidden_entry_count()),
            app.theme.filtered.add_modifier(Modifier::REVERSED | Modifier::BOLD),
        ));
        title.push(Span::raw(" "));
    }
    Block::default()
        .title(Line::from(title))
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Entries {
            app.theme.border_focused
        } else {
            app.theme.border_idle
        })
}

/// An empty table says nothing about why it is empty; spell it out.
fn draw_empty_table(f: &mut Frame, app: &App, block: Block, area: Rect) {
    let lines = match app.filter_summary() {
        Some(summary) => vec![
            Line::from(""),
            Line::from(Span::styled(
                format!("  No entries match: {summary}"),
                app.theme.filtered.add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "  Press R to reset all filters, or a for all dates.",
                app.theme.muted,
            )),
        ],
        None => vec![
            Line::from(""),
            Line::from(Span::styled(
                "  No entries yet — press n to add one.",
                app.theme.muted,
            )),
        ],
    };
    f.render_widget(Paragraph::new(lines).block(block), area);
}

/// Billing view: one row per account with the totals of its filtered entries.
fn draw_account_table(f: &mut Frame, app: &mut App, area: Rect) {
    let block = table_block(app, " Accounts ".to_string());
    if app.account_summaries.is_empty() {
        draw_empty_table(f, app, block, area);
        return;
    }

    let theme = app.theme;
    let header = Row::new(vec![
        Cell::from("Account"),
        Cell::from("Entries"),
        Cell::from("Total"),
        Cell::from("Billable"),
        Cell::from("Non-bill."),
        Cell::from("Projects"),
    ])
    .style(theme.heading)
    .bottom_margin(1);

    let selected = app.account_table_state.selected();
    let rows: Vec<Row> = app
        .account_summaries
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let base = if selected == Some(i) { theme.selection } else { theme.text };
            let name = if s.account.is_empty() {
                Cell::from("(no account)").style(theme.adapt(base, theme.muted))
            } else {
                Cell::from(s.account.clone())
            };
            Row::new(vec![
                name,
                Cell::from(s.entry_count.to_string()),
                Cell::from(format_hm(s.total_minutes)).style(theme.adapt(base, theme.emphasis)),
                Cell::from(format_hm(s.billable_minutes)).style(theme.adapt(base, theme.ok)),
                Cell::from(format_hm(s.total_minutes - s.billable_minutes))
                    .style(theme.adapt(base, theme.error)),
                Cell::from(s.projects.clone()),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(20),
        Constraint::Length(8),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Length(10),
        Constraint::Min(10),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(theme.selection)
        .highlight_symbol("▶ ");
    f.render_stateful_widget(table, area, &mut app.account_table_state);
}

fn draw_collapsed_table(f: &mut Frame, app: &mut App, area: Rect) {
    let sort_hint = if app.newest_first { " ↓" } else { " ↑" };
    let block = table_block(app, format!(" Days{sort_hint} "));
    if app.display_rows.is_empty() {
        draw_empty_table(f, app, block, area);
        return;
    }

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

fn draw_summary(f: &mut Frame, app: &App, area: Rect) {
    let (total, billable, non_billable) = app.summary();

    let edit_hints = app.edit.as_ref().map(form_hints);
    let hints = if let Some(h) = &edit_hints {
        h.as_str()
    } else if app.focus == Panel::Filters {
        "?:Help  Tab:Focus  ↑↓:Nav  Space:Toggle  i:Only this  ←→:Period  b:Billable  R:Reset"
    } else if app.group_by_account {
        "?:Help  Tab:Focus  ↑↓:Nav  Enter:Show entries  i:Only this  g:Days  a/m/w/d:Date  </>:Period  b:Billable  R:Reset"
    } else {
        "?:Help  q:Quit  Tab:Focus  Enter:Edit  n:New  i:Only acct  g:Accounts  a/m/w/d:Date  </>:Period  b:Billable  R:Reset"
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
    if app.filter_summary().is_some() {
        status_spans.push(Span::styled(
            "FILTERED (R: reset) ",
            theme.adapt(theme.bar, theme.filtered).add_modifier(Modifier::BOLD),
        ));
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
    use ratatui::crossterm::event;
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
    /// indicator and an error message render), and the messages panel.
    fn sample_app(mode: ThemeMode) -> App {
        let mut file = TimesheetFile {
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
            filter_month: chrono::NaiveDate::default(),
            filter_week: crate::tui::state::week_start(chrono::NaiveDate::default()),
            active_tags: crate::tui::state::all_active(&all_tags),
            active_projects: crate::tui::state::all_active(&all_projects),
            active_accounts: crate::tui::state::all_active(&all_accounts),
            billable_filter: crate::tui::state::BillableFilter::All,
            theme: Theme::new(mode),
            focus: Panel::Entries,
            filter_cursor: 0,
            show_help: false,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::from([DATE]),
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

    fn open_active_field(app: &mut App, field: crate::tui::edit::EditField) {
        app.start_edit_by_index(DATE, 0);
        if let Some(mut session) = app.edit.take() {
            session.focus = field;
            session.reload_widget(app);
            session.active = true;
            app.edit = Some(session);
        }
    }

    /// Same guard with the entry edit form and its popups open, which is the
    /// only other module that names styles.
    #[test]
    fn edit_form_respects_the_theme() {
        use crate::tui::edit::EditField;
        for mode in [ThemeMode::Auto, ThemeMode::Light] {
            for field in [EditField::Tags, EditField::Description] {
                let mut app = sample_app(mode);
                open_active_field(&mut app, field);
                for cell in render(&mut app).content() {
                    assert_ne!(cell.bg, Color::Black, "black background in {mode:?} {field:?}");
                    assert_ne!(cell.fg, Color::White, "white foreground in {mode:?} {field:?}");
                }
            }
        }
    }

    #[test]
    fn description_picker_shows_favorites_and_where_suggestions_come_from() {
        use crate::config::{Favorites, FavoritesSource};
        let mut app = sample_app(ThemeMode::Auto);
        app.file.days.insert(
            DATE - chrono::Duration::days(1),
            vec![TimeEntry {
                account: "OTHER".into(),
                description: "Elsewhere".into(),
                ..entry("09:00", "10:00", true)
            }],
        );
        app.refresh_metadata();
        app.favorites = FavoritesSource::fixed(Favorites::from_pairs(&[("ACME", &["Daily"])]));
        open_active_field(&mut app, crate::tui::edit::EditField::Description);

        let text = screen_text(&render(&mut app));
        assert!(text.contains("Description — ACME"), "title names the account");
        assert!(text.contains("★ Daily"), "favorite is starred");
        assert!(text.contains("3×"), "own suggestion shows its use count");
        assert!(!text.contains("Elsewhere"), "other accounts only show up when searching");

        if let Some(edit) = &mut app.edit {
            for c in "else".chars() {
                let key = event::KeyEvent::new(event::KeyCode::Char(c), event::KeyModifiers::NONE);
                edit.widget.handle_key(&key, &event::Event::Key(key));
            }
        }
        let text = screen_text(&render(&mut app));
        assert!(text.contains("Elsewhere"), "search covers other accounts");
        assert!(text.contains("OTHER"), "foreign suggestion names its account");

        // Narrow and short terminals clip the popup instead of panicking.
        for (w, h) in [(30, 12), (12, 6)] {
            let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
            terminal.draw(|f| draw(f, &mut app)).expect("draw");
        }
    }


    /// A filtered view must be recognisable at a glance: the `FILTERED` marker and
    /// the `filtered` color appear as soon as any filter hides entries, and never
    /// without one.
    #[test]
    fn active_filter_is_marked_in_filtered_color() {
        fn marked(buffer: &ratatui::buffer::Buffer) -> (bool, bool) {
            let text: String = buffer.content().iter().map(|c| c.symbol()).collect();
            let colored = buffer
                .content()
                .iter()
                .any(|c| c.fg == Color::Magenta || c.bg == Color::Magenta);
            (text.contains("FILTERED"), colored)
        }

        for mode in [ThemeMode::Auto, ThemeMode::Light, ThemeMode::Dark] {
            let mut app = sample_app(mode);
            assert_eq!(marked(&render(&mut app)), (false, false), "{mode:?} unfiltered");

            app.cycle_billable();
            assert_eq!(marked(&render(&mut app)), (true, true), "{mode:?} filtered");
        }
    }

    fn screen_text(buffer: &ratatui::buffer::Buffer) -> String {
        buffer.content().iter().map(|c| c.symbol()).collect()
    }

    /// A filter that matches nothing explains itself instead of leaving an empty table.
    #[test]
    fn empty_filter_result_explains_how_to_reset() {
        let mut app = sample_app(ThemeMode::Auto);
        app.set_month_filter(chrono::NaiveDate::from_ymd_opt(2020, 1, 1).unwrap());
        let text = screen_text(&render(&mut app));
        assert!(text.contains("No entries match: Jan 2020"));
        assert!(text.contains("Press R to reset"));
        assert!(text.contains("FILTERED (R: reset)"));
    }

    #[test]
    fn account_view_replaces_the_day_table() {
        let mut app = sample_app(ThemeMode::Auto);
        app.toggle_account_view();
        let text = screen_text(&render(&mut app));
        assert!(text.contains("Accounts"));
        assert!(text.contains("Non-bill."));
        assert!(!text.contains("Duration"), "day table must not be drawn");
        assert!(text.contains("Enter:Show entries"));
    }

    /// Every help line must fit the overlay: border, indent, key column, gap, text.
    #[test]
    fn help_descriptions_fit_the_overlay() {
        let room = HELP_WIDTH as usize - 2 - (2 + help_key_width() + 2);
        for (_, keys) in HELP {
            for (key, action) in *keys {
                assert!(action.chars().count() <= room, "help for {key:?} is too long: {action:?}");
            }
        }
    }

    #[test]
    fn help_overlay_lists_filter_keys() {
        let mut app = sample_app(ThemeMode::Auto);
        assert!(!screen_text(&render(&mut app)).contains("Reset all filters"));
        app.show_help = true;
        let text = screen_text(&render(&mut app));
        assert!(text.contains("press any key to close"));
        assert!(text.contains("Reset all filters"));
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
