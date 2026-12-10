//! The window's state and behaviour: the open [`Session`], the [`View`] it
//! last computed, what the user is doing (selection, entry form, delete
//! confirmation) and the [`Action`]s that change them.
//!
//! Drawing code only reads this state and returns `Action`s; [`DesktopApp::apply`]
//! runs them afterwards against the session. Every rule (what a filter click
//! means, how an entry is saved) stays in `rtime-core`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{Local, NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

use rtime_core::config::{FavoritesSource, config_path};
use rtime_core::filter::{BillableFilter, DateFilter, Facet};
use rtime_core::model::{EntryId, TimeEntry, TimesheetFile};
use rtime_core::session::{Clock, EntryRef, Session, SessionResult, View};

use crate::form::{EntryForm, FormMode, FormOutcome};

/// How often the file is checked for external changes and the live entry saved.
pub const POLL_INTERVAL: Duration = Duration::from_millis(500);
/// How often the view is rebuilt while an entry runs (its row grows with the clock).
pub const LIVE_REFRESH: Duration = Duration::from_secs(1);
const MAX_MESSAGES: usize = 50;
const FILE_ENV_VAR: &str = "RTIME_FILE";

/// Something the user did; see [`DesktopApp::apply`].
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Show the open-file dialog.
    PickFile,
    Reload,
    SetDateRange(DateFilter),
    /// Select a month or week range and step it back (-1) or forward (1).
    StepPeriod(DateFilter, i32),
    SetBillable(BillableFilter),
    Toggle(Facet, String),
    ShowOnly(Facet, String),
    ShowAll(Facet),
    ResetFilters,
    /// Only this account, back in the day table (the account view's click).
    DrillDownAccount(String),
    EditEntry(EntryRef),
    NewEntry(NaiveDate),
    NewEntryToday,
    /// Ask before deleting.
    AskDelete(EntryRef),
    ConfirmDelete,
    CancelDelete,
    StartLive(EntryRef),
    StopLive,
    SwitchProject,
    Select(Selection),
    ToggleDay(NaiveDate),
    ExpandAll,
    CollapseAll,
    ToggleOrder,
    SetGrouping(bool),
    ClearMessages,
}

/// The selected row. An entry is held by its id, which survives re-sorting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Day(NaiveDate),
    Entry(EntryId),
}

/// [`Selection`] resolved against the current file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selected {
    Day(NaiveDate),
    Entry(EntryRef),
}

/// UI settings kept between runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiState {
    pub group_by_account: bool,
    pub newest_first: bool,
    pub expanded_days: BTreeSet<NaiveDate>,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            group_by_account: false,
            newest_first: true,
            expanded_days: BTreeSet::new(),
        }
    }
}

/// What eframe stores for the next start.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Persisted {
    pub last_file: Option<PathBuf>,
    pub ui: UiState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub at: NaiveTime,
    pub text: String,
    pub error: bool,
}

/// A view and the lookups the table needs, built once per view.
pub struct Shown {
    pub view: View,
    /// Indexes into `view.rows` for each day, in file order (by start time).
    pub rows_by_day: BTreeMap<NaiveDate, Vec<usize>>,
    /// Overlapping entries, as (date, index).
    pub invalid: HashSet<(NaiveDate, usize)>,
    /// The id of each entry by (date, index); the view's rows carry positions only.
    ids: HashMap<(NaiveDate, usize), EntryId>,
    built: Instant,
}

impl Shown {
    fn new(view: View, file: &TimesheetFile) -> Self {
        let mut rows_by_day: BTreeMap<NaiveDate, Vec<usize>> = BTreeMap::new();
        for (i, row) in view.rows.iter().enumerate() {
            rows_by_day.entry(row.date).or_default().push(i);
        }
        let invalid = view.invalid.iter().map(|r| (r.date, r.index)).collect();
        let ids = file
            .days
            .iter()
            .flat_map(|(date, entries)| entries.iter().enumerate().map(|(i, e)| ((*date, i), e.id)))
            .collect();
        Self {
            view,
            rows_by_day,
            invalid,
            ids,
            built: Instant::now(),
        }
    }

    pub fn id_at(&self, at: EntryRef) -> Option<EntryId> {
        self.ids.get(&(at.date, at.index)).copied()
    }

    pub fn is_invalid(&self, date: NaiveDate, index: usize) -> bool {
        self.invalid.contains(&(date, index))
    }

    /// Every filter that hides entries, e.g. `Sep 2026 · billable · ACME`, like
    /// the TUI's badge; `None` when nothing is filtered.
    pub fn filter_summary(&self) -> Option<String> {
        let view = &self.view;
        let mut parts = Vec::new();
        match view.filters.date {
            DateFilter::All => {}
            DateFilter::Month => parts.push(view.labels.month.clone()),
            DateFilter::Week => parts.push(view.filters.week_number_label()),
            DateFilter::Today => parts.push("Today".to_string()),
        }
        match view.filters.billable {
            BillableFilter::All => {}
            BillableFilter::Billable => parts.push("billable".to_string()),
            BillableFilter::NonBillable => parts.push("non-billable".to_string()),
        }
        for section in view.sections.iter().filter(|s| s.restricting) {
            let active: Vec<&str> = section
                .values
                .iter()
                .filter(|v| v.active)
                .map(|v| v.label.as_str())
                .collect();
            parts.push(match active.len() {
                0 => format!("no {}", section.title.to_lowercase()),
                1 | 2 => active.join(", "),
                n => format!("{n}/{} {}", section.values.len(), section.title.to_lowercase()),
            });
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// A row of the day table, in display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayRow {
    /// Index into `view.days`.
    Day(usize),
    /// Index into `view.rows`.
    Entry(usize),
}

/// The day table's rows: each day, followed by its entries when expanded.
pub fn display_rows(shown: &Shown, ui: &UiState) -> Vec<DisplayRow> {
    let days = &shown.view.days;
    let mut order: Vec<usize> = (0..days.len()).collect();
    if ui.newest_first {
        order.reverse();
    }
    let mut rows = Vec::new();
    for i in order {
        rows.push(DisplayRow::Day(i));
        let date = days[i].date;
        if !ui.expanded_days.contains(&date) {
            continue;
        }
        let Some(entries) = shown.rows_by_day.get(&date) else {
            continue;
        };
        if ui.newest_first {
            rows.extend(entries.iter().rev().map(|&r| DisplayRow::Entry(r)));
        } else {
            rows.extend(entries.iter().map(|&r| DisplayRow::Entry(r)));
        }
    }
    rows
}

/// Makes the clock for each session: the local time, or a movable one in tests.
pub type ClockFactory = Box<dyn Fn() -> Clock>;

pub struct DesktopApp {
    pub session: Option<Session>,
    pub shown: Option<Shown>,
    pub ui: UiState,
    pub selection: Option<Selection>,
    /// Scroll the table to the selection on the next frame.
    pub scroll_to_selection: bool,
    pub form: Option<EntryForm>,
    /// The entry waiting for "Delete?" to be confirmed.
    pub confirm_delete: Option<EntryId>,
    pub messages: Vec<Message>,
    /// Someone changed the file while a dialog was open; reload when it closes.
    pub pending_reload: bool,
    last_file: Option<PathBuf>,
    last_poll: Option<Instant>,
    clock: ClockFactory,
    favorites: Option<PathBuf>,
}

impl DesktopApp {
    pub fn new(persisted: Persisted, clock: ClockFactory, favorites: Option<PathBuf>) -> Self {
        Self {
            session: None,
            shown: None,
            ui: persisted.ui,
            selection: None,
            scroll_to_selection: false,
            form: None,
            confirm_delete: None,
            messages: Vec::new(),
            pending_reload: false,
            last_file: persisted.last_file,
            last_poll: None,
            clock,
            favorites,
        }
    }

    /// For eframe: the local clock, favorites from the TUI's config file, and
    /// the file from [`initial_file`].
    pub fn start(persisted: Persisted) -> Self {
        let favorites = config_path(
            std::env::var_os("RTIME_CONFIG"),
            std::env::var_os("XDG_CONFIG_HOME"),
            std::env::var_os("HOME"),
        );
        let initial = initial_file(
            std::env::var_os(FILE_ENV_VAR).map(PathBuf::from),
            std::env::args_os().nth(1).map(PathBuf::from),
            persisted.last_file.clone(),
        );
        let mut app = Self::new(persisted, Box::new(local_clock), favorites);
        if let Some(path) = initial {
            app.open(path);
        }
        app
    }

    pub fn persisted(&self) -> Persisted {
        Persisted {
            last_file: self.last_file.clone(),
            ui: self.ui.clone(),
        }
    }

    pub fn view(&self) -> Option<&View> {
        self.shown.as_ref().map(|s| &s.view)
    }

    /// A dialog is open: the table ignores keys, external changes wait.
    pub fn dialog_open(&self) -> bool {
        self.form.is_some() || self.confirm_delete.is_some()
    }

    pub fn selected(&self) -> Option<Selected> {
        match self.selection? {
            Selection::Day(date) => Some(Selected::Day(date)),
            Selection::Entry(id) => self.session.as_ref()?.find(id).map(Selected::Entry),
        }
    }

    // -- Messages --------------------------------------------------------------

    pub fn push_message(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        // A failing live save retries every minute; one line is enough.
        if self.messages.first().is_some_and(|m| m.text == text) {
            return;
        }
        self.messages.insert(
            0,
            Message {
                at: Local::now().time(),
                text,
                error,
            },
        );
        self.messages.truncate(MAX_MESSAGES);
    }

    fn report<T>(&mut self, result: SessionResult<T>) -> Option<T> {
        result.map_err(|e| self.push_message(e, true)).ok()
    }

    // -- File ------------------------------------------------------------------

    pub fn open(&mut self, path: impl Into<PathBuf>) {
        let path = path.into();
        // Kept as `last_file`: a relative path would point elsewhere when the
        // next start runs in another directory (e.g. from the launcher).
        let path = std::path::absolute(&path).unwrap_or(path);
        match Session::open(&path, (self.clock)()) {
            Ok(mut session) => {
                session.set_favorites(FavoritesSource::new(self.favorites.clone()));
                if let Some(warning) = session.refresh_favorites() {
                    self.push_message(warning, true);
                }
                self.session = Some(session);
                self.last_file = Some(path);
                self.form = None;
                self.confirm_delete = None;
                self.selection = None;
                self.pending_reload = false;
                self.refresh();
            }
            Err(e) => self.push_message(e, true),
        }
    }

    /// Rebuild the view after the session changed.
    pub fn refresh(&mut self) {
        self.shown = self.session.as_ref().map(|s| Shown::new(s.view(), s.file()));
    }

    /// Read the file again. The selection and an open form follow their entries
    /// where the file still has them unchanged; a selected entry that changed
    /// or went away is no longer selected.
    pub fn reload(&mut self) {
        let Some(session) = self.session.as_mut() else {
            return;
        };
        // Reloading gives every entry a new id: remember the selected one by content.
        let selected = match self.selection {
            Some(Selection::Entry(id)) => Some(
                session
                    .find(id)
                    .and_then(|at| Some((at.date, session.entry(at).ok()?.clone()))),
            ),
            _ => None,
        };
        let result = session.reload();
        self.pending_reload = false;
        if self.report(result).is_none() {
            return;
        }
        let session = self.session.as_ref().expect("checked above");
        if let Some(was) = selected {
            self.selection = was.and_then(|(date, was)| {
                let entries = session.file().days.get(&date)?;
                let now = entries.iter().find(|e| same_content(e, &was))?;
                Some(Selection::Entry(now.id))
            });
        }
        if let Some(form) = self.form.as_mut() {
            form.relocate(session);
        }
        self.confirm_delete = self.confirm_delete.filter(|id| session.find(*id).is_some());
        self.refresh();
    }

    /// The file changed on disk: reload now, or once the open dialog closes.
    pub fn on_external_change(&mut self) {
        if self.dialog_open() {
            self.pending_reload = true;
        } else {
            self.reload();
        }
    }

    fn after_dialog(&mut self) {
        if self.pending_reload && !self.dialog_open() {
            self.reload();
        }
    }

    /// Call every frame: checks for external changes, saves the live entry,
    /// and keeps the live row moving. Returns how soon to call it again.
    pub fn poll(&mut self, now: Instant) -> Duration {
        let due = self.last_poll.is_none_or(|last| now.duration_since(last) >= POLL_INTERVAL);
        if due && self.session.is_some() {
            self.last_poll = Some(now);
            if self.session.as_mut().is_some_and(Session::poll_external_change) {
                self.on_external_change();
            }
            let tick = self.session.as_mut().map(Session::tick);
            match tick {
                Some(Ok(true)) => self.refresh(),
                Some(Err(e)) => self.push_message(e, true),
                _ => {}
            }
        }
        let live = self.view().is_some_and(|v| v.live.is_some());
        if live && self.shown.as_ref().is_some_and(|s| s.built.elapsed() >= LIVE_REFRESH) {
            self.refresh();
        }
        if live { LIVE_REFRESH.min(POLL_INTERVAL) } else { POLL_INTERVAL }
    }

    // -- Actions ---------------------------------------------------------------

    pub fn apply(&mut self, action: Action) {
        match action {
            Action::PickFile => {
                let dir = self.last_file.as_deref().and_then(Path::parent);
                let mut dialog = rfd::FileDialog::new().add_filter("YAML timesheet", &["yaml", "yml"]);
                if let Some(dir) = dir {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(path) = dialog.pick_file() {
                    self.open(path);
                }
            }
            Action::Reload => self.reload(),
            Action::SetDateRange(range) => self.filter(|s| s.filters_mut().date = range),
            Action::StepPeriod(range, delta) => self.filter(|s| {
                let filters = s.filters_mut();
                filters.date = range;
                filters.step_period(delta);
            }),
            Action::SetBillable(billable) => self.filter(|s| s.filters_mut().billable = billable),
            Action::Toggle(facet, name) => self.filter(|s| s.filters_mut().toggle(facet, &name)),
            Action::ShowOnly(facet, name) => self.filter(|s| s.filters_mut().show_only(facet, &name)),
            Action::ShowAll(facet) => self.filter(|s| s.show_all(facet)),
            Action::ResetFilters => self.filter(Session::reset_filters),
            Action::DrillDownAccount(name) => {
                self.filter(|s| s.filters_mut().show_only(Facet::Account, &name));
                self.ui.group_by_account = false;
            }
            Action::EditEntry(at) => self.edit_entry(at),
            Action::NewEntry(date) => self.new_entry(date),
            Action::NewEntryToday => {
                if let Some(today) = self.view().map(|v| v.today) {
                    self.new_entry(today);
                }
            }
            Action::AskDelete(at) => {
                let id = self.session.as_ref().and_then(|s| s.entry(at).ok()).map(|e| e.id);
                self.confirm_delete = id;
            }
            Action::ConfirmDelete => {
                if let Some(id) = self.confirm_delete.take() {
                    self.delete(id);
                }
                self.after_dialog();
            }
            Action::CancelDelete => {
                self.confirm_delete = None;
                self.after_dialog();
            }
            Action::StartLive(at) => {
                let Some(session) = self.session.as_mut() else { return };
                let result = session.start_live(at);
                if let Some(at) = self.report(result) {
                    self.select_entry_at(at);
                }
                self.refresh();
            }
            Action::StopLive => {
                let Some(session) = self.session.as_mut() else { return };
                let result = session.stop_live();
                self.report(result);
                self.refresh();
            }
            Action::SwitchProject => {
                let Some(session) = self.session.as_mut() else { return };
                let result = session.switch_project();
                if let Some((date, entry)) = self.report(result) {
                    self.form = Some(EntryForm::new(FormMode::NewLive, date, entry));
                }
                self.refresh();
            }
            Action::Select(selection) => {
                self.selection = Some(selection);
                self.scroll_to_selection = true;
            }
            Action::ToggleDay(date) => {
                if !self.ui.expanded_days.remove(&date) {
                    self.ui.expanded_days.insert(date);
                }
            }
            Action::ExpandAll => {
                if let Some(view) = self.view() {
                    let days = view.days.iter().map(|d| d.date).collect::<Vec<_>>();
                    self.ui.expanded_days.extend(days);
                }
            }
            Action::CollapseAll => self.ui.expanded_days.clear(),
            Action::ToggleOrder => self.ui.newest_first = !self.ui.newest_first,
            Action::SetGrouping(by_account) => self.ui.group_by_account = by_account,
            Action::ClearMessages => self.messages.clear(),
        }
    }

    fn filter(&mut self, change: impl FnOnce(&mut Session)) {
        if let Some(session) = self.session.as_mut() {
            change(session);
            self.refresh();
        }
    }

    fn select_entry_at(&mut self, at: EntryRef) {
        let id = self.session.as_ref().and_then(|s| s.entry(at).ok()).map(|e| e.id);
        if let Some(id) = id {
            self.selection = Some(Selection::Entry(id));
            self.scroll_to_selection = true;
            self.ui.expanded_days.insert(at.date);
        }
    }

    fn edit_entry(&mut self, at: EntryRef) {
        let Some(session) = self.session.as_ref() else { return };
        let result = session.entry(at).cloned();
        let live = session.live() == Some(at);
        if let Some(entry) = self.report(result) {
            let mut form = EntryForm::new(FormMode::Edit { id: entry.id }, at.date, entry);
            form.live = live;
            self.form = Some(form);
        }
    }

    fn new_entry(&mut self, date: NaiveDate) {
        if let Some(session) = self.session.as_ref() {
            self.form = Some(EntryForm::new(FormMode::New, date, session.new_entry(date)));
        }
    }

    fn delete(&mut self, id: EntryId) {
        let Some(session) = self.session.as_mut() else { return };
        let result = match session.find(id) {
            Some(at) => session.delete_entry(at),
            None => Err("This entry is no longer in the file.".to_string()),
        };
        if self.report(result).is_some() && self.selection == Some(Selection::Entry(id)) {
            self.selection = None;
        }
        self.refresh();
    }

    /// What the entry form asked for.
    pub fn apply_form(&mut self, outcome: FormOutcome) {
        match outcome {
            FormOutcome::Cancel => {
                self.form = None;
                self.after_dialog();
            }
            FormOutcome::Save => self.save_form(),
            FormOutcome::Delete => {
                let id = match self.form.as_ref().map(|f| f.mode) {
                    Some(FormMode::Edit { id }) => id,
                    _ => return,
                };
                self.form = None;
                self.delete(id);
                self.after_dialog();
            }
            FormOutcome::Reload => self.reload(),
            FormOutcome::RefreshFavorites => {
                let warning = self.session.as_mut().and_then(Session::refresh_favorites);
                if let Some(warning) = warning {
                    self.push_message(warning, true);
                }
                if let Some(form) = self.form.as_mut() {
                    form.forget_suggestions();
                }
            }
        }
    }

    fn save_form(&mut self) {
        let (Some(session), Some(form)) = (self.session.as_mut(), self.form.as_mut()) else {
            return;
        };
        let (date, entry) = match form.build() {
            Ok(built) => built,
            Err(e) => {
                form.error = Some(e);
                return;
            }
        };
        let id = entry.id;
        let result = match form.mode {
            FormMode::New => session.save_entry(None, date, entry),
            FormMode::Edit { id } => match session.find(id) {
                Some(at) => session.save_entry(Some(at), date, entry),
                None => Err("This entry is no longer in the file.".to_string()),
            },
            FormMode::NewLive => session.save_new_live(date, entry),
        };
        match result {
            Ok(at) => {
                self.form = None;
                self.selection = Some(Selection::Entry(id));
                self.scroll_to_selection = true;
                self.ui.expanded_days.insert(at.date);
                self.refresh();
                let visible = self
                    .shown
                    .as_ref()
                    .is_some_and(|s| s.view.rows.iter().any(|r| r.date == at.date && r.entry_index == at.index));
                if !visible {
                    self.push_message("Saved. The filters hide this entry.", false);
                }
                self.after_dialog();
            }
            Err(e) => form.error = Some(e),
        }
    }
}

fn local_clock() -> Clock {
    Box::new(|| Local::now().naive_local())
}

/// `RTIME_FILE`, else the first argument, else the file opened last time; the
/// first that exists.
pub fn initial_file(env: Option<PathBuf>, arg: Option<PathBuf>, last: Option<PathBuf>) -> Option<PathBuf> {
    [env, arg, last]
        .into_iter()
        .flatten()
        .find(|p| !p.as_os_str().is_empty() && p.is_file())
}

/// Two entries hold the same data (their ids aside).
pub fn same_content(a: &TimeEntry, b: &TimeEntry) -> bool {
    TimeEntry { id: b.id, ..a.clone() } == *b
}
