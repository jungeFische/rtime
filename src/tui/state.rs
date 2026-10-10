use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, NaiveDate, Timelike};
use ratatui::{
    DefaultTerminal,
    widgets::TableState,
};

use crate::config::FavoritesSource;
use crate::edit::{clone_entry_for_new, collect_entry_metadata, default_new_entry, last_entry_on_date};
use crate::editor;
use crate::model::{
    collect_overlap_warnings, sort_timesheet_by_start,
    EntryId, EntryValidation, TimeEntry, TimesheetFile, save_timesheet, validate_timesheet,
    validation_status_summary,
};
use crate::suggest::DescriptionUse;
use crate::tui::theme::Theme;
use crate::watcher::FileWatch;

// ---------------------------------------------------------------------------
// Enums & small types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateFilter {
    All,
    /// The month starting at `App::filter_month`.
    Month,
    /// The Monday-to-Sunday week starting at `App::filter_week`.
    Week,
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BillableFilter {
    All,
    Billable,
    NonBillable,
}

impl BillableFilter {
    fn matches(self, billable: bool) -> bool {
        match self {
            Self::All => true,
            Self::Billable => billable,
            Self::NonBillable => !billable,
        }
    }
}

/// A checkbox section of the sidebar that filters entries by one of their values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Facet {
    Account,
    Project,
    Tag,
}

impl Facet {
    const ALL: [Facet; 3] = [Facet::Account, Facet::Project, Facet::Tag];

    fn title(self) -> &'static str {
        match self {
            Self::Account => "Accounts",
            Self::Project => "Projects",
            Self::Tag => "Tags",
        }
    }

    /// Label for [`NO_VALUE`]: entries with a blank account / project, or no tags.
    fn none_label(self) -> &'static str {
        match self {
            Self::Account => "(no account)",
            Self::Project => "(no project)",
            Self::Tag => "(no tags)",
        }
    }

    fn display(self, name: &str) -> &str {
        if name == NO_VALUE { self.none_label() } else { name }
    }

    fn lacks_value(self, entry: &TimeEntry) -> bool {
        match self {
            Self::Account => entry.account.is_empty(),
            Self::Project => entry.project.is_empty(),
            Self::Tag => entry.tags.is_empty(),
        }
    }
}

/// Member of a facet's active set that stands for "no value". It is never part of
/// the `all_*` name lists (those also feed the editor's pickers); the sidebar only
/// offers it when some entry actually lacks the value.
pub(crate) const NO_VALUE: &str = "";

/// Active set with every name enabled, including [`NO_VALUE`].
pub(crate) fn all_active(names: &[String]) -> BTreeSet<String> {
    names
        .iter()
        .cloned()
        .chain(std::iter::once(NO_VALUE.to_string()))
        .collect()
}

/// First day of the month containing `date`.
pub(crate) fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("day 1 exists in every month")
}

/// Monday of the week containing `date`.
pub(crate) fn week_start(date: NaiveDate) -> NaiveDate {
    date - chrono::Duration::days(date.weekday().num_days_from_monday() as i64)
}

fn toggle_member(set: &mut BTreeSet<String>, name: String) {
    if !set.remove(&name) {
        set.insert(name);
    }
}

/// Carry a section's active set over to a freshly collected name list: names not
/// in `known` are enabled, names that disappeared are dropped. [`NO_VALUE`] is
/// left as the user set it.
fn sync_active(active: &mut BTreeSet<String>, known: &[String], current: &[String]) {
    for name in current.iter().filter(|n| !known.contains(n)) {
        active.insert(name.clone());
    }
    active.retain(|n| n == NO_VALUE || current.contains(n));
}

fn active_count(active: &BTreeSet<String>, names: &[String]) -> usize {
    names.iter().filter(|name| active.contains(*name)).count()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Filters,
    Entries,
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

/// One row of the account view: the filtered entries of one account.
pub(crate) struct AccountSummary {
    /// [`NO_VALUE`] for entries without an account.
    pub(crate) account: String,
    pub(crate) entry_count: usize,
    pub(crate) total_minutes: i64,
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
    /// Set on section headings whose section currently hides entries.
    pub(crate) restricting: bool,
}

impl FilterItem {
    fn label(label: impl Into<String>, restricting: bool) -> Self {
        Self {
            label: label.into(),
            kind: FilterKind::Label,
            restricting,
        }
    }

    fn option(label: String, kind: FilterKind) -> Self {
        Self {
            label,
            kind,
            restricting: false,
        }
    }
}

#[derive(Clone)]
pub(crate) enum FilterKind {
    /// Section heading (non-empty label) or blank separator; never selectable.
    Label,
    DateRadio(DateFilter),
    BillableRadio(BillableFilter),
    /// A facet value; [`NO_VALUE`] is the "(no account)" style entry.
    Value(Facet, String),
}

use super::edit::{EditField, EditSession};

struct ReloadContext {
    date_filter: DateFilter,
    filter_month: NaiveDate,
    filter_week: NaiveDate,
    active_tags: BTreeSet<String>,
    active_projects: BTreeSet<String>,
    active_accounts: BTreeSet<String>,
    billable_filter: BillableFilter,
    known_tags: BTreeSet<String>,
    known_projects: BTreeSet<String>,
    known_accounts: BTreeSet<String>,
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
    /// First day of the month shown by `DateFilter::Month`.
    pub(crate) filter_month: NaiveDate,
    /// Monday of the week shown by `DateFilter::Week`.
    pub(crate) filter_week: NaiveDate,
    pub(crate) active_tags: BTreeSet<String>,
    pub(crate) active_projects: BTreeSet<String>,
    pub(crate) active_accounts: BTreeSet<String>,
    pub(crate) billable_filter: BillableFilter,
    // UI
    pub(crate) theme: Theme,
    pub(crate) focus: Panel,
    pub(crate) filter_cursor: usize,
    /// Key binding overlay toggled with `?`.
    pub(crate) show_help: bool,
    // Table
    pub(crate) collapsed_table_state: TableState,
    pub(crate) expanded_days: BTreeSet<NaiveDate>,
    pub(crate) newest_first: bool,
    /// Show `account_summaries` instead of the day table (toggled with `g`).
    pub(crate) group_by_account: bool,
    pub(crate) account_table_state: TableState,
    // Derived data
    pub(crate) filtered_rows: Vec<FlatRow>,
    pub(crate) day_summaries: Vec<DaySummary>,
    pub(crate) display_rows: Vec<DisplayRow>,
    pub(crate) account_summaries: Vec<AccountSummary>,
    pub(crate) validation_issues: Vec<EntryValidation>,
    pub(crate) invalid_entries: HashSet<(NaiveDate, usize)>,
    // Reference
    pub(crate) all_tags: Vec<String>,
    pub(crate) all_projects: Vec<String>,
    pub(crate) all_accounts: Vec<String>,
    pub(crate) all_descriptions: Vec<DescriptionUse>,
    pub(crate) favorites: FavoritesSource,
    // Editing
    pub(crate) edit: Option<EditSession>,
    pub(crate) undo_slot: Option<(NaiveDate, TimeEntry)>,
    pub(crate) persist_failed: bool,
    pub(crate) message_log: Vec<AppMessage>,
    pub(crate) message_scroll_offset: usize,
    pub(crate) message_scroll_pending: bool,
    pub(crate) messages_panel_width: u16,
    pub(crate) messages_viewport_lines: u16,
    pub(crate) validation_summary: Option<String>,
    pub(crate) watch: FileWatch,
    pub(crate) live_entry: Option<EntryId>,
    pub(crate) last_auto_save: Instant,
}

impl App {
    /// Canonical in-memory order: every day sorted by start time. All entry
    /// references (`live_entry`, `undo_slot`, the edit session) are stored
    /// as `EntryId`s and resolved to positions on demand, so re-sorting
    /// never invalidates anything.
    fn normalize_entry_order(&mut self) {
        sort_timesheet_by_start(&mut self.file);
    }

    /// Resolve an entry id to its current `(date, index)` position.
    pub(crate) fn locate_entry(&self, id: EntryId) -> Option<(NaiveDate, usize)> {
        for (date, entries) in &self.file.days {
            if let Some(idx) = entries.iter().position(|e| e.id == id) {
                return Some((*date, idx));
            }
        }
        None
    }

    pub(crate) fn recompute(&mut self) {
        self.normalize_entry_order();
        let today = Local::now().date_naive();

        self.filtered_rows.clear();
        for (date, entries) in &self.file.days {
            if !self.date_matches_filter_on(*date, today) {
                continue;
            }
            for (entry_index, entry) in entries.iter().enumerate() {
                if !self.matches_entry(entry) {
                    continue;
                }
                let is_live = self.live_entry == Some(entry.id);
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
        self.rebuild_account_summaries();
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

    fn clamp_messages_focus(&mut self) {
        if self.focus == Panel::Messages && !self.messages_panel_visible() {
            self.focus = Panel::Entries;
        }
    }

    pub(crate) fn next_focus(&self, reverse: bool) -> Panel {
        let has_messages = self.messages_panel_visible();
        if reverse {
            match self.focus {
                Panel::Filters => {
                    if has_messages {
                        Panel::Messages
                    } else {
                        Panel::Entries
                    }
                }
                Panel::Entries => Panel::Filters,
                Panel::Messages => Panel::Entries,
            }
        } else {
            match self.focus {
                Panel::Filters => Panel::Entries,
                Panel::Entries => {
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

    /// Group `filtered_rows` by account, by name with entries lacking an account
    /// last, and keep the account view's selection in range.
    fn rebuild_account_summaries(&mut self) {
        let mut by_account: BTreeMap<String, (usize, i64, i64, BTreeSet<String>)> =
            BTreeMap::new();
        for row in &self.filtered_rows {
            let e = by_account.entry(row.account.clone()).or_default();
            e.0 += 1;
            e.1 += row.net_minutes;
            if row.billable {
                e.2 += row.net_minutes;
            }
            if !row.project.is_empty() {
                e.3.insert(row.project.clone());
            }
        }
        let mut summaries: Vec<AccountSummary> = by_account
            .into_iter()
            .map(|(account, (count, total, bill, projs))| AccountSummary {
                account,
                entry_count: count,
                total_minutes: total,
                billable_minutes: bill,
                projects: projs.into_iter().collect::<Vec<_>>().join(", "),
            })
            .collect();
        // The empty name sorts first in the map; "(no account)" belongs at the end.
        if summaries.first().is_some_and(|s| s.account == NO_VALUE) {
            summaries.rotate_left(1);
        }
        self.account_summaries = summaries;

        let len = self.account_summaries.len();
        let sel = match self.account_table_state.selected() {
            _ if len == 0 => None,
            Some(sel) => Some(sel.min(len - 1)),
            None => Some(0),
        };
        self.account_table_state.select(sel);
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

    /// Blank accounts and projects, and entries without tags, are matched against
    /// [`NO_VALUE`], so "only ACME" really excludes entries that have no account.
    fn matches_entry(&self, entry: &TimeEntry) -> bool {
        if !self.billable_filter.matches(entry.billable) {
            return false;
        }
        if !self.active_accounts.contains(&entry.account)
            || !self.active_projects.contains(&entry.project)
        {
            return false;
        }
        if entry.tags.is_empty() {
            self.active_tags.contains(NO_VALUE)
        } else {
            entry.tags.iter().any(|t| self.active_tags.contains(t))
        }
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
        let (session, warn) = EditSession::new_edit(self, date, &entry, EditField::Start);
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
        if self.live_entry == Some(removed.id) {
            self.live_entry = None;
        }
        self.undo_slot = Some((date, removed));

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
        let Some((date, entry)) = self.undo_slot.take() else {
            return;
        };
        let id = entry.id;
        self.file.days.entry(date).or_default().push(entry);
        self.expanded_days.insert(date);
        self.refresh_metadata();
        self.recompute();
        if let Some((date, entry_index)) = self.locate_entry(id) {
            self.select_collapsed_entry(date, entry_index);
        }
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

    // -- Facets (accounts, projects, tags) ------------------------------------

    pub(crate) fn facet_active(&self, facet: Facet) -> &BTreeSet<String> {
        match facet {
            Facet::Account => &self.active_accounts,
            Facet::Project => &self.active_projects,
            Facet::Tag => &self.active_tags,
        }
    }

    fn facet_active_mut(&mut self, facet: Facet) -> &mut BTreeSet<String> {
        match facet {
            Facet::Account => &mut self.active_accounts,
            Facet::Project => &mut self.active_projects,
            Facet::Tag => &mut self.active_tags,
        }
    }

    fn facet_all(&self, facet: Facet) -> &[String] {
        match facet {
            Facet::Account => &self.all_accounts,
            Facet::Project => &self.all_projects,
            Facet::Tag => &self.all_tags,
        }
    }

    /// The values the sidebar offers for `facet`: every known name, plus
    /// [`NO_VALUE`] when some entry lacks the value.
    pub(crate) fn facet_names(&self, facet: Facet) -> Vec<String> {
        let mut names = self.facet_all(facet).to_vec();
        if self.file.days.values().flatten().any(|e| facet.lacks_value(e)) {
            names.push(NO_VALUE.to_string());
        }
        names
    }

    /// How `facet` narrows the view: `None` when every value is shown, the value
    /// itself when only one is, otherwise e.g. `"2/5 accounts"`.
    fn facet_restriction(&self, facet: Facet) -> Option<String> {
        let names = self.facet_names(facet);
        let active = self.facet_active(facet);
        let count = active_count(active, &names);
        if count == names.len() {
            return None;
        }
        if count == 1 {
            let only = names.iter().find(|n| active.contains(*n))?;
            return Some(facet.display(only).to_string());
        }
        Some(format!("{count}/{} {}", names.len(), facet.title().to_lowercase()))
    }

    // -- Filter sidebar helpers ----------------------------------------------

    pub(crate) fn build_filter_items(&self) -> Vec<FilterItem> {
        let mut items = Vec::new();

        items.push(FilterItem::label(
            " Date Range",
            self.date_filter != DateFilter::All,
        ));
        let week_label = format!(
            "KW {} ({})",
            self.filter_week.iso_week().week(),
            self.filter_week.format("%d.%m.")
        );
        for (df, label) in [
            (DateFilter::All, "All".to_string()),
            (DateFilter::Month, self.filter_month.format("%b %Y").to_string()),
            (DateFilter::Week, week_label),
            (DateFilter::Today, "Today".to_string()),
        ] {
            let marker = if self.date_filter == df { "◉" } else { "○" };
            items.push(FilterItem::option(
                format!("  {marker} {label}"),
                FilterKind::DateRadio(df),
            ));
        }

        items.push(FilterItem::label("", false));
        items.push(FilterItem::label(
            " Billable",
            self.billable_filter != BillableFilter::All,
        ));
        for (bf, label) in [
            (BillableFilter::All, "All"),
            (BillableFilter::Billable, "Billable"),
            (BillableFilter::NonBillable, "Non-billable"),
        ] {
            let marker = if self.billable_filter == bf { "◉" } else { "○" };
            items.push(FilterItem::option(
                format!("  {marker} {label}"),
                FilterKind::BillableRadio(bf),
            ));
        }

        for facet in Facet::ALL {
            let names = self.facet_names(facet);
            let active = self.facet_active(facet);
            let count = active_count(active, &names);
            let restricting = count < names.len();
            let heading = if restricting {
                format!(" {} {count}/{}", facet.title(), names.len())
            } else {
                format!(" {}", facet.title())
            };
            items.push(FilterItem::label("", false));
            items.push(FilterItem::label(heading, restricting));
            for name in names {
                let marker = if active.contains(&name) { "☑" } else { "☐" };
                items.push(FilterItem::option(
                    format!("  {marker} {}", facet.display(&name)),
                    FilterKind::Value(facet, name),
                ));
            }
        }

        items
    }

    pub(crate) fn selectable_indices(&self) -> Vec<usize> {
        self.build_filter_items()
            .iter()
            .enumerate()
            .filter(|(_, item)| !matches!(item.kind, FilterKind::Label))
            .map(|(i, _)| i)
            .collect()
    }

    /// The filter item under the sidebar cursor, if any.
    fn current_filter_kind(&self) -> Option<FilterKind> {
        let items = self.build_filter_items();
        let idx = *self.selectable_indices().get(self.filter_cursor)?;
        Some(items[idx].kind.clone())
    }

    /// Sidebar ←/→: step the period when the cursor is on the month or week radio.
    pub(crate) fn step_period_at_cursor(&mut self, delta: i32) {
        if let Some(FilterKind::DateRadio(df @ (DateFilter::Month | DateFilter::Week))) =
            self.current_filter_kind()
        {
            self.date_filter = df;
            self.step_period(delta);
        }
    }

    pub(crate) fn toggle_current_filter(&mut self) {
        let Some(kind) = self.current_filter_kind() else {
            return;
        };
        match kind {
            FilterKind::Label => return,
            FilterKind::DateRadio(df) => self.date_filter = df,
            FilterKind::BillableRadio(bf) => self.billable_filter = bf,
            FilterKind::Value(facet, name) => toggle_member(self.facet_active_mut(facet), name),
        }
        self.recompute();
    }

    /// Show only the account, project or tag under the sidebar cursor.
    pub(crate) fn isolate_current_filter(&mut self) {
        if let Some(FilterKind::Value(facet, name)) = self.current_filter_kind() {
            self.isolate_value(facet, name);
        }
    }

    /// Keep only `name` active in `facet` — "(no account)" style entries are
    /// switched off too, so totals cover exactly that value. If it already is
    /// the only active value, re-enable the whole section instead.
    pub(crate) fn isolate_value(&mut self, facet: Facet, name: String) {
        let names = self.facet_names(facet);
        let active = self.facet_active(facet);
        let only_this = active_count(active, &names) == 1 && active.contains(&name);
        let next = if only_this {
            all_active(self.facet_all(facet))
        } else {
            BTreeSet::from([name])
        };
        *self.facet_active_mut(facet) = next;
        self.recompute();
    }

    /// `i` on an entry row of the day table: only that entry's account (again:
    /// all accounts). The entry stays selected.
    pub(crate) fn isolate_selected_entry_account(&mut self) {
        let sel = self.collapsed_table_state.selected();
        let Some(DisplayRow::Entry(ri)) = sel.and_then(|s| self.display_rows.get(s)) else {
            return;
        };
        let row = &self.filtered_rows[*ri];
        let (date, entry_index, account) = (row.date, row.entry_index, row.account.clone());
        self.isolate_value(Facet::Account, account);
        self.select_collapsed_entry(date, entry_index);
    }

    // -- Account view ----------------------------------------------------------

    pub(crate) fn toggle_account_view(&mut self) {
        self.group_by_account = !self.group_by_account;
        if self.group_by_account {
            self.focus = Panel::Entries;
        }
    }

    pub(crate) fn selected_account(&self) -> Option<String> {
        let sel = self.account_table_state.selected()?;
        self.account_summaries.get(sel).map(|s| s.account.clone())
    }

    pub(crate) fn move_account_cursor(&mut self, down: bool) {
        let last = self.account_summaries.len().saturating_sub(1);
        if let Some(sel) = self.account_table_state.selected() {
            let next = if down { (sel + 1).min(last) } else { sel.saturating_sub(1) };
            self.account_table_state.select(Some(next));
        }
    }

    /// Enter in the account view: show the selected account's entries in the
    /// day table, keeping the date and billable filters.
    pub(crate) fn drill_into_selected_account(&mut self) {
        let Some(account) = self.selected_account() else {
            return;
        };
        self.active_accounts = BTreeSet::from([account]);
        self.group_by_account = false;
        self.recompute();
        self.collapsed_table_state
            .select((!self.display_rows.is_empty()).then_some(0));
    }

    /// `i` in the account view: only the selected account (again: all accounts).
    pub(crate) fn isolate_selected_account(&mut self) {
        let Some(account) = self.selected_account() else {
            return;
        };
        self.isolate_value(Facet::Account, account.clone());
        if let Some(row) = self.account_summaries.iter().position(|s| s.account == account) {
            self.account_table_state.select(Some(row));
        }
    }

    /// Clear every filter: all dates, billable and non-billable, every value.
    pub(crate) fn reset_filters(&mut self) {
        self.date_filter = DateFilter::All;
        self.billable_filter = BillableFilter::All;
        for facet in Facet::ALL {
            *self.facet_active_mut(facet) = all_active(self.facet_all(facet));
        }
        self.recompute();
    }

    pub(crate) fn refresh_metadata(&mut self) {
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&self.file);
        // Only auto-enable names that are brand-new; preserve the user's filter
        // choices, and drop active names that no longer exist.
        sync_active(&mut self.active_tags, &self.all_tags, &all_tags);
        sync_active(&mut self.active_projects, &self.all_projects, &all_projects);
        sync_active(&mut self.active_accounts, &self.all_accounts, &all_accounts);
        self.all_tags = all_tags;
        self.all_projects = all_projects;
        self.all_accounts = all_accounts;
        self.all_descriptions = all_descriptions;
    }

    /// Re-read the favorites file so edits to it apply without a restart.
    pub(crate) fn refresh_favorites(&mut self) {
        if let Some(msg) = self.favorites.refresh() {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
    }

    /// `Esc` on an active field. A popup picker (`Esc:Cancel`) drops what was
    /// chosen in it; in-place adjusters (`Esc:Done`) keep their value.
    pub(crate) fn deactivate_edit_field(&mut self) {
        let Some(mut session) = self.edit.take() else {
            return;
        };
        session.active = false;
        if session.widget.is_popup() {
            session.reload_widget(self);
        }
        self.edit = Some(session);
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

    /// Advance or retreat field focus in the open edit form. The session is
    /// borrowed through a brief take/restore so callers never hold a detached
    /// session across a re-sort; entry identity is by `EntryId`, not index.
    pub(crate) fn edit_move_focus(&mut self, delta: i32) {
        let Some(mut session) = self.edit.take() else {
            return;
        };
        session.move_focus(self, delta);
        self.edit = Some(session);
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
        // The live entry is materialized with a concrete end time on disk
        // only; write it before the save and restore the open-ended state
        // after. Both target the entry by id, so the sort inside
        // `save_timesheet` cannot redirect the restore.
        self.write_live_end_time();
        let result = save_timesheet(&self.path, &mut self.file);
        // Always restore the open-ended state in memory, even if the write
        // failed, so the live entry never lingers with a stale end time.
        self.restore_live_end_none();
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
        self.file.days.entry(date).or_default().push(entry.clone());
        self.refresh_metadata();
        self.recompute();

        if let Some((date, entry_index)) = self.locate_entry(entry.id) {
            self.select_collapsed_entry(date, entry_index);
        }

        let (session, warn) = EditSession::new_create(self, date, entry, EditField::Project);
        if let Some(msg) = warn {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
        self.edit = Some(session);
    }

    pub(crate) fn switch_project(&mut self) {
        let now = Local::now().time();
        let (date, source) = if let Some(live_id) = self.live_entry {
            self.write_live_end_time();
            self.live_entry = None;
            let source = self
                .locate_entry(live_id)
                .and_then(|(d, i)| self.file.days.get(&d).and_then(|e| e.get(i)))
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
        // The new entry is about different work, so the old project and
        // description would almost always be wrong.
        entry.project.clear();
        entry.description.clear();
        self.file.days.entry(date).or_default().push(entry.clone());
        self.live_entry = Some(entry.id);
        self.refresh_metadata();
        self.recompute();
        if let Some((date, entry_index)) = self.locate_entry(entry.id) {
            self.select_collapsed_entry(date, entry_index);
        }
        let (session, warn) = EditSession::new_create(self, date, entry, EditField::Project);
        if let Some(msg) = warn {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
        self.edit = Some(session);
    }

    /// Remove an entry wherever it currently lives. Clears live tracking if
    /// it pointed at the removed entry.
    pub(crate) fn remove_entry_by_id(&mut self, id: EntryId) {
        let Some((date, entry_index)) = self.locate_entry(id) else {
            return;
        };
        if let Some(entries) = self.file.days.get_mut(&date) {
            entries.remove(entry_index);
            if entries.is_empty() {
                self.file.days.remove(&date);
                self.expanded_days.remove(&date);
            }
        }
        if self.live_entry == Some(id) {
            self.live_entry = None;
        }
    }

    /// Move an entry to another day. Identity (and therefore live tracking
    /// and any open edit session) travels with it.
    pub(crate) fn move_entry(&mut self, id: EntryId, to: NaiveDate) {
        let Some((from, entry_index)) = self.locate_entry(id) else {
            return;
        };
        if from == to {
            return;
        }
        let entry = self
            .file
            .days
            .get_mut(&from)
            .map(|v| v.remove(entry_index));
        if self
            .file
            .days
            .get(&from)
            .is_some_and(|v| v.is_empty())
        {
            self.file.days.remove(&from);
            self.expanded_days.remove(&from);
        }
        if let Some(entry) = entry {
            self.file.days.entry(to).or_default().push(entry);
        }
        self.refresh_metadata();
        self.recompute();
    }

    pub(crate) fn clear_live_entry(&mut self) {
        self.live_entry = None;
    }

    fn date_matches_filter_on(&self, date: NaiveDate, today: NaiveDate) -> bool {
        match self.date_filter {
            DateFilter::All => true,
            DateFilter::Today => date == today,
            DateFilter::Month => month_start(date) == self.filter_month,
            DateFilter::Week => week_start(date) == self.filter_week,
        }
    }

    // -- Date range and billable shortcuts -----------------------------------

    pub(crate) fn set_month_filter(&mut self, date: NaiveDate) {
        self.date_filter = DateFilter::Month;
        self.filter_month = month_start(date);
        self.recompute();
    }

    pub(crate) fn set_week_filter(&mut self, date: NaiveDate) {
        self.date_filter = DateFilter::Week;
        self.filter_week = week_start(date);
        self.recompute();
    }

    /// Step the active week or month back (`delta < 0`) or forward. With no
    /// steppable range active (All, Today) this switches to the month filter
    /// and steps from the remembered month.
    pub(crate) fn step_period(&mut self, delta: i32) {
        if self.date_filter == DateFilter::Week {
            self.set_week_filter(self.filter_week + chrono::Duration::weeks(delta as i64));
            return;
        }
        let months = chrono::Months::new(delta.unsigned_abs());
        let stepped = if delta < 0 {
            self.filter_month.checked_sub_months(months)
        } else {
            self.filter_month.checked_add_months(months)
        };
        self.set_month_filter(stepped.unwrap_or(self.filter_month));
    }

    /// Cycle billable visibility: all → billable only → non-billable only → all.
    /// The filter badge shows the result, so no message is logged.
    pub(crate) fn cycle_billable(&mut self) {
        self.billable_filter = match self.billable_filter {
            BillableFilter::All => BillableFilter::Billable,
            BillableFilter::Billable => BillableFilter::NonBillable,
            BillableFilter::NonBillable => BillableFilter::All,
        };
        self.recompute();
    }

    // -- Filter indication ---------------------------------------------------

    /// Describes every filter that currently hides entries, e.g.
    /// `Sep 2026 · billable · ACME`, or `None` when nothing is filtered.
    pub(crate) fn filter_summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        match self.date_filter {
            DateFilter::All => {}
            DateFilter::Month => parts.push(self.filter_month.format("%b %Y").to_string()),
            DateFilter::Week => parts.push(format!("KW {}", self.filter_week.iso_week().week())),
            DateFilter::Today => parts.push("Today".to_string()),
        }
        match self.billable_filter {
            BillableFilter::All => {}
            BillableFilter::Billable => parts.push("billable".to_string()),
            BillableFilter::NonBillable => parts.push("non-billable".to_string()),
        }
        parts.extend(Facet::ALL.into_iter().filter_map(|f| self.facet_restriction(f)));
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    /// Whether the entry with `id` passes the current filters.
    pub(crate) fn entry_visible(&self, id: EntryId) -> bool {
        self.locate_entry(id).is_some_and(|(date, index)| {
            self.filtered_rows
                .iter()
                .any(|r| r.date == date && r.entry_index == index)
        })
    }

    /// Number of entries in the file that the current filters hide.
    pub(crate) fn hidden_entry_count(&self) -> usize {
        let total: usize = self.file.days.values().map(Vec::len).sum();
        total.saturating_sub(self.filtered_rows.len())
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
            filter_month: self.filter_month,
            filter_week: self.filter_week,
            active_tags: self.active_tags.clone(),
            active_projects: self.active_projects.clone(),
            active_accounts: self.active_accounts.clone(),
            billable_filter: self.billable_filter,
            known_tags: self.all_tags.iter().cloned().collect(),
            known_projects: self.all_projects.iter().cloned().collect(),
            known_accounts: self.all_accounts.iter().cloned().collect(),
            expanded_days: self.expanded_days.clone(),
            selected_date,
            selected_entry_index,
        }
    }

    fn restore_reload_context(&mut self, ctx: ReloadContext) {
        self.date_filter = ctx.date_filter;
        self.filter_month = ctx.filter_month;
        self.filter_week = ctx.filter_week;
        self.billable_filter = ctx.billable_filter;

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

        self.active_accounts = ctx.active_accounts;
        for account in &self.all_accounts {
            if !ctx.known_accounts.contains(account) {
                self.active_accounts.insert(account.clone());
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
        let Some(live_id) = self.live_entry else {
            return false;
        };
        self.file
            .days
            .get(&date)
            .and_then(|entries| entries.get(entry_index))
            .is_some_and(|entry| entry.id == live_id)
    }

    pub(crate) fn toggle_live_tracking(&mut self, date: NaiveDate, entry_index: usize) {
        if self.is_live_entry(date, entry_index) {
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
        self.live_entry = Some(entry.id);
        self.last_auto_save = Instant::now();
        self.recompute();
        self.push_app_message(AppMessageKind::Info, "Live tracking on");
        self.persist_and_report();
    }

    fn stop_live_tracking(&mut self) {
        if self.live_entry.is_none() {
            return;
        }
        self.write_live_end_time();
        self.live_entry = None;
        self.recompute();
        self.push_app_message(AppMessageKind::Info, "Live tracking off");
        self.persist_and_report();
    }

    /// Give the live entry a concrete end time (the current clock).
    fn write_live_end_time(&mut self) {
        let Some(live_id) = self.live_entry else {
            return;
        };
        let now_str = Local::now().format("%H:%M").to_string();
        if let Some((date, entry_index)) = self.locate_entry(live_id)
            && let Some(entries) = self.file.days.get_mut(&date)
            && let Some(entry) = entries.get_mut(entry_index)
        {
            entry.end_time = Some(now_str);
        }
    }

    /// Re-open the live entry after a save materialized its end time.
    fn restore_live_end_none(&mut self) {
        let Some(live_id) = self.live_entry else {
            return;
        };
        if let Some((date, entry_index)) = self.locate_entry(live_id)
            && let Some(entries) = self.file.days.get_mut(&date)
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
        // Write/restore target the live entry by id (see `save_to_disk`), so
        // the sort inside `save_timesheet` cannot redirect the restore.
        self.write_live_end_time();
        let saved = save_timesheet(&self.path, &mut self.file).is_ok();
        // Restore the open-ended state regardless of the write outcome.
        self.restore_live_end_none();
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
                days: Default::default(),
            },
            path: std::env::temp_dir().join("rtime_tui_test.yaml"),
            date_filter: DateFilter::All,
            filter_month: chrono::NaiveDate::default(),
            filter_week: crate::tui::state::week_start(chrono::NaiveDate::default()),
            active_tags: BTreeSet::from([String::new()]),
            active_projects: BTreeSet::from([String::new()]),
            active_accounts: BTreeSet::from([String::new()]),
            billable_filter: BillableFilter::All,
            theme: Theme::default(),
            focus: Panel::Entries,
            filter_cursor: 0,
            show_help: false,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            group_by_account: false,
            account_table_state: TableState::default(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            account_summaries: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags: Vec::new(),
            all_projects: Vec::new(),
            all_accounts: Vec::new(),
            all_descriptions: Vec::new(),
            favorites: crate::config::FavoritesSource::default(),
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
                id: crate::model::EntryId::fresh(),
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
            m.kind == AppMessageKind::Warning && m.text.contains("hidden by filters")
        });
        assert!(has_filter_warning, "expected a filter-mismatch warning");
    }

    #[test]
    fn account_filter_hiding_saved_entry_pushes_warning() {
        let mut app = test_app();
        app.add_entry_and_start_edit(DATE);
        app.save_edit();
        let warned = |app: &App| {
            app.message_log
                .iter()
                .any(|m| m.kind == AppMessageKind::Warning && m.text.contains("hidden by filters"))
        };
        assert!(!warned(&app), "visible entry must not warn");

        // The draft has no account; hide entries without one.
        app.active_accounts.clear();
        app.add_entry_and_start_edit(DATE);
        app.save_edit();
        assert!(warned(&app), "expected a warning for an entry hidden by the account filter");
    }

    fn focus_cycle(app: &mut App, reverse: bool) -> Vec<Panel> {
        app.focus = Panel::Filters;
        let mut seen = Vec::new();
        for _ in 0..3 {
            app.focus = app.next_focus(reverse);
            seen.push(app.focus);
        }
        seen
    }

    #[test]
    fn tab_skips_messages_panel_when_hidden() {
        let mut app = test_app();
        assert_eq!(
            focus_cycle(&mut app, false),
            vec![Panel::Entries, Panel::Filters, Panel::Entries]
        );
        assert_eq!(
            focus_cycle(&mut app, true),
            vec![Panel::Entries, Panel::Filters, Panel::Entries]
        );
    }

    #[test]
    fn tab_includes_messages_panel_when_visible() {
        let mut app = test_app();
        app.push_app_message(AppMessageKind::Info, "hello");
        assert_eq!(
            focus_cycle(&mut app, false),
            vec![Panel::Entries, Panel::Messages, Panel::Filters]
        );
        assert_eq!(
            focus_cycle(&mut app, true),
            vec![Panel::Messages, Panel::Entries, Panel::Filters]
        );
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
            id: crate::model::EntryId::fresh(),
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
            days: Default::default(),
        };
        file.days.insert(DATE, vec![sample_entry()]);
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            crate::edit::collect_entry_metadata(&file);
        let mut app = App {
            file,
            path: std::env::temp_dir().join("rtime_tui_test.yaml"),
            date_filter: DateFilter::All,
            filter_month: chrono::NaiveDate::default(),
            filter_week: crate::tui::state::week_start(chrono::NaiveDate::default()),
            active_tags: all_active(&all_tags),
            active_projects: all_active(&all_projects),
            active_accounts: all_active(&all_accounts),
            billable_filter: BillableFilter::All,
            theme: Theme::default(),
            focus: Panel::Entries,
            filter_cursor: 0,
            show_help: false,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            group_by_account: false,
            account_table_state: TableState::default(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            account_summaries: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            favorites: crate::config::FavoritesSource::default(),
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
            id: crate::model::EntryId::fresh(),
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
            id: crate::model::EntryId::fresh(),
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
            days: Default::default(),
        };
        file.days.insert(DATE, entries);
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            crate::edit::collect_entry_metadata(&file);
        let mut app = App {
            file,
            path: std::env::temp_dir().join("rtime_tui_test.yaml"),
            date_filter: DateFilter::All,
            filter_month: chrono::NaiveDate::default(),
            filter_week: crate::tui::state::week_start(chrono::NaiveDate::default()),
            active_tags: all_active(&all_tags),
            active_projects: all_active(&all_projects),
            active_accounts: all_active(&all_accounts),
            billable_filter: BillableFilter::All,
            theme: Theme::default(),
            focus: Panel::Entries,
            filter_cursor: 0,
            show_help: false,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            group_by_account: false,
            account_table_state: TableState::default(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            account_summaries: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            favorites: crate::config::FavoritesSource::default(),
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
        let live_id = app.live_entry.unwrap();
        let (live_date, live_idx) = app.locate_entry(live_id).expect("live entry in file");
        assert_eq!(
            app.file.days[&live_date][live_idx].project, "",
            "switch_project should clear the cloned project"
        );
    }

    #[test]
    fn switch_project_starts_without_the_old_description() {
        let mut app = app_with_day(vec![completed("09:00", "12:00", "Old work")]);
        app.switch_project();
        let (live_date, live_idx) = app
            .locate_entry(app.live_entry.expect("live entry"))
            .expect("live entry in file");
        assert_eq!(app.file.days[&live_date][live_idx].description, "");
        assert_eq!(app.edit.as_ref().unwrap().draft.description, "");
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

        let live_id = app.live_entry.expect("live entry set");
        let (live_date, live_idx) = app.locate_entry(live_id).expect("live entry in file");
        let session = app.edit.as_ref().expect("edit session open");
        assert_eq!(
            (session.date, session.entry_id),
            (live_date, live_id),
            "edit session must reference the same entry as live tracking"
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
        app.live_entry = Some(app.file.days[&DATE][0].id);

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
        let live_id = app.live_entry.expect("live entry retained");
        let (ld, li) = app.locate_entry(live_id).expect("live entry in file");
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
            id: crate::model::EntryId::fresh(),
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

    pub(super) fn app_with_days(days: Vec<(NaiveDate, Vec<TimeEntry>)>) -> App {
        let mut file = TimesheetFile {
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
            filter_month: chrono::NaiveDate::default(),
            filter_week: crate::tui::state::week_start(chrono::NaiveDate::default()),
            active_tags: all_active(&all_tags),
            active_projects: all_active(&all_projects),
            active_accounts: all_active(&all_accounts),
            billable_filter: BillableFilter::All,
            theme: Theme::default(),
            focus: Panel::Entries,
            filter_cursor: 0,
            show_help: false,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            group_by_account: false,
            account_table_state: TableState::default(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            account_summaries: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            favorites: crate::config::FavoritesSource::default(),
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
        let (_, draft_idx) = app.locate_entry(session.entry_id).expect("draft in file");
        assert_eq!(
            day[draft_idx].start, "00:00",
            "session must track the draft across the re-sort"
        );
    }

    /// Regression: `move_entry` places the moved entry at its sorted
    /// position on the target day, not at the last index.
    #[test]
    fn move_entry_returns_sorted_index() {
        let mut app = app_with_days(vec![
            (DATE, vec![entry("09:00", Some("10:00"), "moved")]),
            (OTHER_DATE, vec![entry("18:00", Some("19:00"), "existing")]),
        ]);
        let moved_id = app.file.days[&DATE][0].id;

        app.move_entry(moved_id, OTHER_DATE);

        let day = &app.file.days[&OTHER_DATE];
        assert_eq!(day.len(), 2);
        let (_, idx) = app.locate_entry(moved_id).expect("moved entry on target day");
        assert_eq!(
            day[idx].description, "moved",
            "moved entry must be findable at its sorted position"
        );
    }

    /// Regression: moving the live entry to another day keeps live tracking
    /// on the same entry (by id), so save's write/restore of the temporary
    /// end time cannot hit an unrelated entry on the old day.
    #[test]
    fn move_entry_remaps_live_entry() {
        let live = entry("09:00", None, "live");
        let live_id = live.id;
        let mut app = app_with_days(vec![
            (
                DATE,
                vec![
                    live,
                    entry("13:00", Some("14:00"), "completed"),
                ],
            ),
            (OTHER_DATE, vec![entry("18:00", Some("19:00"), "existing")]),
        ]);
        app.live_entry = Some(live_id);

        app.move_entry(live_id, OTHER_DATE);

        assert_eq!(
            app.live_entry,
            Some(live_id),
            "live_entry must follow the moved entry by id"
        );
        let (_, idx) = app.locate_entry(live_id).expect("live entry on target day");
        assert!(
            app.file.days[&OTHER_DATE][idx].end_time.is_none(),
            "tracked entry must still be the open-ended one"
        );
    }

    /// Regression: `n` while a later-starting live entry is tracked must not
    /// re-point live tracking at the new draft.
    #[test]
    fn add_entry_keeps_live_entry_pinned() {
        // Completed entries at 00:00..23:30 plus a live entry at 23:45.
        let mut entries = quarter_hour_entries(0, 95);
        let live = entry("23:45", None, "live");
        let live_id = live.id;
        entries.push(live);
        let mut app = app_with_days(vec![(DATE, entries)]);
        app.live_entry = Some(live_id);
        app.recompute();
        assert_eq!(app.live_entry, Some(live_id));

        app.add_entry_and_start_edit(DATE);

        assert_eq!(app.live_entry, Some(live_id), "live_entry must stay pinned");
        let (live_date, live_idx) = app.locate_entry(live_id).expect("live entry in file");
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
            days: Default::default(),
        };
        file.days.insert(date, entries);
        let (all_tags, all_projects, all_accounts, all_descriptions) =
            collect_entry_metadata(&file);

        let mut app = App {
            file,
            path: std::env::temp_dir().join("rtime_tui_test.yaml"),
            date_filter: DateFilter::All,
            filter_month: chrono::NaiveDate::default(),
            filter_week: crate::tui::state::week_start(chrono::NaiveDate::default()),
            active_tags: all_active(&all_tags),
            active_projects: all_active(&all_projects),
            active_accounts: all_active(&all_accounts),
            billable_filter: BillableFilter::All,
            theme: Theme::default(),
            focus: Panel::Entries,
            filter_cursor: 0,
            show_help: false,
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            newest_first: true,
            group_by_account: false,
            account_table_state: TableState::default(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            account_summaries: Vec::new(),
            validation_issues: Vec::new(),
            invalid_entries: HashSet::new(),
            all_tags,
            all_projects,
            all_accounts,
            all_descriptions,
            favorites: crate::config::FavoritesSource::default(),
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
            id: crate::model::EntryId::fresh(),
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
            id: crate::model::EntryId::fresh(),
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
            id: crate::model::EntryId::fresh(),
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
    fn live_entry_id_survives_start_time_sort() {
        let later = TimeEntry {
            id: crate::model::EntryId::fresh(),
            project: "Q".into(),
            account: "A".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let live_id = later.id;
        let mut app = test_app_with_day(DATE, vec![later, sample_entry()]);
        // Reintroduce unsorted file order while live_entry tracks the 13:00 row.
        app.file.days.get_mut(&DATE).unwrap().swap(0, 1);
        app.live_entry = Some(live_id);
        app.recompute();
        assert_eq!(app.live_entry, Some(live_id));
    }

    #[test]
    fn toggle_entries_sort_preserves_selection() {
        let second = TimeEntry {
            id: crate::model::EntryId::fresh(),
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
        let live_id = app.file.days[&DATE][0].id;
        assert_eq!(app.live_entry, Some(live_id));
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
        let second = TimeEntry {
            id: crate::model::EntryId::fresh(),
            project: "Q".into(),
            account: "A".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let live_id = second.id;
        let mut app = test_app_with_day(DATE, vec![sample_entry(), second]);
        app.toggle_live_tracking(DATE, 1);
        app.delete_entry_by_index(DATE, 0);
        assert_eq!(app.live_entry, Some(live_id));
    }

    #[test]
    fn undo_delete_restores_live_index() {
        let second = TimeEntry {
            id: crate::model::EntryId::fresh(),
            project: "Q".into(),
            account: "A".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let live_id = second.id;
        let mut app = test_app_with_day(DATE, vec![sample_entry(), second]);
        app.toggle_live_tracking(DATE, 1);
        app.delete_entry_by_index(DATE, 0);
        assert_eq!(app.live_entry, Some(live_id));
        app.undo_delete();
        assert_eq!(app.live_entry, Some(live_id));
        assert_eq!(app.file.days[&DATE][0].project, "P");
    }

    #[test]
    fn remove_entry_by_id_keeps_unrelated_live_entry() {
        let first = sample_entry();
        let other_id = first.id;
        let second = TimeEntry {
            id: crate::model::EntryId::fresh(),
            project: "Q".into(),
            account: "A".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let live_id = second.id;
        let mut app = test_app_with_day(DATE, vec![first, second]);
        app.toggle_live_tracking(DATE, 1);
        app.remove_entry_by_id(other_id);
        assert_eq!(app.live_entry, Some(live_id));
    }
}

#[cfg(test)]
mod filter_tests {
    use chrono::NaiveDate;

    use crate::model::{EntryId, TimeEntry};

    use super::sort_index_invariant_tests::app_with_days;
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn entry(account: &str, start: &str, end: &str, billable: bool) -> TimeEntry {
        TimeEntry {
            id: EntryId::fresh(),
            project: "P".into(),
            account: account.into(),
            start: start.into(),
            end_time: Some(end.into()),
            break_mins: 0,
            billable,
            description: String::new(),
            tags: Vec::new(),
        }
    }

    /// Sep and Oct 2026, two accounts, billable and non-billable time.
    fn billing_app() -> App {
        app_with_days(vec![
            (
                date(2026, 9, 7),
                vec![
                    entry("ACME", "08:00", "10:00", true),
                    entry("INT", "10:00", "11:00", false),
                ],
            ),
            (date(2026, 9, 13), vec![entry("ACME", "09:00", "10:30", true)]),
            (date(2026, 9, 14), vec![entry("OTHER", "09:00", "09:30", true)]),
            (date(2026, 10, 1), vec![entry("ACME", "08:00", "12:00", true)]),
        ])
    }

    fn visible_dates(app: &App) -> Vec<NaiveDate> {
        let mut dates: Vec<_> = app.filtered_rows.iter().map(|r| r.date).collect();
        dates.dedup();
        dates.sort();
        dates
    }

    /// Move the sidebar cursor onto the item with the given label text.
    fn put_cursor_on(app: &mut App, needle: &str) {
        let items = app.build_filter_items();
        app.filter_cursor = app
            .selectable_indices()
            .iter()
            .position(|&i| items[i].label.ends_with(needle))
            .unwrap_or_else(|| panic!("no filter item ending in {needle:?}"));
    }

    #[test]
    fn month_filter_keeps_only_that_month() {
        let mut app = billing_app();
        app.set_month_filter(date(2026, 9, 20));
        assert_eq!(app.filter_month, date(2026, 9, 1));
        assert_eq!(
            visible_dates(&app),
            vec![date(2026, 9, 7), date(2026, 9, 13), date(2026, 9, 14)]
        );
    }

    #[test]
    fn step_period_crosses_year_boundary() {
        let mut app = billing_app();
        app.set_month_filter(date(2026, 12, 5));
        app.step_period(1);
        assert_eq!(app.filter_month, date(2027, 1, 1));
        app.step_period(-1);
        assert_eq!(app.filter_month, date(2026, 12, 1));
    }

    #[test]
    fn step_period_from_all_switches_to_month() {
        let mut app = billing_app();
        app.filter_month = date(2026, 10, 1);
        app.step_period(-1);
        assert_eq!(app.date_filter, DateFilter::Month);
        assert_eq!(app.filter_month, date(2026, 9, 1));
    }

    #[test]
    fn week_filter_runs_monday_to_sunday() {
        let mut app = billing_app();
        // Thursday 17.09. lies in the week after 07.–13.09.
        app.set_week_filter(date(2026, 9, 17));
        assert_eq!(app.filter_week, date(2026, 9, 14));
        app.step_period(-1);
        assert_eq!(app.filter_week, date(2026, 9, 7));
        // Sunday 13.09. still belongs to that week, Monday 14.09. does not.
        assert_eq!(visible_dates(&app), vec![date(2026, 9, 7), date(2026, 9, 13)]);
    }

    #[test]
    fn cycle_billable_walks_all_billable_non_billable() {
        let mut app = billing_app();
        for expected in [
            BillableFilter::Billable,
            BillableFilter::NonBillable,
            BillableFilter::All,
        ] {
            app.cycle_billable();
            assert_eq!(app.billable_filter, expected);
        }
        // The badge shows the state; `b` must not pop the messages panel open.
        assert!(app.message_log.is_empty());
    }

    #[test]
    fn billable_radios_select_one_mode() {
        let mut app = billing_app();
        put_cursor_on(&mut app, "Non-billable");
        app.toggle_current_filter();
        assert_eq!(app.billable_filter, BillableFilter::NonBillable);
        assert!(app.filtered_rows.iter().all(|r| !r.billable));
    }

    #[test]
    fn isolating_an_account_drops_entries_without_account() {
        let mut app = billing_app();
        app.file
            .days
            .get_mut(&date(2026, 9, 7))
            .unwrap()
            .push(entry("", "13:00", "14:00", true));
        app.refresh_metadata();
        app.recompute();
        // Blank accounts are offered as their own value and shown by default.
        assert!(app.build_filter_items().iter().any(|i| i.label == "  ☑ (no account)"));
        // 9h of fixture time plus the new hour.
        assert_eq!(app.summary().0, 10 * 60);

        app.set_month_filter(date(2026, 9, 1));
        app.cycle_billable();
        put_cursor_on(&mut app, "ACME");
        app.isolate_current_filter();
        assert_eq!(app.summary(), (210, 210, 0));

        put_cursor_on(&mut app, "(no account)");
        app.isolate_current_filter();
        assert_eq!(app.filter_summary().as_deref(), Some("Sep 2026 · billable · (no account)"));
        assert_eq!(app.summary().0, 60);
    }

    #[test]
    fn no_value_entry_appears_only_when_needed() {
        let app = billing_app();
        assert!(!app
            .build_filter_items()
            .iter()
            .any(|i| i.label.contains("(no account)")));
    }

    #[test]
    fn reset_filters_clears_everything() {
        let mut app = billing_app();
        app.set_week_filter(date(2026, 9, 7));
        app.cycle_billable();
        put_cursor_on(&mut app, "ACME");
        app.isolate_current_filter();
        assert!(app.filter_summary().is_some());

        app.reset_filters();
        assert_eq!(app.filter_summary(), None);
        assert_eq!(app.hidden_entry_count(), 0);
    }

    #[test]
    fn month_billable_and_account_combine_in_totals() {
        let mut app = billing_app();
        app.set_month_filter(date(2026, 9, 1));
        app.cycle_billable();
        put_cursor_on(&mut app, "ACME");
        app.isolate_current_filter();

        // 2h on 07.09. plus 1h30 on 13.09.; INT is non-billable, OTHER is filtered.
        let (total, billable, non_billable) = app.summary();
        assert_eq!((total, billable, non_billable), (210, 210, 0));
    }

    #[test]
    fn account_filter_hides_unchecked_accounts_but_not_blank_ones() {
        let mut app = billing_app();
        app.file
            .days
            .get_mut(&date(2026, 10, 1))
            .unwrap()
            .push(entry("", "13:00", "14:00", true));
        app.refresh_metadata();
        put_cursor_on(&mut app, "ACME");
        app.toggle_current_filter();

        assert!(app.filtered_rows.iter().all(|r| r.account != "ACME"));
        assert!(app.filtered_rows.iter().any(|r| r.account.is_empty()));
    }

    #[test]
    fn isolate_toggles_between_one_and_all() {
        let mut app = billing_app();
        put_cursor_on(&mut app, "INT");
        app.isolate_current_filter();
        assert_eq!(app.active_accounts, BTreeSet::from(["INT".to_string()]));
        app.isolate_current_filter();
        assert_eq!(app.active_accounts, all_active(&app.all_accounts));
    }

    #[test]
    fn filter_summary_lists_only_restricting_filters() {
        let mut app = billing_app();
        assert_eq!(app.filter_summary(), None);
        assert_eq!(app.hidden_entry_count(), 0);

        app.set_month_filter(date(2026, 9, 1));
        app.cycle_billable();
        put_cursor_on(&mut app, "ACME");
        app.isolate_current_filter();
        assert_eq!(
            app.filter_summary().as_deref(),
            Some("Sep 2026 · billable · ACME")
        );
        assert_eq!(app.hidden_entry_count(), 3);

        put_cursor_on(&mut app, "INT");
        app.toggle_current_filter();
        assert_eq!(
            app.filter_summary().as_deref(),
            Some("Sep 2026 · billable · 2/3 accounts")
        );
    }

    #[test]
    fn sidebar_sections_are_ordered_and_headings_not_selectable() {
        let app = billing_app();
        let items = app.build_filter_items();
        let headings: Vec<&str> = items
            .iter()
            .filter(|i| matches!(i.kind, FilterKind::Label) && !i.label.is_empty())
            .map(|i| i.label.trim())
            .collect();
        assert_eq!(headings, ["Date Range", "Billable", "Accounts", "Projects", "Tags"]);
        for idx in app.selectable_indices() {
            assert!(!matches!(items[idx].kind, FilterKind::Label));
        }
    }

    #[test]
    fn restricting_section_heading_shows_count() {
        let mut app = billing_app();
        put_cursor_on(&mut app, "ACME");
        app.isolate_current_filter();
        let heading = app
            .build_filter_items()
            .into_iter()
            .find(|i| i.label.starts_with(" Accounts"))
            .unwrap();
        assert_eq!(heading.label, " Accounts 1/3");
        assert!(heading.restricting);
    }

    fn account_rows(app: &App) -> Vec<(String, usize, i64, i64)> {
        app.account_summaries
            .iter()
            .map(|s| (s.account.clone(), s.entry_count, s.total_minutes, s.billable_minutes))
            .collect()
    }

    #[test]
    fn account_summaries_follow_the_filters() {
        let mut app = billing_app();
        app.file
            .days
            .get_mut(&date(2026, 9, 14))
            .unwrap()
            .push(entry("", "13:00", "14:00", false));
        app.refresh_metadata();
        app.set_month_filter(date(2026, 9, 1));
        assert_eq!(
            account_rows(&app),
            vec![
                ("ACME".to_string(), 2, 210, 210),
                ("INT".to_string(), 1, 60, 0),
                ("OTHER".to_string(), 1, 30, 30),
                // Entries without an account come last.
                (String::new(), 1, 60, 0),
            ]
        );

        app.cycle_billable();
        assert_eq!(
            account_rows(&app),
            vec![("ACME".to_string(), 2, 210, 210), ("OTHER".to_string(), 1, 30, 30)]
        );
    }

    #[test]
    fn enter_in_account_view_shows_that_accounts_entries() {
        let mut app = billing_app();
        app.set_month_filter(date(2026, 9, 1));
        app.toggle_account_view();
        assert!(app.group_by_account);
        app.move_account_cursor(true);
        app.move_account_cursor(true);
        assert_eq!(app.selected_account().as_deref(), Some("OTHER"));

        app.drill_into_selected_account();
        assert!(!app.group_by_account);
        assert_eq!(app.date_filter, DateFilter::Month, "date filter is kept");
        assert!(app.filtered_rows.iter().all(|r| r.account == "OTHER"));
        assert_eq!(app.collapsed_table_state.selected(), Some(0));
    }

    #[test]
    fn i_in_account_view_isolates_and_keeps_the_cursor() {
        let mut app = billing_app();
        app.toggle_account_view();
        app.move_account_cursor(true);
        assert_eq!(app.selected_account().as_deref(), Some("INT"));

        app.isolate_selected_account();
        assert_eq!(account_rows(&app).len(), 1);
        assert_eq!(app.selected_account().as_deref(), Some("INT"));

        app.isolate_selected_account();
        assert_eq!(account_rows(&app).len(), 3);
        assert_eq!(app.selected_account().as_deref(), Some("INT"));
    }

    #[test]
    fn i_on_an_entry_row_isolates_its_account() {
        let mut app = billing_app();
        // 07.09.: ACME at index 0, INT at index 1.
        app.select_collapsed_entry(date(2026, 9, 7), 1);
        app.isolate_selected_entry_account();
        assert_eq!(app.filter_summary().as_deref(), Some("INT"));
        assert_eq!(app.selected_day(), Some(date(2026, 9, 7)), "entry stays selected");

        app.isolate_selected_entry_account();
        assert_eq!(app.filter_summary(), None);
    }

    #[test]
    fn i_on_a_day_row_changes_nothing() {
        let mut app = billing_app();
        app.collapsed_table_state.select(Some(0));
        app.isolate_selected_entry_account();
        assert_eq!(app.filter_summary(), None);
    }

    const EXAMPLE: &str = include_str!("../../examples/timesheet.yaml");

    fn example_app() -> App {
        let file: crate::model::TimesheetFile = serde_saphyr::from_str(EXAMPLE).unwrap();
        app_with_days(file.days.into_iter().collect())
    }

    /// `examples/timesheet.yaml` is the hands-on demo for the filters (see
    /// docs/usage.md). Keep it overlap-free and covering every case; that it stays
    /// in rtime's own save format is checked by `model::tests::round_trip_serialization`.
    #[test]
    fn example_stays_a_complete_filter_demo() {
        let file: crate::model::TimesheetFile = serde_saphyr::from_str(EXAMPLE).unwrap();
        assert!(crate::model::validate_timesheet(&file).is_empty(), "example has overlaps");

        let mut app = example_app();
        for facet in Facet::ALL {
            assert!(
                app.facet_names(facet).iter().any(|n| n == NO_VALUE),
                "{facet:?} needs an entry without a value"
            );
        }
        assert!(app.build_filter_items().len() > 30, "sidebar should need scrolling");

        // ISO week 1 of 2026 spans the year boundary, the month does not.
        app.set_week_filter(date(2026, 1, 2));
        assert_eq!(visible_dates(&app), vec![date(2025, 12, 31), date(2026, 1, 2)]);
        app.set_month_filter(date(2026, 1, 2));
        assert_eq!(visible_dates(&app), vec![date(2026, 1, 2)]);
        // KW 40 spans September and October.
        app.set_week_filter(date(2026, 10, 1));
        assert_eq!(visible_dates(&app), vec![date(2026, 9, 30), date(2026, 10, 1)]);
        // Sunday 13.09. ends KW 37, Monday 14.09. starts KW 38.
        app.set_week_filter(date(2026, 9, 13));
        assert_eq!(visible_dates(&app).last(), Some(&date(2026, 9, 13)));
    }

    /// The September numbers quoted in docs/usage.md.
    #[test]
    fn example_september_numbers() {
        let mut app = example_app();
        app.set_month_filter(date(2026, 9, 1));
        assert_eq!(app.summary(), (48 * 60 + 30, 38 * 60 + 30, 10 * 60));

        app.cycle_billable();
        assert_eq!(
            account_rows(&app),
            vec![
                ("ACME-WARTUNGSVERTRAG-2026".to_string(), 3, 6 * 60 + 30, 6 * 60 + 30),
                ("PRJ-ALPHA".to_string(), 6, 18 * 60 + 30, 18 * 60 + 30),
                ("PRJ-BETA".to_string(), 4, 12 * 60, 12 * 60),
                (String::new(), 2, 90, 90),
            ]
        );

        // Only PRJ-ALPHA: the entry without an account no longer counts.
        app.isolate_value(Facet::Account, "PRJ-ALPHA".to_string());
        assert_eq!(app.summary().1, 18 * 60 + 30);
    }

    #[test]
    fn arrow_keys_step_only_on_period_radios() {
        let mut app = billing_app();
        app.filter_month = date(2026, 10, 1);
        put_cursor_on(&mut app, "Oct 2026");
        app.step_period_at_cursor(-1);
        assert_eq!(app.date_filter, DateFilter::Month);
        assert_eq!(app.filter_month, date(2026, 9, 1));

        put_cursor_on(&mut app, "ACME");
        app.step_period_at_cursor(-1);
        assert_eq!(app.filter_month, date(2026, 9, 1));
    }
}
