use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::PathBuf;
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate};
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, List, ListItem, Paragraph, Row, Table, TableState},
};
use tui_input::backend::crossterm::EventHandler;
use tui_input::Input;

use crate::editor;
use crate::model::{Note, TimeEntry, TimesheetFile, format_hm, save_timesheet};
use crate::watcher::{FileWatch, WatchEvent};

// ---------------------------------------------------------------------------
// Enums & small types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DateFilter {
    All,
    ThisWeek,
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Panel {
    Filters,
    Entries,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum TableView {
    Collapsed,
    DrillIn(NaiveDate),
}

struct FlatRow {
    date: NaiveDate,
    entry_index: usize,
    project: String,
    account: String,
    start: String,
    end_time: String,
    net_minutes: i64,
    billable: bool,
    description: String,
}

struct DaySummary {
    date: NaiveDate,
    entry_count: usize,
    total_minutes: i64,
    billable_minutes: i64,
    projects: String,
}

/// A visual row in the collapsed table — either a day header or a child entry.
#[derive(Clone)]
enum DisplayRow {
    Day(usize),
    Entry(usize),
}

struct FilterItem {
    label: String,
    kind: FilterKind,
}

#[derive(Clone)]
enum FilterKind {
    DateRadio(DateFilter),
    Tag(String),
    Project(String),
    BillableYes,
    BillableNo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditField {
    Start,
    End,
    Break,
    Billable,
    Project,
    Account,
    Description,
    Tags,
}

impl EditField {
    fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::End => "End",
            Self::Break => "Break (min)",
            Self::Billable => "Billable",
            Self::Project => "Project",
            Self::Account => "Account",
            Self::Description => "Description",
            Self::Tags => "Tags",
        }
    }

    fn next(self) -> Self {
        match self {
            Self::Start => Self::End,
            Self::End => Self::Break,
            Self::Break => Self::Billable,
            Self::Billable => Self::Project,
            Self::Project => Self::Account,
            Self::Account => Self::Description,
            Self::Description => Self::Tags,
            Self::Tags => Self::Start,
        }
    }

    fn prev(self) -> Self {
        match self {
            Self::Start => Self::Tags,
            Self::End => Self::Start,
            Self::Break => Self::End,
            Self::Billable => Self::Break,
            Self::Project => Self::Billable,
            Self::Account => Self::Project,
            Self::Description => Self::Account,
            Self::Tags => Self::Description,
        }
    }

    fn read(self, entry: &TimeEntry) -> String {
        match self {
            Self::Start => entry.start.clone(),
            Self::End => entry.end_time.clone(),
            Self::Break => entry.break_mins.to_string(),
            Self::Billable => entry.billable.to_string(),
            Self::Project => entry.project.clone(),
            Self::Account => entry.account.clone(),
            Self::Description => entry.description.clone(),
            Self::Tags => entry.tags.join(", "),
        }
    }

    fn apply(self, entry: &mut TimeEntry, value: &str) -> Result<(), String> {
        let value = value.trim();
        match self {
            Self::Start | Self::End => {
                chrono::NaiveTime::parse_from_str(value, "%H:%M")
                    .map_err(|_| format!("Invalid time '{value}', use HH:MM"))?;
                if matches!(self, Self::Start) {
                    entry.start = value.to_string();
                } else {
                    entry.end_time = value.to_string();
                }
            }
            Self::Break => {
                entry.break_mins = value
                    .parse()
                    .map_err(|_| format!("Invalid break minutes '{value}'"))?;
            }
            Self::Billable => match value.to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" => entry.billable = true,
                "false" | "no" | "0" => entry.billable = false,
                _ => return Err(format!("Invalid billable value '{value}'")),
            },
            Self::Project => entry.project = value.to_string(),
            Self::Account => entry.account = value.to_string(),
            Self::Description => entry.description = value.to_string(),
            Self::Tags => {
                entry.tags = if value.is_empty() {
                    Vec::new()
                } else {
                    value.split(',').map(|t| t.trim().to_string()).collect()
                };
            }
        }
        Ok(())
    }
}

struct EditState {
    date: NaiveDate,
    entry_index: usize,
    field: EditField,
    input: Input,
}

struct ReloadContext {
    date_filter: DateFilter,
    active_tags: BTreeSet<String>,
    active_projects: BTreeSet<String>,
    show_billable: bool,
    show_non_billable: bool,
    known_tags: BTreeSet<String>,
    known_projects: BTreeSet<String>,
    view: TableView,
    expanded_days: BTreeSet<NaiveDate>,
    selected_date: Option<NaiveDate>,
    selected_entry_index: Option<usize>,
}

// ---------------------------------------------------------------------------
// App state
// ---------------------------------------------------------------------------

struct App {
    file: TimesheetFile,
    path: PathBuf,
    // Filters
    date_filter: DateFilter,
    active_tags: BTreeSet<String>,
    active_projects: BTreeSet<String>,
    show_billable: bool,
    show_non_billable: bool,
    // UI
    focus: Panel,
    filter_cursor: usize,
    // Table views
    view: TableView,
    table_state: TableState,
    collapsed_table_state: TableState,
    expanded_days: BTreeSet<NaiveDate>,
    // Derived data
    filtered_rows: Vec<FlatRow>,
    day_summaries: Vec<DaySummary>,
    display_rows: Vec<DisplayRow>,
    // Reference
    all_tags: Vec<String>,
    all_projects: Vec<String>,
    // Editing
    dirty: bool,
    edit: Option<EditState>,
    quit_pending: bool,
    status_message: Option<String>,
    watch: FileWatch,
}

impl App {
    fn new(file: TimesheetFile, path: PathBuf, watch_enabled: bool) -> Self {
        let mut all_tags = BTreeSet::new();
        let mut all_projects = BTreeSet::new();
        for entries in file.days.values() {
            for entry in entries {
                for tag in &entry.tags {
                    all_tags.insert(tag.clone());
                }
                all_projects.insert(entry.project.clone());
            }
        }
        let all_tags_vec: Vec<String> = all_tags.iter().cloned().collect();
        let all_projects_vec: Vec<String> = all_projects.iter().cloned().collect();
        let watch = FileWatch::new(&path, watch_enabled);

        let mut app = App {
            file,
            path,
            date_filter: DateFilter::All,
            active_tags: all_tags,
            active_projects: all_projects,
            show_billable: true,
            show_non_billable: true,
            focus: Panel::Entries,
            filter_cursor: 0,
            view: TableView::Collapsed,
            table_state: TableState::default(),
            collapsed_table_state: TableState::default(),
            expanded_days: BTreeSet::new(),
            filtered_rows: Vec::new(),
            day_summaries: Vec::new(),
            display_rows: Vec::new(),
            all_tags: all_tags_vec,
            all_projects: all_projects_vec,
            dirty: false,
            edit: None,
            quit_pending: false,
            status_message: None,
            watch,
        };
        app.recompute();
        if !app.display_rows.is_empty() {
            app.collapsed_table_state.select(Some(0));
        }
        app
    }

    fn recompute(&mut self) {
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
                self.filtered_rows.push(FlatRow {
                    date: *date,
                    entry_index,
                    project: entry.project.clone(),
                    account: entry.account.clone(),
                    start: entry.start.clone(),
                    end_time: entry.end_time.clone(),
                    net_minutes: entry.net_minutes(),
                    billable: entry.billable,
                    description: entry.description.clone(),
                });
            }
        }

        self.rebuild_day_summaries();
        self.rebuild_display_rows();
        self.clamp_selections();
    }

    fn rebuild_day_summaries(&mut self) {
        let mut by_date: BTreeMap<NaiveDate, (usize, i64, i64, BTreeSet<String>)> =
            BTreeMap::new();
        for row in &self.filtered_rows {
            let e = by_date.entry(row.date).or_default();
            e.0 += 1;
            e.1 += row.net_minutes;
            if row.billable {
                e.2 += row.net_minutes;
            }
            e.3.insert(row.project.clone());
        }
        self.day_summaries = by_date
            .into_iter()
            .map(|(date, (count, total, bill, projs))| DaySummary {
                date,
                entry_count: count,
                total_minutes: total,
                billable_minutes: bill,
                projects: projs.into_iter().collect::<Vec<_>>().join(", "),
            })
            .collect();
    }

    fn rebuild_display_rows(&mut self) {
        self.display_rows.clear();
        for (si, summary) in self.day_summaries.iter().enumerate() {
            self.display_rows.push(DisplayRow::Day(si));
            if self.expanded_days.contains(&summary.date) {
                for (ri, row) in self.filtered_rows.iter().enumerate() {
                    if row.date == summary.date {
                        self.display_rows.push(DisplayRow::Entry(ri));
                    }
                }
            }
        }
    }

    fn clamp_selections(&mut self) {
        // Collapsed view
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

        // Drill-in view
        if let TableView::DrillIn(date) = self.view {
            let count = self.filtered_rows.iter().filter(|r| r.date == date).count();
            if let Some(sel) = self.table_state.selected() {
                if sel >= count {
                    self.table_state
                        .select(if count == 0 { None } else { Some(count - 1) });
                }
            } else if count > 0 {
                self.table_state.select(Some(0));
            }
        }
    }

    fn matches_entry(&self, entry: &TimeEntry) -> bool {
        if entry.billable && !self.show_billable {
            return false;
        }
        if !entry.billable && !self.show_non_billable {
            return false;
        }
        if !self.active_projects.contains(&entry.project) {
            return false;
        }
        if !self.active_tags.is_empty() || !entry.tags.is_empty() {
            if !entry.tags.is_empty() && !entry.tags.iter().any(|t| self.active_tags.contains(t)) {
                return false;
            }
        }
        true
    }

    fn selected_day(&self) -> Option<NaiveDate> {
        let sel = self.collapsed_table_state.selected()?;
        let dr = self.display_rows.get(sel)?;
        match dr {
            DisplayRow::Day(si) => Some(self.day_summaries[*si].date),
            DisplayRow::Entry(ri) => Some(self.filtered_rows[*ri].date),
        }
    }

    fn collapsed_row_count(&self) -> usize {
        self.display_rows.len()
    }

    fn drill_in_entry_index(&self, date: NaiveDate, filtered_idx: usize) -> Option<usize> {
        self.filtered_rows
            .iter()
            .filter(|row| row.date == date)
            .nth(filtered_idx)
            .map(|row| row.entry_index)
    }

    fn drill_in_rows(&self, date: NaiveDate) -> Vec<&FlatRow> {
        self.filtered_rows.iter().filter(|r| r.date == date).collect()
    }

    fn summary(&self) -> (i64, i64, i64) {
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

    // -- Filter sidebar helpers (unchanged) ----------------------------------

    fn build_filter_items(&self) -> Vec<FilterItem> {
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

    fn selectable_indices(&self) -> Vec<usize> {
        self.build_filter_items()
            .iter()
            .enumerate()
            .filter(|(_, item)| Self::is_selectable_filter(item))
            .map(|(i, _)| i)
            .collect()
    }

    fn toggle_current_filter(&mut self) {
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

    fn refresh_metadata(&mut self) {
        let mut all_tags = BTreeSet::new();
        let mut all_projects = BTreeSet::new();
        for entries in self.file.days.values() {
            for entry in entries {
                for tag in &entry.tags {
                    all_tags.insert(tag.clone());
                }
                all_projects.insert(entry.project.clone());
            }
        }
        let old_tags: BTreeSet<String> = self.all_tags.iter().cloned().collect();
        let old_projects: BTreeSet<String> = self.all_projects.iter().cloned().collect();
        self.all_tags = all_tags.iter().cloned().collect();
        self.all_projects = all_projects.iter().cloned().collect();
        // Only auto-enable tags/projects that are brand-new; preserve user's filter choices.
        for tag in all_tags.difference(&old_tags) {
            self.active_tags.insert(tag.clone());
        }
        for proj in all_projects.difference(&old_projects) {
            self.active_projects.insert(proj.clone());
        }
        // Drop active entries that no longer exist.
        self.active_tags.retain(|t| all_tags.contains(t));
        self.active_projects.retain(|p| all_projects.contains(p));
    }

    fn start_edit(&mut self, date: NaiveDate, filtered_idx: usize) {
        let Some(entry_index) = self
            .drill_in_rows(date)
            .get(filtered_idx)
            .map(|row| row.entry_index)
        else {
            return;
        };
        let field = EditField::Start;
        let value = self
            .file
            .days
            .get(&date)
            .and_then(|entries| entries.get(entry_index))
            .map(|entry| field.read(entry))
            .unwrap_or_default();
        self.edit = Some(EditState {
            date,
            entry_index,
            field,
            input: value.into(),
        });
    }

    fn cancel_edit(&mut self) {
        self.edit = None;
        self.maybe_retry_auto_reload();
    }

    fn commit_edit_field(&mut self, advance: bool) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        let value = edit.input.value().to_string();
        let apply_result = self
            .file
            .days
            .get_mut(&edit.date)
            .and_then(|entries| entries.get_mut(edit.entry_index))
            .map(|entry| edit.field.apply(entry, &value));

        match apply_result {
            Some(Ok(())) => {
                self.dirty = true;
                self.quit_pending = false;
                self.status_message = None;
                self.refresh_metadata();
                self.recompute();
                if advance {
                    let field = edit.field.next();
                    let next_value = self
                        .file
                        .days
                        .get(&edit.date)
                        .and_then(|entries| entries.get(edit.entry_index))
                        .map(|entry| field.read(entry))
                        .unwrap_or_default();
                    self.edit = Some(EditState {
                        date: edit.date,
                        entry_index: edit.entry_index,
                        field,
                        input: next_value.into(),
                    });
                }
            }
            Some(Err(err)) => {
                self.status_message = Some(err);
                self.edit = Some(edit);
            }
            None => {
                self.status_message = Some("Entry not found".to_string());
            }
        }
        if self.edit.is_none() {
            self.maybe_retry_auto_reload();
        }
    }

    /// Like `commit_edit_field` but moves to the previous field on success.
    fn commit_edit_field_prev(&mut self) {
        let Some(edit) = self.edit.take() else {
            return;
        };
        let value = edit.input.value().to_string();
        let apply_result = self
            .file
            .days
            .get_mut(&edit.date)
            .and_then(|entries| entries.get_mut(edit.entry_index))
            .map(|entry| edit.field.apply(entry, &value));

        match apply_result {
            Some(Ok(())) => {
                self.dirty = true;
                self.quit_pending = false;
                self.status_message = None;
                self.refresh_metadata();
                self.recompute();
                let field = edit.field.prev();
                let prev_value = self
                    .file
                    .days
                    .get(&edit.date)
                    .and_then(|entries| entries.get(edit.entry_index))
                    .map(|entry| field.read(entry))
                    .unwrap_or_default();
                self.edit = Some(EditState {
                    date: edit.date,
                    entry_index: edit.entry_index,
                    field,
                    input: prev_value.into(),
                });
            }
            Some(Err(err)) => {
                self.status_message = Some(err);
                self.edit = Some(edit);
            }
            None => {
                self.status_message = Some("Entry not found".to_string());
            }
        }
    }

    fn save(&mut self) -> io::Result<()> {
        save_timesheet(&self.path, &self.file)?;
        self.dirty = false;
        self.quit_pending = false;
        self.watch.note_write(&self.path);
        Ok(())
    }

    fn add_entry(&mut self, date: NaiveDate) {
        let entries = self.file.days.entry(date).or_default();
        entries.push(TimeEntry {
            project: String::new(),
            account: String::new(),
            start: "09:00".to_string(),
            end_time: "17:00".to_string(),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        });
        self.dirty = true;
        self.quit_pending = false;
        self.refresh_metadata();
        self.recompute();
        let count = self.drill_in_rows(date).len();
        if count > 0 {
            self.table_state.select(Some(count - 1));
        }
    }

    fn delete_selected_entry(&mut self, date: NaiveDate, filtered_idx: usize) {
        let Some(entry_index) = self
            .drill_in_rows(date)
            .get(filtered_idx)
            .map(|row| row.entry_index)
        else {
            return;
        };
        let Some(entries) = self.file.days.get_mut(&date) else {
            return;
        };
        if entry_index >= entries.len() {
            return;
        }
        entries.remove(entry_index);
        if entries.is_empty() {
            self.file.days.remove(&date);
            self.view = TableView::Collapsed;
            self.edit = None;
        }
        self.dirty = true;
        self.quit_pending = false;
        self.refresh_metadata();
        self.recompute();
        self.clamp_selections();
    }

    fn reload(&mut self) -> io::Result<()> {
        let ctx = self.snapshot_reload_context();
        let contents = std::fs::read_to_string(&self.path)?;
        let file: TimesheetFile = serde_saphyr::from_str(&contents)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
        self.file = file;

        let mut all_tags = BTreeSet::new();
        let mut all_projects = BTreeSet::new();
        for entries in self.file.days.values() {
            for entry in entries {
                for tag in &entry.tags {
                    all_tags.insert(tag.clone());
                }
                all_projects.insert(entry.project.clone());
            }
        }
        self.all_tags = all_tags.iter().cloned().collect();
        self.all_projects = all_projects.iter().cloned().collect();

        self.edit = None;
        self.dirty = false;
        self.quit_pending = false;
        self.restore_reload_context(ctx);
        self.watch.note_write(&self.path);
        Ok(())
    }

    fn try_auto_reload(&mut self) {
        if self.edit.is_some() {
            return;
        }
        if self.dirty {
            self.status_message = Some(
                "Disk changed — save (s) or discard (q) before reload".to_string(),
            );
            return;
        }
        match self.reload() {
            Ok(()) => self.status_message = Some("Reloaded from disk".to_string()),
            Err(e) => self.status_message = Some(format!("Reload failed: {e}")),
        }
    }

    fn maybe_retry_auto_reload(&mut self) {
        if self.watch.has_unacknowledged_change() && self.edit.is_none() && !self.dirty {
            self.try_auto_reload();
        }
    }

    fn toggle_watch(&mut self) {
        let enabled = !self.watch.enabled();
        self.watch.set_enabled(enabled);
        self.status_message = Some(if enabled {
            "Watch on".to_string()
        } else {
            "Watch off".to_string()
        });
    }

    fn snapshot_reload_context(&self) -> ReloadContext {
        let (selected_date, selected_entry_index) = match &self.view {
            TableView::DrillIn(date) => {
                let entry_index = self
                    .table_state
                    .selected()
                    .and_then(|sel| self.drill_in_entry_index(*date, sel));
                (Some(*date), entry_index)
            }
            TableView::Collapsed => {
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
            view: self.view.clone(),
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

        self.view = match ctx.view {
            TableView::DrillIn(date) if self.file.days.contains_key(&date) => {
                TableView::DrillIn(date)
            }
            _ => TableView::Collapsed,
        };

        self.recompute();
        self.restore_selection(ctx.selected_date, ctx.selected_entry_index);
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

        match self.view {
            TableView::DrillIn(drill_date) => {
                if let Some(entry_index) = selected_entry_index {
                    for (sel, row) in self
                        .filtered_rows
                        .iter()
                        .filter(|row| row.date == drill_date)
                        .enumerate()
                    {
                        if row.entry_index == entry_index {
                            self.table_state.select(Some(sel));
                            return;
                        }
                    }
                }
                if self.drill_in_rows(drill_date).is_empty() {
                    self.table_state.select(None);
                } else {
                    self.table_state.select(Some(0));
                }
            }
            TableView::Collapsed => self.restore_collapsed_selection(date, selected_entry_index),
        }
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
            if let DisplayRow::Day(si) = display_row {
                if self.day_summaries[*si].date == date {
                    self.collapsed_table_state.select(Some(sel));
                    return;
                }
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
        match &self.view {
            TableView::DrillIn(date) => {
                let sel = self.table_state.selected()?;
                let entry_index = self.drill_in_entry_index(*date, sel)?;
                Some((*date, entry_index))
            }
            TableView::Collapsed => {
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
        }
    }

    fn open_external_editor(&mut self, terminal: &mut DefaultTerminal) {
        let line = self.selected_entry_line();
        ratatui::restore();
        // Let the terminal fully leave the alternate screen before launching a GUI editor.
        std::thread::sleep(std::time::Duration::from_millis(250));
        let result = editor::spawn_editor(&self.path, line);
        std::thread::sleep(std::time::Duration::from_millis(100));
        *terminal = ratatui::init();

        match result {
            Ok(()) => match self.reload() {
                Ok(()) => self.status_message = Some("Reloaded from disk".to_string()),
                Err(e) => self.status_message = Some(format!("Reload failed: {e}")),
            },
            Err(e) => self.status_message = Some(format!("Editor failed: {e}")),
        }
    }
}

// ---------------------------------------------------------------------------
// Entry point & event loop
// ---------------------------------------------------------------------------

pub fn run(file: TimesheetFile, path: PathBuf, watch: bool) -> io::Result<()> {
    let mut terminal = ratatui::init();
    let result = run_loop(&mut terminal, App::new(file, path, watch));
    ratatui::restore();
    result
}

fn handle_edit_key(app: &mut App, key: &event::KeyEvent, event: &Event) {
    match key.code {
        KeyCode::Esc => app.cancel_edit(),
        KeyCode::Enter => app.commit_edit_field(false),
        KeyCode::Tab => {
            if key.modifiers.contains(KeyModifiers::SHIFT) {
                app.commit_edit_field_prev();
            } else {
                app.commit_edit_field(true);
            }
        }
        KeyCode::BackTab => {
            app.commit_edit_field_prev();
        }
        _ => {
            if let Some(edit) = &mut app.edit {
                edit.input.handle_event(event);
            }
        }
    }
}

fn run_loop(terminal: &mut DefaultTerminal, mut app: App) -> io::Result<()> {
    const POLL_MS: u64 = 200;

    loop {
        terminal.draw(|f| draw(f, &mut app))?;

        if event::poll(Duration::from_millis(POLL_MS))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press {
                    continue;
                }

                if app.edit.is_some() {
                    handle_edit_key(&mut app, &key, &Event::Key(key));
                    continue;
                }

                // `q` and Ctrl-C always quit (with unsaved-changes guard)
                if key.code == KeyCode::Char('q')
                    || (key.code == KeyCode::Char('c')
                        && key.modifiers.contains(KeyModifiers::CONTROL))
                {
                    if app.dirty && !app.quit_pending {
                        app.quit_pending = true;
                        app.status_message =
                            Some("Unsaved changes — press q again to quit".to_string());
                        continue;
                    }
                    return Ok(());
                }

                match key.code {
                KeyCode::Esc => match &app.view {
                    TableView::DrillIn(_) => {
                        app.view = TableView::Collapsed;
                    }
                    TableView::Collapsed => return Ok(()),
                },

                KeyCode::Backspace => {
                    if matches!(app.view, TableView::DrillIn(_)) {
                        app.view = TableView::Collapsed;
                    }
                }

                KeyCode::Tab | KeyCode::BackTab => {
                    app.focus = match app.focus {
                        Panel::Filters => Panel::Entries,
                        Panel::Entries => Panel::Filters,
                    };
                }

                KeyCode::Up | KeyCode::Char('k') => match app.focus {
                    Panel::Entries => {
                        let state = match &app.view {
                            TableView::Collapsed => &mut app.collapsed_table_state,
                            TableView::DrillIn(_) => &mut app.table_state,
                        };
                        if let Some(sel) = state.selected() {
                            if sel > 0 {
                                state.select(Some(sel - 1));
                            }
                        }
                    }
                    Panel::Filters => {
                        if app.filter_cursor > 0 {
                            app.filter_cursor -= 1;
                        }
                    }
                },

                KeyCode::Down | KeyCode::Char('j') => match app.focus {
                    Panel::Entries => match &app.view {
                        TableView::Collapsed => {
                            if let Some(sel) = app.collapsed_table_state.selected() {
                                if sel + 1 < app.collapsed_row_count() {
                                    app.collapsed_table_state.select(Some(sel + 1));
                                }
                            }
                        }
                        TableView::DrillIn(date) => {
                            let count = app.drill_in_rows(*date).len();
                            if let Some(sel) = app.table_state.selected() {
                                if sel + 1 < count {
                                    app.table_state.select(Some(sel + 1));
                                }
                            }
                        }
                    },
                    Panel::Filters => {
                        let max = app.selectable_indices().len();
                        if app.filter_cursor + 1 < max {
                            app.filter_cursor += 1;
                        }
                    }
                },

                KeyCode::Enter => match app.focus {
                    Panel::Filters => app.toggle_current_filter(),
                    Panel::Entries => match &app.view {
                        TableView::Collapsed => {
                            if let Some(date) = app.selected_day() {
                                app.view = TableView::DrillIn(date);
                                app.table_state.select(Some(0));
                            }
                        }
                        TableView::DrillIn(date) => {
                            if let Some(sel) = app.table_state.selected() {
                                app.start_edit(*date, sel);
                            }
                        }
                    },
                },

                KeyCode::Char(' ') => match app.focus {
                    Panel::Filters => app.toggle_current_filter(),
                    Panel::Entries => {
                        if matches!(app.view, TableView::Collapsed) {
                            if let Some(date) = app.selected_day() {
                                if app.expanded_days.contains(&date) {
                                    app.expanded_days.remove(&date);
                                } else {
                                    app.expanded_days.insert(date);
                                }
                                app.rebuild_display_rows();
                                app.clamp_selections();
                            }
                        }
                    }
                },

                KeyCode::Char('a') => {
                    app.date_filter = DateFilter::All;
                    app.recompute();
                }
                KeyCode::Char('w') => {
                    app.date_filter = DateFilter::ThisWeek;
                    app.recompute();
                }
                KeyCode::Char('d') => {
                    app.date_filter = DateFilter::Today;
                    app.recompute();
                }

                KeyCode::Char('e') => {
                    if app.focus == Panel::Entries {
                        if app.dirty {
                            app.status_message =
                                Some("Unsaved changes — save first (s) or quit without saving (q)".to_string());
                        } else {
                            app.open_external_editor(terminal);
                        }
                    }
                }

                KeyCode::Char('s') => {
                    match app.save() {
                        Ok(()) => app.status_message = Some("Saved".to_string()),
                        Err(e) => app.status_message = Some(format!("Save failed: {e}")),
                    }
                }

                KeyCode::Char('n') => {
                    if app.focus == Panel::Entries {
                        if let TableView::DrillIn(date) = app.view {
                            app.add_entry(date);
                        }
                    }
                }

                KeyCode::Char('x') => {
                    if app.focus == Panel::Entries {
                        if let TableView::DrillIn(date) = app.view {
                            if let Some(sel) = app.table_state.selected() {
                                app.delete_selected_entry(date, sel);
                            }
                        }
                    }
                }

                KeyCode::Char('W') => {
                    app.toggle_watch();
                }

                _ => {}
            }
            }
        }

        if app.watch.enabled() {
            if let WatchEvent::Changed = app.watch.poll(&app.path) {
                app.try_auto_reload();
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let outer = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(area);
    let main = Layout::horizontal([Constraint::Length(22), Constraint::Min(1)]).split(outer[0]);

    draw_filters(f, app, main[0]);
    draw_right(f, app, main[1]);
    draw_summary(f, app, outer[1]);
}

fn draw_filters(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Filters ")
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Filters {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let items = app.build_filter_items();
    let selectable = app.selectable_indices();

    let list_items: Vec<ListItem> = items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let is_cursor = app.focus == Panel::Filters
                && selectable.get(app.filter_cursor).copied() == Some(i);
            let style = if is_cursor {
                Style::default().bg(Color::DarkGray).fg(Color::White)
            } else if item.label.starts_with(' ')
                && !item.label.starts_with("  ")
                && !item.label.is_empty()
            {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(item.label.clone())).style(style)
        })
        .collect();

    let list = List::new(list_items).block(block);
    f.render_widget(list, area);
}

fn draw_right(f: &mut Frame, app: &mut App, area: Rect) {
    let has_notes = !app.file.notes.is_empty();
    let notes_height = if has_notes {
        (app.file.notes.len() as u16 + 2).min(8)
    } else {
        0
    };

    let chunks =
        Layout::vertical([Constraint::Min(1), Constraint::Length(notes_height)]).split(area);

    match &app.view {
        TableView::Collapsed => draw_collapsed_table(f, app, chunks[0]),
        TableView::DrillIn(date) => draw_drill_in_table(f, app, *date, chunks[0]),
    }
    if app.edit.is_some() {
        draw_edit_overlay(f, app, chunks[0]);
    }
    if has_notes {
        draw_notes(f, app, chunks[1]);
    }
}

fn draw_collapsed_table(f: &mut Frame, app: &mut App, area: Rect) {
    let block = Block::default()
        .title(" Days ")
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Entries {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let header = Row::new(vec![
        Cell::from(""),
        Cell::from("Date"),
        Cell::from("Entries"),
        Cell::from("Total"),
        Cell::from("Billable"),
        Cell::from("Non-bill."),
        Cell::from("Projects"),
    ])
    .style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )
    .bottom_margin(1);

    let rows: Vec<Row> = app
        .display_rows
        .iter()
        .map(|dr| match dr {
            DisplayRow::Day(si) => {
                let s = &app.day_summaries[*si];
                let expanded = app.expanded_days.contains(&s.date);
                let marker = if expanded { "▼" } else { "▶" };
                let non_bill = s.total_minutes - s.billable_minutes;
                Row::new(vec![
                    Cell::from(marker),
                    Cell::from(s.date.format("%a %d.%m").to_string()),
                    Cell::from(format!("{}", s.entry_count)),
                    Cell::from(format_hm(s.total_minutes)),
                    Cell::from(format_hm(s.billable_minutes))
                        .style(Style::default().fg(Color::Green)),
                    Cell::from(format_hm(non_bill)).style(Style::default().fg(Color::Red)),
                    Cell::from(s.projects.clone()),
                ])
                .style(Style::default().add_modifier(Modifier::BOLD))
            }
            DisplayRow::Entry(ri) => {
                let row = &app.filtered_rows[*ri];
                let bill = if row.billable { "✓" } else { "✗" };
                let bill_style = if row.billable {
                    Style::default().fg(Color::Green)
                } else {
                    Style::default().fg(Color::Red)
                };
                Row::new(vec![
                    Cell::from(""),
                    Cell::from(format!("  {} – {}", row.start, row.end_time)),
                    Cell::from(format_hm(row.net_minutes)),
                    Cell::from(bill).style(bill_style),
                    Cell::from(row.project.clone()),
                    Cell::from(row.account.clone()),
                    Cell::from(row.description.clone()),
                ])
                .style(Style::default().fg(Color::White))
            }
        })
        .collect();

    let widths = [
        Constraint::Length(1),
        Constraint::Length(12),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Length(9),
        Constraint::Min(10),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    f.render_stateful_widget(table, area, &mut app.collapsed_table_state);
}

fn draw_drill_in_table(f: &mut Frame, app: &mut App, date: NaiveDate, area: Rect) {
    let title = format!(" Entries — {} ", date.format("%A, %d.%m.%Y"));
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(if app.focus == Panel::Entries {
            Style::default().fg(Color::Cyan)
        } else {
            Style::default().fg(Color::DarkGray)
        });

    let header = Row::new(vec![
        Cell::from("Start"),
        Cell::from("End"),
        Cell::from("Net"),
        Cell::from("$"),
        Cell::from("Project"),
        Cell::from("Account"),
        Cell::from("Description"),
    ])
    .style(
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD),
    )
    .bottom_margin(1);

    let rows: Vec<Row> = app
        .filtered_rows
        .iter()
        .filter(|r| r.date == date)
        .map(|row| {
            let bill = if row.billable { "✓" } else { "✗" };
            let bill_style = if row.billable {
                Style::default().fg(Color::Green)
            } else {
                Style::default().fg(Color::Red)
            };
            Row::new(vec![
                Cell::from(row.start.clone()),
                Cell::from(row.end_time.clone()),
                Cell::from(format_hm(row.net_minutes)),
                Cell::from(bill).style(bill_style),
                Cell::from(row.project.clone()),
                Cell::from(row.account.clone()),
                Cell::from(row.description.clone()),
            ])
        })
        .collect();

    let widths = [
        Constraint::Length(5),
        Constraint::Length(5),
        Constraint::Length(9),
        Constraint::Length(1),
        Constraint::Length(14),
        Constraint::Length(16),
        Constraint::Min(10),
    ];

    let table = Table::new(rows, widths)
        .header(header)
        .block(block)
        .row_highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ");

    f.render_stateful_widget(table, area, &mut app.table_state);
}

fn draw_edit_overlay(f: &mut Frame, app: &App, area: Rect) {
    let Some(edit) = &app.edit else {
        return;
    };

    let overlay_area = Layout::vertical([Constraint::Min(1), Constraint::Length(3)]).split(area)[1];
    let block = Block::default()
        .title(format!(" Edit: {} ", edit.field.label()))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow));

    let width = overlay_area.width.saturating_sub(3) as usize;
    let scroll = edit.input.visual_scroll(width);
    let paragraph = Paragraph::new(edit.input.value())
        .style(Style::default().fg(Color::White))
        .scroll((0, scroll as u16))
        .block(block);
    f.render_widget(paragraph, overlay_area);

    let x = edit.input.visual_cursor().max(scroll) - scroll + 1;
    f.set_cursor_position((overlay_area.x + x as u16, overlay_area.y + 1));
}

fn draw_notes(f: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .title(" Notes ")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::DarkGray));

    let items: Vec<ListItem> = app
        .file
        .notes
        .iter()
        .map(|note| match note {
            Note::Text(s) => ListItem::new(format!("  • {s}")),
            Note::Todo { text, done } => {
                let marker = if *done { "☑" } else { "☐" };
                let style = if *done {
                    Style::default().fg(Color::DarkGray)
                } else {
                    Style::default()
                };
                ListItem::new(format!("  {marker} {text}")).style(style)
            }
        })
        .collect();

    let list = List::new(items).block(block);
    f.render_widget(list, area);
}

fn draw_summary(f: &mut Frame, app: &App, area: Rect) {
    let (total, billable, non_billable) = app.summary();

    let hints = if app.edit.is_some() {
        "Esc:Cancel  Enter:Save  Tab:Next field  Shift+Tab:Prev"
    } else {
        match &app.view {
            TableView::Collapsed => {
                "q:Quit  Tab:Focus  ↑↓:Nav  Space:Expand  Enter:Detail  e:Edit  a/w/d:Date  W:Watch"
            }
            TableView::DrillIn(_) => {
                "q:Quit  Esc:Back  ↑↓:Nav  Enter:Edit  n:New  x:Delete  s:Save  e:Ext  W:Watch"
            }
        }
    };

    let mut spans = vec![
        Span::raw(if app.dirty { " *" } else { "  " }),
    ];
    if app.watch.enabled() {
        spans.push(Span::styled("W● ", Style::default().fg(Color::DarkGray)));
    }
    spans.extend([
        Span::raw(" Total: "),
        Span::styled(
            format_hm(total),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("  │  Billable: "),
        Span::styled(format_hm(billable), Style::default().fg(Color::Green)),
        Span::raw("  │  Non-billable: "),
        Span::styled(format_hm(non_billable), Style::default().fg(Color::Red)),
        Span::raw("  │  "),
        Span::styled(
            format!("{} entries", app.filtered_rows.len()),
            Style::default().fg(Color::DarkGray),
        ),
        Span::raw("  │  "),
        Span::styled(hints, Style::default().fg(Color::DarkGray)),
    ]);

    if let Some(message) = &app.status_message {
        spans.push(Span::raw("  │  "));
        spans.push(Span::styled(message.clone(), Style::default().fg(Color::Yellow)));
    }

    let text = Line::from(spans);
    let bar = Paragraph::new(text).style(Style::default().bg(Color::Black));
    f.render_widget(bar, area);
}
