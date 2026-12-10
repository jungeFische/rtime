use std::collections::{BTreeSet, HashSet};

use chrono::{NaiveDate, NaiveDateTime};
use ratatui::{
    DefaultTerminal,
    widgets::TableState,
};

use rtime_core::edit::{clone_entry_for_new, default_new_entry, format_hh_mm, last_entry_on_date, live_end};
use crate::editor;
pub(crate) use rtime_core::filter::Facet;
use rtime_core::filter::{
    account_summaries, day_summaries, flatten, totals, AccountSummary, BillableFilter, DateFilter,
    DaySummary, Filters, FlatRow,
};
use rtime_core::model::{
    collect_overlap_warnings, has_time_entries, EntryId, EntryValidation, TimeEntry, TimesheetFile,
    validate_timesheet, validation_status_summary,
};
use rtime_core::session::{EntryRef, Session, SessionResult, CHANGED_ON_DISK};
use crate::tui::theme::Theme;

// ---------------------------------------------------------------------------
// Enums & small types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Panel {
    Filters,
    Entries,
    Messages,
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
    /// The open file, its filters and live tracking. Every change goes
    /// through it and is saved at once, or refused when someone else changed
    /// the file since rtime last read or wrote it.
    pub(crate) session: Session,
    /// Reload as soon as the file changes on disk (`-w`, toggled with `W`).
    /// Without it a change is noticed at the next save, which then reloads.
    pub(crate) watch: bool,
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
    // Editing
    pub(crate) edit: Option<EditSession>,
    pub(crate) undo_slot: Option<(NaiveDate, TimeEntry)>,
    pub(crate) message_log: Vec<AppMessage>,
    pub(crate) message_scroll_offset: usize,
    pub(crate) message_scroll_pending: bool,
    pub(crate) messages_panel_width: u16,
    pub(crate) messages_viewport_lines: u16,
    pub(crate) validation_summary: Option<String>,
}

impl App {
    pub(crate) fn file(&self) -> &TimesheetFile {
        self.session.file()
    }

    pub(crate) fn filters(&self) -> &Filters {
        self.session.filters()
    }

    pub(crate) fn filters_mut(&mut self) -> &mut Filters {
        self.session.filters_mut()
    }

    /// The current time, from the session's clock.
    pub(crate) fn now(&self) -> NaiveDateTime {
        self.session.now()
    }

    pub(crate) fn today(&self) -> NaiveDate {
        self.now().date()
    }

    /// The entry being tracked.
    pub(crate) fn live_id(&self) -> Option<EntryId> {
        let at = self.session.live()?;
        self.session.entry(at).ok().map(|e| e.id)
    }

    /// Resolve an entry id to its current `(date, index)` position. The file
    /// stays sorted by start time, so positions change; ids do not (until a
    /// reload).
    pub(crate) fn locate_entry(&self, id: EntryId) -> Option<(NaiveDate, usize)> {
        self.session.find(id).map(|at| (at.date, at.index))
    }

    /// Where `original`, which an edit form opened on `date`, is now: by id,
    /// or after a reload (new ids) by its contents. `None` when it was changed
    /// or deleted outside rtime.
    pub(crate) fn locate_original(&self, date: NaiveDate, original: &TimeEntry) -> Option<EntryRef> {
        if let Some(at) = self.session.find(original.id) {
            return Some(at);
        }
        let index = self.file().days.get(&date)?.iter().position(|e| {
            *e == TimeEntry {
                id: e.id,
                ..original.clone()
            }
        })?;
        Some(EntryRef { date, index })
    }

    /// A new, empty timesheet gets one entry for today to start from.
    pub(crate) fn seed_if_empty(&mut self) {
        if has_time_entries(self.file()) {
            return;
        }
        let now = self.now();
        let entry = default_new_entry(self.file(), now.time());
        match self.session.save_entry(None, now.date(), entry) {
            Ok(at) => {
                self.recompute();
                self.select_collapsed_entry(at.date, at.index);
            }
            Err(e) => self.report_error(e),
        }
    }

    /// Show why a change was not saved. When someone else changed the file,
    /// reload it, so the next try starts from what is on disk.
    pub(crate) fn report_error(&mut self, err: String) {
        if err != CHANGED_ON_DISK {
            self.push_app_message(AppMessageKind::Error, err);
            return;
        }
        match self.reload() {
            Ok(()) => self.push_app_message(
                AppMessageKind::Error,
                "The file was changed outside rtime, so it was reloaded. Make your change again.",
            ),
            Err(e) => self.push_app_message(
                AppMessageKind::Error,
                format!("The file was changed outside rtime and could not be reloaded: {e}"),
            ),
        }
    }

    pub(crate) fn recompute(&mut self) {
        let now = self.now();
        let live = self.live_id().map(|id| (id, now));
        self.filtered_rows = flatten(self.file(), self.filters(), now.date(), live);

        self.rebuild_day_summaries();
        self.rebuild_account_summaries();
        self.rebuild_display_rows();
        self.clamp_selections();
        self.update_validation();
    }

    fn update_validation(&mut self) {
        let issues = validate_timesheet(self.file());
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
        let warnings = collect_overlap_warnings(self.file());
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
        self.day_summaries = day_summaries(&self.filtered_rows);
    }

    /// Group `filtered_rows` by account, by name with entries lacking an account
    /// last, and keep the account view's selection in range.
    fn rebuild_account_summaries(&mut self) {
        self.account_summaries = account_summaries(&self.filtered_rows);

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
            .file()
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
        let at = EntryRef { date, index: entry_index };
        let Ok(entry) = self.session.entry(at) else {
            return;
        };
        let mut removed = entry.clone();
        // A live entry has no end in memory; brought back, it is no longer
        // tracked, so it keeps the end it has now.
        if self.session.live() == Some(at) {
            removed.end_time = Some(format_hh_mm(live_end(date, self.now())));
        }
        if let Err(e) = self.session.delete_entry(at) {
            self.report_error(e);
            return;
        }
        self.undo_slot = Some((date, removed));
        if !self.file().days.contains_key(&date) {
            self.expanded_days.remove(&date);
        }
        self.edit = None;
        self.recompute();
        self.clamp_selections();
    }

    pub(crate) fn undo_delete(&mut self) {
        let Some((date, entry)) = self.undo_slot.take() else {
            return;
        };
        match self.session.save_entry(None, date, entry.clone()) {
            Ok(at) => {
                self.recompute();
                self.select_collapsed_entry(at.date, at.index);
                self.push_app_message(AppMessageKind::Info, "Restored deleted entry");
            }
            Err(e) => {
                // After a reload the entry may exist again; only keep it for
                // another try when the file did not change.
                if e != CHANGED_ON_DISK {
                    self.undo_slot = Some((date, entry));
                }
                self.report_error(e);
            }
        }
    }

    pub(crate) fn summary(&self) -> (i64, i64, i64) {
        let t = totals(&self.filtered_rows);
        (t.total_minutes, t.billable_minutes, t.non_billable_minutes())
    }

    // -- Facets (accounts, projects, tags) ------------------------------------

    pub(crate) fn facet_active(&self, facet: Facet) -> &BTreeSet<String> {
        self.filters().active(facet)
    }

    /// The values the sidebar offers for `facet` (see [`Session::offered`]).
    pub(crate) fn facet_names(&self, facet: Facet) -> Vec<String> {
        self.session.offered(facet)
    }

    /// How `facet` narrows the view: `None` when every value is shown, the value
    /// itself when only one is, otherwise e.g. `"2/5 accounts"`.
    fn facet_restriction(&self, facet: Facet) -> Option<String> {
        let names = self.facet_names(facet);
        let active = self.facet_active(facet);
        let count = self.filters().active_count(facet, &names);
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
        let filters = self.filters();

        items.push(FilterItem::label(
            " Date Range",
            filters.date != DateFilter::All,
        ));
        for (df, label) in [
            (DateFilter::All, "All".to_string()),
            (DateFilter::Month, filters.month_label()),
            (DateFilter::Week, filters.week_label()),
            (DateFilter::Today, "Today".to_string()),
        ] {
            let marker = if filters.date == df { "◉" } else { "○" };
            items.push(FilterItem::option(
                format!("  {marker} {label}"),
                FilterKind::DateRadio(df),
            ));
        }

        items.push(FilterItem::label("", false));
        items.push(FilterItem::label(
            " Billable",
            filters.billable != BillableFilter::All,
        ));
        for (bf, label) in [
            (BillableFilter::All, "All"),
            (BillableFilter::Billable, "Billable"),
            (BillableFilter::NonBillable, "Non-billable"),
        ] {
            let marker = if filters.billable == bf { "◉" } else { "○" };
            items.push(FilterItem::option(
                format!("  {marker} {label}"),
                FilterKind::BillableRadio(bf),
            ));
        }

        for facet in Facet::ALL {
            let names = self.facet_names(facet);
            let active = self.facet_active(facet);
            let count = filters.active_count(facet, &names);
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
            self.filters_mut().date = df;
            self.step_period(delta);
        }
    }

    pub(crate) fn toggle_current_filter(&mut self) {
        let Some(kind) = self.current_filter_kind() else {
            return;
        };
        let filters = self.filters_mut();
        match kind {
            FilterKind::Label => return,
            FilterKind::DateRadio(df) => filters.date = df,
            FilterKind::BillableRadio(bf) => filters.billable = bf,
            FilterKind::Value(facet, name) => filters.toggle(facet, &name),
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
        self.filters_mut().isolate(facet, &name, &names);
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
        self.filters_mut().accounts = BTreeSet::from([account]);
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
        self.session.reset_filters();
        self.recompute();
    }

    /// Re-read the favorites file so edits to it apply without a restart.
    pub(crate) fn refresh_favorites(&mut self) {
        if let Some(msg) = self.session.refresh_favorites() {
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
    }

    pub(crate) fn save_edit(&mut self) {
        let Some(mut session) = self.edit.take() else {
            return;
        };
        match session.save(self) {
            Ok(()) => {
                self.push_app_message(AppMessageKind::Info, "Entry saved");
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

    /// `s`: write the file as it is now (a live entry ending now). Every change
    /// is saved on its own already, so this only refreshes the live end.
    pub(crate) fn save(&mut self) {
        match self.session.save() {
            Ok(()) => self.push_app_message(AppMessageKind::Info, "Saved"),
            Err(e) => self.report_error(e),
        }
    }

    fn clone_source_for_new_entry(&self, date: NaiveDate) -> TimeEntry {
        if let Some(sel) = self.collapsed_table_state.selected()
            && let Some(DisplayRow::Entry(ri)) = self.display_rows.get(sel)
        {
            let row = &self.filtered_rows[*ri];
            if let Some(entry) = self
                .file()
                .days
                .get(&row.date)
                .and_then(|e| e.get(row.entry_index))
            {
                return entry.clone();
            }
        }
        last_entry_on_date(self.file(), date)
            .or_else(|| {
                self.file()
                    .days
                    .values()
                    .next_back()
                    .and_then(|v| v.last())
                    .cloned()
            })
            .unwrap_or_else(|| default_new_entry(self.file(), self.now().time()))
    }

    /// `n`: open the form for a new entry on `date`, prefilled from the
    /// selected entry. Nothing is saved until the form is.
    pub(crate) fn add_entry_and_start_edit(&mut self, date: NaiveDate) {
        let source = self.clone_source_for_new_entry(date);
        let entry = clone_entry_for_new(&source, self.now().time(), false);
        self.open_create_form(date, entry, false);
    }

    /// `p`: stop the live entry (saved right away) and open the form for the
    /// next one, which is tracked from now on once the form is saved.
    pub(crate) fn switch_project(&mut self) {
        match self.session.switch_project() {
            Ok((date, entry)) => {
                self.recompute();
                self.open_create_form(date, entry, true);
            }
            Err(e) => self.report_error(e),
        }
    }

    fn open_create_form(&mut self, date: NaiveDate, entry: TimeEntry, live: bool) {
        let (session, warn) = EditSession::new_create(self, date, entry, EditField::Project, live);
        if let Some(msg) = warn {
            self.push_app_message(AppMessageKind::Warning, msg);
        }
        self.edit = Some(session);
    }

    // -- Date range and billable shortcuts -----------------------------------

    pub(crate) fn set_month_filter(&mut self, date: NaiveDate) {
        self.filters_mut().set_month(date);
        self.recompute();
    }

    pub(crate) fn set_week_filter(&mut self, date: NaiveDate) {
        self.filters_mut().set_week(date);
        self.recompute();
    }

    /// Step the active week or month back (`delta < 0`) or forward. With no
    /// steppable range active (All, Today) this switches to the month filter
    /// and steps from the remembered month.
    pub(crate) fn step_period(&mut self, delta: i32) {
        self.filters_mut().step_period(delta);
        self.recompute();
    }

    /// Cycle billable visibility: all → billable only → non-billable only → all.
    /// The filter badge shows the result, so no message is logged.
    pub(crate) fn cycle_billable(&mut self) {
        let filters = self.filters_mut();
        filters.billable = match filters.billable {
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
        let filters = self.filters();
        match filters.date {
            DateFilter::All => {}
            DateFilter::Month => parts.push(filters.month_label()),
            DateFilter::Week => parts.push(filters.week_number_label()),
            DateFilter::Today => parts.push("Today".to_string()),
        }
        match filters.billable {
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
        let total: usize = self.file().days.values().map(Vec::len).sum();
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
            expanded_days: self.expanded_days.clone(),
            selected_date,
            selected_entry_index,
        }
    }

    fn restore_reload_context(&mut self, ctx: ReloadContext) {
        self.expanded_days = ctx
            .expanded_days
            .into_iter()
            .filter(|date| self.session.file().days.contains_key(date))
            .collect();

        self.recompute();
        self.restore_selection(ctx.selected_date, ctx.selected_entry_index);
    }

    /// Read the file again. Filters, open days, the selection and an open
    /// form stay; so does live tracking unless someone changed that entry.
    pub(crate) fn reload(&mut self) -> SessionResult<()> {
        let ctx = self.snapshot_reload_context();
        let live_before = self.session.live().and_then(|at| self.session.entry(at).ok().cloned());
        self.session.reload()?;
        self.undo_slot = None;
        self.restore_reload_context(ctx);
        if let Some(before) = live_before {
            self.report_live_after_reload(&before);
        }
        Ok(())
    }

    /// Tell what a reload did to live tracking, which otherwise goes unnoticed.
    fn report_live_after_reload(&mut self, before: &TimeEntry) {
        let after = self.session.live().and_then(|at| self.session.entry(at).ok().cloned());
        match after {
            None => self.push_app_message(
                AppMessageKind::Warning,
                "Live tracking ended: the tracked entry was deleted, moved to another day \
                 or changed beyond recognition outside rtime.",
            ),
            Some(after) if after != (TimeEntry { id: after.id, ..before.clone() }) => self.push_app_message(
                AppMessageKind::Info,
                "The tracked entry was changed outside rtime; live tracking continues with the changes.",
            ),
            Some(_) => {}
        }
    }

    pub(crate) fn try_auto_reload(&mut self) {
        match self.reload() {
            Ok(()) => self.push_app_message(AppMessageKind::Info, "Reloaded from disk"),
            Err(e) => self.push_app_message(AppMessageKind::Error, format!("Reload failed: {e}")),
        }
    }

    pub(crate) fn toggle_watch(&mut self) {
        self.watch = !self.watch;
        self.push_app_message(
            AppMessageKind::Info,
            if self.watch { "Watch on" } else { "Watch off" },
        );
    }

    pub(crate) fn is_live_entry(&self, date: NaiveDate, entry_index: usize) -> bool {
        self.session.live() == Some(EntryRef { date, index: entry_index })
    }

    /// `L`: stop tracking the live entry, or track this one from now on.
    /// Today's newest entry continues itself; any other gets a copy for today
    /// (see [`Session::start_live`]).
    pub(crate) fn toggle_live_tracking(&mut self, date: NaiveDate, entry_index: usize) {
        let at = EntryRef { date, index: entry_index };
        if self.session.live() == Some(at) {
            match self.session.stop_live() {
                Ok(()) => self.push_app_message(AppMessageKind::Info, "Live tracking off"),
                Err(e) => self.report_error(e),
            }
            self.recompute();
            return;
        }
        let Ok(source) = self.session.entry(at).map(|e| e.id) else {
            return;
        };
        match self.session.start_live(at) {
            Ok(live) => {
                let in_place = self.session.entry(live).is_ok_and(|e| e.id == source);
                self.push_app_message(
                    AppMessageKind::Info,
                    if in_place { "Live tracking on" } else { "Live tracking on a copy for today" },
                );
                self.recompute();
                self.select_collapsed_entry(live.date, live.index);
            }
            Err(e) => self.report_error(e),
        }
    }

    /// Called while no key is pressed: saves the live entry every minute and
    /// moves it onto the new day after midnight ([`Session::tick`]).
    pub(crate) fn tick_live(&mut self) {
        let Some(before) = self.session.live() else {
            return;
        };
        match self.session.tick() {
            Ok(true) if before.date < self.today() => self.push_app_message(
                AppMessageKind::Info,
                "Live tracking continues on today from 00:00",
            ),
            Ok(_) => {}
            // Nothing of the user's was refused: pick up the other change.
            Err(e) if e == CHANGED_ON_DISK => self.try_auto_reload(),
            Err(e) => self.report_error(e),
        }
        self.recompute();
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
        editor::entry_line_on_disk(self.session.path(), date, entry_index)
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
        let path = self.session.path().to_path_buf();
        let result = editor::spawn_editor(&path, line);
        std::thread::sleep(std::time::Duration::from_millis(100));
        *terminal = ratatui::init();

        match result {
            Ok(()) => self.try_auto_reload(),
            Err(e) => self.push_app_message(AppMessageKind::Error, format!("Editor failed: {e}")),
        }
    }
}

/// Apps on a private temp file, with a clock that stands still.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chrono::{NaiveDate, NaiveDateTime};

    use rtime_core::model::{timesheet_yaml, TimeEntry, TimesheetFile};
    use rtime_core::session::Session;

    use super::App;
    use crate::tui::ThemeMode;

    /// The day most tests use.
    pub(crate) const DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 24) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    /// "Now" in the tests: noon on [`DATE`].
    pub(crate) fn test_now() -> NaiveDateTime {
        DATE.and_hms_opt(12, 0, 0).unwrap()
    }

    /// A file of its own for every app, so tests can run in parallel.
    pub(crate) fn temp_path() -> std::path::PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("rtime-tui-tests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(format!("{}.yaml", NEXT.fetch_add(1, Ordering::Relaxed)))
    }

    /// An app on a file with `days`, at `now`.
    pub(crate) fn app_at(days: Vec<(NaiveDate, Vec<TimeEntry>)>, now: NaiveDateTime) -> App {
        let mut file = TimesheetFile {
            days: days.into_iter().collect(),
        };
        let path = temp_path();
        std::fs::write(&path, timesheet_yaml(&mut file).unwrap()).unwrap();
        let session = Session::open(path, Box::new(move || now)).unwrap();
        App::new(session, false, ThemeMode::default())
    }

    /// A clock a test can move.
    pub(crate) type TestClock = std::sync::Arc<std::sync::Mutex<NaiveDateTime>>;

    /// An app on a file with `days` and a clock starting at `now`.
    pub(crate) fn app_with_clock(days: Vec<(NaiveDate, Vec<TimeEntry>)>, now: NaiveDateTime) -> (App, TestClock) {
        let mut file = TimesheetFile {
            days: days.into_iter().collect(),
        };
        let path = temp_path();
        std::fs::write(&path, timesheet_yaml(&mut file).unwrap()).unwrap();
        let clock: TestClock = std::sync::Arc::new(std::sync::Mutex::new(now));
        let shared = clock.clone();
        let session = Session::open(path, Box::new(move || *shared.lock().unwrap())).unwrap();
        (App::new(session, false, ThemeMode::default()), clock)
    }

    /// Change the file the way another program would.
    pub(crate) fn edit_on_disk(app: &App, change: impl FnOnce(&mut TimesheetFile)) {
        let mut file = on_disk(app);
        change(&mut file);
        std::fs::write(app.session.path(), timesheet_yaml(&mut file).unwrap()).unwrap();
    }

    /// An app on a file with `days`, at [`test_now`].
    pub(crate) fn app_with_days(days: Vec<(NaiveDate, Vec<TimeEntry>)>) -> App {
        app_at(days, test_now())
    }

    /// An app on a file with `entries` on [`DATE`].
    pub(crate) fn app_with_day(entries: Vec<TimeEntry>) -> App {
        app_with_days(vec![(DATE, entries)])
    }

    /// An app on an empty file.
    pub(crate) fn empty_app() -> App {
        app_with_days(Vec::new())
    }

    /// Add `entry` on `date` the way the app saves it.
    pub(crate) fn add(app: &mut App, date: NaiveDate, entry: TimeEntry) {
        app.session.save_entry(None, date, entry).unwrap();
        app.recompute();
    }

    /// The file as written to disk.
    pub(crate) fn on_disk(app: &App) -> TimesheetFile {
        rtime_core::model::parse_timesheet(&std::fs::read_to_string(app.session.path()).unwrap()).unwrap()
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

    use chrono::{NaiveDate, Timelike};

    use rtime_core::model::TimeEntry;
    use crate::tui::edit::widgets::FieldWidget;

    use super::test_support::{add, app_with_days, empty_app, on_disk, test_now, DATE};
    use super::*;

    fn draft(app: &App) -> &TimeEntry {
        &app.edit.as_ref().expect("form open").draft
    }

    #[test]
    fn add_entry_opens_form_on_project() {
        let mut app = empty_app();
        app.add_entry_and_start_edit(DATE);
        assert!(app.edit.as_ref().is_some_and(|e| e.is_creating()));
        assert!(matches!(
            app.edit.as_ref().unwrap().focus,
            EditField::Project
        ));
        assert!(app.file().days.is_empty(), "the draft is not in the file until saved");
    }

    #[test]
    fn cancel_edit_discards_draft_entry() {
        let mut app = empty_app();
        app.add_entry_and_start_edit(DATE);
        app.cancel_edit();
        assert!(app.edit.is_none());
        assert!(!app.file().days.contains_key(&DATE));
        assert!(on_disk(&app).days.is_empty());
    }

    #[test]
    fn save_creation_closes_form() {
        let mut app = empty_app();
        app.add_entry_and_start_edit(DATE);
        app.save_edit();
        assert!(app.edit.is_none());
        assert_eq!(app.file().days[&DATE].len(), 1);
        assert_eq!(on_disk(&app).days[&DATE].len(), 1, "saved to disk at once");
    }

    #[test]
    fn add_entry_seeds_defaults_from_last_entry() {
        let prior_date = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = app_with_days(vec![(
            prior_date,
            vec![TimeEntry {
                id: rtime_core::model::EntryId::fresh(),
                project: "Alpha".into(),
                account: "ACC-1".into(),
                start: "10:00".into(),
                end_time: Some("18:00".into()),
                break_mins: 45,
                billable: false,
                description: "Prior work".into(),
                tags: vec!["backend".into(), "dev".into()],
            }],
        )]);
        app.add_entry_and_start_edit(DATE);

        let entry = draft(&app);
        assert_eq!(entry.project, "Alpha");
        assert_eq!(entry.account, "ACC-1");
        assert!(!entry.billable);
        assert_eq!(entry.tags, vec!["backend", "dev"]);
        assert_eq!(entry.description, "Prior work");
        assert_eq!(entry.break_mins, 0);
    }

    #[test]
    fn add_entry_seeds_start_from_rounded_now() {
        use rtime_core::edit::round_to_nearest_quarter_hour;

        let now = round_to_nearest_quarter_hour(test_now().time());
        let expected_start = format!("{:02}:{:02}", now.hour(), now.minute());
        let mut app = empty_app();
        app.add_entry_and_start_edit(DATE);

        assert_eq!(draft(&app).start, expected_start);
    }

    #[test]
    fn add_entry_uses_empty_sheet_fallback() {
        let mut app = empty_app();
        app.add_entry_and_start_edit(DATE);

        let entry = draft(&app);
        assert!(entry.project.is_empty());
        assert!(entry.account.is_empty());
        assert!(entry.billable);
        assert!(entry.tags.is_empty());
    }

    #[test]
    fn date_change_during_creation_saves_on_the_new_day() {
        let mut app = empty_app();
        let other_date = NaiveDate::from_ymd_opt(2026, 1, 15).unwrap();
        app.add_entry_and_start_edit(DATE);

        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Date;
        session.reload_widget(&app);
        if let FieldWidget::DateInput { input } = &mut session.widget {
            *input = other_date.format("%Y-%m-%d").to_string().into();
        }
        session.sync_widget_to_draft().unwrap();
        app.edit = Some(session);
        app.save_edit();

        assert!(app.edit.is_none());
        assert!(!app.file().days.contains_key(&DATE));
        assert_eq!(app.file().days[&other_date].len(), 1);
    }

    #[test]
    fn save_expands_day() {
        let mut app = empty_app();
        app.add_entry_and_start_edit(DATE);
        app.save_edit();
        assert!(app.expanded_days.contains(&DATE));
    }

    #[test]
    fn invalid_date_string_shows_error() {
        let mut app = empty_app();
        app.add_entry_and_start_edit(DATE);

        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Date;
        session.reload_widget(&app);
        if let FieldWidget::DateInput { input } = &mut session.widget {
            *input = "not-a-date".to_string().into();
        }
        let err = session.sync_widget_to_draft();
        app.edit = Some(session);
        assert!(err.is_err());
    }

    #[test]
    fn date_outside_filter_pushes_warning_on_save() {
        let mut app = empty_app();
        app.filters_mut().date = DateFilter::Today;
        let yesterday = DATE.pred_opt().unwrap();
        app.add_entry_and_start_edit(yesterday);
        app.save_edit();

        let has_filter_warning = app.message_log.iter().any(|m| {
            m.kind == AppMessageKind::Warning && m.text.contains("hidden by filters")
        });
        assert!(has_filter_warning, "expected a filter-mismatch warning");
    }

    #[test]
    fn account_filter_hiding_saved_entry_pushes_warning() {
        let mut app = empty_app();
        app.add_entry_and_start_edit(DATE);
        app.save_edit();
        let warned = |app: &App| {
            app.message_log
                .iter()
                .any(|m| m.kind == AppMessageKind::Warning && m.text.contains("hidden by filters"))
        };
        assert!(!warned(&app), "visible entry must not warn");

        // The draft has no account; hide entries without one.
        app.filters_mut().accounts.clear();
        app.add_entry_and_start_edit(DATE);
        if let Some(edit) = &mut app.edit {
            edit.draft.start = "14:00".into();
            edit.draft.end_time = Some("15:00".into());
        }
        app.save_edit();
        assert!(warned(&app), "expected a warning for an entry hidden by the account filter");
    }

    #[test]
    fn a_new_entry_does_not_touch_the_others() {
        let mut app = empty_app();
        let first = TimeEntry {
            id: rtime_core::model::EntryId::fresh(),
            project: "Keep".into(),
            account: "A".into(),
            start: "08:00".into(),
            end_time: Some("09:00".into()),
            break_mins: 0,
            billable: true,
            description: "first".into(),
            tags: Vec::new(),
        };
        add(&mut app, DATE, first.clone());
        app.add_entry_and_start_edit(DATE);
        app.save_edit();
        let day = &on_disk(&app).days[&DATE];
        assert_eq!(day.len(), 2);
        assert!(day.iter().any(|e| e.description == "first" && e.end_time == first.end_time));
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
        let mut app = empty_app();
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
        let mut app = empty_app();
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

    use rtime_core::model::TimeEntry;

    use super::test_support::{app_with_day, on_disk, DATE};
    use super::*;

    fn sample_entry() -> TimeEntry {
        TimeEntry {
            id: rtime_core::model::EntryId::fresh(),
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
        app_with_day(vec![sample_entry()])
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
        assert_eq!(app.file().days[&DATE][0].project, "P");
    }

    #[test]
    fn save_edit_applies_draft() {
        let mut app = app_with_entry();
        app.start_edit_by_index(DATE, 0);
        if let Some(edit) = &mut app.edit {
            edit.draft.project = "Updated".into();
        }
        app.save_edit();
        assert_eq!(app.file().days[&DATE][0].project, "Updated");
        assert_eq!(on_disk(&app).days[&DATE][0].project, "Updated");
        assert!(app.edit.is_none());
    }

    #[test]
    fn delete_then_undo_restores_entry() {
        let mut app = app_with_entry();
        app.delete_entry_by_index(DATE, 0);
        assert!(!app.file().days.contains_key(&DATE));
        assert!(on_disk(&app).days.is_empty());
        app.undo_delete();
        assert_eq!(app.file().days[&DATE].len(), 1);
        assert_eq!(app.file().days[&DATE][0].project, "P");
        assert_eq!(on_disk(&app).days[&DATE][0].project, "P");
    }
}

#[cfg(test)]
mod quick_action_tests {

    use rtime_core::model::TimeEntry;

    use super::test_support::{app_with_day, on_disk, DATE};
    use super::*;

    fn completed(start: &str, end: &str, description: &str) -> TimeEntry {
        TimeEntry {
            id: rtime_core::model::EntryId::fresh(),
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

    fn draft(app: &App) -> &TimeEntry {
        &app.edit.as_ref().expect("form open").draft
    }

    #[test]
    fn switch_project_without_live_opens_live_draft() {
        let mut app = app_with_day(vec![completed("09:00", "12:00", "")]);
        app.switch_project();
        let edit = app.edit.as_ref().expect("form open");
        assert!(edit.is_creating());
        assert!(matches!(edit.focus, EditField::Project));
        assert_eq!(draft(&app).project, "", "switch_project should clear the cloned project");
        assert_eq!(draft(&app).end_time, None);

        app.save_edit();
        let live = app.live_id().expect("tracked once saved");
        let (date, index) = app.locate_entry(live).unwrap();
        assert_eq!((date, app.file().days[&date][index].end_time.as_deref()), (DATE, None));
    }

    #[test]
    fn switch_project_starts_without_the_old_description() {
        let mut app = app_with_day(vec![completed("09:00", "12:00", "Old work")]);
        app.switch_project();
        assert_eq!(draft(&app).description, "");
    }

    /// `p` while an entry runs: the running one gets its end at once (saved),
    /// the next one is tracked from the save of the form on.
    #[test]
    fn switch_project_stops_the_live_entry_and_tracks_the_next() {
        let mut app = app_with_day(vec![completed("09:00", "11:00", "first")]);
        app.toggle_live_tracking(DATE, 0);
        let first = app.live_id().expect("live");

        app.switch_project();
        assert_eq!(app.live_id(), None, "the old entry is stopped");
        let (d, i) = app.locate_entry(first).unwrap();
        assert_eq!(app.file().days[&d][i].end_time.as_deref(), Some("12:00"));

        let mut edit = app.edit.take().expect("form open");
        edit.draft.project = "Beta".into();
        edit.reload_widget(&app);
        app.edit = Some(edit);
        app.save_edit();
        let next = app.live_id().expect("the new entry is tracked");
        let (d, i) = app.locate_entry(next).unwrap();
        assert_eq!(app.file().days[&d][i].project, "Beta");
        assert_eq!(app.file().days[&d][i].start, "12:00");
    }

    /// Regression: pressing `p` and then saving must not mutate or drop any
    /// pre-existing entry.
    #[test]
    fn switch_project_then_save_preserves_existing_entries() {
        let originals = vec![
            completed("09:00", "10:00", "morning"),
            completed("10:00", "11:38", "late morning"),
            completed("11:45", "11:55", "noon"),
        ];
        let mut app = app_with_day(originals.clone());

        app.switch_project();
        app.save_edit();

        let day = &on_disk(&app).days[&DATE];
        assert_eq!(day.len(), originals.len() + 1, "exactly one new entry should be added");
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

    /// On disk the live entry always has a real end; in memory it stays open.
    #[test]
    fn save_writes_the_live_end_and_keeps_tracking() {
        let mut app = app_with_day(vec![completed("09:00", "10:00", "morning"), completed("11:00", "11:30", "late")]);
        app.toggle_live_tracking(DATE, 1);
        let live = app.live_id().expect("live");

        app.save();

        let (d, i) = app.locate_entry(live).unwrap();
        assert_eq!(app.file().days[&d][i].end_time, None, "open in memory");
        let disk = on_disk(&app);
        let late = disk.days[&DATE].iter().find(|e| e.start == "11:00").unwrap();
        assert_eq!(late.end_time.as_deref(), Some("12:00"));
        let morning = disk.days[&DATE].iter().find(|e| e.start == "09:00").unwrap();
        assert_eq!(morning.end_time.as_deref(), Some("10:00"), "other entries keep their end");
    }
}

#[cfg(test)]
mod sort_index_invariant_tests {
    use chrono::{NaiveDate, NaiveTime};

    use rtime_core::model::TimeEntry;
    use crate::tui::edit::widgets::FieldWidget;
    use crate::tui::edit::EditField;

    use super::test_support::{app_with_clock, app_with_days, edit_on_disk, on_disk, test_now, DATE};
    use super::*;

    const OTHER_DATE: NaiveDate = match NaiveDate::from_ymd_opt(2026, 6, 25) {
        Some(d) => d,
        None => panic!("invalid test date"),
    };

    fn entry(start: &str, end: Option<&str>, description: &str) -> TimeEntry {
        TimeEntry {
            id: rtime_core::model::EntryId::fresh(),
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

    /// Every quarter hour from `from_q` (inclusive) to `to_q` (exclusive)
    /// gets a completed 5-minute entry.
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

    fn set_start(session: &mut crate::tui::edit::EditSession, h: u32, m: u32) {
        if let FieldWidget::Time { time, .. } = &mut session.widget {
            *time = NaiveTime::from_hms_opt(h, m, 0).unwrap();
        } else {
            panic!("expected Time widget for Start");
        }
        session.modified = true;
    }

    fn has_message(app: &App, text: &str) -> bool {
        app.message_log.iter().any(|m| m.text.contains(text))
    }

    #[test]
    fn live_tracking_continues_past_midnight_on_a_copy() {
        let late = DATE.and_hms_opt(23, 0, 0).unwrap();
        let (mut app, clock) = app_with_clock(vec![(DATE, vec![entry("22:00", Some("22:30"), "late")])], late);
        app.toggle_live_tracking(DATE, 0);
        assert!(app.live_id().is_some());

        *clock.lock().unwrap() = DATE.and_hms_opt(23, 30, 0).unwrap();
        app.tick_live();
        assert_eq!(app.file().days.len(), 1, "no split before midnight");

        *clock.lock().unwrap() = OTHER_DATE.and_hms_opt(0, 5, 0).unwrap();
        app.tick_live();
        assert_eq!(app.file().days[&DATE][0].end_time.as_deref(), Some("23:59"));
        let (date, index) = app.locate_entry(app.live_id().expect("live")).unwrap();
        assert_eq!(date, OTHER_DATE);
        let copy = &app.file().days[&date][index];
        assert_eq!((copy.start.as_str(), copy.end_time.as_deref()), ("00:00", None));
        assert_eq!(copy.description, "late");
        assert!(has_message(&app, "continues on today"));
    }

    /// Moving through the form of a new entry changes nothing in the file;
    /// saving adds exactly the draft.
    #[test]
    fn create_form_navigation_leaves_the_file_alone() {
        let originals = quarter_hour_entries(4, 96);
        let mut app = app_with_days(vec![(DATE, originals.clone())]);

        app.add_entry_and_start_edit(DATE);
        let mut session = app.edit.take().expect("edit open");
        session.focus = EditField::Start;
        session.reload_widget(&app);
        set_start(&mut session, 0, 0);
        session.move_focus(&mut app, 1);
        session.move_focus(&mut app, 1);
        app.edit = Some(session);
        assert_eq!(app.file().days[&DATE].len(), originals.len(), "nothing saved yet");

        app.save_edit();
        let day = &on_disk(&app).days[&DATE];
        assert_eq!(day.len(), originals.len() + 1, "no entry may be lost");
        for original in &originals {
            assert!(
                day.iter().any(|e| e.start == original.start
                    && e.end_time == original.end_time
                    && e.description == original.description),
                "pre-existing entry {:?} must survive",
                original.description
            );
        }
        assert_eq!(day[0].start, "00:00");
    }

    /// Changing the date of an existing entry moves it to its sorted
    /// position on the other day.
    #[test]
    fn edit_date_change_moves_the_entry() {
        let mut app = app_with_days(vec![
            (DATE, vec![entry("09:00", Some("10:00"), "moved")]),
            (OTHER_DATE, vec![entry("18:00", Some("19:00"), "existing")]),
        ]);
        app.start_edit_by_index(DATE, 0);
        if let Some(edit) = &mut app.edit {
            edit.date = OTHER_DATE;
        }
        app.save_edit();

        assert!(app.edit.is_none());
        assert!(!app.file().days.contains_key(&DATE));
        let day = &app.file().days[&OTHER_DATE];
        assert_eq!(day[0].description, "moved");
        assert_eq!(day[1].description, "existing");
    }

    /// A tracked entry stays on today: moving it away without an end is
    /// refused and the form stays open.
    #[test]
    fn moving_the_live_entry_to_another_day_needs_an_end() {
        let mut app = app_with_days(vec![(DATE, vec![entry("09:00", Some("10:00"), "live")])]);
        app.toggle_live_tracking(DATE, 0);
        app.start_edit_by_index(DATE, 0);
        if let Some(edit) = &mut app.edit {
            edit.date = OTHER_DATE;
        }
        app.save_edit();

        assert!(app.edit.is_some(), "the form stays open");
        assert!(has_message(&app, "must be on today"));
        assert!(app.live_id().is_some());
        assert_eq!(app.file().days[&DATE].len(), 1);
    }

    /// `n` while an entry is tracked leaves live tracking where it is.
    #[test]
    fn add_entry_keeps_live_entry_pinned() {
        let mut app = app_with_days(vec![(DATE, vec![entry("11:00", Some("11:30"), "live")])]);
        app.toggle_live_tracking(DATE, 0);
        let live_id = app.live_id().expect("live");

        app.add_entry_and_start_edit(DATE);
        if let Some(edit) = &mut app.edit {
            edit.draft.start = "08:00".into();
            edit.draft.end_time = Some("09:00".into());
        }
        app.save_edit();

        assert_eq!(app.live_id(), Some(live_id), "live tracking must stay on its entry");
        let (d, i) = app.locate_entry(live_id).unwrap();
        assert_eq!(app.file().days[&d][i].description, "live");
        assert_eq!(app.file().days[&d][i].end_time, None);
    }

    /// Regression: saving an edit that changes the start time re-sorts the
    /// day; the restored selection must follow the edited entry.
    #[test]
    fn edit_save_selects_moved_entry() {
        let mut app = app_with_days(vec![(
            DATE,
            vec![
                entry("09:00", Some("10:00"), "a"),
                entry("11:00", Some("12:00"), "b"),
                entry("13:00", Some("14:00"), "c"),
            ],
        )]);

        app.start_edit_by_index(DATE, 0);
        let mut session = app.edit.take().expect("edit open");
        assert_eq!(session.focus, EditField::Start);
        set_start(&mut session, 20, 0);
        app.edit = Some(session);
        app.save_edit();

        assert!(app.edit.is_none(), "save should succeed");
        assert_eq!(
            app.selected_file_entry(),
            Some((DATE, 2)),
            "selection must follow the entry to its sorted position"
        );
    }

    // -- Someone else changed the file -------------------------------------------

    fn external() -> TimeEntry {
        entry("07:00", Some("08:00"), "external")
    }

    fn kept_external(app: &App) -> bool {
        on_disk(app).days[&DATE].iter().any(|e| e.description == "external")
            && app.file().days[&DATE].iter().any(|e| e.description == "external")
    }

    /// Without watching, the next save notices the change: it is refused,
    /// the file reloaded and the form kept, and saving again keeps both.
    #[test]
    fn edit_save_after_an_external_change_reloads_and_keeps_the_form() {
        let mut app = app_with_days(vec![(
            DATE,
            vec![entry("09:00", Some("10:00"), "a"), entry("11:00", Some("12:00"), "b")],
        )]);
        app.start_edit_by_index(DATE, 0);
        if let Some(edit) = &mut app.edit {
            edit.draft.description = "edited".into();
        }
        edit_on_disk(&app, |file| file.days.get_mut(&DATE).unwrap().push(external()));

        app.save_edit();
        assert!(app.edit.is_some(), "the form keeps what was typed");
        assert!(has_message(&app, "Press Ctrl+S"));
        assert!(kept_external(&app), "reloaded");

        app.save_edit();
        assert!(app.edit.is_none(), "saved into the reloaded file");
        assert!(kept_external(&app), "the other change survives");
        let day = &on_disk(&app).days[&DATE];
        assert_eq!(day.len(), 3);
        assert!(day.iter().any(|e| e.start == "09:00" && e.description == "edited"));
        assert!(!day.iter().any(|e| e.description == "a"), "edited, not copied");
    }

    #[test]
    fn new_entry_after_an_external_change_is_saved_on_the_second_try() {
        let mut app = app_with_days(vec![(DATE, vec![entry("09:00", Some("10:00"), "a")])]);
        app.add_entry_and_start_edit(DATE);
        edit_on_disk(&app, |file| file.days.get_mut(&DATE).unwrap().push(external()));

        app.save_edit();
        assert!(app.edit.is_some());
        app.save_edit();
        assert!(app.edit.is_none());
        assert!(kept_external(&app));
        assert_eq!(on_disk(&app).days[&DATE].len(), 3);
    }

    /// The entry under an open form was changed by someone else: saving
    /// would overwrite their version, so it is refused.
    #[test]
    fn edit_of_an_entry_changed_outside_is_refused() {
        let mut app = app_with_days(vec![(DATE, vec![entry("09:00", Some("10:00"), "a")])]);
        app.start_edit_by_index(DATE, 0);
        if let Some(edit) = &mut app.edit {
            edit.draft.description = "mine".into();
        }
        edit_on_disk(&app, |file| file.days.get_mut(&DATE).unwrap()[0].description = "theirs".into());

        app.save_edit();
        app.save_edit();
        assert!(app.edit.is_some());
        assert!(has_message(&app, "changed or deleted outside rtime"));
        assert_eq!(on_disk(&app).days[&DATE][0].description, "theirs");
    }

    #[test]
    fn delete_after_an_external_change_is_refused_and_reloads() {
        let mut app = app_with_days(vec![(DATE, vec![entry("09:00", Some("10:00"), "a")])]);
        edit_on_disk(&app, |file| file.days.get_mut(&DATE).unwrap().push(external()));

        app.delete_entry_by_index(DATE, 0);
        assert!(has_message(&app, "changed outside rtime"));
        assert!(kept_external(&app));
        assert_eq!(on_disk(&app).days[&DATE].len(), 2, "nothing deleted");
        assert!(app.undo_slot.is_none(), "nothing to undo");
    }

    /// The minutely live save finds the change, reloads, and tracking goes on.
    #[test]
    fn live_save_after_an_external_change_reloads_and_keeps_tracking() {
        let (mut app, clock) = app_with_clock(
            vec![(DATE, vec![entry("09:00", Some("10:00"), "a"), entry("11:00", Some("11:30"), "live")])],
            test_now(),
        );
        app.toggle_live_tracking(DATE, 1);
        edit_on_disk(&app, |file| file.days.get_mut(&DATE).unwrap().push(external()));

        *clock.lock().unwrap() = DATE.and_hms_opt(12, 2, 0).unwrap();
        app.tick_live();
        assert!(kept_external(&app));
        assert!(has_message(&app, "Reloaded from disk"));
        let live = app.live_id().expect("still tracking");
        let (d, i) = app.locate_entry(live).unwrap();
        assert_eq!(app.file().days[&d][i].description, "live");

        *clock.lock().unwrap() = DATE.and_hms_opt(12, 5, 0).unwrap();
        app.tick_live();
        assert!(kept_external(&app), "the next live save keeps it");
        let disk = on_disk(&app);
        let live = disk.days[&DATE].iter().find(|e| e.description == "live").unwrap();
        assert_eq!(live.end_time.as_deref(), Some("12:05"));
    }

    /// The usual editor case: its buffer is a few live saves old, so the
    /// live entry in it has an older end. Tracking goes on all the same.
    #[test]
    fn live_save_after_an_editor_saved_an_older_buffer_keeps_tracking() {
        let (mut app, clock) = app_with_clock(
            vec![(DATE, vec![entry("09:00", Some("10:00"), "a"), entry("11:00", Some("11:30"), "live")])],
            test_now(),
        );
        app.toggle_live_tracking(DATE, 1);
        *clock.lock().unwrap() = DATE.and_hms_opt(12, 2, 0).unwrap();
        app.tick_live();
        let buffer = on_disk(&app);
        *clock.lock().unwrap() = DATE.and_hms_opt(12, 4, 0).unwrap();
        app.tick_live();

        let mut edited = buffer;
        edited.days.get_mut(&DATE).unwrap().push(external());
        std::fs::write(app.session.path(), rtime_core::model::timesheet_yaml(&mut edited).unwrap()).unwrap();

        *clock.lock().unwrap() = DATE.and_hms_opt(12, 6, 0).unwrap();
        app.tick_live();
        assert!(kept_external(&app));
        assert!(app.live_id().is_some(), "still tracking");
        *clock.lock().unwrap() = DATE.and_hms_opt(12, 8, 0).unwrap();
        app.tick_live();
        let disk = on_disk(&app);
        let live = disk.days[&DATE].iter().find(|e| e.description == "live").unwrap();
        assert_eq!(live.end_time.as_deref(), Some("12:08"));
    }

    /// A start corrected in an editor is taken over; tracking goes on.
    #[test]
    fn a_start_corrected_outside_keeps_tracking() {
        let (mut app, clock) = app_with_clock(
            vec![(DATE, vec![entry("09:00", Some("10:00"), "a"), entry("11:00", Some("11:30"), "live")])],
            test_now(),
        );
        app.toggle_live_tracking(DATE, 1);
        edit_on_disk(&app, |file| {
            let live = file.days.get_mut(&DATE).unwrap().iter_mut().find(|e| e.description == "live").unwrap();
            live.start = "10:30".into();
            live.end_time = Some("11:58".into()); // a buffer one save behind
        });

        *clock.lock().unwrap() = DATE.and_hms_opt(12, 2, 0).unwrap();
        app.tick_live();
        let live = app.live_id().expect("still tracking");
        let (d, i) = app.locate_entry(live).unwrap();
        assert_eq!(app.file().days[&d][i].start, "10:30");
        assert!(has_message(&app, "live tracking continues with the changes"));

        *clock.lock().unwrap() = DATE.and_hms_opt(12, 4, 0).unwrap();
        app.tick_live();
        let disk = on_disk(&app);
        let live = disk.days[&DATE].iter().find(|e| e.description == "live").unwrap();
        assert_eq!((live.start.as_str(), live.end_time.as_deref()), ("10:30", Some("12:04")));
    }

    #[test]
    fn deleting_the_tracked_entry_outside_ends_tracking_with_a_message() {
        let mut app = app_with_days(vec![(DATE, vec![entry("09:00", Some("10:00"), "a"), entry("11:00", Some("11:30"), "live")])]);
        app.toggle_live_tracking(DATE, 1);
        edit_on_disk(&app, |file| file.days.get_mut(&DATE).unwrap().retain(|e| e.description != "live"));

        app.try_auto_reload();
        assert!(app.live_id().is_none());
        assert!(has_message(&app, "Live tracking ended"));
    }

    /// With `-w` the change is picked up without a save, live tracking kept.
    #[test]
    fn watch_reloads_and_keeps_tracking() {
        let mut app = app_with_days(vec![(DATE, vec![entry("11:00", Some("11:30"), "live")])]);
        app.toggle_live_tracking(DATE, 0);
        app.start_edit_by_index(DATE, 0);
        edit_on_disk(&app, |file| file.days.get_mut(&DATE).unwrap().push(external()));

        app.try_auto_reload();
        assert!(kept_external(&app));
        assert!(app.live_id().is_some(), "tracking survives the reload");
        assert!(app.edit.is_some(), "an open form survives the reload");
    }
}

#[cfg(test)]
mod accordion_tests {

    use chrono::NaiveDate;

    use rtime_core::model::TimeEntry;

    use super::test_support::{add, app_with_days, on_disk, DATE};
    use super::*;

    fn test_app_with_day(date: NaiveDate, entries: Vec<TimeEntry>) -> App {
        let mut app = app_with_days(vec![(date, entries)]);
        app.collapsed_table_state.select(Some(0));
        app
    }

    fn sample_entry() -> TimeEntry {
        TimeEntry {
            id: rtime_core::model::EntryId::fresh(),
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

    fn later() -> TimeEntry {
        TimeEntry {
            project: "Q".into(),
            start: "13:00".into(),
            end_time: Some("17:00".into()),
            description: String::new(),
            ..sample_entry()
        }
    }

    fn day_dates(app: &App) -> Vec<NaiveDate> {
        app.display_rows
            .iter()
            .filter_map(|row| match row {
                DisplayRow::Day(si) => Some(app.day_summaries[*si].date),
                _ => None,
            })
            .collect()
    }

    fn entry_indices(app: &App) -> Vec<usize> {
        app.display_rows
            .iter()
            .filter_map(|row| match row {
                DisplayRow::Entry(ri) => Some(app.filtered_rows[*ri].entry_index),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn default_newest_first_puts_latest_day_on_top() {
        let older = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        add(&mut app, older, sample_entry());

        assert!(app.newest_first);
        assert_eq!(day_dates(&app), vec![DATE, older]);
    }

    #[test]
    fn toggle_entries_sort_reverses_day_order() {
        let older = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        add(&mut app, older, sample_entry());

        app.toggle_entries_sort();

        assert!(!app.newest_first);
        assert_eq!(day_dates(&app), vec![older, DATE]);
    }

    #[test]
    fn newest_first_reverses_within_day_entry_order() {
        // Intentionally unsorted on disk; the session sorts by start time.
        let mut app = test_app_with_day(DATE, vec![later(), sample_entry()]);
        assert_eq!(app.file().days[&DATE][0].start, "09:00");
        assert_eq!(app.file().days[&DATE][1].start, "13:00");
        app.toggle_day_expansion(DATE);
        assert_eq!(entry_indices(&app), vec![1, 0]);

        app.toggle_entries_sort();
        assert_eq!(entry_indices(&app), vec![0, 1]);
    }

    #[test]
    fn toggle_entries_sort_preserves_selection() {
        let mut app = test_app_with_day(DATE, vec![sample_entry(), later()]);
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
        add(&mut app, other_date, sample_entry());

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

        assert!(!app.file().days.contains_key(&DATE));
        assert!(!app.expanded_days.contains(&DATE));
    }

    #[test]
    fn toggle_live_tracking_sets_and_clears_end_time() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.toggle_live_tracking(DATE, 0);
        let live_id = app.file().days[&DATE][0].id;
        assert_eq!(app.live_id(), Some(live_id));
        assert_eq!(app.file().days[&DATE][0].end_time, None);
        assert_eq!(on_disk(&app).days[&DATE][0].end_time.as_deref(), Some("12:00"));

        app.toggle_live_tracking(DATE, 0);
        assert!(app.live_id().is_none());
        assert_eq!(app.file().days[&DATE][0].end_time.as_deref(), Some("12:00"));
    }

    #[test]
    fn delete_entry_keeps_live_tracking_on_its_entry() {
        let second = TimeEntry {
            start: "10:00".into(),
            end_time: Some("11:00".into()),
            ..later()
        };
        let mut app = test_app_with_day(DATE, vec![sample_entry(), second]);
        app.toggle_live_tracking(DATE, 1);
        let live_id = app.live_id().expect("live");
        assert_eq!(app.file().days[&DATE][1].id, live_id, "continued in place");
        app.delete_entry_by_index(DATE, 0);
        assert_eq!(app.live_id(), Some(live_id));
        app.undo_delete();
        assert_eq!(app.live_id(), Some(live_id));
        assert_eq!(app.file().days[&DATE][0].project, "P");
    }

    /// Deleting the live entry stops tracking; brought back, it keeps the
    /// end it had when it was deleted instead of running on.
    #[test]
    fn undo_of_the_deleted_live_entry_restores_it_with_an_end() {
        let mut app = test_app_with_day(DATE, vec![sample_entry()]);
        app.toggle_live_tracking(DATE, 0);
        app.delete_entry_by_index(DATE, 0);
        assert!(app.live_id().is_none());
        app.undo_delete();
        assert!(app.live_id().is_none());
        assert_eq!(app.file().days[&DATE][0].end_time.as_deref(), Some("12:00"));
    }

    #[test]
    fn live_tracking_an_old_entry_tracks_a_copy_for_today() {
        let yesterday = DATE.pred_opt().unwrap();
        let mut app = test_app_with_day(yesterday, vec![sample_entry()]);
        let before = app.file().days[&yesterday][0].clone();
        app.toggle_live_tracking(yesterday, 0);

        assert_eq!(app.file().days[&yesterday][0].end_time, before.end_time, "the old entry keeps its times");
        let (date, index) = app.locate_entry(app.live_id().expect("live")).unwrap();
        assert_eq!(date, DATE);
        let copy = &app.file().days[&DATE][index];
        assert_eq!((&copy.project, copy.end_time.as_ref()), (&before.project, None));
        assert_eq!(copy.start, "12:00");
    }
}

#[cfg(test)]
mod filter_tests {
    use chrono::NaiveDate;

    use rtime_core::filter::{all_active, NO_VALUE};
    use rtime_core::model::{EntryId, TimeEntry};

    use super::test_support::{add, app_with_days};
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
        assert_eq!(app.filters().month, date(2026, 9, 1));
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
        assert_eq!(app.filters().month, date(2027, 1, 1));
        app.step_period(-1);
        assert_eq!(app.filters().month, date(2026, 12, 1));
    }

    #[test]
    fn step_period_from_all_switches_to_month() {
        let mut app = billing_app();
        app.filters_mut().month = date(2026, 10, 1);
        app.step_period(-1);
        assert_eq!(app.filters().date, DateFilter::Month);
        assert_eq!(app.filters().month, date(2026, 9, 1));
    }

    #[test]
    fn week_filter_runs_monday_to_sunday() {
        let mut app = billing_app();
        // Thursday 17.09. lies in the week after 07.–13.09.
        app.set_week_filter(date(2026, 9, 17));
        assert_eq!(app.filters().week, date(2026, 9, 14));
        app.step_period(-1);
        assert_eq!(app.filters().week, date(2026, 9, 7));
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
            assert_eq!(app.filters().billable, expected);
        }
        // The badge shows the state; `b` must not pop the messages panel open.
        assert!(app.message_log.is_empty());
    }

    #[test]
    fn billable_radios_select_one_mode() {
        let mut app = billing_app();
        put_cursor_on(&mut app, "Non-billable");
        app.toggle_current_filter();
        assert_eq!(app.filters().billable, BillableFilter::NonBillable);
        assert!(app.filtered_rows.iter().all(|r| !r.billable));
    }

    #[test]
    fn isolating_an_account_drops_entries_without_account() {
        let mut app = billing_app();
        add(&mut app, date(2026, 9, 7), entry("", "13:00", "14:00", true));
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
        add(&mut app, date(2026, 10, 1), entry("", "13:00", "14:00", true));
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
        assert_eq!(app.filters().accounts, BTreeSet::from(["INT".to_string()]));
        app.isolate_current_filter();
        assert_eq!(app.filters().accounts, all_active(&app.session.names().accounts));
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
        add(&mut app, date(2026, 9, 14), entry("", "13:00", "14:00", false));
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
        assert_eq!(app.filters().date, DateFilter::Month, "date filter is kept");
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
        let file = rtime_core::model::parse_timesheet(EXAMPLE).unwrap();
        app_with_days(file.days.into_iter().collect())
    }

    /// `examples/timesheet.yaml` is the hands-on demo for the filters (see
    /// docs/usage.md). Keep it overlap-free and covering every case; that it stays
    /// in rtime's own save format is checked by `model::tests::round_trip_serialization`.
    #[test]
    fn example_stays_a_complete_filter_demo() {
        let file = rtime_core::model::parse_timesheet(EXAMPLE).unwrap();
        assert!(rtime_core::model::validate_timesheet(&file).is_empty(), "example has overlaps");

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
        app.filters_mut().month = date(2026, 10, 1);
        put_cursor_on(&mut app, "Oct 2026");
        app.step_period_at_cursor(-1);
        assert_eq!(app.filters().date, DateFilter::Month);
        assert_eq!(app.filters().month, date(2026, 9, 1));

        put_cursor_on(&mut app, "ACME");
        app.step_period_at_cursor(-1);
        assert_eq!(app.filters().month, date(2026, 9, 1));
    }
}
