use chrono::NaiveDate;

use crate::model::TimeEntry;
use crate::tui::state::App;

use super::field::{EditField, ALL_FIELDS};
use super::widgets::{apply_payload, CommitPayload, FieldWidget};

#[derive(Debug, Clone)]
pub(crate) enum EditMode {
    Create,
    Edit {
        original: TimeEntry,
        original_date: NaiveDate,
        original_index: usize,
    },
}

pub(crate) struct EditSession {
    pub(crate) date: NaiveDate,
    pub(crate) entry_index: usize,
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
        entry_index: usize,
        draft: TimeEntry,
        focus: EditField,
    ) -> (Self, Option<String>) {
        let is_live = app.is_live_entry(date, entry_index);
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
                entry_index,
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
        entry_index: usize,
        entry: &TimeEntry,
        focus: EditField,
    ) -> (Self, Option<String>) {
        let draft = entry.clone();
        let is_live = app.is_live_entry(date, entry_index);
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
                entry_index,
                mode: EditMode::Edit {
                    original: entry.clone(),
                    original_date: date,
                    original_index: entry_index,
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
                let old_date = self.date;
                let old_index = self.entry_index;
                if self.is_creating() {
                    self.entry_index = app.move_entry(old_date, old_index, new_date);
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
        let is_live = app.is_live_entry(self.date, self.entry_index);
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
            if let Err(err) = self.apply_create_draft_to_file(app) {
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
        if let Some(msg) = self.reload_widget(app) {
            app.push_app_message(crate::tui::state::AppMessageKind::Warning, msg);
        }
    }

    fn apply_create_draft_to_file(&mut self, app: &mut App) -> Result<(), String> {
        {
            let Some(entries) = app.file.days.get_mut(&self.date) else {
                return Err("Entry not found".to_string());
            };
            let Some(entry) = entries.get_mut(self.entry_index) else {
                return Err("Entry not found".to_string());
            };
            *entry = self.draft.clone();
        }
        // The commit may have changed the draft's start time, which re-sorts
        // the day. The session lives *outside* `app.edit` while this runs
        // (the input layer takes it out), so `App::recompute` cannot remap
        // `entry_index` for us — follow the remap here or the next commit
        // would overwrite an unrelated sibling entry.
        let remap = app.sort_day_and_remap(self.date);
        self.entry_index = remap[self.entry_index];
        Ok(())
    }

    pub(crate) fn save(&mut self, app: &mut App) -> Result<(), String> {
        self.sync_widget_to_draft(app)?;

        match &self.mode {
            EditMode::Create => {
                self.apply_create_draft_to_file(app)?;
            }
            EditMode::Edit {
                original_date,
                original_index,
                ..
            } => {
                let from_date = *original_date;
                let from_index = *original_index;
                let target_date = self.date;
                let draft = self.draft.clone();

                if target_date != from_date || self.entry_index != from_index {
                    app.remove_entry_at(from_date, from_index);
                    let new_index = app.insert_entry(target_date, draft);
                    self.entry_index = new_index;
                    self.date = target_date;
                } else if let Some(entry) = app
                    .file
                    .days
                    .get_mut(&target_date)
                    .and_then(|e| e.get_mut(self.entry_index))
                {
                    *entry = draft;
                } else {
                    return Err("Entry not found".to_string());
                }

                // A changed start time (or the insert above) re-sorts the
                // day, and the session is detached from `app.edit` here, so
                // follow the remap ourselves. Without this the re-anchored
                // session would target the wrong entry on a retry after a
                // failed persist, and the restored selection would be off.
                let remap = app.sort_day_and_remap(self.date);
                if self.entry_index < remap.len() {
                    self.entry_index = remap[self.entry_index];
                }
            }
        }

        // The draft is applied; re-anchor the session so a retry after a
        // failed persist doesn't move/remove the wrong entry.
        self.mode = EditMode::Edit {
            original: self.draft.clone(),
            original_date: self.date,
            original_index: self.entry_index,
        };

        if self.draft.end_time.is_some()
            && app.live_entry == Some((self.date, self.entry_index))
        {
            app.clear_live_entry();
        }

        app.refresh_metadata();
        app.recompute();
        app.select_collapsed_entry(self.date, self.entry_index);

        if !app.date_matches_filter(self.date) {
            app.push_app_message(
                crate::tui::state::AppMessageKind::Warning,
                "Entry hidden by current date filter — press 'a' to show all",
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
            app.remove_entry_at(self.date, self.entry_index);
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
                if app.is_live_entry(self.date, self.entry_index) {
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
        if self.entry_index < entries.len() {
            entries[self.entry_index] = self.draft.clone();
        } else {
            entries.push(self.draft.clone());
        }
        let issues = crate::model::validate_timesheet(&crate::model::TimesheetFile {
            notes: vec![],
            days: std::collections::BTreeMap::from([(self.date, entries)]),
        });
        issues
            .iter()
            .find(|i| i.index == self.entry_index)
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
