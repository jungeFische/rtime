//! The day table: one row per day with its totals; an expanded day shows its
//! entries below it. Click selects (and opens or closes a day), double-click
//! edits an entry, right-click offers the rest.

use eframe::egui::{Align, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder, TableRow};

use rtime_core::filter::{DaySummary, FlatRow};
use rtime_core::model::format_hm;
use rtime_core::session::EntryRef;

use crate::app::{Action, DisplayRow, Selected, Selection, Shown, UiState, display_rows};
use crate::theme::{Palette, symbol};

const ROW_HEIGHT: f32 = 22.0;

pub struct Context<'a> {
    pub shown: &'a Shown,
    pub ui: &'a UiState,
    pub selected: Option<Selected>,
    pub scroll_to_selection: bool,
}

pub fn show(ui: &mut Ui, cx: &Context, actions: &mut Vec<Action>) {
    let view = &cx.shown.view;
    let palette = Palette::of(ui);
    if view.days.is_empty() {
        empty(ui, cx.shown, actions);
        return;
    }
    let rows = display_rows(cx.shown, cx.ui);
    let selected_index = cx.selected.and_then(|sel| {
        rows.iter().position(|row| match (row, sel) {
            (DisplayRow::Day(i), Selected::Day(date)) => view.days[*i].date == date,
            (DisplayRow::Entry(i), Selected::Entry(at)) => {
                let r = &view.rows[*i];
                r.date == at.date && r.entry_index == at.index
            }
            _ => false,
        })
    });

    let mut table = TableBuilder::new(ui)
        .id_salt("days")
        .striped(true)
        .resizable(true)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::exact(18.0))
        .column(Column::initial(140.0).at_least(90.0))
        .column(Column::initial(220.0).at_least(80.0).clip(true))
        .column(Column::initial(80.0).at_least(60.0))
        .column(Column::initial(80.0).at_least(60.0))
        .column(Column::initial(60.0).at_least(40.0))
        .column(Column::remainder().at_least(120.0).clip(true))
        .column(Column::exact(28.0));
    if cx.scroll_to_selection && let Some(index) = selected_index {
        table = table.scroll_to_row(index, None);
    }
    table
        .header(ROW_HEIGHT, |mut header| {
            for title in ["", "Date / time", "Entries / project", "Total", "Billable", "Break", "Projects / description", ""] {
                header.col(|ui| {
                    ui.strong(title);
                });
            }
        })
        .body(|body| {
            body.rows(ROW_HEIGHT, rows.len(), |mut row| {
                let index = row.index();
                row.set_selected(selected_index == Some(index));
                match rows[index] {
                    DisplayRow::Day(i) => day_row(&mut row, &view.days[i], cx, &palette, actions),
                    DisplayRow::Entry(i) => entry_row(&mut row, &view.rows[i], cx, &palette, actions),
                }
            });
        });
}

fn empty(ui: &mut Ui, shown: &Shown, actions: &mut Vec<Action>) {
    ui.add_space(24.0);
    ui.vertical_centered(|ui| {
        if shown.view.total_entries > 0 {
            ui.label("No entries match the filters.");
            if ui.button("Reset filters").clicked() {
                actions.push(Action::ResetFilters);
            }
        } else {
            ui.label("No entries yet.");
            if ui.button("New entry today").clicked() {
                actions.push(Action::NewEntryToday);
            }
        }
    });
}

fn right(ui: &mut Ui, text: impl Into<RichText>) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.label(text.into());
    });
}

fn day_row(row: &mut TableRow, day: &DaySummary, cx: &Context, palette: &Palette, actions: &mut Vec<Action>) {
    let expanded = cx.ui.expanded_days.contains(&day.date);
    let today = day.date == cx.shown.view.today;
    row.col(|ui| {
        ui.label(if expanded { symbol::EXPANDED } else { symbol::COLLAPSED });
    });
    row.col(|ui| {
        let text = RichText::new(day.date.format("%a %d.%m.%Y").to_string()).strong();
        ui.label(if today { text.color(palette.emphasis) } else { text });
    });
    row.col(|ui| {
        let noun = if day.entry_count == 1 { "entry" } else { "entries" };
        ui.label(format!("{} {noun}", day.entry_count));
    });
    row.col(|ui| right(ui, RichText::new(format_hm(day.total_minutes)).strong()));
    row.col(|ui| right(ui, format_hm(day.billable_minutes)));
    row.col(|ui| {
        if day.break_minutes > 0 {
            right(ui, format_hm(day.break_minutes));
        }
    });
    row.col(|ui| {
        ui.colored_label(palette.muted, &day.projects);
    });
    row.col(|ui| {
        if ui.small_button("+").on_hover_text("New entry on this day").clicked() {
            actions.push(Action::NewEntry(day.date));
        }
    });
    let response = row.response();
    if response.clicked() {
        actions.push(Action::Select(Selection::Day(day.date)));
        actions.push(Action::ToggleDay(day.date));
    }
    response.context_menu(|ui| {
        if ui.button("New entry on this day…").clicked() {
            actions.push(Action::NewEntry(day.date));
            ui.close();
        }
    });
}

fn entry_row(row: &mut TableRow, entry: &FlatRow, cx: &Context, palette: &Palette, actions: &mut Vec<Action>) {
    let view = &cx.shown.view;
    let at = EntryRef {
        date: entry.date,
        index: entry.entry_index,
    };
    let live = view.live == Some(at);
    let invalid = cx.shown.is_invalid(entry.date, entry.entry_index);
    row.col(|ui| {
        if live {
            ui.colored_label(palette.emphasis, symbol::LIVE).on_hover_text("Being tracked");
        } else if invalid {
            ui.colored_label(palette.warn, symbol::WARN).on_hover_text("Overlaps another entry");
        }
    });
    row.col(|ui| {
        let text = RichText::new(format!("  {}–{}", entry.start, entry.end_time)).monospace();
        ui.label(if invalid { text.color(palette.warn) } else { text });
    });
    row.col(|ui| {
        if entry.project.is_empty() {
            ui.colored_label(palette.muted, RichText::new("(no project)").italics());
        } else {
            ui.label(&entry.project);
        }
        if !entry.account.is_empty() {
            ui.colored_label(palette.muted, format!("· {}", entry.account));
        }
    });
    row.col(|ui| {
        let text = RichText::new(format_hm(entry.net_minutes));
        right(ui, if live { text.color(palette.emphasis) } else { text });
    });
    row.col(|ui| {
        if entry.billable {
            right(ui, format_hm(entry.net_minutes));
        } else {
            right(ui, RichText::new("–").color(palette.muted));
        }
    });
    row.col(|ui| {
        if entry.break_mins > 0 {
            right(ui, format!("{}min", entry.break_mins));
        }
    });
    row.col(|ui| {
        ui.label(&entry.description);
        for tag in &entry.tags {
            ui.label(RichText::new(tag).small().background_color(ui.visuals().faint_bg_color));
        }
    });
    row.col(|_| {});
    let response = row.response();
    if response.clicked()
        && let Some(id) = cx.shown.id_at(at)
    {
        actions.push(Action::Select(Selection::Entry(id)));
    }
    if response.double_clicked() {
        actions.push(Action::EditEntry(at));
    }
    response.context_menu(|ui| {
        if ui.button("Edit…").clicked() {
            actions.push(Action::EditEntry(at));
            ui.close();
        }
        if live {
            if ui.button("Stop tracking").clicked() {
                actions.push(Action::StopLive);
                ui.close();
            }
        } else if ui
            .button("Track from now")
            .on_hover_text("Today's newest entry continues; any other entry is tracked again as a copy for today")
            .clicked()
        {
            actions.push(Action::StartLive(at));
            ui.close();
        }
        ui.separator();
        if ui.button("Delete…").clicked() {
            actions.push(Action::AskDelete(at));
            ui.close();
        }
    });
}

