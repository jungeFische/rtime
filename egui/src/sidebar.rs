//! The filter sidebar, drawn from the view: date range, billable, and one
//! section per facet. Like the other apps, a click on a value shows only it;
//! Ctrl/⌘-click adds or removes it.

use eframe::egui::{RichText, ScrollArea, Ui};

use rtime_core::filter::{BillableFilter, DateFilter, NO_VALUE};
use rtime_core::session::View;

use crate::app::{Action, Shown};
use crate::theme::{Palette, symbol};

pub fn show(ui: &mut Ui, shown: &Shown, actions: &mut Vec<Action>) {
    let view = &shown.view;
    let palette = Palette::of(ui);
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        date_range(ui, view, &palette, actions);
        ui.separator();
        billable(ui, view, &palette, actions);
        let add = ui.input(|i| i.modifiers.command);
        for section in view.sections.iter().filter(|s| !s.values.is_empty()) {
            ui.separator();
            let active = section.values.iter().filter(|v| v.active).count();
            let title = if section.restricting {
                format!("{}  {active}/{}", section.title, section.values.len())
            } else {
                section.title.clone()
            };
            heading(ui, &title, section.restricting, &palette);
            if ui.radio(!section.restricting, "All").clicked() {
                actions.push(Action::ShowAll(section.facet));
            }
            for value in &section.values {
                let mut label = RichText::new(&value.label);
                if value.name == NO_VALUE {
                    label = label.italics().color(palette.muted);
                }
                let clicked = ui
                    .radio(section.restricting && value.active, label)
                    .on_hover_text("Click: only this · Ctrl/⌘-click: add or remove")
                    .clicked();
                if clicked {
                    actions.push(if add {
                        Action::Toggle(section.facet, value.name.clone())
                    } else {
                        Action::ShowOnly(section.facet, value.name.clone())
                    });
                }
            }
        }
        ui.separator();
        if ui.button("Reset filters").clicked() {
            actions.push(Action::ResetFilters);
        }
    });
}

fn heading(ui: &mut Ui, title: &str, restricting: bool, palette: &Palette) {
    let text = RichText::new(title).strong();
    ui.label(if restricting { text.color(palette.filtered) } else { text });
}

fn date_range(ui: &mut Ui, view: &View, palette: &Palette, actions: &mut Vec<Action>) {
    let date = view.filters.date;
    heading(ui, "Date range", date != DateFilter::All, palette);
    if ui.radio(date == DateFilter::All, "All").clicked() {
        actions.push(Action::SetDateRange(DateFilter::All));
    }
    for (range, label, unit) in [
        (DateFilter::Month, &view.labels.month, "month"),
        (DateFilter::Week, &view.labels.week, "week"),
    ] {
        ui.horizontal(|ui| {
            if ui.radio(date == range, label.as_str()).clicked() {
                actions.push(Action::SetDateRange(range));
            }
            if ui.small_button(symbol::PREVIOUS).on_hover_text(format!("Previous {unit}")).clicked() {
                actions.push(Action::StepPeriod(range, -1));
            }
            if ui.small_button(symbol::NEXT).on_hover_text(format!("Next {unit}")).clicked() {
                actions.push(Action::StepPeriod(range, 1));
            }
        });
    }
    if ui.radio(date == DateFilter::Today, "Today").clicked() {
        actions.push(Action::SetDateRange(DateFilter::Today));
    }
}

fn billable(ui: &mut Ui, view: &View, palette: &Palette, actions: &mut Vec<Action>) {
    let current = view.filters.billable;
    heading(ui, "Billable", current != BillableFilter::All, palette);
    for (value, label) in [
        (BillableFilter::All, "All"),
        (BillableFilter::Billable, "Billable"),
        (BillableFilter::NonBillable, "Non-billable"),
    ] {
        if ui.radio(current == value, label).clicked() {
            actions.push(Action::SetBillable(value));
        }
    }
}
