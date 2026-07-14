use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, Timelike};
use ratatui::{
    DefaultTerminal,
    widgets::TableState,
};

use crate::edit::{clone_entry_for_new, collect_entry_metadata, default_new_entry, last_entry_on_date};
use crate::editor;
use crate::model::{
    collect_overlap_warnings, sort_day_entries_by_start, sort_timesheet_by_start,
    EntryValidation, TimeEntry, TimesheetFile, save_timesheet, validate_timesheet,
    validation_status_summary,
};
use crate::watcher::FileWatch;

// ---------------------------------------------------------------------------
// Enums & small types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateFilter {
    All,
    ThisWeek,
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Filters,
    Entries,
    Notes,
    Messages,
}


pub(crate) struct FlatRow {
    pub(crate) date: NaiveDate,
    pub(crate) entry_index: usize,
    pub(crate) project: String,
    pub(crate) account: String,
    pub(crate) start: String,
    pub(crate) end_time: String,
    pub(crate) net_minutes: i64,
    pub(crate) break_mins: u32,
    pub(crate) billable: bool,
    pub(crate) description: String,
    pub(crate) tags: Vec<String>,
}

pub(crate) struct DaySummary {
    pub(crate) date: NaiveDate,
    pub(crate) entry_count: usize,
    pub(crate) total_minutes: i64,
    pub(crate) break_minutes: i64,
    pub(crate) billable_minutes: i64,
    pub(crate) projects: String,
}

/// A visual row in the collapsed table — either a day header or a child entry.
#[derive(Clone)]
pub(crate) enum DisplayRow {
    Day(usize),
    Entry(usize),
}

pub(crate) struct FilterItem {
    pub(crate) label: String,
    pub(crate) kind: FilterKind,
}

#[derive(Clone)]
pub(crate) enum FilterKind {
    DateRadio(DateFilter),
    Tag(String),
    Project(String),
    BillableYes,
    BillableNo,
}

use super::edit::{EditField, EditSession};
use super::edit::session::EditMode;

struct ReloadContext {
    date_filter: DateFilter,
    active_tags: BTreeSet<String>,
    active_projects: BTreeSet<String>,
    show_billable: bool,
    show_non_billable: bool,
    known_tags: BTreeSet<String>,
    known_projects: BTreeSet<String>,
    expanded_days: BTreeSet<NaiveDate>,
    selected_date: Option<NaiveDate>,
    selected_entry_index: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AppMessageKind {
    Info,
    Warning,
    Error,
    Validation,
}

pub(crate) struct AppMessage {
    pub(crate) kind: AppMessageKind,
    pub(crate) text: String,
}

/// Width reserved for message number + separator (e.g. `12 │ `).
const MSG_PREFIX_WIDTH: usize = 5;

pub(crate) struct FlatMessageLine {
    pub(crate) text: String,
    pub(crate) kind: AppMessageKind,
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    if width == 0 {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        if current.is_empty() {
            current = word.to_string();
        } else if current.len() + 1 + word.len() <= width {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(current);
            current = word.to_string();
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

const MESSAGE_LOG_CAP: usize = 100;
pub(crate) const MESSAGES_PANEL_HEIGHT: u16 = 5;
pub(crate) const MESSAGES_VIEWPORT_LINES: u16 = 3;

pub(crate) fn flatten_message_log(log: &[AppMessage], width: usize) -> Vec<FlatMessageLine> {
    let content_width = width.saturating_sub(MSG_PREFIX_WIDTH);
    let mut items = Vec::new();
    for (i, msg) in log.iter().enumerate() {
        let num = i + 1;
        for (j, line) in wrap_text(&msg.text, content_width).into_iter().enumerate() {
            let text = if j == 0 {
                format!("{num:>2} │ {line}")
            } else {
                format!("    │ {line}")
            };
            items.push(FlatMessageLine {
                text,
                kind: msg.kind,
            });
        }
    }
    items
}

fn cap_message_log(log: &mut Vec<AppMessage>) {
    // Session messages are at the front; drop the oldest (furthest from 0)
    // while keeping validation lines at the end intact when possible.
    while log.len() > MESSAGE_LOG_CAP {
        if let Some(pos) = log.iter().rposition(|m| m.kind != AppMessageKind::Validation) {
            log.remove(pos);
        } else if let Some(pos) = log.iter().rposition(|m| m.kind == AppMessageKind::Validation) {
            log.remove(pos);
        } else {
            break;
        }
    }
}

fn validation_indicator_text(base: &str, total_invalid: usize, visible_invalid: usize) -> String {
    if visible_invalid < total_invalid {
        format!(
            "{base} ({} hidden by filters)",
            total_invalid - visible_invalid
        )
    } else {
        base.to_string()
    }
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

pub(crate) struct App {
    pub(crate) file: TimesheetFile,
    pub(crate) path: PathBuf,
    // Filters
    pub(crate) date_filter: DateFilter,
    pub(crate) active_tags: BTreeSet<String>,
    pub(crate) active_projects: BTreeSet<String>,
    pub(crate) show_billable: bool,
    pub(crate) show_non_billable: bool,
    // UI
    pub(crate) focus: Panel,
    pub(crate) filter_cursor: usize,
    // Table
    pub(crate) collapsed_table_state: TableState,
    pub(crate) expanded_days: BTreeSet<NaiveDate>,
    pub(crate) newest_first: bool,
    // Derived data
    pub(crate) filtered_rows: Vec<FlatRow>,
    pub(crate) day_summaries: Vec<DaySummary>,
    pub(crate) display_rows: Vec<DisplayRow>,
    pub(crate) validation_issues: Vec<EntryValidation>,
    pub(crate) invalid_entries: HashSet<(NaiveDate, usize)>,
    // Reference
    pub(crate) all_tags: Vec<String>,
    pub(crate) all_projects: Vec<String>,
    pub(crate) all_accounts: Vec<String>,
    pub(crate) all_descriptions: Vec<String>,
    // Notes editing
    pub(crate) notes_cursor: usize,
    pub(crate) notes_editing: bool,
    pub(crate) notes_edit_buffer: String,
    // Editing
    pub(crate) edit: Option<EditSession>,
    pub(crate) undo_slot: Option<(NaiveDate, usize, TimeEntry)>,
    pub(crate) persist_failed: bool,
    pub(crate) message_log: Vec<AppMessage>,
    pub(crate) message_scroll_offset: usize,
    pub(crate) message_scroll_pending: bool,
    pub(crate) messages_panel_width: u16,
    pub(crate) messages_viewport_lines: u16,
    pub(crate) validation_summary: Option<String>,
    pub(crate) watch: FileWatch,
    pub(crate) live_entry: Option<(NaiveDate, usize)>,
    pub(crate) last_auto_save: Instant,
}

impl App {
    /// Sort one day's entries by start time and remap every app-held index
    /// into that day (`live_entry`, `undo_slot`, an open edit session).
    /// Returns the `old_index -> new_index` remap so callers can update any
    /// locally-held indices too. This is the ONLY place a day may be
    /// reordered; anything holding an index across a call must follow the
    /// returned remap.
    pub(crate) fn sort_day_and_remap(&mut self, date: NaiveDate) -> Vec<usize> {
        let Some(entries) = self.file.days.get_mut(&date) else {
            return Vec::new();
        };
        let remap = sort_day_entries_by_start(entries);

        if let Some((live_date, live_idx)) = self.live_entry
            && live_date == date
            && live_idx < remap.len()
        {
            self.live_entry = Some((date, remap[live_idx]));
        }

        if let Some((undo_date, undo_idx, _)) = &mut self.undo_slot
            && *undo_date == date
            && *undo_idx < remap.len()
        {
            *undo_idx = remap[*undo_idx];
        }

        if let Some(edit) = &mut self.edit {
            if edit.date == date && edit.entry_index < remap.len() {
                edit.entry_index = remap[edit.entry_index];
            }
            if let EditMode::Edit {
                original_date,
                original_index,
                ..
            } = &mut edit.mode
                && *original_date == date
                && *original_index < remap.len()
            {
                *original_index = remap[*original_index];
            }
        }

        remap
    }

    fn normalize_entry_order(&mut self) {
        let dates: Vec<NaiveDate> = self.file.days.keys().copied().collect();
        for date in dates {
            self.sort_day_and_remap(date);
        }
    }

    pub(crate) fn recompute(&mut self) {
        self.normalize_entry_order();
        let today = Local::now().date_naive();
        let week_start =
            today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
        let week_end = week_start + chrono::Duration::days(6);

        self.filtered_rows.clear();
        for (date, entries) in &self.file.days {
            match self.date_filter {
                DateFilter::All => {}
                DateFilter::Today => {
                    if *date != today {
                        continue;
                    }
                }
                DateFilter::ThisWeek => {
                    if *date < week_start || *date > week_end {
                        continue;
                    }
                }
            }
            for (entry_index, entry) in entries.iter().enumerate() {
                if !self.matches_entry(entry) {
                    continue;
                }
                let is_live = self.live_entry == Some((*date, entry_index));
                let (end_time, net_minutes) = if is_live {
                    let now = Local::now().time();
                    let end_str = format!("{:02}:{:02}", now.hour(), now.minute());
                    let mins = entry.net_minutes_until(now).unwrap_or(0);
                    (end_str, mins)
                } else {
                    let end_str = entry
                        .end_time
                        .clone()
                        .unwrap_or_else(|| "live".to_string());
                    (end_str, entry.net_minutes().unwrap_or(0))
                };
                self.filtered_rows.push(FlatRow {
                    date: *date,
                    entry_index,
                    project: entry.project.clone(),
                    account: entry.account.clone(),
                    start: entry.start.clone(),
                    end_time,
                    net_minutes,
                    break_mins: entry.break_mins,
                    billable: entry.billable,
                    description: entry.description.clone(),
                    tags: entry.tags.clone(),
                });
            }
        }

        self.rebuild_day_summaries();
        self.rebuild_display_rows();
        self.clamp_selections();
        self.update_validation();
    }

    fn update_validation(&mut self) {
        let issues = validate_timesheet(&self.file);
        let changed = issues != self.validation_issues;
        self.validation_issues = issues;
        self.invalid_entries = self
            .validation_issues
            .iter()
            .map(|issue| (issue.date, issue.index))
            .collect();
        self.validation_summary = if self.invalid_entries.is_empty() {
            None
        } else {
            Some(self.build_validation_indicator())
        };
        if changed {
            self.sync_validation_messages();
        }
        self.clamp_messages_focus();
    }

    fn sync_validation_messages(&mut self) {
        // Remove old validation lines, then append fresh ones at the end so
        // session messages remain at the top where offset-0 shows them.
        self.message_log
            .retain(|m| m.kind != AppMessageKind::Validation);
        let warnings = collect_overlap_warnings(&self.file);
        for text in warnings {
            self.message_log.push(AppMessage {
                kind: AppMessageKind::Validation,
                text,
            });
        }
    }

    pub(crate) fn messages_panel_visible(&self) -> bool {
        !self.message_log.is_empty()
    }

    /// Notes panel is visible when there are notes, or when the user has
    /// focused it (so an empty panel can be used to create the first note).
    pub(crate) fn notes_panel_visible(&self) -> bool {
        !self.file.notes.is_empty() || self.focus == Panel::Notes
    }

    fn clamp_messages_focus(&mut self) {
        if self.focus == Panel::Messages && !self.messages_panel_visible() {
            self.focus = Panel::Entries;
        }
    }

    /// Enter inline edit mode for the note at `notes_cursor`.  If the notes
    /// list is empty the cursor is implicitly pointing at a new (empty) note.
    pub(crate) fn start_notes_edit(&mut self) {
        use crate::model::Note;
        let text = self.file.notes.get(self.notes_cursor).map(|n| match n {
            Note::Text(s) => s.clone(),
            Note::Todo { text, .. } => text.clone(),
        }).unwrap_or_default();
        self.notes_edit_buffer = text;
        self.notes_editing = true;
    }

    /// Commit the current `notes_edit_buffer` back into the notes list and persist.
    pub(crate) fn commit_notes_edit(&mut self) {
        use crate::model::Note;
        let buf = self.notes_edit_buffer.clone();
        if self.notes_cursor < self.file.notes.len() {
            match &mut self.file.notes[self.notes_cursor] {
                Note::Text(s) => *s = buf,
                Note::Todo { text, .. } => *text = buf,
            }
        } else {
            self.file.notes.push(Note::Text(buf));
            self.notes_cursor = self.file.notes.len().saturating_sub(1);
        }
        self.notes_editing = false;
        self.notes_edit_buffer.clear();
        self.persist_and_report();
    }

    /// Discard any in-progress notes edit without mutating the notes list.
    pub(crate) fn cancel_notes_edit(&mut self) {
        self.notes_editing = false;
        self.notes_edit_buffer.clear();
    }

    pub(crate) fn next_focus(&self, reverse: bool) -> Panel {
        let has_notes = !self.file.notes.is_empty();
        let has_messages = self.messages_panel_visible();
        if reverse {
            match self.focus {
                Panel::Filters => {
                    if has_messages {
                        Panel::Messages
                    } else if has_notes {
                        Panel::Notes
                    } else {
                        Panel::Entries
                    }
                }
                Panel::Entries => Panel::Filters,
                Panel::Notes => Panel::Entries,
                Panel::Messages => {
                    if has_notes {
                        Panel::Notes
                    } else {
                        Panel::Entries
                    }
                }
            }
        } else {
            match self.focus {
                Panel::Filters => Panel::Entries,
                Panel::Entries => {
                    if has_notes {
                        Panel::Notes
                    } else if has_messages {
                        Panel::Messages
                    } else {
                        Panel::Filters
                    }
                }
                Panel::Notes => {
                    if has_messages {
                        Panel::Messages
                    } else {
                        Panel::Filters
                    }
                }
                Panel::Messages => Panel::Filters,
            }
        }
    }

    fn build_validation_indicator(&self) -> String {
        let base = validation_status_summary(&self.validation_issues);
        let visible_invalid = self
            .filtered_rows
            .iter()
            .filter(|row| self.invalid_entries.contains(&(row.date, row.entry_index)))
            .map(|row| (row.date, row.entry_index))
            .collect::<HashSet<_>>()
            .len();
        validation_indicator_text(&base, self.invalid_entries.len(), visible_invalid)
    }

    pub(crate) fn push_app_message(&mut self, kind: AppMessageKind, text: impl Into<String>) {
        // Prepend: session messages always go at index 0 so offset-0 shows
        // the latest action immediately. Validation lines live at the end.
        self.message_log.insert(
            0,
            AppMessage {
                kind,
                text: text.into(),
            },
        );
        cap_message_log(&mut self.message_log);
        self.message_scroll_pending = true;
        self.clamp_messages_focus();
    }

    fn message_line_count(&self, width: usize) -> usize {
        flatten_message_log(&self.message_log, width).len()
    }

    pub(crate) fn scroll_messages_panel(&mut self, direction: i8) {
        if self.message_log.is_empty() {
            return;
        }
        let width = self.messages_panel_width.max(1) as usize;
        let viewport = self.messages_viewport_lines.max(1) as usize;
        let max_offset = self.message_line_count(width).saturating_sub(viewport);
        if max_offset == 0 {
            return;
        }
        if direction < 0 {
            self.message_scroll_offset = self.message_scroll_offset.saturating_sub(1);
        } else {
            self.message_scroll_offset = (self.message_scroll_offset + 1).min(max_offset);
        }
    }

    pub(crate) fn is_invalid_entry(&self, date: NaiveDate, entry_index: usize) -> bool {
        self.invalid_entries.contains(&(date, entry_index))
    }

    fn rebuild_day_summaries(&mut self) {
        let mut by_date: BTreeMap<NaiveDate, (usize, i64, i64, i64, BTreeSet<String>)> =
            BTreeMap::new();
        for row in &self.filtered_rows {
            let e = by_date.entry(row.date).or_default();
            e.0 += 1;
            e.1 += row.net_minutes;
            e.2 += row.break_mins as i64;
            if row.billable {
                e.3 += row.net_minutes;
            }
            e.4.insert(row.project.clone());
        }
        self.day_summaries = by_date
            .into_iter()
            .map(|(date, (count, total, break_mins, bill, projs))| DaySummary {
                date,
                entry_count: count,
                total_minutes: total,
                break_minutes: break_mins,
                billable_minutes: bill,
                projects: projs.into_iter().collect::<Vec<_>>().join(", "),
            })
            .collect();
    }

    pub(crate) fn rebuild_display_rows(&mut self) {
        self.display_rows.clear();
        let day_order: Vec<usize> = if self.newest_first {
            (0..self.day_summaries.len()).rev().collect()
        } else {
            (0..self.day_summaries.len()).collect()
        };
        for si in day_order {
            let summary = &self.day_summaries[si];
            self.display_rows.push(DisplayRow::Day(si));
            if self.expanded_days.contains(&summary.date) {
                let mut entry_indices: Vec<usize> = self
                    .filtered_rows
                    .iter()
                    .enumerate()
                    .filter(|(_, row)| row.date == summary.date)
                    .map(|(ri, _)| ri)
                    .collect();
                if self.newest_first {
                    entry_indices.reverse();
                }
                for ri in entry_indices {
                    self.display_rows.push(DisplayRow::Entry(ri));
                }
            }
        }
    }

    pub(crate) fn toggle_entries_sort(&mut self) {
        let date = self.selected_day();
        let entry_index = self.selected_file_entry().map(|(_, i)| i);
        self.newest_first = !self.newest_first;
        self.rebuild_display_rows();
        if let Some(date) = date {
            self.restore_collapsed_selection(date, entry_index);
        } else {
            self.clamp_selections();
        }
    }

    pub(crate) fn toggle_day_expansion(&mut self, date: NaiveDate) {
        if self.expanded_days.contains(&date) {
            self.expanded_days.remove(&date);
        } else {
            self.expanded_days.insert(date);
        }
        self.rebuild_display_rows();
        self.clamp_selections();
    }

    pub(crate) fn expand_all_days(&mut self) {
        for summary in &self.day_summaries {
            self.expanded_days.insert(summary.date);
        }
        self.rebuild_display_rows();
        self.clamp_selections();
    }

    pub(crate) fn collapse_all_days(&mut self) {
        self.expanded_days.clear();
        self.rebuild_display_rows();
        self.clamp_selections();
    }

    pub(crate) fn select_collapsed_entry(&mut self, date: NaiveDate, entry_index: usize) {
        self.expanded_days.insert(date);
        self.rebuild_display_rows();
        for (sel, display_row) in self.display_rows.iter().enumerate() {
            if let DisplayRow::Entry(ri) = display_row {
                let row = &self.filtered_rows[*ri];
                if row.date == date && row.entry_index == entry_index {
                    self.collapsed_table_state.select(Some(sel));
                    return;
                }
            }
        }
        self.clamp_selections();
    }

    pub(crate) fn clamp_selections(&mut self) {
        if let Some(sel) = self.collapsed_table_state.selected() {
            if sel >= self.display_rows.len() {
                self.collapsed_table_state.select(if self.display_rows.is_empty() {
                    None
                } else {
                    Some(self.display_rows.len() - 1)
                });
            }
        } else if !self.display_rows.is_empty() {
            self.collapsed_table_state.select(Some(0));
        }
    }

    fn matches_entry(&self, entry: &TimeEntry) -> bool {
        if entry.billable && !self.show_billable {
            return false;
        }
        if !entry.billable && !self.show_non_billable {
            return false;
        }
        if !entry.project.is_empty() && !self.active_projects.contains(&entry.project) {
            return false;
        }
        if (!self.active_tags.is_empty() || !entry.tags.is_empty())
            && !entry.tags.is_empty() && !entry.tags.iter().any(|t| self.active_tags.contains(t)) {
                return false;
            }
        true
    }

    pub(crate) fn selected_day(&self) -> Option<NaiveDate> {
        let sel = self.collapsed_table_state.selected()?;
        let dr = self.display_rows.get(sel)?;
        match dr {
            DisplayRow::Day(si) => Some(self.day_summaries[*si].date),
            DisplayRow::Entry(ri) => Some(self.filtered_rows[*ri].date),
        }
    }

    pub(crate) fn collapsed_row_count(&self) -> usize {
        self.display_rows.len()
    }

    pub(crate) fn start_edit_by_index(&mut self, date: NaiveDate, entry_index: usize) {
        let Some(entry) = self
            .file
            .days
            .get(&date)
            .and_then(|entries| entries.get(entry_index))
            .cloned()
        else {
            return;
        };
        let (session, warn) =
            EditSession::new_edit(self, date, entry_index, &entry, EditField::Start);
        if let Some(msg) = warn {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
        self.edit = Some(session);
    }

    pub(crate) fn delete_selected_collapsed_entry(&mut self) {
        let Some(sel) = self.collapsed_table_state.selected() else {
            return;
        };
        let Some(DisplayRow::Entry(ri)) = self.display_rows.get(sel) else {
            return;
        };
        let row = &self.filtered_rows[*ri];
        self.delete_entry_by_index(row.date, row.entry_index);
    }

    pub(crate) fn delete_entry_by_index(&mut self, date: NaiveDate, entry_index: usize) {
        let Some(entries) = self.file.days.get(&date) else {
            return;
        };
        if entry_index >= entries.len() {
            return;
        }
        let removed = entries[entry_index].clone();
        self.undo_slot = Some((date, entry_index, removed));

        if let Some((live_date, live_idx)) = self.live_entry
            && live_date == date
        {
            if live_idx == entry_index {
                self.live_entry = None;
            } else if live_idx > entry_index {
                self.live_entry = Some((date, live_idx - 1));
            }
        }
        if let Some(entries) = self.file.days.get_mut(&date) {
            entries.remove(entry_index);
            if entries.is_empty() {
                self.file.days.remove(&date);
                self.expanded_days.remove(&date);
            }
        }
        self.edit = None;
        self.refresh_metadata();
        self.recompute();
        self.clamp_selections();
        self.persist_and_report();
    }

    pub(crate) fn undo_delete(&mut self) {
        let Some((date, index, entry)) = self.undo_slot.take() else {
            return;
        };
        let entries = self.file.days.entry(date).or_default();
        let insert_at = index.min(entries.len());
        entries.insert(insert_at, entry);
        // Deleting shifted any later live entry down; restoring shifts it back.
        if let Some((live_date, live_idx)) = self.live_entry
            && live_date == date
            && live_idx >= insert_at
        {
            self.live_entry = Some((date, live_idx + 1));
        }
        self.expanded_days.insert(date);
        self.refresh_metadata();
        self.recompute();
        self.select_collapsed_entry(date, insert_at);
        self.persist_and_report();
        if !self.persist_failed {
            self.push_app_message(AppMessageKind::Info, "Restored deleted entry");
        }
    }

    pub(crate) fn summary(&self) -> (i64, i64, i64) {
        let mut total = 0i64;
        let mut billable = 0i64;
        for row in &self.filtered_rows {
            total += row.net_minutes;
            if row.billable {
                billable += row.net_minutes;
            }
        }
        (total, billable, total - billable)
    }

    // -- Filter sidebar helpers ----------------------------------------------

    pub(crate) fn build_filter_items(&self) -> Vec<FilterItem> {
        let mut items = Vec::new();

        items.push(FilterItem {
            label: " Date Range".to_string(),
            kind: FilterKind::DateRadio(DateFilter::All),
        });
        for (df, label) in [
            (DateFilter::All, "All"),
            (DateFilter::ThisWeek, "This week"),
            (DateFilter::Today, "Today"),
        ] {
            let marker = if self.date_filter == df { "◉" } else { "○" };
            items.push(FilterItem {
                label: format!("  {marker} {label}"),
                kind: FilterKind::DateRadio(df),
            });
        }

        items.push(FilterItem {
            label: String::new(),
            kind: FilterKind::DateRadio(DateFilter::All),
        });
        items.push(FilterItem {
            label: " Tags".to_string(),
            kind: FilterKind::Tag(String::new()),
        });
        for tag in &self.all_tags {
            let marker = if self.active_tags.contains(tag) { "☑" } else { "☐" };
            items.push(FilterItem {
                label: format!("  {marker} {tag}"),
                kind: FilterKind::Tag(tag.clone()),
            });
        }

        items.push(FilterItem {
            label: String::new(),
            kind: FilterKind::Project(String::new()),
        });
        items.push(FilterItem {
            label: " Projects".to_string(),
            kind: FilterKind::Project(String::new()),
        });
        for proj in &self.all_projects {
            let marker = if self.active_projects.contains(proj) { "☑" } else { "☐" };
            items.push(FilterItem {
                label: format!("  {marker} {proj}"),
                kind: FilterKind::Project(proj.clone()),
            });
        }

        items.push(FilterItem {
            label: String::new(),
            kind: FilterKind::BillableYes,
        });
        items.push(FilterItem {
            label: " Billable".to_string(),
            kind: FilterKind::BillableYes,
        });
        let yes_marker = if self.show_billable { "☑" } else { "☐" };
        items.push(FilterItem {
            label: format!("  {yes_marker} Yes"),
            kind: FilterKind::BillableYes,
        });
        let no_marker = if self.show_non_billable { "☑" } else { "☐" };
        items.push(FilterItem {
            label: format!("  {no_marker} No"),
            kind: FilterKind::BillableNo,
        });

        items
    }

    fn is_selectable_filter(item: &FilterItem) -> bool {
        match &item.kind {
            FilterKind::DateRadio(_) => item.label.contains('◉') || item.label.contains('○'),
            FilterKind::Tag(t) => !t.is_empty(),
            FilterKind::Project(p) => !p.is_empty(),
            FilterKind::BillableYes => item.label.contains('☑') || item.label.contains('☐'),
            FilterKind::BillableNo => true,
        }
    }

    pub(crate) fn selectable_indices(&self) -> Vec<usize> {
        self.build_filter_items()
            .iter()
            .enumerate()
            .filter(|(_, item)| Self::is_selectable_filter(item))
            .map(|(i, _)| i)
            .collect()
    }

    pub(crate) fn toggle_current_filter(&mut self) {
        let items = self.build_filter_items();
        let selectable = self.selectable_indices();
        if self.filter_cursor >= selectable.len() {
            return;
        }
        let idx = selectable[self.filter_cursor];
        let item = &items[idx];
        match &item.kind {
            FilterKind::DateRadio(df) => self.date_filter = *df,
            FilterKind::Tag(tag) => {
                if self.active_tags.contains(tag) {
                    self.active_tags.remove(tag);
                } else {
                    self.active_tags.insert(tag.clone());
                }
            }
            FilterKind::Project(proj) => {
                if self.active_projects.contains(proj) {
                    self.active_projects.remove(proj);
                } else {
                    self.active_projects.insert(proj.clone());
                }
            }
            FilterKind::BillableYes => self.show_billable = !self.show_billable,
            FilterKind::BillableNo => self.show_non_billable = !self.show_non_billable,
        }
        self.recompute();
    }

    pub(crate) fn refresh_metadata(&mut self) {
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&self.file);
        let old_tags: BTreeSet<String> = self.all_tags.iter().cloned().collect();
        let old_projects: BTreeSet<String> = self.all_projects.iter().cloned().collect();
        self.all_tags = all_tags;
        self.all_projects = all_projects;
        self.all_accounts = all_accounts;
        self.all_descriptions = all_descriptions;
        // Only auto-enable tags/projects that are brand-new; preserve user's filter choices.
        for tag in self.all_tags.iter().filter(|t| !old_tags.contains(*t)) {
            self.active_tags.insert(tag.clone());
        }
        for proj in self
            .all_projects
            .iter()
            .filter(|p| !old_projects.contains(*p))
        {
            self.active_projects.insert(proj.clone());
        }
        // Drop active entries that no longer exist.
        self.active_tags.retain(|t| self.all_tags.contains(t));
        self.active_projects
            .retain(|p| self.all_projects.contains(p));
    }

    pub(crate) fn cancel_edit(&mut self) {
        if let Some(mut session) = self.edit.take() {
            if session.modified && !session.discard_pending {
                session.discard_pending = true;
                self.edit = Some(session);
                return;
            }
            session.discard(self);
        }
        self.maybe_retry_auto_reload();
    }

    pub(crate) fn save_edit(&mut self) {
        let Some(mut session) = self.edit.take() else {
            return;
        };
        match session.save(self) {
            Ok(()) => {
                self.push_app_message(AppMessageKind::Info, "Entry saved");
                self.persist_failed = false;
            }
            Err(err) => {
                self.push_app_message(AppMessageKind::Error, err);
                self.edit = Some(session);
            }
        }
    }

    /// Write-through save. If an external change is pending (reload is
    /// deferred while the form is open), the in-app mutation wins: skipping
    /// the write here would let the deferred reload silently drop the user's
    /// change, so we overwrite and warn instead.
    pub(crate) fn persist(&mut self) -> io::Result<()> {
        if self.watch.has_unacknowledged_change() {
            self.push_app_message(
                AppMessageKind::Warning,
                "Disk changed externally — overwritten by in-app change",
            );
        }
        self.save_to_disk()
    }

    /// Persist and surface failures in the message log; sets `persist_failed`
    /// so the summary bar shows `!` and quitting is blocked until a manual save.
    pub(crate) fn persist_and_report(&mut self) {
        if let Err(e) = self.persist() {
            self.push_app_message(AppMessageKind::Error, format!("Save failed: {e}"));
            self.persist_failed = true;
        }
    }

    pub(crate) fn save(&mut self) -> io::Result<()> {
        self.save_to_disk()
    }

    fn save_to_disk(&mut self) -> io::Result<()> {
        // Canonicalize in-memory order first. `save_timesheet` sorts the file,
        // so the index we use to write/restore the live entry's temporary end
        // time is only stable if the file is already sorted going in. Sorting
        // here (which also remaps `live_entry`) makes that sort idempotent and
        // keeps the write/restore aimed at the same entry.
        self.normalize_entry_order();
        let live_snapshot = self.live_entry;
        if let Some((date, idx)) = live_snapshot {
            self.write_live_end_time(date, idx);
        }
        let result = save_timesheet(&self.path, &mut self.file);
        // Always restore the open-ended state in memory, even if the write
        // failed, so the live entry never lingers with a stale end time.
        if let Some((date, idx)) = live_snapshot {
            self.restore_live_end_none(date, idx);
        }
        result?;
        self.watch.note_write(&self.path);
        self.persist_failed = false;
        self.recompute();
        Ok(())
    }

    fn clone_source_for_new_entry(&self, date: NaiveDate) -> TimeEntry {
        if let Some(sel) = self.collapsed_table_state.selected()
            && let Some(DisplayRow::Entry(ri)) = self.display_rows.get(sel)
        {
            let row = &self.filtered_rows[*ri];
            if let Some(entry) = self
                .file
                .days
                .get(&row.date)
                .and_then(|e| e.get(row.entry_index))
            {
                return entry.clone();
            }
        }
        last_entry_on_date(&self.file, date)
            .or_else(|| {
                self.file
                    .days
                    .values()
                    .next_back()
                    .and_then(|v| v.last())
                    .cloned()
            })
            .unwrap_or_else(|| default_new_entry(&self.file, Local::now().time()))
    }

    pub(crate) fn add_entry_and_start_edit(&mut self, date: NaiveDate) {
        let now = Local::now().time();
        let source = self.clone_source_for_new_entry(date);
        let entry = clone_entry_for_new(&source, now, false);
        let entries = self.file.days.entry(date).or_default();
        entries.push(entry.clone());
        // The new entry's start is the current clock time, so on a historical
        // day it does not necessarily stay last after sorting. Follow the
        // remap to the new entry's true index instead of assuming it is last,
        // otherwise the edit session would overwrite an unrelated entry.
        // `sort_day_and_remap` also re-points `live_entry`/`undo_slot` when
        // the insert shifts them.
        let pushed_index = entries.len() - 1;
        let remap = self.sort_day_and_remap(date);
        let entry_index = remap[pushed_index];
        self.refresh_metadata();
        self.recompute();

        self.select_collapsed_entry(date, entry_index);

        let (session, warn) =
            EditSession::new_create(self, date, entry_index, entry, EditField::Project);
        if let Some(msg) = warn {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
        self.edit = Some(session);
    }

    pub(crate) fn switch_project(&mut self) {
        let now = Local::now().time();
        let (date, source) = if let Some((live_date, live_idx)) = self.live_entry {
            self.write_live_end_time(live_date, live_idx);
            self.live_entry = None;
            let source = self
                .file
                .days
                .get(&live_date)
                .and_then(|e| e.get(live_idx))
                .cloned()
                .unwrap_or_else(|| default_new_entry(&self.file, now));
            self.persist_and_report();
            // The new live entry starts now, so it belongs to today even if
            // the previous live entry was started on an earlier day.
            (Local::now().date_naive(), source)
        } else {
            let date = self
                .selected_day()
                .unwrap_or_else(|| Local::now().date_naive());
            (date, self.clone_source_for_new_entry(date))
        };

        let mut entry = clone_entry_for_new(&source, now, true);
        entry.project.clear();
        let entries = self.file.days.entry(date).or_default();
        entries.push(entry.clone());
        // A live entry starts at the current clock time, which on a historical
        // day sorts *before* existing later entries. Sort now and follow the
        // remap so the tracked index points at the new entry rather than a
        // stale "last" slot that would clobber an unrelated existing entry.
        let pushed_index = entries.len() - 1;
        let remap = self.sort_day_and_remap(date);
        let entry_index = remap[pushed_index];
        self.live_entry = Some((date, entry_index));
        self.refresh_metadata();
        self.recompute();
        self.select_collapsed_entry(date, entry_index);
        let (session, warn) =
            EditSession::new_create(self, date, entry_index, entry, EditField::Project);
        if let Some(msg) = warn {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
        self.edit = Some(session);
    }

    pub(crate) fn remove_entry_at(&mut self, date: NaiveDate, entry_index: usize) {
        if let Some(entries) = self.file.days.get_mut(&date) {
            if entry_index < entries.len() {
                entries.remove(entry_index);
            }
            if entries.is_empty() {
                self.file.days.remove(&date);
                self.expanded_days.remove(&date);
            }
        }
        if let Some((live_date, live_idx)) = self.live_entry
            && live_date == date
        {
            if live_idx == entry_index {
                self.live_entry = None;
            } else if live_idx > entry_index {
                self.live_entry = Some((date, live_idx - 1));
            }
        }
        // Keep the undo insertion hint aligned; `undo_delete` uses it to
        // decide whether the live index must shift.
        if let Some((undo_date, undo_idx, _)) = &mut self.undo_slot
            && *undo_date == date
            && *undo_idx > entry_index
        {
            *undo_idx -= 1;
        }
    }

    pub(crate) fn insert_entry(&mut self, date: NaiveDate, entry: TimeEntry) -> usize {
        let entries = self.file.days.entry(date).or_default();
        entries.push(entry);
        entries.len() - 1
    }

    pub(crate) fn move_entry(&mut self, from: NaiveDate, idx: usize, to: NaiveDate) -> usize {
        let entry = self
            .file
            .days
            .get_mut(&from)
            .and_then(|v| {
                if idx < v.len() {
                    Some(v.remove(idx))
                } else {
                    None
                }
            });
        let live_was_moved = entry.is_some() && self.live_entry == Some((from, idx));
        // The removal shifts later entries on the source day down by one.
        if entry.is_some()
            && let Some((live_date, live_idx)) = self.live_entry
            && live_date == from
            && live_idx > idx
        {
            self.live_entry = Some((from, live_idx - 1));
        }
        if self
            .file
            .days
            .get(&from)
            .is_some_and(|v| v.is_empty())
        {
            self.file.days.remove(&from);
            self.expanded_days.remove(&from);
        }
        let new_index = if let Some(entry) = entry {
            let entries = self.file.days.entry(to).or_default();
            entries.push(entry);
            let pushed_index = entries.len() - 1;
            if live_was_moved {
                self.live_entry = Some((to, pushed_index));
            }
            // The moved entry does not necessarily stay last on the target
            // day; sort now and follow the remap (which also re-points
            // `live_entry` if it was the moved entry).
            let remap = self.sort_day_and_remap(to);
            remap[pushed_index]
        } else {
            0
        };
        self.refresh_metadata();
        self.recompute();
        new_index
    }

    pub(crate) fn clear_live_entry(&mut self) {
        self.live_entry = None;
    }

    /// Returns `true` when `date` is visible under the current `date_filter`.
    pub(crate) fn date_matches_filter(&self, date: NaiveDate) -> bool {
        let today = Local::now().date_naive();
        match self.date_filter {
            DateFilter::All => true,
            DateFilter::Today => date == today,
            DateFilter::ThisWeek => {
                let week_start = today
                    - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
                let week_end = week_start + chrono::Duration::days(6);
                date >= week_start && date <= week_end
            }
        }
    }

    fn snapshot_reload_context(&self) -> ReloadContext {
        let (selected_date, selected_entry_index) = {
            let Some(sel) = self.collapsed_table_state.selected() else {
                return self.base_reload_context(None, None);
            };
            match self.display_rows.get(sel) {
                Some(DisplayRow::Day(si)) => (
                    Some(self.day_summaries[*si].date),
                    None,
                ),
                Some(DisplayRow::Entry(ri)) => {
                    let row = &self.filtered_rows[*ri];
                    (Some(row.date), Some(row.entry_index))
                }
                None => (None, None),
            }
        };

        self.base_reload_context(selected_date, selected_entry_index)
    }

    fn base_reload_context(
        &self,
        selected_date: Option<NaiveDate>,
        selected_entry_index: Option<usize>,
    ) -> ReloadContext {
        ReloadContext {
            date_filter: self.date_filter,
            active_tags: self.active_tags.clone(),
            active_projects: self.active_projects.clone(),
            show_billable: self.show_billable,
            show_non_billable: self.show_non_billable,
            known_tags: self.all_tags.iter().cloned().collect(),
            known_projects: self.all_projects.iter().cloned().collect(),
            expanded_days: self.expanded_days.clone(),
            selected_date,
            selected_entry_index,
        }
    }

    fn restore_reload_context(&mut self, ctx: ReloadContext) {
        self.date_filter = ctx.date_filter;
        self.show_billable = ctx.show_billable;
        self.show_non_billable = ctx.show_non_billable;

        self.active_tags = ctx.active_tags;
        for tag in &self.all_tags {
            if !ctx.known_tags.contains(tag) {
                self.active_tags.insert(tag.clone());
            }
        }

        self.active_projects = ctx.active_projects;
        for project in &self.all_projects {
            if !ctx.known_projects.contains(project) {
                self.active_projects.insert(project.clone());
            }
        }

        self.expanded_days = ctx
            .expanded_days
            .into_iter()
            .filter(|date| self.file.days.contains_key(date))
            .collect();

        self.recompute();
        self.restore_selection(ctx.selected_date, ctx.selected_entry_index);
    }

    fn reload(&mut self) -> io::Result<()> {
        let ctx = self.snapshot_reload_context();
        let contents = std::fs::read_to_string(&self.path)?;
        let file: TimesheetFile = serde_saphyr::from_str(&contents)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        self.file = file;
        sort_timesheet_by_start(&mut self.file);

        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&self.file);
        self.all_tags = all_tags;
        self.all_projects = all_projects;
        self.all_accounts = all_accounts;
        self.all_descriptions = all_descriptions;

        self.edit = None;
        self.live_entry = None;
        self.undo_slot = None;
        self.persist_failed = false;
        self.restore_reload_context(ctx);
        self.watch.note_write(&self.path);
        Ok(())
    }

    pub(crate) fn try_auto_reload(&mut self) {
        if self.edit.is_some() {
            return;
        }
        match self.reload() {
            Ok(()) => self.push_app_message(AppMessageKind::Info, "Reloaded from disk"),
            Err(e) => self.push_app_message(AppMessageKind::Error, format!("Reload failed: {e}")),
        }
    }

    pub(crate) fn maybe_retry_auto_reload(&mut self) {
        if self.watch.has_unacknowledged_change() && self.edit.is_none() {
            self.try_auto_reload();
        }
    }

    pub(crate) fn toggle_watch(&mut self) {
        let enabled = !self.watch.enabled();
        self.watch.set_enabled(enabled);
        self.push_app_message(
            AppMessageKind::Info,
            if enabled { "Watch on" } else { "Watch off" },
        );
    }

    pub(crate) fn is_live_entry(&self, date: NaiveDate, entry_index: usize) -> bool {
        self.live_entry == Some((date, entry_index))
    }

    pub(crate) fn toggle_live_tracking(&mut self, date: NaiveDate, entry_index: usize) {
        if self.live_entry == Some((date, entry_index)) {
            self.stop_live_tracking();
            return;
        }
        if self.live_entry.is_some() {
            self.stop_live_tracking();
        }
        self.start_live_tracking(date, entry_index);
    }

    fn start_live_tracking(&mut self, date: NaiveDate, entry_index: usize) {
        let Some(entries) = self.file.days.get_mut(&date) else {
            return;
        };
        let Some(entry) = entries.get_mut(entry_index) else {
            return;
        };
        entry.end_time = None;
        self.live_entry = Some((date, entry_index));
        self.last_auto_save = Instant::now();
        self.recompute();
        self.push_app_message(AppMessageKind::Info, "Live tracking on");
        self.persist_and_report();
    }

    fn stop_live_tracking(&mut self) {
        let Some((date, entry_index)) = self.live_entry.take() else {
            return;
        };
        self.write_live_end_time(date, entry_index);
        self.recompute();
        self.push_app_message(AppMessageKind::Info, "Live tracking off");
        self.persist_and_report();
    }

    fn write_live_end_time(&mut self, date: NaiveDate, entry_index: usize) {
        let now_str = Local::now().format("%H:%M").to_string();
        if let Some(entries) = self.file.days.get_mut(&date)
            && let Some(entry) = entries.get_mut(entry_index)
        {
            entry.end_time = Some(now_str);
        }
    }

    fn restore_live_end_none(&mut self, date: NaiveDate, entry_index: usize) {
        if let Some(entries) = self.file.days.get_mut(&date)
            && let Some(entry) = entries.get_mut(entry_index)
        {
            entry.end_time = None;
        }
    }

    pub(crate) fn tick_live(&mut self) {
        if self.edit.is_some() {
            return;
        }
        if self.live_entry.is_none() {
            return;
        }
        self.recompute();
    }

    pub(crate) fn maybe_auto_save(&mut self) {
        // Don't flush while the form is open: a creation draft (e.g. from `p`)
        // sits in the file with placeholder values until the user saves.
        if self.edit.is_some() {
            return;
        }
        if self.live_entry.is_none() {
            return;
        }
        if self.last_auto_save.elapsed() < Duration::from_secs(60) {
            return;
        }
        // Sort first so the write/restore index survives the sort inside
        // `save_timesheet` (see `save_to_disk`), then read the remapped index.
        self.normalize_entry_order();
        let Some((date, idx)) = self.live_entry else {
            return;
        };
        self.write_live_end_time(date, idx);
        let saved = save_timesheet(&self.path, &mut self.file).is_ok();
        // Restore the open-ended state regardless of the write outcome.
        self.restore_live_end_none(date, idx);
        if saved {
            self.watch.note_write(&self.path);
        }
        self.last_auto_save = Instant::now();
    }

    fn restore_selection(
        &mut self,
        selected_date: Option<NaiveDate>,
        selected_entry_index: Option<usize>,
    ) {
        let Some(date) = selected_date else {
            if !self.display_rows.is_empty() {
                self.collapsed_table_state.select(Some(0));
            }
            return;
        };

        self.restore_collapsed_selection(date, selected_entry_index);
    }

    fn restore_collapsed_selection(
        &mut self,
        date: NaiveDate,
        selected_entry_index: Option<usize>,
    ) {
        if let Some(entry_index) = selected_entry_index {
            for (sel, display_row) in self.display_rows.iter().enumerate() {
                if let DisplayRow::Entry(ri) = display_row {
                    let row = &self.filtered_rows[*ri];
                    if row.date == date && row.entry_index == entry_index {
                        self.collapsed_table_state.select(Some(sel));
                        return;
                    }
                }
            }
        }

        for (sel, display_row) in self.display_rows.iter().enumerate() {
            if let DisplayRow::Day(si) = display_row
                && self.day_summaries[*si].date == date {
                    self.collapsed_table_state.select(Some(sel));
                    return;
                }
        }

        if !self.display_rows.is_empty() {
            self.collapsed_table_state.select(Some(0));
        }
    }

    fn selected_entry_line(&self) -> Option<usize> {
        let (date, entry_index) = self.selected_file_entry()?;
        editor::entry_line_on_disk(&self.path, date, entry_index)
    }

    fn selected_file_entry(&self) -> Option<(NaiveDate, usize)> {
        let sel = self.collapsed_table_state.selected()?;
        match self.display_rows.get(sel)? {
            DisplayRow::Entry(ri) => {
                let row = self.filtered_rows.get(*ri)?;
                Some((row.date, row.entry_index))
            }
            DisplayRow::Day(si) => {
                let date = self.day_summaries.get(*si)?.date;
                Some((date, 0))
            }
        }
    }

    pub(crate) fn open_external_editor(&mut self, terminal: &mut DefaultTerminal) {
        let line = self.selected_entry_line();
        ratatui::restore();
        // Let the terminal fully leave the alternate screen before launching a GUI editor.
        std::thread::sleep(std::time::Duration::from_millis(250));
        let result = editor::spawn_editor(&self.path, line);
        std::thread::sleep(std::time::Duration::from_millis(100));
        *terminal = ratatui::init();

        match result {
            Ok(()) => match self.reload() {
                Ok(()) => self.push_app_message(AppMessageKind::Info, "Reloaded from disk"),
                Err(e) => self.push_app_message(AppMessageKind::Error, format!("Reload failed: {e}")),
            },
            Err(e) => self.push_app_message(AppMessageKind::Error, format!("Editor failed: {e}")),
        }
    }
}

#[cfg(test)]
mod bar_tests {
    use super::*;

    #[test]
    fn validation_indicator_text_no_hidden() {
        let text = validation_indicator_text("2 overlapping entries on Tue 24.06.2026", 2, 2);
        assert_eq!(text, "2 overlapping entries on Tue 24.06.2026");
    }

    #[test]
    fn validation_indicator_text_with_hidden() {
        let text = validation_indicator_text("2 overlapping entries on Tue 24.06.2026", 2, 1);
        assert_eq!(
            text,
            "2 overlapping entries on Tue 24.06.2026 (1 hidden by filters)"
        );
    }

    #[test]
    fn wrap_text_splits_long_lines() {
        let lines = wrap_text("one two three four five", 10);
        assert_eq!(lines, vec!["one two", "three four", "five"]);
    }

    #[test]
    fn flatten_message_log_wraps_and_numbers() {
        let log = vec![
            AppMessage {
                kind: AppMessageKind::Info,
                text: "Saved".into(),
            },
            AppMessage {
                kind: AppMessageKind::Error,
                text: "one two three four five".into(),
            },
        ];
        let lines = flatten_message_log(&log, 14);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].text, " 1 │ Saved");
        assert_eq!(lines[1].text, " 2 │ one two");
        assert_eq!(lines[2].text, "    │ three");
        assert_eq!(lines[3].text, "    │ four five");
    }

    #[test]
    fn cap_message_log_drops_oldest() {
        // Session messages are at the front; cap drops the last (oldest) session
        // message, so msg 100 (last) is dropped and msg 0..99 survive.
        let mut log: Vec<AppMessage> = (0..MESSAGE_LOG_CAP + 1)
            .map(|i| AppMessage {
                kind: AppMessageKind::Info,
                text: format!("msg {i}"),
            })
            .collect();
        cap_message_log(&mut log);
        assert_eq!(log.len(), MESSAGE_LOG_CAP);
        assert_eq!(log[0].text, "msg 0");
        assert_eq!(log.last().unwrap().text, "msg 99");
    }

    #[test]
    fn cap_message_log_trims_validation_when_only_validation() {
        let mut log: Vec<AppMessage> = (0..MESSAGE_LOG_CAP + 1)
            .map(|i| AppMessage {
                kind: AppMessageKind::Validation,
                text: format!("overlap {i}"),
            })
            .collect();
        cap_message_log(&mut log);
        assert_eq!(log.len(), MESSAGE_LOG_CAP);
        assert_eq!(log[0].text, "overlap 0");
        assert_eq!(log.last().unwrap().text, "overlap 99");
    }
}

#[cfg(test)]
mod creation_flow_tests {

    use chrono::NaiveDate;

    use crate::edit::last_entry_defaults;
    use crate::model::{TimeEntry, TimesheetFile};
    use crate::tui::edit::widgets::FieldWidget;

    use super::*;

    fn test_app() -> App {
        App {
            file: TimesheetFile {
                notes: vec![],
                days: Default::default(),
            },
            path: std::env::temp_dir().join("rtime_tui_test.yaml"),
            date_filter: DateFilter::All,
            active_tags: BTreeSet::new(),
            active_projects: BTreeSet::new(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags: Vec::new(),
            all_projects: Vec::new(),
            all_accounts: Vec::new(),
            all_descriptions: Vec::new(),
            notes_cursor: 0,
            notes_editing: false,
            notes_edit_buffer: String::new(),
            edit: None,
            undo_slot: None,
            persist_failed: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&std::env::temp_dir().join("rtime_tui_test.yaml"), false),
            live_entry: None,
            last_auto_save: Instant::now(),
        }
    }

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    #[test]
    fn add_entry_opens_form_on_project() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        assert!(app.edit.as_ref().is_some_and(|e| e.is_creating()));
        assert!(matches!(
            app.edit.as_ref().unwrap().focus,
            EditField::Project
        ));
        assert_eq!(app.file.days[&DATE].len(), 1);
    }

    #[test]
    fn cancel_edit_discards_draft_entry() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        app.cancel_edit();
        assert!(app.edit.is_none());
        assert!(!app.file.days.contains_key(&DATE));
    }

    #[test]
    fn save_creation_closes_form() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        app.save_edit();
        assert!(app.edit.is_none());
        assert_eq!(app.file.days[&DATE].len(), 1);
    }

    #[test]
    fn add_entry_seeds_defaults_from_last_entry() {
        let prior_date = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = test_app();
        app.file.days.insert(
            prior_date,
            vec![TimeEntry {
                project: "Alpha".into(),
                account: "ACC-1".into(),
                start: "10:00".into(),
                end_time: Some("18:00".into()),
                break_mins: 45,
                billable: false,
                description: "Prior work".into(),
                tags: vec!["backend".into(), "dev".into()],
            }],
        );
        app.add_entry_and_start_edit(DATE);

        let entry = &app.file.days[&DATE][0];
        assert_eq!(entry.project, "Alpha");
        assert_eq!(entry.account, "ACC-1");
        assert!(!entry.billable);
        assert_eq!(entry.tags, vec!["backend", "dev"]);
        assert_eq!(entry.description, "Prior work");
        assert_eq!(entry.break_mins, 0);
    }

    #[test]
    fn add_entry_seeds_start_from_rounded_now() {
        use crate::edit::round_to_nearest_quarter_hour;

        let now = chrono::Local::now().time();
        let expected_start = format!(
            "{:02}:{:02}",
            round_to_nearest_quarter_hour(now).hour(),
            round_to_nearest_quarter_hour(now).minute()
        );
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);

        let entry = &app.file.days[&DATE][0];
        assert_eq!(entry.start, expected_start);
    }

    #[test]
    fn add_entry_uses_empty_sheet_fallback() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);

        let entry = &app.file.days[&DATE][0];
        assert!(entry.project.is_empty());
        assert!(entry.account.is_empty());
        assert!(entry.billable);
        assert!(entry.tags.is_empty());
        assert!(last_entry_defaults(&app.file).billable);
    }

    #[test]
    fn n_opens_project_focus_in_creation_mode() {
        let mut app = test_app();
        let today = chrono::Local::now().date_naive();
        app.add_entry_and_start_edit(today);
        let edit = app.edit.as_ref().expect("edit should be open");
        assert!(edit.is_creating());
        assert!(matches!(edit.focus, EditField::Project));
        assert_eq!(app.file.days[&today].len(), 1);
    }

    #[test]
    fn date_move_during_creation_updates_day_key() {
        let mut app = test_app();
        let other_date = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        app.add_entry_and_start_edit(DATE);
        assert!(app.file.days.contains_key(&DATE));

        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Date;
        session.reload_widget(&app);
        if let FieldWidget::DateInput { input } = &mut session.widget {
            *input = other_date.format("%Y-%m-%d").to_string().into();
        }
        session.sync_widget_to_draft(&mut app).unwrap();
        app.edit = Some(session);

        assert!(!app.file.days.contains_key(&DATE));
        assert!(app.file.days.contains_key(&other_date));
        assert_eq!(app.file.days[&other_date].len(), 1);
    }

    #[test]
    fn cancel_removes_draft_entry() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        app.cancel_edit();
        assert!(app.edit.is_none());
        assert!(!app.file.days.contains_key(&DATE));
    }

    #[test]
    fn save_expands_day() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        app.save_edit();
        assert!(app.expanded_days.contains(&DATE));
    }

    #[test]
    fn invalid_date_string_shows_error() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);

        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Date;
        session.reload_widget(&app);
        if let FieldWidget::DateInput { input } = &mut session.widget {
            *input = "not-a-date".to_string().into();
        }
        let err = session.sync_widget_to_draft(&mut app);
        app.edit = Some(session);
        assert!(err.is_err());
    }

    #[test]
    fn date_outside_filter_pushes_warning_on_save() {
        let mut app = test_app();
        app.date_filter = DateFilter::Today;
        app.add_entry_and_start_edit(DATE);
        app.save_edit();

        let has_filter_warning = app.message_log.iter().any(|m| {
            m.kind == AppMessageKind::Warning && m.text.contains("date filter")
        });
        assert!(has_filter_warning, "expected a filter-mismatch warning");
    }
}

#[cfg(test)]
mod edit_session_tests {

    use chrono::NaiveDate;

    use crate::model::{TimeEntry, TimesheetFile};

    use super::*;

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    fn sample_entry() -> TimeEntry {
        TimeEntry {
            project: "P".into(),
            account: "A".into(),
            start: "09:00".into(),
            end_time: Some("12:00".into()),
            break_mins: 0,
            billable: true,
            description: "Work".into(),
            tags: vec!["ops".into()],
        }
    }

    fn app_with_entry() -> App {
        let mut file = TimesheetFile {
            notes: vec![],
            days: Default::default(),
        };
        file.days.insert(DATE, vec![sample_entry()]);
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            crate::edit::collect_entry_metadata(&file);
        let mut app = App {
            file,
            path: std::env::temp_dir().join("rtime_tui_test.yaml"),
            date_filter: DateFilter::All,
            active_tags: all_tags.iter().cloned().collect(),
            active_projects: all_projects.iter().cloned().collect(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            notes_cursor: 0,
            notes_editing: false,
            notes_edit_buffer: String::new(),
            edit: None,
            undo_slot: None,
            persist_failed: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&std::env::temp_dir().join("rtime_tui_test.yaml"), false),
            live_entry: None,
            last_auto_save: Instant::now(),
        };
        app.recompute();
        app
    }

    #[test]
    fn edit_discard_restores_original_entry() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);
        if let Some(edit) = &mut app.edit {
            edit.draft.project = "Changed".into();
            edit.modified = true;
        }
        app.cancel_edit();
        app.cancel_edit();
        assert_eq!(app.file.days[&DATE][0].project, "P");
    }

    #[test]
    fn save_edit_applies_draft() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);
        if let Some(edit) = &mut app.edit {
            edit.draft.project = "Updated".into();
        }
        app.save_edit();
        assert_eq!(app.file.days[&DATE][0].project, "Updated");
        assert!(app.edit.is_none());
    }

    #[test]
    fn delete_then_undo_restores_entry() {
        let mut app = app_with_entry();
        app.delete_entry_by_index(DATE, 0);
        assert!(!app.file.days.contains_key(&DATE));
        app.undo_delete();
        assert_eq!(app.file.days[&DATE].len(), 1);
        assert_eq!(app.file.days[&DATE][0].project, "P");
    }
}

#[cfg(test)]
mod quick_action_tests {

    use chrono::NaiveDate;

    use crate::model::{TimeEntry, TimesheetFile};

    use super::*;

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    fn completed(start: &str, end: &str, description: &str) -> TimeEntry {
        TimeEntry {
            project: "Alpha".into(),
            account: "A".into(),
            start: start.into(),
            end_time: Some(end.into()),
            break_mins: 0,
            billable: true,
            description: description.into(),
            tags: Vec::new(),
        }
    }

    fn live_open(start: &str) -> TimeEntry {
        TimeEntry {
            project: "Beta".into(),
            account: "A".into(),
            start: start.into(),
            end_time: None,
            break_mins: 0,
            billable: true,
            description: "live".into(),
            tags: Vec::new(),
        }
    }

    fn app_with_day(entries: Vec<TimeEntry>) -> App {
        let mut file = TimesheetFile {
            notes: vec![],
            days: Default::default(),
        };
        file.days.insert(DATE, entries);
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            crate::edit::collect_entry_metadata(&file);
        let mut app = App {
            file,
            path: std::env::temp_dir().join("rtime_tui_test.yaml"),
            date_filter: DateFilter::All,
            active_tags: all_tags.iter().cloned().collect(),
            active_projects: all_projects.iter().cloned().collect(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            notes_cursor: 0,
            notes_editing: false,
            notes_edit_buffer: String::new(),
            edit: None,
            undo_slot: None,
            persist_failed: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&std::env::temp_dir().join("rtime_tui_test.yaml"), false),
            live_entry: None,
            last_auto_save: Instant::now(),
        };
        app.recompute();
        app
    }

    #[test]
    fn switch_project_without_live_opens_live_draft() {
        let mut app = app_with_day(vec![completed("09:00", "12:00", "")]);
        app.switch_project();
        assert!(app.live_entry.is_some());
        assert!(app.edit.is_some());
        assert!(matches!(
            app.edit.as_ref().unwrap().focus,
            EditField::Project
        ));
        let (live_date, live_idx) = app.live_entry.unwrap();
        assert_eq!(
            app.file.days[&live_date][live_idx].project, "",
            "switch_project should clear the cloned project"
        );
    }

    /// Regression: after `switch_project` the edit session must point at the
    /// same slot as the live entry. The new live entry starts at the current
    /// clock time, so sorting by start moves it away from the last index; a
    /// stale index would make the create draft overwrite an unrelated entry
    /// (data loss / scrambled start & end times). See the `p` then save bug.
    #[test]
    fn switch_project_edit_session_tracks_live_entry_after_sort() {
        // Fill the whole day so that, whatever time "now" rounds to, the new
        // live entry almost never lands on the last index — forcing the sort
        // remap to be non-identity and exercising the index bookkeeping.
        let entries: Vec<TimeEntry> = (0..96)
            .map(|q| {
                let mins = q * 15;
                let start = format!("{:02}:{:02}", mins / 60, mins % 60);
                let end_mins = mins + 5;
                let end = format!("{:02}:{:02}", end_mins / 60, end_mins % 60);
                completed(&start, &end, &format!("entry-{q}"))
            })
            .collect();
        let mut app = app_with_day(entries);

        app.switch_project();

        let (live_date, live_idx) = app.live_entry.expect("live entry set");
        let session = app.edit.as_ref().expect("edit session open");
        assert_eq!(
            (session.date, session.entry_index),
            (live_date, live_idx),
            "edit session must reference the same slot as the live entry"
        );
        let tracked = &app.file.days[&live_date][live_idx];
        assert_eq!(tracked.project, "", "tracked entry must be the live draft");
        assert!(
            tracked.end_time.is_none(),
            "tracked entry must be the live (open-ended) draft"
        );
    }

    /// Regression: pressing `p` on a historical day and then saving must not
    /// mutate or drop any pre-existing entry. Previously the edit session
    /// wrote its draft over a wrongly-indexed sibling, corrupting its
    /// start/end times and duplicating rows.
    #[test]
    fn switch_project_then_save_preserves_existing_entries() {
        let originals = vec![
            completed("09:00", "12:00", "morning"),
            completed("18:00", "19:38", "evening"),
            completed("21:45", "23:16", "night"),
        ];
        let mut app = app_with_day(originals.clone());

        app.switch_project();
        app.save_edit();

        let day = &app.file.days[&DATE];
        assert_eq!(
            day.len(),
            originals.len() + 1,
            "exactly one new entry should be added"
        );
        for original in &originals {
            assert!(
                day.iter().any(|e| e.start == original.start
                    && e.end_time == original.end_time
                    && e.description == original.description),
                "existing entry {:?} must survive unchanged",
                original.description
            );
        }
    }

    /// Regression: saving while a day's in-memory order has drifted out of
    /// start-time order must not clear the wrong entry's end time. Previously
    /// `save_to_disk` wrote a temporary end at the live index, let
    /// `save_timesheet` sort, then restored `None` at the *same* index — which
    /// then pointed at a different (completed) entry, wiping its end time.
    #[test]
    fn save_preserves_end_times_when_memory_order_drifts() {
        let path = std::env::temp_dir().join("rtime_harden_save_test.yaml");
        let mut app = app_with_day(vec![completed("09:00", "12:00", "morning")]);
        app.path = path.clone();
        app.watch = FileWatch::new(&path, false);

        // Force an unsorted layout: the live (open-ended) entry sits *before*
        // an earlier completed entry, so `save_timesheet`'s sort will reorder.
        app.file.days.insert(
            DATE,
            vec![live_open("18:00"), completed("09:00", "12:00", "morning")],
        );
        app.live_entry = Some((DATE, 0));

        app.save().expect("save succeeds");

        let day = &app.file.days[&DATE];
        let morning = day.iter().find(|e| e.start == "09:00").expect("morning");
        assert_eq!(
            morning.end_time.as_deref(),
            Some("12:00"),
            "completed entry must keep its end time"
        );
        let evening = day.iter().find(|e| e.start == "18:00").expect("evening");
        assert!(
            evening.end_time.is_none(),
            "live entry must stay open-ended in memory after save"
        );
        let (ld, li) = app.live_entry.expect("live entry retained");
        assert_eq!(
            app.file.days[&ld][li].start, "18:00",
            "live_entry must still point at the open-ended entry"
        );

        // On disk the live entry is materialized with a concrete end time.
        let saved: TimesheetFile =
            serde_saphyr::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let disk_evening = saved.days[&DATE]
            .iter()
            .find(|e| e.start == "18:00")
            .expect("evening on disk");
        assert!(
            disk_evening.end_time.is_some(),
            "saved file should give the live entry a concrete end time"
        );
    }
}

#[cfg(test)]
mod sort_index_invariant_tests {
    use chrono::{NaiveDate, NaiveTime};

    use crate::model::{TimeEntry, TimesheetFile};
    use crate::tui::edit::widgets::FieldWidget;
    use crate::tui::edit::EditField;

    use super::*;

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };
    const OTHER_DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 25) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    fn entry(start: &str, end: Option<&str>, description: &str) -> TimeEntry {
        TimeEntry {
            project: "P".into(),
            account: "A".into(),
            start: start.into(),
            end_time: end.map(Into::into),
            break_mins: 0,
            billable: true,
            description: description.into(),
            tags: Vec::new(),
        }
    }

    fn app_with_days(days: Vec<(NaiveDate, Vec<TimeEntry>)>) -> App {
        let mut file = TimesheetFile {
            notes: vec![],
            days: Default::default(),
        };
        for (date, entries) in days {
            file.days.insert(date, entries);
        }
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            crate::edit::collect_entry_metadata(&file);
        let path = std::env::temp_dir().join("rtime_sort_invariant_test.yaml");
        let mut app = App {
            file,
            path: path.clone(),
            date_filter: DateFilter::All,
            active_tags: all_tags.iter().cloned().collect(),
            active_projects: all_projects.iter().cloned().collect(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            notes_cursor: 0,
            notes_editing: false,
            notes_edit_buffer: String::new(),
            edit: None,
            undo_slot: None,
            persist_failed: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&path, false),
            live_entry: None,
            last_auto_save: Instant::now(),
        };
        app.recompute();
        app
    }

    /// Every quarter hour from `from_q` (inclusive) to `to_q` (exclusive)
    /// gets a completed 5-minute entry, so a wall-clock-timed draft almost
    /// always sorts strictly *before* later entries (non-identity remap).
    fn quarter_hour_entries(from_q: u32, to_q: u32) -> Vec<TimeEntry> {
        (from_q..to_q)
            .map(|q| {
                let mins = q * 15;
                let start = format!("{:02}:{:02}", mins / 60, mins % 60);
                let end = format!("{:02}:{:02}", (mins + 5) / 60, (mins + 5) % 60);
                entry(&start, Some(&end), &format!("q{q}"))
            })
            .collect()
    }

    /// Regression (create flow): changing the Start field mid-form re-sorts
    /// the day; the session must keep pointing at the draft, otherwise the
    /// next field commit overwrites an unrelated sibling entry.
    #[test]
    fn create_form_start_edit_keeps_session_on_draft() {
        // Fill 01:00..23:45 so the wall-clock draft start collides with the
        // day and the forced 00:00 start moves the draft to index 0.
        let originals = quarter_hour_entries(4, 96);
        let mut app = app_with_days(vec![(DATE, originals.clone())]);

        app.add_entry_and_start_edit(DATE);

        // Simulate the real key flow: focus Start, type 00:00, Tab, Tab.
        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Start;
        session.reload_widget(&app);
        if let FieldWidget::Time { time, .. } = &mut session.widget {
            *time = NaiveTime::from_hms_opt(0, 0, 0).unwrap();
        } else {
            panic!("expected Time widget for Start");
        }
        session.move_focus(&mut app, 1); // commits start, re-sorts the day
        session.move_focus(&mut app, 1); // commits next field at session index
        app.edit = Some(session);

        let day = &app.file.days[&DATE];
        assert_eq!(day.len(), originals.len() + 1, "no entry may be lost");
        for original in &originals {
            assert!(
                day.iter().any(|e| e.start == original.start
                    && e.end_time == original.end_time
                    && e.description == original.description),
                "pre-existing entry {:?} must survive the form navigation",
                original.description
            );
        }
        let session = app.edit.as_ref().unwrap();
        assert_eq!(
            day[session.entry_index].start, "00:00",
            "session must track the draft across the re-sort"
        );
    }

    /// Regression: `move_entry` must return the moved entry's index *after*
    /// the destination day is sorted, not assume it stays last.
    #[test]
    fn move_entry_returns_sorted_index() {
        let mut app = app_with_days(vec![
            (DATE, vec![entry("09:00", Some("10:00"), "moved")]),
            (OTHER_DATE, vec![entry("18:00", Some("19:00"), "existing")]),
        ]);

        let idx = app.move_entry(DATE, 0, OTHER_DATE);

        let day = &app.file.days[&OTHER_DATE];
        assert_eq!(day.len(), 2);
        assert_eq!(
            day[idx].description, "moved",
            "returned index must point at the moved entry"
        );
    }

    /// Regression: moving the live entry to another day must re-point
    /// `live_entry`, otherwise save's write/restore of the temporary end time
    /// hits an unrelated entry on the old day.
    #[test]
    fn move_entry_remaps_live_entry() {
        let mut app = app_with_days(vec![
            (
                DATE,
                vec![
                    entry("09:00", None, "live"),
                    entry("13:00", Some("14:00"), "completed"),
                ],
            ),
            (OTHER_DATE, vec![entry("18:00", Some("19:00"), "existing")]),
        ]);
        app.live_entry = Some((DATE, 0));

        let idx = app.move_entry(DATE, 0, OTHER_DATE);

        assert_eq!(
            app.live_entry,
            Some((OTHER_DATE, idx)),
            "live_entry must follow the moved entry"
        );
        assert!(
            app.file.days[&OTHER_DATE][idx].end_time.is_none(),
            "tracked entry must still be the open-ended one"
        );
    }

    /// Regression: `n` while a later-starting live entry is tracked must not
    /// leave `live_entry` pointing at the wrong slot after the insert-sort.
    #[test]
    fn add_entry_keeps_live_entry_pinned() {
        // Completed entries at 00:00..23:30 plus a live entry at 23:45; the
        // new draft (wall-clock start) sorts before 23:45, shifting the live
        // entry's index.
        let mut entries = quarter_hour_entries(0, 95);
        entries.push(entry("23:45", None, "live"));
        let mut app = app_with_days(vec![(DATE, entries)]);
        app.live_entry = Some((DATE, 95));
        app.recompute();
        assert_eq!(app.live_entry, Some((DATE, 95)));

        app.add_entry_and_start_edit(DATE);

        let (live_date, live_idx) = app.live_entry.expect("live entry retained");
        assert!(
            app.file.days[&live_date][live_idx].end_time.is_none(),
            "live_entry must still point at the open-ended entry"
        );
        assert_eq!(app.file.days[&live_date][live_idx].description, "live");
    }

    /// Regression: saving an edit that changes the start time re-sorts the
    /// day; the restored selection must follow the edited entry.
    #[test]
    fn edit_save_selects_moved_entry() {
        let path = std::env::temp_dir().join("rtime_edit_save_select_test.yaml");
        let mut app = app_with_days(vec![(
            DATE,
            vec![
                entry("09:00", Some("10:00"), "a"),
                entry("11:00", Some("12:00"), "b"),
                entry("13:00", Some("14:00"), "c"),
            ],
        )]);
        app.path = path.clone();
        app.watch = FileWatch::new(&path, false);

        app.start_edit_by_index(DATE, 0);
        let mut session = app.edit.take().expect("edit open");
        assert_eq!(session.focus, EditField::Start);
        if let FieldWidget::Time { time, .. } = &mut session.widget {
            *time = NaiveTime::from_hms_opt(20, 0, 0).unwrap();
        } else {
            panic!("expected Time widget for Start");
        }
        session.modified = true;
        app.edit = Some(session);
        app.save_edit();

        assert!(app.edit.is_none(), "save should succeed");
        assert_eq!(
            app.selected_file_entry(),
            Some((DATE, 2)),
            "selection must follow the entry to its sorted position"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// Regression: when persist fails, the restored session must stay
    /// anchored to the edited entry so a retry save does not overwrite an
    /// unrelated entry at the stale pre-sort index.
    #[test]
    fn edit_save_retry_after_failed_persist_targets_same_entry() {
        let mut app = app_with_days(vec![(
            DATE,
            vec![
                entry("09:00", Some("10:00"), "a"),
                entry("11:00", Some("12:00"), "b"),
                entry("13:00", Some("14:00"), "c"),
            ],
        )]);
        // A directory path makes the write fail while everything else works.
        app.path = std::env::temp_dir();
        app.watch = FileWatch::new(&app.path.clone(), false);

        app.start_edit_by_index(DATE, 0);
        let mut session = app.edit.take().expect("edit open");
        if let FieldWidget::Time { time, .. } = &mut session.widget {
            *time = NaiveTime::from_hms_opt(20, 0, 0).unwrap();
        } else {
            panic!("expected Time widget for Start");
        }
        session.modified = true;
        app.edit = Some(session);

        app.save_edit();
        assert!(app.edit.is_some(), "failed persist must keep the session");
        assert!(app.persist_failed);

        // Point at a writable file and retry.
        let path = std::env::temp_dir().join("rtime_edit_save_retry_test.yaml");
        app.path = path.clone();
        app.watch = FileWatch::new(&path, false);
        app.save_edit();

        assert!(app.edit.is_none(), "retry save should succeed");
        let day = &app.file.days[&DATE];
        assert_eq!(day.len(), 3);
        assert!(
            day.iter().any(|e| e.start == "11:00" && e.description == "b"),
            "unrelated entry 'b' must survive the retry"
        );
        assert_eq!(
            day.iter().filter(|e| e.start == "20:00").count(),
            1,
            "the edited entry must exist exactly once"
        );
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(test)]
mod accordion_tests {

    use chrono::NaiveDate;

    use crate::edit::collect_entry_metadata;
    use crate::model::{TimeEntry, TimesheetFile};

    use super::*;

    fn test_app_with_day(date: NaiveDate, entries: Vec<TimeEntry>) -> App {
        let mut file = TimesheetFile {
            notes: vec![],
            days: Default::default(),
        };
        file.days.insert(date, entries);
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&file);

        let mut app = App {
            file,
            path: std::env::temp_dir().join("rtime_tui_test.yaml"),
            date_filter: DateFilter::All,
            active_tags: all_tags.iter().cloned().collect(),
            active_projects: all_projects.iter().cloned().collect(),
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            notes_cursor: 0,
            notes_editing: false,
            notes_edit_buffer: String::new(),
            edit: None,
            undo_slot: None,
            persist_failed: false,
            message_log: Vec::new(),
            message_scroll_offset: 0,
            message_scroll_pending: false,
            messages_panel_width: 80,
            messages_viewport_lines: MESSAGES_VIEWPORT_LINES,
            validation_summary: None,
            watch: FileWatch::new(&std::env::temp_dir().join("rtime_tui_test.yaml"), false),
            live_entry: None,
            last_auto_save: Instant::now(),
        };
        app.recompute();
        app.collapsed_table_state.select(Some(0));
        app
    }

    fn sample_entry() -> TimeEntry {
        TimeEntry {
            project: "P".into(),
            account: "A".into(),
            start: "09:00".into(),
            end_time: Some("12:00".into()),
            break_mins: 0,
            billable: true,
            description: "Work".into(),
            tags: Vec::new(),
        }
    }

    const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    #[test]
    fn default_newest_first_puts_latest_day_on_top() {
        let older = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.file.days.insert(older, vec![sample_entry()]);
        app.refresh_metadata();
        app.recompute();

        assert!(app.newest_first);
        let day_dates: Vec<NaiveDate> = app
            .display_rows
            .iter()
            .filter_map(|row| match row {
                DisplayRow::Day(si) => Some(app.day_summaries[*si].date),
                _ => None,
            })
            .collect();
        assert_eq!(day_dates, vec![DATE, older]);
    }

    #[test]
    fn toggle_entries_sort_reverses_day_order() {
        let older = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.file.days.insert(older, vec![sample_entry()]);
        app.refresh_metadata();
        app.recompute();

        app.toggle_entries_sort();

        assert!(!app.newest_first);
        let day_dates: Vec<NaiveDate> = app
            .display_rows
            .iter()
            .filter_map(|row| match row {
                DisplayRow::Day(si) => Some(app.day_summaries[*si].date),
                _ => None,
            })
            .collect();
        assert_eq!(day_dates, vec![older, DATE]);
    }

    #[test]
    fn newest_first_reverses_within_day_entry_order() {
        let later = TimeEntry {
            project: "Q".into(),
            account: "A".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        // Intentionally unsorted on disk; recompute normalizes to ascending start time.
        let mut app = test_app_with_day(DATE, vec![later.clone(), sample_entry()]);
        assert_eq!(app.file.days[&DATE][0].start, "09:00");
        assert_eq!(app.file.days[&DATE][1].start, "13:00");
        app.toggle_day_expansion(DATE);

        let entry_indices: Vec<usize> = app
            .display_rows
            .iter()
            .filter_map(|row| match row {
                DisplayRow::Entry(ri) => Some(app.filtered_rows[*ri].entry_index),
                _ => None,
            })
            .collect();
        assert_eq!(entry_indices, vec![1, 0]);

        app.toggle_entries_sort();
        let entry_indices: Vec<usize> = app
            .display_rows
            .iter()
            .filter_map(|row| match row {
                DisplayRow::Entry(ri) => Some(app.filtered_rows[*ri].entry_index),
                _ => None,
            })
            .collect();
        assert_eq!(entry_indices, vec![0, 1]);
    }

    #[test]
    fn start_time_edit_reorders_entries_in_file() {
        let later = TimeEntry {
            project: "Q".into(),
            account: "A".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let mut app = test_app_with_day(DATE, vec![sample_entry(), later]);
        app.file.days.get_mut(&DATE).unwrap()[1].start = "08:00".into();
        app.recompute();
        assert_eq!(app.file.days[&DATE][0].start, "08:00");
        assert_eq!(app.file.days[&DATE][1].start, "09:00");
    }

    #[test]
    fn live_entry_index_follows_start_time_sort() {
        let later = TimeEntry {
            project: "Q".into(),
            account: "A".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let mut app = test_app_with_day(DATE, vec![later, sample_entry()]);
        // Reintroduce unsorted file order while live_entry tracks the 13:00 row.
        app.file.days.get_mut(&DATE).unwrap().swap(0, 1);
        app.live_entry = Some((DATE, 0));
        app.recompute();
        assert_eq!(app.live_entry, Some((DATE, 1)));
    }

    #[test]
    fn toggle_entries_sort_preserves_selection() {
        let second = TimeEntry {
            project: "Q".into(),
            account: "A".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let mut app = test_app_with_day(DATE, vec![sample_entry(), second]);
        app.select_collapsed_entry(DATE, 1);
        let sel_before = app.collapsed_table_state.selected().unwrap();

        app.toggle_entries_sort();

        assert_eq!(app.selected_file_entry(), Some((DATE, 1)));
        let sel_after = app.collapsed_table_state.selected().unwrap();
        assert_ne!(sel_before, sel_after);
    }

    #[test]
    fn toggle_day_expansion_shows_child_rows() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        assert_eq!(app.display_rows.len(), 1);

        app.toggle_day_expansion(DATE);

        assert!(app.expanded_days.contains(&DATE));
        assert_eq!(app.display_rows.len(), 2);
        assert!(matches!(app.display_rows[1], DisplayRow::Entry(_)));
    }

    #[test]
    fn expand_all_then_collapse_all() {
        let other_date = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.file.days.insert(other_date, vec![sample_entry()]);
        app.refresh_metadata();
        app.recompute();

        app.expand_all_days();
        assert_eq!(app.expanded_days.len(), 2);
        assert_eq!(app.display_rows.len(), 4);

        app.collapse_all_days();
        assert!(app.expanded_days.is_empty());
        assert_eq!(app.display_rows.len(), 2);
    }

    #[test]
    fn delete_day_clears_expanded() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.expand_all_days();
        assert!(app.expanded_days.contains(&DATE));

        app.delete_entry_by_index(DATE, 0);

        assert!(!app.file.days.contains_key(&DATE));
        assert!(!app.expanded_days.contains(&DATE));
    }

    #[test]
    fn toggle_live_tracking_sets_and_clears_end_time() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.toggle_live_tracking(DATE, 0);
        assert_eq!(app.live_entry, Some((DATE, 0)));
        assert_eq!(app.file.days[&DATE][0].end_time, None);

        app.toggle_live_tracking(DATE, 0);
        assert!(app.live_entry.is_none());
        assert!(app.file.days[&DATE][0].end_time.is_some());
    }

    #[test]
    fn tick_live_skips_during_edit() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.toggle_live_tracking(DATE, 0);
        app.start_edit_by_index(DATE, 0);
        let net_before = app.filtered_rows[0].net_minutes;
        std::thread::sleep(Duration::from_millis(1100));
        app.tick_live();
        assert_eq!(app.filtered_rows[0].net_minutes, net_before);
    }

    #[test]
    fn delete_entry_adjusts_live_index() {
        let mut app = test_app_with_day(
            DATE,
            vec![sample_entry(), TimeEntry {
                project: "Q".into(),
                account: "A".into(),
                start: "13:00".into(),
                end_time: Some("17:00".into()),
                break_mins: 0,
                billable: true,
                description: String::new(),
                tags: Vec::new(),
            }],
        );
        app.toggle_live_tracking(DATE, 1);
        app.delete_entry_by_index(DATE, 0);
        assert_eq!(app.live_entry, Some((DATE, 0)));
    }

    #[test]
    fn undo_delete_restores_live_index() {
        let mut app = test_app_with_day(
            DATE,
            vec![sample_entry(), TimeEntry {
                project: "Q".into(),
                account: "A".into(),
                start: "13:00".into(),
                end_time: Some("17:00".into()),
                break_mins: 0,
                billable: true,
                description: String::new(),
                tags: Vec::new(),
            }],
        );
        app.toggle_live_tracking(DATE, 1);
        app.delete_entry_by_index(DATE, 0);
        assert_eq!(app.live_entry, Some((DATE, 0)));
        app.undo_delete();
        assert_eq!(app.live_entry, Some((DATE, 1)));
        assert_eq!(app.file.days[&DATE][0].project, "P");
    }

    #[test]
    fn remove_entry_at_adjusts_live_index() {
        let mut app = test_app_with_day(
            DATE,
            vec![sample_entry(), TimeEntry {
                project: "Q".into(),
                account: "A".into(),
                start: "13:00".into(),
                end_time: Some("17:00".into()),
                break_mins: 0,
                billable: true,
                description: String::new(),
                tags: Vec::new(),
            }],
        );
        app.toggle_live_tracking(DATE, 1);
        app.remove_entry_at(DATE, 0);
        assert_eq!(app.live_entry, Some((DATE, 0)));
    }
}
