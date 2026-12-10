//! The entry dialog: create, edit or delete one entry, or start the next live
//! entry after "Switch project". It edits its own copy; nothing is saved until
//! [`FormOutcome::Save`], which [`crate::app::DesktopApp::apply_form`] carries out.

use chrono::{Datelike, NaiveDate, NaiveTime};
use eframe::egui::{
    self, Align, DragValue, Id, Key, LayerId, Layout, Modal, Order, Popup, PopupCloseBehavior, Rect, RichText,
    ScrollArea, TextEdit, Ui,
};
use egui_extras::DatePickerButton;

use rtime_core::edit::{MAX_BREAK_MINUTES, clamp_break_minutes};
use rtime_core::model::{EntryId, TimeEntry};
use rtime_core::session::{CHANGED_ON_DISK, Names, Session};
use rtime_core::suggest::Suggestion;

use crate::app::same_content;
use crate::theme::{Palette, symbol};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormMode {
    New,
    /// The entry with this id; resolved again just before saving.
    Edit { id: EntryId },
    /// The next live entry after "Switch project": it has no end and is tracked once saved.
    NewLive,
}

/// What the dialog asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormOutcome {
    Cancel,
    Save,
    Delete,
    /// Read the file again (after a save was refused because it changed on disk).
    Reload,
    /// The description field got the focus: re-read the favorites file.
    RefreshFavorites,
}

#[derive(Default)]
struct SuggestState {
    open: bool,
    highlighted: Option<usize>,
    /// (account, query) and what the session suggested for them.
    cache: Option<(String, String, Vec<Suggestion>)>,
    popup_rect: Option<Rect>,
}

pub struct EntryForm {
    pub mode: FormMode,
    /// The entry as it was when the dialog opened, and its day: finds it again
    /// after a reload.
    original: Option<(NaiveDate, TimeEntry)>,
    /// The id the saved entry keeps.
    id: EntryId,
    pub date: jiff::civil::Date,
    pub start: String,
    pub end: String,
    pub break_mins: u32,
    pub project: String,
    pub account: String,
    pub description: String,
    pub tags: String,
    pub billable: bool,
    /// The entry is the one being tracked.
    pub live: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    confirm_delete: bool,
    focus_requested: bool,
    suggest: SuggestState,
}

impl EntryForm {
    pub fn new(mode: FormMode, date: NaiveDate, entry: TimeEntry) -> Self {
        Self {
            mode,
            original: matches!(mode, FormMode::Edit { .. }).then(|| (date, entry.clone())),
            id: entry.id,
            date: to_jiff(date),
            start: entry.start.clone(),
            end: entry.end_time.clone().unwrap_or_default(),
            break_mins: entry.break_mins,
            project: entry.project.clone(),
            account: entry.account.clone(),
            description: entry.description.clone(),
            tags: entry.tags.join(", "),
            billable: entry.billable,
            live: mode == FormMode::NewLive,
            error: None,
            notice: None,
            confirm_delete: false,
            focus_requested: false,
            suggest: SuggestState::default(),
        }
    }

    pub fn title(&self) -> &'static str {
        match self.mode {
            FormMode::New => "New entry",
            FormMode::Edit { .. } => "Edit entry",
            FormMode::NewLive => "Switch project",
        }
    }

    /// The entry as entered, or what is wrong with it.
    pub fn build(&self) -> Result<(NaiveDate, TimeEntry), String> {
        let date = from_jiff(self.date).ok_or("Invalid date")?;
        let start = normalize_time(&self.start).ok_or("Start must be a time like 08:30.")?;
        let end_time = match (self.mode, self.end.trim()) {
            (FormMode::NewLive, _) | (_, "") => None,
            (_, end) => Some(
                normalize_time(end).ok_or("End must be a time like 17:00, or empty for an open entry.")?,
            ),
        };
        let tags = self
            .tags
            .split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(String::from)
            .collect();
        let entry = TimeEntry {
            id: self.id,
            project: self.project.trim().to_string(),
            account: self.account.trim().to_string(),
            start,
            end_time,
            break_mins: clamp_break_minutes(self.break_mins),
            billable: self.billable,
            description: self.description.trim().to_string(),
            tags,
        };
        Ok((date, entry))
    }

    /// After a reload ids are new: find the edited entry again, unchanged on its
    /// day. If someone changed or removed it, saving adds the form's data as a
    /// new entry instead of replacing a different one.
    pub fn relocate(&mut self, session: &Session) {
        let FormMode::Edit { .. } = self.mode else { return };
        let Some((date, original)) = &self.original else { return };
        let found = session
            .file()
            .days
            .get(date)
            .and_then(|entries| entries.iter().find(|e| same_content(e, original)));
        match found {
            Some(entry) => {
                self.mode = FormMode::Edit { id: entry.id };
                self.id = entry.id;
                self.original = Some((*date, entry.clone()));
                self.error = None;
            }
            None => {
                self.mode = FormMode::New;
                self.id = EntryId::fresh();
                self.original = None;
                self.error = None;
                self.notice = Some(
                    "This entry was changed or removed outside the app. Saving adds it as a new entry."
                        .to_string(),
                );
            }
        }
    }

    pub fn forget_suggestions(&mut self) {
        self.suggest.cache = None;
    }

    fn suggestions(&mut self, session: &Session) -> &[Suggestion] {
        let account = self.account.trim();
        let fresh = matches!(&self.suggest.cache, Some((a, q, _)) if a == account && *q == self.description);
        if !fresh {
            let items = session.suggestions(account, &self.description);
            self.suggest.cache = Some((account.to_string(), self.description.clone(), items));
        }
        self.suggest.cache.as_ref().map(|(_, _, items)| items.as_slice()).unwrap_or_default()
    }
}

/// `9:5`, `09:05` → `09:05`.
pub fn normalize_time(raw: &str) -> Option<String> {
    NaiveTime::parse_from_str(raw.trim(), "%H:%M")
        .ok()
        .map(|t| t.format("%H:%M").to_string())
}

fn to_jiff(date: NaiveDate) -> jiff::civil::Date {
    jiff::civil::Date::new(date.year() as i16, date.month() as i8, date.day() as i8)
        .unwrap_or(jiff::civil::Date::ZERO)
}

fn from_jiff(date: jiff::civil::Date) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(date.year().into(), date.month() as u32, date.day() as u32)
}

// -- Drawing ---------------------------------------------------------------------

pub fn show(ctx: &egui::Context, form: &mut EntryForm, session: &Session, names: &Names) -> Option<FormOutcome> {
    let mut outcome = None;
    let response = Modal::new(Id::unique("entry-form")).show(ctx, |ui| {
        ui.set_width(520.0);
        let palette = Palette::of(ui);
        ui.heading(form.title());
        ui.add_space(6.0);
        if let Some(notice) = &form.notice {
            ui.colored_label(palette.warn, notice);
        }
        if let Some(error) = form.error.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(palette.error, &error);
                if error == CHANGED_ON_DISK && ui.button("Reload").clicked() {
                    outcome = Some(FormOutcome::Reload);
                }
            });
        }
        ui.add_space(4.0);
        let mut enter_used = false;
        egui::Grid::new("entry-grid")
            .num_columns(2)
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                ui.label("Date");
                if form.mode == FormMode::NewLive {
                    // A tracked entry is always on today (the core refuses any other day).
                    let today = from_jiff(form.date).map(|d| d.format("%a %d.%m.%Y").to_string());
                    ui.label(today.unwrap_or_default());
                } else {
                    ui.add(
                        DatePickerButton::new(&mut form.date)
                            .id_salt("entry-date")
                            .calendar_week(true)
                            .format("%a %d.%m.%Y"),
                    );
                }
                ui.end_row();

                ui.label("Start");
                let start = ui.add(
                    TextEdit::singleline(&mut form.start)
                        .id_salt("entry-start")
                        .desired_width(70.0)
                        .hint_text("08:30"),
                );
                if !form.focus_requested {
                    start.request_focus();
                    form.focus_requested = true;
                }
                ui.end_row();

                ui.label("End");
                if form.mode == FormMode::NewLive {
                    ui.colored_label(palette.emphasis, format!("{} runs from the start until you stop it", symbol::LIVE));
                } else {
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut form.end)
                                .id_salt("entry-end")
                                .desired_width(70.0)
                                .hint_text("open"),
                        );
                        let hint = if form.live {
                            "running; empty keeps tracking"
                        } else {
                            "empty for an open entry"
                        };
                        ui.colored_label(palette.muted, hint);
                    });
                }
                ui.end_row();

                ui.label("Break");
                ui.add(
                    DragValue::new(&mut form.break_mins)
                        .range(0..=MAX_BREAK_MINUTES)
                        .speed(1)
                        .suffix(" min"),
                );
                ui.end_row();

                ui.label("Project");
                picker(ui, "entry-project", &mut form.project, &names.projects);
                ui.end_row();

                ui.label("Account");
                if picker(ui, "entry-account", &mut form.account, &names.accounts) {
                    form.forget_suggestions();
                }
                ui.end_row();

                ui.label("Description");
                let (picked_with_enter, refresh) = description(ui, form, session, &palette);
                enter_used = picked_with_enter;
                if refresh {
                    outcome = outcome.or(Some(FormOutcome::RefreshFavorites));
                }
                ui.end_row();

                ui.label("Tags");
                tags(ui, &mut form.tags, &names.tags);
                ui.end_row();

                ui.label("");
                ui.checkbox(&mut form.billable, "Billable");
                ui.end_row();
            });

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if matches!(form.mode, FormMode::Edit { .. }) {
                if form.confirm_delete {
                    if ui.button(RichText::new("Really delete?").color(palette.error)).clicked() {
                        outcome = Some(FormOutcome::Delete);
                    }
                } else if ui.button("Delete").clicked() {
                    form.confirm_delete = true;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if form.mode == FormMode::NewLive { "Start tracking" } else { "Save" };
                if ui.button(RichText::new(label).strong()).clicked() {
                    outcome = Some(FormOutcome::Save);
                }
                if ui.button("Cancel").clicked() {
                    outcome = Some(FormOutcome::Cancel);
                }
                ui.colored_label(palette.muted, "Enter saves · Esc cancels");
            });
        });

        // Enter on a highlighted suggestion picks it; otherwise it saves, also
        // from the description field while suggestions show.
        let enter = ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.any());
        if enter && !enter_used && outcome.is_none() {
            outcome = Some(FormOutcome::Save);
        }
    });
    if outcome.is_none() && response.should_close() {
        outcome = Some(FormOutcome::Cancel);
    }
    outcome
}

/// A text field with a menu of the names already used. Returns whether one was picked.
fn picker(ui: &mut Ui, id: &str, value: &mut String, known: &[String]) -> bool {
    let mut picked = false;
    ui.horizontal(|ui| {
        let edit = ui.add(TextEdit::singleline(value).id_salt(id).desired_width(300.0));
        picked |= edit.changed();
        ui.add_enabled_ui(!known.is_empty(), |ui| {
            let menu = ui.menu_button(symbol::MENU, |ui| {
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for name in known {
                        if ui.selectable_label(value == name, name).clicked() {
                            *value = name.clone();
                            picked = true;
                            ui.close();
                        }
                    }
                });
            });
            let menu_id = Popup::default_response_id(&menu.response);
            keep_above_dialog(ui, LayerId::new(Order::Foreground, menu_id));
        });
    });
    picked
}

/// A click into the dialog moves it to the top of its layer order; without
/// this, a popup it opened would end up behind it.
fn keep_above_dialog(ui: &Ui, popup: LayerId) {
    ui.ctx().set_sublayer(ui.layer_id(), popup);
}

/// The description field and its suggestions: favorites (★) and this account's
/// recent descriptions; typing searches all. ↑/↓ move, Enter picks, Esc closes.
/// Returns (Enter picked a suggestion, the field just got the focus).
fn description(ui: &mut Ui, form: &mut EntryForm, session: &Session, palette: &Palette) -> (bool, bool) {
    let edit = ui.add(
        TextEdit::singleline(&mut form.description)
            .id_salt("entry-description")
            .desired_width(360.0)
            .hint_text("What did you work on?"),
    );
    let gained = edit.gained_focus();
    if gained || edit.changed() {
        form.suggest.open = true;
        form.suggest.highlighted = None;
    }
    let pointer_over_popup = match (form.suggest.popup_rect, ui.ctx().pointer_hover_pos()) {
        (Some(rect), Some(pos)) => rect.contains(pos),
        _ => false,
    };
    if !edit.has_focus() && !edit.lost_focus() && !pointer_over_popup {
        form.suggest.open = false;
    }

    let mut picked: Option<String> = None;
    let mut enter_used = false;
    let count = form.suggestions(session).len();
    if form.suggest.open && count > 0 {
        let (down, up, enter, escape) = ui.input(|i| {
            (
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::Escape),
            )
        });
        let highlighted = &mut form.suggest.highlighted;
        if down {
            *highlighted = Some(highlighted.map_or(0, |h| (h + 1).min(count - 1)));
        }
        if up {
            *highlighted = highlighted.and_then(|h| h.checked_sub(1));
        }
        if enter && let Some(h) = *highlighted {
            picked = form.suggestions(session).get(h).map(|s| s.text.clone());
            enter_used = true;
        }
        if escape {
            // Consumed here, so the dialog stays open.
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
            form.suggest.open = false;
        }
    }

    let show = form.suggest.open && count > 0;
    let highlighted = form.suggest.highlighted;
    let width = edit.rect.width();
    let items = form.suggestions(session).to_vec();
    let popup = Popup::from_response(&edit)
        .id(Id::unique("entry-suggestions"))
        .open(show)
        .close_behavior(PopupCloseBehavior::IgnoreClicks)
        .width(width)
        .show(|ui| {
            ui.set_min_width(width - 12.0);
            ScrollArea::vertical().max_height(240.0).show(ui, |ui| {
                for (i, item) in items.iter().enumerate() {
                    let mut text = RichText::new(if item.favorite { format!("{} {}", symbol::FAVORITE, item.text) } else { item.text.clone() });
                    if item.other_account.is_some() {
                        text = text.color(palette.muted);
                    }
                    let row = ui.selectable_label(highlighted == Some(i), text);
                    let row = match &item.other_account {
                        Some(account) => row.on_hover_text(format!("Last used on {account}")),
                        None => row,
                    };
                    if highlighted == Some(i) {
                        row.scroll_to_me(None);
                    }
                    if row.clicked() {
                        picked = Some(item.text.clone());
                    }
                }
            });
        });
    if let Some(popup) = &popup {
        keep_above_dialog(ui, popup.response.layer_id);
    }
    form.suggest.popup_rect = popup.map(|p| p.response.rect);
    if !show {
        form.suggest.popup_rect = None;
    }

    if let Some(text) = picked {
        form.description = text;
        form.suggest.open = false;
        form.suggest.highlighted = None;
        form.suggest.popup_rect = None;
        edit.request_focus();
    }
    (enter_used, gained)
}

/// Comma-separated tags, with the known ones as toggles below.
fn tags(ui: &mut Ui, value: &mut String, known: &[String]) {
    ui.vertical(|ui| {
        ui.add(
            TextEdit::singleline(value)
                .id_salt("entry-tags")
                .desired_width(360.0)
                .hint_text("comma separated, e.g. dev, meeting"),
        );
        if known.is_empty() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let mut current: Vec<String> = value
                .split(',')
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(String::from)
                .collect();
            let mut changed = false;
            for tag in known {
                let on = current.contains(tag);
                if ui.selectable_label(on, RichText::new(tag).small()).clicked() {
                    if on {
                        current.retain(|t| t != tag);
                    } else {
                        current.push(tag.clone());
                    }
                    changed = true;
                }
            }
            if changed {
                *value = current.join(", ");
            }
        });
    });
}
