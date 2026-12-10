//! The bottom of the window: the summary bar with the totals, and above it the
//! messages panel (overlap warnings and the session log) when it has content.

use eframe::egui::{RichText, ScrollArea, Ui};

use rtime_core::model::format_hm;

use crate::app::{Action, Message, Shown};
use crate::theme::{Palette, symbol};

pub fn summary(ui: &mut Ui, shown: &Shown, pending_reload: bool, actions: &mut Vec<Action>) {
    let view = &shown.view;
    let palette = Palette::of(ui);
    ui.horizontal(|ui| {
        if let Some(summary) = shown.filter_summary() {
            ui.label(RichText::new(format!("FILTERED: {summary}")).color(palette.filtered).strong());
            if ui.small_button("Reset").clicked() {
                actions.push(Action::ResetFilters);
            }
            ui.separator();
        }
        ui.label(RichText::new(format!("Total {}", format_hm(view.totals.total_minutes))).strong());
        ui.colored_label(palette.ok, format!("Billable {}", format_hm(view.totals.billable_minutes)));
        ui.colored_label(
            palette.error,
            format!("Non-billable {}", format_hm(view.totals.non_billable_minutes())),
        );
        let entries = if view.hidden > 0 {
            format!("{} entries ({} hidden)", view.rows.len(), view.hidden)
        } else {
            format!("{} entries", view.rows.len())
        };
        ui.colored_label(palette.muted, entries);
        if !view.warnings.is_empty() {
            let n = view.warnings.len();
            ui.colored_label(palette.warn, format!("{} {n} overlap{}", symbol::WARN, if n == 1 { "" } else { "s" }));
        }
        if pending_reload {
            ui.colored_label(palette.warn, "File changed on disk: reloads when the dialog closes");
        }
    });
}

/// Whether there is anything for [`messages`] to show.
pub fn has_messages(shown: Option<&Shown>, messages: &[Message]) -> bool {
    !messages.is_empty() || shown.is_some_and(|s| !s.view.warnings.is_empty())
}

pub fn messages(ui: &mut Ui, shown: Option<&Shown>, messages: &[Message], actions: &mut Vec<Action>) {
    let palette = Palette::of(ui);
    ui.horizontal(|ui| {
        ui.strong("Messages");
        if !messages.is_empty() && ui.small_button("Clear").clicked() {
            actions.push(Action::ClearMessages);
        }
    });
    ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
        for warning in shown.map(|s| s.view.warnings.as_slice()).unwrap_or_default() {
            ui.colored_label(palette.warn, format!("{} {warning}", symbol::WARN));
        }
        for message in messages {
            let text = format!("{}  {}", message.at.format("%H:%M:%S"), message.text);
            if message.error {
                ui.colored_label(palette.error, text);
            } else {
                ui.label(text);
            }
        }
    });
}
