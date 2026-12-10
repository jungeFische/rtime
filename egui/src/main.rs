//! Desktop front end for rtime with egui (experiment).
//!
//! The open timesheet is an `rtime_core::session::Session`; this app draws the
//! `View` it computes, so its numbers match the TUI's and the other apps'.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::time::Instant;

use eframe::egui;

mod accounts;
mod app;
mod days;
mod form;
mod sidebar;
mod status;
mod theme;
mod toolbar;
mod window;

#[cfg(test)]
mod tests;

use app::{DesktopApp, Persisted};

const STORAGE_KEY: &str = "rtime";

struct EframeApp {
    app: DesktopApp,
    title: Option<String>,
}

impl eframe::App for EframeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let again = self.app.poll(Instant::now());
        self.app.show(ui);
        let title = match self.app.view() {
            Some(view) => {
                let name = std::path::Path::new(&view.path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                format!("{name} — rtime")
            }
            None => "rtime".to_string(),
        };
        if self.title.as_ref() != Some(&title) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = Some(title);
        }
        ui.ctx().request_repaint_after(again);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, STORAGE_KEY, &self.app.persisted());
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("rtime")
            .with_app_id("rtime")
            .with_inner_size([1180.0, 720.0])
            .with_min_inner_size([720.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native(
        "rtime",
        options,
        Box::new(|cc| {
            cc.egui_ctx.set_theme(egui::ThemePreference::System);
            let persisted: Persisted = cc
                .storage
                .and_then(|s| eframe::get_value(s, STORAGE_KEY))
                .unwrap_or_default();
            Ok(Box::new(EframeApp {
                app: DesktopApp::start(persisted),
                title: None,
            }))
        }),
    )
}
