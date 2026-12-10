//! The bar at the top: file, live tracking, and how the table is shown.

use eframe::egui::{Label, RichText, Sides, Ui};

use rtime_core::model::format_hm;
use rtime_core::session::Session;

use crate::app::{Action, Shown, UiState};
use crate::theme::{Palette, symbol};

pub fn show(ui: &mut Ui, session: Option<&Session>, shown: Option<&Shown>, state: &UiState, actions: &mut Vec<Action>) {
    let palette = Palette::of(ui);
    let (Some(session), Some(shown)) = (session, shown) else {
        if ui.button("Open…").on_hover_text("Ctrl/⌘+O").clicked() {
            actions.push(Action::PickFile);
        }
        return;
    };
    let mut left = Vec::new();
    let mut right = Vec::new();
    // The controls on the right come first; the path gets what is left and is cut short.
    Sides::new().shrink_left().truncate().show(
        ui,
        |ui| {
            if ui.button("Open…").on_hover_text("Ctrl/⌘+O").clicked() {
                left.push(Action::PickFile);
            }
            if ui.button("Reload").on_hover_text("Ctrl/⌘+R").clicked() {
                left.push(Action::Reload);
            }
            ui.add(Label::new(RichText::new(&shown.view.path).color(palette.muted)))
                .on_hover_text(&shown.view.path);
        },
        |ui| {
            if !state.group_by_account {
                let order = if state.newest_first { "Newest first" } else { "Oldest first" };
                if ui.button(order).clicked() {
                    right.push(Action::ToggleOrder);
                }
                if ui.button("Collapse all").clicked() {
                    right.push(Action::CollapseAll);
                }
                if ui.button("Expand all").clicked() {
                    right.push(Action::ExpandAll);
                }
            }
            if ui.selectable_label(state.group_by_account, "Accounts").clicked() {
                right.push(Action::SetGrouping(true));
            }
            if ui
                .selectable_label(!state.group_by_account, "Days")
                .on_hover_text("Ctrl/⌘+G switches")
                .clicked()
            {
                right.push(Action::SetGrouping(false));
            }
            ui.separator();
            live(ui, session, shown, &palette, &mut right);
        },
    );
    actions.extend(left);
    actions.extend(right);
}

/// Right to left: Switch project, then Stop and the running entry.
fn live(ui: &mut Ui, session: &Session, shown: &Shown, palette: &Palette, actions: &mut Vec<Action>) {
    if ui
        .button("Switch project")
        .on_hover_text("Stop the running entry and start a new one now (Ctrl/⌘+Shift+N)")
        .clicked()
    {
        actions.push(Action::SwitchProject);
    }
    let Some(at) = shown.view.live else {
        return;
    };
    if ui.button("Stop").on_hover_text("Ctrl/⌘+.").clicked() {
        actions.push(Action::StopLive);
    }
    let Ok(entry) = session.entry(at) else {
        return;
    };
    let name = [entry.project.as_str(), entry.account.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let minutes = shown.view.live_minutes.unwrap_or(0);
    let text = format!("{} {} {}", symbol::LIVE, if name.is_empty() { "(no project)" } else { &name }, format_hm(minutes));
    let label = ui.label(RichText::new(text).color(palette.emphasis).strong());
    if !entry.description.is_empty() {
        label.on_hover_text(&entry.description);
    }
}
