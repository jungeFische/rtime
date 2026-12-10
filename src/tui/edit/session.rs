use chrono::NaiveDate;

use rtime_core::model::{EntryId, TimeEntry};
use rtime_core::session::CHANGED_ON_DISK;
use crate::tui::state::{App, AppMessageKind};

use super::field::{EditField, ALL_FIELDS};
use super::widgets::{apply_payload, CommitPayload, FieldWidget};

#[derive(Debug, Clone)]
pub(crate) enum EditMode {
    /// A new entry, which is not in the file until the form is saved. `live`
    /// for `p`: saved without an end, it is tracked from then on.
    Create { live: bool },
    Edit {
        original: TimeEntry,
        original_date: NaiveDate,
    },
}

pub(crate) struct EditSession {
    pub(crate) date: NaiveDate,
    /// The draft's id: for an edit the entry's, for a new entry its own.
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
        live: bool,
    ) -> (Self, Option<String>) {
        let (widget, warn) = FieldWidget::for_field(
            focus,
            &draft,
            app,
            &date.format("%Y-%m-%d").to_string(),
            live,
        );
        (
            Self {
                date,
                entry_id: draft.id,
                mode: EditMode::Create { live },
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
        let is_live = app.live_id() == Some(entry.id);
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
        matches!(self.mode, EditMode::Create { .. })
    }

    /// Whether the entry is tracked (or, for `p`, will be once saved).
    fn is_live(&self, app: &App) -> bool {
        match self.mode {
            EditMode::Create { live } => live,
            EditMode::Edit { .. } => app.live_id() == Some(self.entry_id),
        }
    }

    pub(crate) fn title_suffix(&self) -> &'static str {
        if self.modified {
            " [modified]"
        } else {
            ""
        }
    }

    pub(crate) fn sync_widget_to_draft(&mut self) -> Result<(), String> {
        if self.focus == EditField::Date {
            let CommitPayload::Text(date_str) = self.widget.commit_payload() else {
                return Ok(());
            };
            let new_date = NaiveDate::parse_from_str(date_str.trim(), "%Y-%m-%d")
                .map_err(|_| format!("Invalid date '{date_str}', use YYYY-MM-DD"))?;
            if new_date != self.date {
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
            EditMode::Create { .. } => false,
        }
    }

    pub(crate) fn reload_widget(&mut self, app: &App) -> Option<String> {
        let is_live = self.is_live(app);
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

        if let Err(err) = self.sync_widget_to_draft() {
            app.push_app_message(AppMessageKind::Error, err);
            return;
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
            app.push_app_message(AppMessageKind::Warning, msg);
        }
    }

    /// Save the draft through the session. On success the caller closes the
    /// form; on an error it stays open with the draft, so nothing typed is
    /// lost. When someone else changed the file, it is reloaded first and the
    /// next Ctrl+S saves the draft into the reloaded file.
    pub(crate) fn save(&mut self, app: &mut App) -> Result<(), String> {
        self.sync_widget_to_draft()?;
        let draft = self.draft.clone();
        let result = match &self.mode {
            EditMode::Create { live: true } if draft.end_time.is_none() => {
                app.session.save_new_live(self.date, draft)
            }
            EditMode::Create { .. } => app.session.save_entry(None, self.date, draft),
            EditMode::Edit {
                original,
                original_date,
            } => {
                let at = app.locate_original(*original_date, original).ok_or(ENTRY_GONE)?;
                app.session.save_entry(Some(at), self.date, draft)
            }
        };
        let at = match result {
            Ok(at) => at,
            Err(e) if e == CHANGED_ON_DISK => {
                app.reload().map_err(|e| format!("The file was changed outside rtime and could not be reloaded: {e}"))?;
                return Err(SAVE_AGAIN.to_string());
            }
            Err(e) => return Err(e),
        };

        app.recompute();
        app.select_collapsed_entry(at.date, at.index);
        let id = self.draft.id;
        if !app.entry_visible(id) {
            let filters = app.filter_summary().unwrap_or_default();
            app.push_app_message(
                AppMessageKind::Warning,
                format!("Saved entry is hidden by filters ({filters}) — press R to reset"),
            );
        }
        Ok(())
    }

    pub(crate) fn discard(&mut self, app: &mut App) {
        app.edit = None;
    }

    pub(crate) fn field_display_value(&self, field: EditField, app: &App) -> String {
        if field == self.focus {
            return String::new();
        }
        match field {
            EditField::Date => self.date.format("%Y-%m-%d").to_string(),
            EditField::Start => self.draft.start.clone(),
            EditField::End => {
                if self.is_live(app) {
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
        let mut entries = app.file().days.get(&self.date).cloned().unwrap_or_default();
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

/// The entry an edit form was opened on is no longer in the file as it was.
const ENTRY_GONE: &str = "This entry was changed or deleted outside rtime. \
     Press Esc to close the form, then edit it again.";

/// A save refused because the file changed on disk; it has been reloaded.
const SAVE_AGAIN: &str = "The file was changed outside rtime and has been reloaded. \
     Press Ctrl+S to save this entry into it.";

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
