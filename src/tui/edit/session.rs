use chrono::NaiveDate;

use rtime_core::model::{EntryId, TimeEntry};
use crate::tui::state::App;

use super::field::{EditField, ALL_FIELDS};
use super::widgets::{apply_payload, CommitPayload, FieldWidget};

#[derive(Debug, Clone)]
pub(crate) enum EditMode {
    Create,
    Edit {
        original: TimeEntry,
        original_date: NaiveDate,
    },
}

pub(crate) struct EditSession {
    pub(crate) date: NaiveDate,
    /// Identity of the entry being edited. Create drafts are materialized in
    /// the file immediately, so this always refers to an in-file entry;
    /// positions are resolved on demand and survive any re-sort.
    pub(crate) entry_id: EntryId,
    pub(crate) mode: EditMode,
    pub(crate) draft: TimeEntry,
    pub(crate) focus: EditField,
    pub(crate) widget: FieldWidget,
    pub(crate) modified: bool,
    pub(crate) discard_pending: bool,
    /// Whether the focused field's widget currently owns arrow-key input
    /// (e.g. a popup is open, or a value is being adjusted in place),
    /// as opposed to arrows moving field focus.
    pub(crate) active: bool,
}

impl EditSession {
    pub(crate) fn new_create(
        app: &App,
        date: NaiveDate,
        draft: TimeEntry,
        focus: EditField,
    ) -> (Self, Option<String>) {
        let is_live = app.live_entry == Some(draft.id);
        let (widget, warn) = FieldWidget::for_field(
            focus,
            &draft,
            app,
            &date.format("%Y-%m-%d").to_string(),
            is_live,
        );
        (
            Self {
                date,
                entry_id: draft.id,
                mode: EditMode::Create,
                draft,
                focus,
                widget,
                modified: false,
                discard_pending: false,
                active: false,
            },
            warn,
        )
    }

    pub(crate) fn new_edit(
        app: &App,
        date: NaiveDate,
        entry: &TimeEntry,
        focus: EditField,
    ) -> (Self, Option<String>) {
        let draft = entry.clone();
        let is_live = app.live_entry == Some(entry.id);
        let (widget, warn) = FieldWidget::for_field(
            focus,
            &draft,
            app,
            &date.format("%Y-%m-%d").to_string(),
            is_live,
        );
        (
            Self {
                date,
                entry_id: entry.id,
                mode: EditMode::Edit {
                    original: entry.clone(),
                    original_date: date,
                },
                draft,
                focus,
                widget,
                modified: false,
                discard_pending: false,
                active: false,
            },
            warn,
        )
    }

    pub(crate) fn is_creating(&self) -> bool {
        matches!(self.mode, EditMode::Create)
    }

    pub(crate) fn title_suffix(&self) -> &'static str {
        if self.modified {
            " [modified]"
        } else {
            ""
        }
    }

    pub(crate) fn sync_widget_to_draft(&mut self, app: &mut App) -> Result<(), String> {
        if self.focus == EditField::Date {
            let CommitPayload::Text(date_str) = self.widget.commit_payload() else {
                return Ok(());
            };
            let new_date = NaiveDate::parse_from_str(date_str.trim(), "%Y-%m-%d")
                .map_err(|_| format!("Invalid date '{date_str}', use YYYY-MM-DD"))?;
            if new_date != self.date {
                if self.is_creating() {
                    app.move_entry(self.entry_id, new_date);
                }
                self.date = new_date;
                self.mark_modified();
            }
            return Ok(());
        }

        let payload = self.widget.commit_payload();
        apply_payload(self.focus, &mut self.draft, payload)?;
        self.mark_modified();
        Ok(())
    }

    fn mark_modified(&mut self) {
        if let EditMode::Edit { original, .. } = &self.mode {
            if self.draft != *original || self.date_changed_in_edit() {
                self.modified = true;
            }
        } else {
            self.modified = true;
        }
    }

    fn date_changed_in_edit(&self) -> bool {
        match &self.mode {
            EditMode::Edit { original_date, .. } => self.date != *original_date,
            EditMode::Create => false,
        }
    }

    pub(crate) fn reload_widget(&mut self, app: &App) -> Option<String> {
        let is_live = app.live_entry == Some(self.entry_id);
        let (widget, warn) = FieldWidget::for_field(
            self.focus,
            &self.draft,
            app,
            &self.date.format("%Y-%m-%d").to_string(),
            is_live,
        );
        self.widget = widget;
        warn
    }

    pub(crate) fn move_focus(&mut self, app: &mut App, delta: i32) {
        self.active = false;

        if let Err(err) = self.sync_widget_to_draft(app) {
            app.push_app_message(crate::tui::state::AppMessageKind::Error, err);
            return;
        }

        if self.is_creating() {
            if let Err(err) = self.apply_draft_to_file(app) {
                app.push_app_message(crate::tui::state::AppMessageKind::Error, err);
                return;
            }
            // Keep the days table in sync with the in-file draft.
            app.recompute();
        }

        let new_focus = match delta {
            1 => self.focus.next(),
            -1 => self.focus.prev(),
            _ => return,
        };

        if new_focus == self.focus {
            return;
        }

        self.focus = new_focus;
        if new_focus == EditField::Description {
            app.refresh_favorites();
        }
        if let Some(msg) = self.reload_widget(app) {
            app.push_app_message(crate::tui::state::AppMessageKind::Warning, msg);
        }
    }

    /// Write the draft over the in-file entry it represents, located by id.
    fn apply_draft_to_file(&mut self, app: &mut App) -> Result<(), String> {
        let Some((date, entry_index)) = app.locate_entry(self.entry_id) else {
            return Err("Entry not found".to_string());
        };
        let Some(entry) = app
            .file
            .days
            .get_mut(&date)
            .and_then(|entries| entries.get_mut(entry_index))
        else {
            return Err("Entry not found".to_string());
        };
        *entry = self.draft.clone();
        Ok(())
    }

    pub(crate) fn save(&mut self, app: &mut App) -> Result<(), String> {
        self.sync_widget_to_draft(app)?;

        // In Edit mode a date change is deferred until save; move the entry
        // now. (Create drafts are moved eagerly in `sync_widget_to_draft`.)
        // Identity travels with the entry, so live tracking survives.
        if let Some((current_date, _)) = app.locate_entry(self.entry_id)
            && current_date != self.date
        {
            app.move_entry(self.entry_id, self.date);
        }
        self.apply_draft_to_file(app)?;

        // The draft is applied; re-anchor the session so a retry after a
        // failed persist starts from the saved state.
        self.mode = EditMode::Edit {
            original: self.draft.clone(),
            original_date: self.date,
        };

        if self.draft.end_time.is_some() && app.live_entry == Some(self.entry_id) {
            app.clear_live_entry();
        }

        app.refresh_metadata();
        app.recompute();
        if let Some((date, entry_index)) = app.locate_entry(self.entry_id) {
            app.select_collapsed_entry(date, entry_index);
        }

        if !app.entry_visible(self.entry_id) {
            let filters = app.filter_summary().unwrap_or_default();
            app.push_app_message(
                crate::tui::state::AppMessageKind::Warning,
                format!("Saved entry is hidden by filters ({filters}) — press R to reset"),
            );
        }

        // The caller (`App::save_edit`) reports the returned error.
        if let Err(e) = app.persist() {
            app.persist_failed = true;
            return Err(format!("Save failed: {e}"));
        }

        app.edit = None;
        app.maybe_retry_auto_reload();
        Ok(())
    }

    pub(crate) fn discard(&mut self, app: &mut App) {
        if self.is_creating() {
            app.remove_entry_by_id(self.entry_id);
            app.refresh_metadata();
            app.recompute();
        }
        app.edit = None;
        app.maybe_retry_auto_reload();
    }

    pub(crate) fn field_display_value(&self, field: EditField, app: &App) -> String {
        if field == self.focus {
            return String::new();
        }
        match field {
            EditField::Date => self.date.format("%Y-%m-%d").to_string(),
            EditField::Start => self.draft.start.clone(),
            EditField::End => {
                if app.live_entry == Some(self.entry_id) {
                    "(live)".to_string()
                } else {
                    self.draft
                        .end_time
                        .clone()
                        .unwrap_or_else(|| "(live)".to_string())
                }
            }
            EditField::Break => format!("{} min", self.draft.break_mins),
            EditField::Billable => {
                if self.draft.billable {
                    "Yes".to_string()
                } else {
                    "No".to_string()
                }
            }
            EditField::Project => self.draft.project.clone(),
            EditField::Account => self.draft.account.clone(),
            EditField::Description => self.draft.description.clone(),
            EditField::Tags => {
                if self.draft.tags.is_empty() {
                    "(none)".to_string()
                } else {
                    self.draft.tags.join(", ")
                }
            }
        }
    }

    pub(crate) fn overlap_warning(&self, app: &App) -> Option<String> {
        let mut entries = app.file.days.get(&self.date)?.clone();
        let draft_index = match entries.iter().position(|e| e.id == self.entry_id) {
            Some(idx) => {
                entries[idx] = self.draft.clone();
                idx
            }
            None => {
                // The entry still lives on another day (date changed in Edit
                // mode); preview the draft as an addition to the target day.
                entries.push(self.draft.clone());
                entries.len() - 1
            }
        };
        let issues = rtime_core::model::validate_timesheet(&rtime_core::model::TimesheetFile {
            days: std::collections::BTreeMap::from([(self.date, entries)]),
        });
        issues
            .iter()
            .find(|i| i.index == draft_index)
            .map(|_| "Draft overlaps another entry on this day".to_string())
    }
}

pub(crate) const EDIT_FORM_HEIGHT: u16 = 12;

pub(crate) fn form_hints(session: &EditSession) -> String {
    let field_hint = session.widget.edit_hints(session.active);
    if session.active {
        format!("{field_hint}  Ctrl+S:Save")
    } else {
        format!(
            "↑↓/Tab:Field  {field_hint}  Ctrl+S:Save  Esc:Discard{}",
            if session.discard_pending {
                " (Esc again)"
            } else {
                ""
            }
        )
    }
}

pub(crate) fn all_fields() -> &'static [EditField] {
    &ALL_FIELDS
}
