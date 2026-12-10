//! Lays out the window, handles keyboard shortcuts, and applies what the
//! user did once everything is drawn.

use eframe::egui::{self, Align, Id, Key, KeyboardShortcut, Layout, Modal, Modifiers, Panel, RichText, Ui};

use rtime_core::model::format_hm;

use crate::app::{Action, DesktopApp, DisplayRow, Selected, Selection, display_rows};
use crate::theme::Palette;
use crate::{accounts, days, form, sidebar, status, toolbar};

impl DesktopApp {
    /// Draw one frame and apply what the user did.
    pub fn show(&mut self, ui: &mut Ui) {
        let mut actions = Vec::new();
        if !self.dialog_open() {
            self.shortcuts(ui.ctx(), &mut actions);
        }

        Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(2.0);
            toolbar::show(ui, self.session.as_ref(), self.shown.as_ref(), &self.ui, &mut actions);
            ui.add_space(2.0);
        });
        if let Some(shown) = &self.shown {
            Panel::bottom("summary").show(ui, |ui| {
                ui.add_space(2.0);
                status::summary(ui, shown, self.pending_reload, &mut actions);
                ui.add_space(2.0);
            });
        }
        if status::has_messages(self.shown.as_ref(), &self.messages) {
            Panel::bottom("messages")
                .resizable(true)
                .default_size(90.0)
                .show(ui, |ui| status::messages(ui, self.shown.as_ref(), &self.messages, &mut actions));
        }
        if let Some(shown) = &self.shown {
            Panel::left("filters")
                .resizable(true)
                .default_size(210.0)
                .show(ui, |ui| sidebar::show(ui, shown, &mut actions));
        }
        egui::CentralPanel::default().show(ui, |ui| match &self.shown {
            Some(shown) if self.ui.group_by_account => accounts::show(ui, shown, &mut actions),
            Some(shown) => {
                let cx = days::Context {
                    shown,
                    ui: &self.ui,
                    selected: self.selected(),
                    scroll_to_selection: self.scroll_to_selection,
                };
                days::show(ui, &cx, &mut actions);
            }
            None => welcome(ui, &mut actions),
        });
        self.scroll_to_selection = false;

        if let (Some(entry_form), Some(session), Some(shown)) = (self.form.as_mut(), &self.session, &self.shown)
            && let Some(outcome) = form::show(ui.ctx(), entry_form, session, &shown.view.names)
        {
            self.apply_form(outcome);
        }
        if let Some(action) = self.delete_dialog(ui.ctx()) {
            actions.push(action);
        }

        for action in actions {
            self.apply(action);
        }
    }

    fn shortcuts(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let command = |key| KeyboardShortcut::new(Modifiers::COMMAND, key);
        let command_shift = |key| KeyboardShortcut::new(Modifiers::COMMAND | Modifiers::SHIFT, key);
        ctx.input_mut(|i| {
            if i.consume_shortcut(&command(Key::O)) {
                actions.push(Action::PickFile);
            }
            if self.session.is_none() {
                return;
            }
            // Shift+N before N: a shortcut without Shift also matches with it.
            if i.consume_shortcut(&command_shift(Key::N)) {
                actions.push(Action::SwitchProject);
            }
            if i.consume_shortcut(&command(Key::N)) {
                actions.push(Action::NewEntryToday);
            }
            if i.consume_shortcut(&command(Key::R)) {
                actions.push(Action::Reload);
            }
            if i.consume_shortcut(&command(Key::Period)) {
                actions.push(Action::StopLive);
            }
            if i.consume_shortcut(&command(Key::G)) {
                actions.push(Action::SetGrouping(!self.ui.group_by_account));
            }
        });
        if !self.ui.group_by_account && !ctx.egui_wants_keyboard_input() {
            self.table_keys(ctx, actions);
        }
    }

    /// ↑/↓ move, ←/→ close and open a day, Enter/Space open a day or edit an
    /// entry, Delete asks to delete the selected entry.
    fn table_keys(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let Some(shown) = &self.shown else { return };
        let view = &shown.view;
        let rows = display_rows(shown, &self.ui);
        if rows.is_empty() {
            return;
        }
        let selected = self.selected();
        let current = selected.and_then(|sel| {
            rows.iter().position(|row| match (row, sel) {
                (DisplayRow::Day(i), Selected::Day(date)) => view.days[*i].date == date,
                (DisplayRow::Entry(i), Selected::Entry(at)) => {
                    view.rows[*i].date == at.date && view.rows[*i].entry_index == at.index
                }
                _ => false,
            })
        });
        let selection_of = |row: DisplayRow| match row {
            DisplayRow::Day(i) => Some(Selection::Day(view.days[i].date)),
            DisplayRow::Entry(i) => {
                let r = &view.rows[i];
                shown
                    .id_at(rtime_core::session::EntryRef {
                        date: r.date,
                        index: r.entry_index,
                    })
                    .map(Selection::Entry)
            }
        };
        let pressed = |key| ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));

        if pressed(Key::ArrowDown) {
            let next = current.map_or(0, |c| (c + 1).min(rows.len() - 1));
            actions.extend(selection_of(rows[next]).map(Action::Select));
        }
        if pressed(Key::ArrowUp) {
            let next = current.map_or(0, |c| c.saturating_sub(1));
            actions.extend(selection_of(rows[next]).map(Action::Select));
        }
        let Some(selected) = selected else { return };
        let expanded = |date| self.ui.expanded_days.contains(&date);
        match selected {
            Selected::Day(date) => {
                if pressed(Key::ArrowRight) && !expanded(date) {
                    actions.push(Action::ToggleDay(date));
                }
                if pressed(Key::ArrowLeft) && expanded(date) {
                    actions.push(Action::ToggleDay(date));
                }
                if pressed(Key::Enter) || pressed(Key::Space) {
                    actions.push(Action::ToggleDay(date));
                }
            }
            Selected::Entry(at) => {
                if pressed(Key::ArrowLeft) {
                    actions.push(Action::Select(Selection::Day(at.date)));
                }
                if pressed(Key::Enter) {
                    actions.push(Action::EditEntry(at));
                }
                if pressed(Key::Delete) || pressed(Key::Backspace) {
                    actions.push(Action::AskDelete(at));
                }
            }
        }
    }

    fn delete_dialog(&self, ctx: &egui::Context) -> Option<Action> {
        let id = self.confirm_delete?;
        let session = self.session.as_ref()?;
        let at = session.find(id)?;
        let entry = session.entry(at).ok()?;
        let mut action = None;
        let response = Modal::new(Id::unique("confirm-delete")).show(ctx, |ui| {
            ui.set_width(380.0);
            let palette = Palette::of(ui);
            ui.heading("Delete entry?");
            ui.add_space(4.0);
            ui.label(format!(
                "{}  {}–{}  {}",
                at.date.format("%a %d.%m.%Y"),
                entry.start,
                entry.end_time.as_deref().unwrap_or("open"),
                entry.net_minutes().map(format_hm).unwrap_or_default(),
            ));
            let what = [entry.project.as_str(), entry.description.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            if !what.is_empty() {
                ui.colored_label(palette.muted, what);
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(RichText::new("Delete").color(palette.error)).clicked()
                    || ui.input(|i| i.key_pressed(Key::Enter))
                {
                    action = Some(Action::ConfirmDelete);
                }
                if ui.button("Cancel").clicked() {
                    action = Some(Action::CancelDelete);
                }
            });
        });
        if action.is_none() && response.should_close() {
            action = Some(Action::CancelDelete);
        }
        action
    }
}

fn welcome(ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.add_space(60.0);
    ui.vertical_centered(|ui| {
        ui.heading("rtime");
        ui.add_space(8.0);
        ui.label("Open a timesheet YAML file to start.");
        ui.add_space(8.0);
        if ui.button("Open…").clicked() {
            actions.push(Action::PickFile);
        }
    });
}
