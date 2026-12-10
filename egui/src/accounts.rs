//! The account view: one row per account over the filtered entries. A click
//! shows only that account's days.

use eframe::egui::{Align, Layout, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};

use rtime_core::filter::{Facet, NO_VALUE};
use rtime_core::model::format_hm;

use crate::app::{Action, Shown};
use crate::theme::Palette;

const ROW_HEIGHT: f32 = 22.0;

pub fn show(ui: &mut Ui, shown: &Shown, actions: &mut Vec<Action>) {
    let accounts = &shown.view.accounts;
    let palette = Palette::of(ui);
    if accounts.is_empty() {
        ui.add_space(24.0);
        ui.vertical_centered(|ui| ui.label("No entries match the filters."));
        return;
    }
    let right = |ui: &mut Ui, text: RichText| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.label(text));
    };
    TableBuilder::new(ui)
        .id_salt("accounts")
        .striped(true)
        .resizable(true)
        .sense(Sense::click())
        .cell_layout(Layout::left_to_right(Align::Center))
        .column(Column::initial(240.0).at_least(100.0).clip(true))
        .column(Column::initial(70.0))
        .column(Column::initial(90.0))
        .column(Column::initial(90.0))
        .column(Column::remainder().at_least(120.0).clip(true))
        .header(ROW_HEIGHT, |mut header| {
            for title in ["Account", "Entries", "Total", "Billable", "Projects"] {
                header.col(|ui| {
                    ui.strong(title);
                });
            }
        })
        .body(|body| {
            body.rows(ROW_HEIGHT, accounts.len(), |mut row| {
                let account = &accounts[row.index()];
                row.col(|ui| {
                    if account.account == NO_VALUE {
                        ui.colored_label(palette.muted, RichText::new(Facet::Account.none_label()).italics());
                    } else {
                        ui.label(&account.account);
                    }
                });
                row.col(|ui| right(ui, RichText::new(account.entry_count.to_string())));
                row.col(|ui| right(ui, RichText::new(format_hm(account.total_minutes)).strong()));
                row.col(|ui| right(ui, RichText::new(format_hm(account.billable_minutes))));
                row.col(|ui| {
                    ui.colored_label(palette.muted, &account.projects);
                });
                if row
                    .response()
                    .on_hover_text("Show only this account's days")
                    .clicked()
                {
                    actions.push(Action::DrillDownAccount(account.account.clone()));
                }
            });
        });
}
