//! An open timesheet as the app front ends see it.
//!
//! A [`Session`] owns the file, the active [`Filters`] and a [`FileWatch`].
//! Front ends ask it for a [`View`] (rows, totals, warnings, filter names) and
//! change entries through it; every change is saved right away. Entries are
//! addressed by day and position within the day ([`EntryRef`]).
//!
//! The current date and time are parameters, so the session never reads the
//! clock itself and front ends and tests decide what "today" is.
//!
//! The TUI keeps its own state (`App` in the CLI) and does not use this.

use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::edit::{clone_entry_for_new, collect_entry_metadata, default_new_entry, last_entry_on_date};
use crate::filter::{
    account_summaries, day_summaries, flatten, sync_active, AccountSummary, DaySummary, Facet,
    Filters, FlatRow, NO_VALUE,
};
use crate::model::{
    collect_overlap_warnings, save_timesheet, sort_timesheet_by_start, validate_timesheet,
    TimeEntry, TimesheetFile,
};
use crate::watcher::{FileWatch, WatchEvent};

/// Errors are messages meant for the user.
pub type SessionResult<T> = Result<T, String>;

/// An entry by its day and position within that day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntryRef {
    pub date: NaiveDate,
    pub index: usize,
}

/// Every account, project and tag used in the file, sorted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Names {
    pub accounts: Vec<String>,
    pub projects: Vec<String>,
    pub tags: Vec<String>,
}

/// One value of a filter section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FacetValue {
    /// [`NO_VALUE`] for "(no account)" etc.; pass it back unchanged.
    pub name: String,
    pub label: String,
    pub active: bool,
}

/// A filter section (accounts, projects or tags) ready to render.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FacetSection {
    pub facet: Facet,
    pub title: String,
    /// Every name in the file, then [`NO_VALUE`] when some entry lacks one.
    pub values: Vec<FacetValue>,
    /// Some values are switched off.
    pub restricting: bool,
}

/// What the filter controls show besides the [`Filters`] themselves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FilterLabels {
    /// e.g. "Sep 2026"
    pub month: String,
    /// e.g. "KW 38 (14.09.)"
    pub week: String,
}

/// Everything a front end renders.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub path: String,
    pub today: NaiveDate,
    pub filters: Filters,
    /// Entries that pass the filters.
    pub rows: Vec<FlatRow>,
    pub days: Vec<DaySummary>,
    pub accounts: Vec<AccountSummary>,
    /// Entries in the file, filtered or not.
    pub total_entries: usize,
    /// Entries that overlap another one on the same day.
    pub invalid: Vec<EntryRef>,
    pub warnings: Vec<String>,
    /// For pickers in an entry form.
    pub names: Names,
    pub sections: Vec<FacetSection>,
    pub labels: FilterLabels,
}

pub struct Session {
    path: PathBuf,
    file: TimesheetFile,
    filters: Filters,
    names: Names,
    watch: FileWatch,
}

impl Session {
    /// Load `path` with nothing filtered; month and week start at the ones containing `today`.
    pub fn open(path: impl Into<PathBuf>, today: NaiveDate) -> SessionResult<Self> {
        let path = path.into();
        let file = load(&path)?;
        let names = collect_names(&file);
        let filters = Filters::new(today, &names.accounts, &names.projects, &names.tags);
        let watch = FileWatch::new(&path, true);
        Ok(Self { path, file, filters, names, watch })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file(&self) -> &TimesheetFile {
        &self.file
    }

    pub fn filters(&self) -> &Filters {
        &self.filters
    }

    pub fn set_filters(&mut self, filters: Filters) {
        self.filters = filters;
    }

    /// For changes that need no file data (date range, billable, toggling a value).
    pub fn filters_mut(&mut self) -> &mut Filters {
        &mut self.filters
    }

    /// The values a filter list shows for `facet`: every name in the file, plus
    /// [`NO_VALUE`] when some entry lacks one.
    pub fn offered(&self, facet: Facet) -> Vec<String> {
        let mut values = match facet {
            Facet::Account => self.names.accounts.clone(),
            Facet::Project => self.names.projects.clone(),
            Facet::Tag => self.names.tags.clone(),
        };
        if self.file.days.values().flatten().any(|e| facet.lacks_value(e)) {
            values.push(NO_VALUE.to_string());
        }
        values
    }

    /// Show only `name` in `facet`, or everything again; see [`Filters::isolate`].
    pub fn isolate(&mut self, facet: Facet, name: &str) {
        let offered = self.offered(facet);
        self.filters.isolate(facet, name, &offered);
    }

    /// Every value of `facet` again (the "All" choice of a filter section).
    pub fn show_all(&mut self, facet: Facet) {
        let offered = self.offered(facet);
        self.filters.show_all(facet, &offered);
    }

    pub fn reset_filters(&mut self) {
        let Names { accounts, projects, tags } = &self.names;
        self.filters.reset(accounts, projects, tags);
    }

    pub fn view(&self, today: NaiveDate) -> View {
        let rows = flatten(&self.file, &self.filters, today, None);
        let all = || self.file.days.values().flatten();
        View {
            path: self.path.display().to_string(),
            today,
            filters: self.filters.clone(),
            days: day_summaries(&rows),
            accounts: account_summaries(&rows),
            rows,
            total_entries: all().count(),
            invalid: validate_timesheet(&self.file)
                .into_iter()
                .map(|v| EntryRef { date: v.date, index: v.index })
                .collect(),
            warnings: collect_overlap_warnings(&self.file),
            names: self.names.clone(),
            sections: Facet::ALL.into_iter().map(|f| self.section(f)).collect(),
            labels: FilterLabels {
                month: self.filters.month.format("%b %Y").to_string(),
                week: format!(
                    "KW {} ({})",
                    self.filters.week.iso_week().week(),
                    self.filters.week.format("%d.%m.")
                ),
            },
        }
    }

    fn section(&self, facet: Facet) -> FacetSection {
        let offered = self.offered(facet);
        let active = self.filters.active(facet);
        FacetSection {
            facet,
            title: facet.title().to_string(),
            restricting: self.filters.active_count(facet, &offered) < offered.len(),
            values: offered
                .iter()
                .map(|name| FacetValue {
                    name: name.clone(),
                    label: facet.display(name).to_string(),
                    active: active.contains(name),
                })
                .collect(),
        }
    }

    pub fn entry(&self, at: EntryRef) -> SessionResult<&TimeEntry> {
        self.file
            .days
            .get(&at.date)
            .and_then(|entries| entries.get(at.index))
            .ok_or_else(|| format!("No entry {} on {}", at.index + 1, at.date))
    }

    /// Defaults for a new entry on `date`, like `n` in the TUI: a copy of that
    /// day's last entry, else the file's most recent metadata, starting at `now`.
    /// Nothing is saved until [`Session::save_entry`].
    pub fn new_entry(&self, date: NaiveDate, now: NaiveTime) -> TimeEntry {
        match last_entry_on_date(&self.file, date) {
            Some(source) => clone_entry_for_new(&source, now, false),
            None => default_new_entry(&self.file, now),
        }
    }

    /// Create (`at` is `None`) or replace the entry at `at`, storing it on `date`
    /// (which may differ from `at.date` to move it). Saves the file.
    pub fn save_entry(&mut self, at: Option<EntryRef>, date: NaiveDate, entry: TimeEntry) -> SessionResult<()> {
        entry.try_parse_start()?;
        entry.try_parse_end()?;
        if let Some(at) = at {
            self.entry(at)?;
        }
        self.update(|file| {
            if let Some(at) = at {
                remove_entry(file, at);
            }
            file.days.entry(date).or_default().push(entry);
            Ok(())
        })
    }

    /// Remove the entry at `at`, and its day when it was the last one. Saves the file.
    pub fn delete_entry(&mut self, at: EntryRef) -> SessionResult<()> {
        self.entry(at)?;
        self.update(|file| {
            remove_entry(file, at);
            Ok(())
        })
    }

    /// Read the file again, e.g. after [`Session::poll_external_change`]. Keeps the filters.
    pub fn reload(&mut self) -> SessionResult<()> {
        self.file = load(&self.path)?;
        self.refresh_names();
        self.watch.note_write(&self.path);
        Ok(())
    }

    /// Whether someone else changed the file since it was last read or saved.
    /// Reports a change once; call it periodically and [`Session::reload`] on `true`.
    pub fn poll_external_change(&mut self) -> bool {
        self.watch.poll(&self.path) == WatchEvent::Changed
    }

    /// Apply `change` to a copy of the file and save it; the session only
    /// changes when the write succeeded.
    fn update(&mut self, change: impl FnOnce(&mut TimesheetFile) -> SessionResult<()>) -> SessionResult<()> {
        let mut next = self.file.clone();
        change(&mut next)?;
        save_timesheet(&self.path, &mut next)
            .map_err(|e| format!("Could not save '{}': {e}", self.path.display()))?;
        self.file = next;
        self.watch.note_write(&self.path);
        self.refresh_names();
        Ok(())
    }

    /// Pick up names added or removed since the last look; new ones start active.
    fn refresh_names(&mut self) {
        let names = collect_names(&self.file);
        sync_active(&mut self.filters.accounts, &self.names.accounts, &names.accounts);
        sync_active(&mut self.filters.projects, &self.names.projects, &names.projects);
        sync_active(&mut self.filters.tags, &self.names.tags, &names.tags);
        self.names = names;
    }
}

fn load(path: &Path) -> SessionResult<TimesheetFile> {
    let contents = std::fs::read_to_string(path)
        .map_err(|e| format!("Error reading '{}': {e}", path.display()))?;
    let mut file: TimesheetFile = serde_saphyr::from_str(&contents)
        .map_err(|e| format!("Error parsing '{}': {e}", path.display()))?;
    sort_timesheet_by_start(&mut file);
    Ok(file)
}

fn collect_names(file: &TimesheetFile) -> Names {
    let (tags, projects, accounts, _) = collect_entry_metadata(file);
    Names { accounts, projects, tags }
}

fn remove_entry(file: &mut TimesheetFile, at: EntryRef) {
    if let Some(entries) = file.days.get_mut(&at.date) {
        if at.index < entries.len() {
            entries.remove(at.index);
        }
        if entries.is_empty() {
            file.days.remove(&at.date);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../../examples/timesheet.yaml");

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2030, 1, 1).unwrap()
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2030, 2, day).unwrap()
    }

    /// A session on a private copy of the example timesheet.
    fn session(name: &str) -> Session {
        let dir = std::env::temp_dir().join(format!("rtime-session-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("timesheet.yaml");
        std::fs::write(&path, EXAMPLE).unwrap();
        Session::open(path, today()).unwrap()
    }

    fn first_ref(s: &Session) -> EntryRef {
        let date = *s.file.days.keys().next().unwrap();
        EntryRef { date, index: 0 }
    }

    fn on_disk(s: &Session) -> String {
        std::fs::read_to_string(s.path()).unwrap()
    }

    #[test]
    fn view_counts_every_entry_without_filters() {
        let s = session("view");
        let view = s.view(today());
        assert!(view.total_entries > 0);
        assert_eq!(view.rows.len(), view.total_entries);
        assert!(view.invalid.is_empty(), "example has no overlaps");
    }

    #[test]
    fn moving_an_entry_to_another_day_saves_and_survives_reload() {
        let mut s = session("move");
        let at = first_ref(&s);
        let entry = s.entry(at).unwrap().clone();
        let before = s.view(today()).total_entries;

        s.save_entry(Some(at), date(2), entry.clone()).unwrap();
        s.reload().unwrap();

        assert_eq!(s.view(today()).total_entries, before);
        let moved = &s.file.days[&date(2)][0];
        assert_eq!((&moved.project, &moved.start), (&entry.project, &entry.start));
    }

    #[test]
    fn deleting_the_last_entry_of_a_day_drops_the_day() {
        let mut s = session("delete");
        let entry = s.entry(first_ref(&s)).unwrap().clone();
        s.save_entry(None, date(3), entry).unwrap();

        s.delete_entry(EntryRef { date: date(3), index: 0 }).unwrap();
        s.reload().unwrap();

        assert!(!s.file.days.contains_key(&date(3)));
    }

    #[test]
    fn invalid_time_is_rejected_and_nothing_saved() {
        let mut s = session("bad-time");
        let before = on_disk(&s);
        let mut entry = s.new_entry(date(4), NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        entry.start = "25:99".into();

        assert!(s.save_entry(None, date(4), entry).is_err());
        assert!(!s.file.days.contains_key(&date(4)));
        assert_eq!(on_disk(&s), before);
    }

    #[test]
    fn unknown_entry_ref_is_rejected_and_nothing_saved() {
        let mut s = session("unknown-ref");
        let before = on_disk(&s);
        let missing = EntryRef { date: date(5), index: 0 };
        let entry = s.entry(first_ref(&s)).unwrap().clone();

        assert!(s.save_entry(Some(missing), date(6), entry).is_err());
        assert!(s.delete_entry(missing).is_err());
        assert!(!s.file.days.contains_key(&date(6)));
        assert_eq!(on_disk(&s), before);
    }

    #[test]
    fn failed_change_leaves_file_and_session_alone() {
        let mut s = session("fail");
        let before = on_disk(&s);
        let err = s.update(|file| {
            file.days.clear();
            Err("nope".into())
        });
        assert!(err.is_err());
        assert!(!s.file.days.is_empty());
        assert_eq!(on_disk(&s), before);
    }

    #[test]
    fn new_entry_copies_the_last_entry_of_that_day() {
        let s = session("new");
        let day = *s.file.days.keys().next().unwrap();
        let last = s.file.days[&day].last().unwrap();
        let entry = s.new_entry(day, NaiveTime::from_hms_opt(14, 5, 0).unwrap());

        assert_eq!((&entry.account, &entry.project), (&last.account, &last.project));
        assert_eq!(entry.start, "14:00");
    }

    #[test]
    fn new_names_from_a_saved_entry_are_shown() {
        let mut s = session("names");
        let mut entry = s.new_entry(date(7), NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        entry.account = "Brand New Account".into();
        s.save_entry(None, date(7), entry).unwrap();

        let view = s.view(today());
        assert!(view.names.accounts.contains(&"Brand New Account".to_string()));
        assert!(view.filters.accounts.contains("Brand New Account"));
        assert_eq!(view.rows.len(), view.total_entries);
    }

    #[test]
    fn own_saves_are_not_external_changes() {
        let mut s = session("own-save");
        let entry = s.entry(first_ref(&s)).unwrap().clone();
        s.save_entry(None, date(8), entry).unwrap();
        assert!(!s.poll_external_change());
    }

    #[test]
    fn filters_round_trip_through_json() {
        let s = session("json");
        let json = serde_json::to_string(s.filters()).unwrap();
        let back: Filters = serde_json::from_str(&json).unwrap();
        assert_eq!(&back, s.filters());
    }

    #[test]
    fn isolating_and_resetting_go_through_the_offered_values() {
        let mut s = session("isolate");
        let account = s.names.accounts[0].clone();
        s.isolate(Facet::Account, &account);
        let view = s.view(today());
        assert!(view.rows.iter().all(|r| r.account == account));
        assert!(view.rows.len() < view.total_entries);

        s.reset_filters();
        let view = s.view(today());
        assert_eq!(view.rows.len(), view.total_entries);
    }

    #[test]
    fn view_sections_list_every_value_with_labels() {
        let mut s = session("sections");
        let mut entry = s.entry(first_ref(&s)).unwrap().clone();
        entry.account.clear();
        s.save_entry(None, date(9), entry).unwrap();
        s.filters_mut().show_only(Facet::Account, NO_VALUE);

        let view = s.view(today());
        let accounts = &view.sections[0];
        assert_eq!(accounts.facet, Facet::Account);
        assert!(accounts.restricting);
        let none = accounts.values.last().unwrap();
        assert_eq!((none.name.as_str(), none.label.as_str(), none.active), ("", "(no account)", true));
        assert_eq!(accounts.values.iter().filter(|v| v.active).count(), 1);
        assert_eq!(view.labels.month, "Jan 2030");
        assert_eq!(view.labels.week, "KW 1 (31.12.)");

        s.show_all(Facet::Account);
        assert!(!s.view(today()).sections[0].restricting);
    }
}
