//! An open timesheet as the app front ends see it.
//!
//! A [`Session`] owns the file, the active [`Filters`], a [`FileWatch`], the
//! live entry and the description favorites. Front ends ask it for a [`View`]
//! (rows, totals, warnings, filter sections) and change entries through it;
//! every change is saved right away. Entries are addressed by day and position
//! within the day ([`EntryRef`]).
//!
//! The session never reads the system clock: it asks the [`Clock`] it was
//! opened with, so front ends pass the local time and tests a fixed one.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use serde::{Deserialize, Serialize};

use crate::config::FavoritesSource;
use crate::edit::{
    clone_entry_for_new, collect_entry_metadata, default_new_entry, format_hh_mm, last_entry_on_date,
    live_continuation, live_end, resumes_in_place,
};
use crate::filter::{
    account_summaries, day_summaries, flatten, offered, sync_active, totals, AccountSummary,
    DaySummary, Facet, Filters, FlatRow, Totals,
};
use crate::model::{
    collect_overlap_warnings, parse_timesheet, sort_timesheet_by_start, timesheet_yaml,
    validate_timesheet, EntryId, TimeEntry, TimesheetFile,
};
use crate::suggest::{
    collect_description_history, rank_suggestions, visible_suggestions, DescriptionUse, Suggestion,
};
use crate::watcher::{file_mtime, FileWatch, WatchEvent};

/// Errors are messages meant for the user.
pub type SessionResult<T> = Result<T, String>;

/// The current local date and time.
pub type Clock = Box<dyn Fn() -> NaiveDateTime + Send>;

/// While an entry is live, the file is saved this often so it shows the time
/// tracked so far (like the TUI).
pub const LIVE_SAVE_INTERVAL: TimeDelta = TimeDelta::seconds(60);

/// Returned instead of saving when someone else changed the file since the
/// session read or wrote it: saving would silently drop their change.
pub const CHANGED_ON_DISK: &str =
    "The file was changed outside this app. Reload it, then make your change again.";

/// Returned when an entry would be tracked on a day other than today: the
/// next tick would book every hour from its start until now.
const LIVE_ONLY_TODAY: &str =
    "A tracked entry must be on today. To save it on another day, give it an end time.";

/// Returned when a form that still shows the entry as running saves it without
/// an end after tracking ended (stopped, or split at midnight).
const NO_LONGER_TRACKED: &str = "This entry is no longer tracked (stopped, or split at midnight). \
     Enter an end time, or start tracking it again.";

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
    /// [`crate::filter::NO_VALUE`] for "(no account)" etc.; pass it back unchanged.
    pub name: String,
    pub label: String,
    pub active: bool,
}

/// A filter section (accounts, projects or tags) ready to render.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FacetSection {
    pub facet: Facet,
    pub title: String,
    /// Every name in the file, then [`crate::filter::NO_VALUE`] when some entry lacks one.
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
    /// Over all `rows`.
    pub totals: Totals,
    /// Entries in the file, filtered or not.
    pub total_entries: usize,
    /// Entries the filters hide.
    pub hidden: usize,
    /// Entries that overlap another one on the same day.
    pub invalid: Vec<EntryRef>,
    pub warnings: Vec<String>,
    /// For pickers in an entry form.
    pub names: Names,
    pub sections: Vec<FacetSection>,
    pub labels: FilterLabels,
    /// The entry being tracked; its row runs until now.
    pub live: Option<EntryRef>,
    /// Net minutes of the live entry until now, also when the filters hide it.
    pub live_minutes: Option<i64>,
}

pub struct Session {
    path: PathBuf,
    file: TimesheetFile,
    filters: Filters,
    names: Names,
    /// Every description per account, for suggestions; kept with `names`.
    history: Vec<DescriptionUse>,
    watch: FileWatch,
    clock: Clock,
    /// The entry being tracked. In memory it has no end; every save writes
    /// the current time as its end, so the file always holds real times.
    live: Option<EntryId>,
    /// The entry that last stopped being live. A form opened while it ran
    /// still has no end for it; saving that must not take away its end.
    ended: Option<EntryId>,
    last_save: NaiveDateTime,
    /// The file as last read or written; a save first checks it is still there.
    on_disk: String,
    favorites: FavoritesSource,
}

impl Session {
    /// Load `path` with nothing filtered; month and week start at today's.
    pub fn open(path: impl Into<PathBuf>, clock: Clock) -> SessionResult<Self> {
        let path = path.into();
        let (file, on_disk, mtime) = load(&path)?;
        let names = collect_names(&file);
        let history = collect_description_history(&file);
        let now = clock();
        let filters = Filters::new(now.date(), &names.accounts, &names.projects, &names.tags);
        let mut watch = FileWatch::new(&path, true);
        watch.note_mtime(mtime);
        Ok(Self {
            path,
            file,
            filters,
            names,
            history,
            watch,
            clock,
            live: None,
            ended: None,
            last_save: now,
            on_disk,
            favorites: FavoritesSource::default(),
        })
    }

    /// Where description favorites come from (see [`crate::config::config_path`]).
    pub fn set_favorites(&mut self, favorites: FavoritesSource) {
        self.favorites = favorites;
    }

    /// The current time by the session's clock.
    pub fn now(&self) -> NaiveDateTime {
        (self.clock)()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn file(&self) -> &TimesheetFile {
        &self.file
    }

    /// Every account, project and tag used in the file.
    pub fn names(&self) -> &Names {
        &self.names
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
    /// [`crate::filter::NO_VALUE`] when some entry lacks one.
    pub fn offered(&self, facet: Facet) -> Vec<String> {
        let names = match facet {
            Facet::Account => &self.names.accounts,
            Facet::Project => &self.names.projects,
            Facet::Tag => &self.names.tags,
        };
        offered(facet, names, &self.file)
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

    pub fn view(&self) -> View {
        let now = self.now();
        let today = now.date();
        let live = self.live.map(|id| (id, now));
        let rows = flatten(&self.file, &self.filters, today, live);
        let total_entries = self.file.days.values().map(Vec::len).sum::<usize>();
        let live_at = self.live();
        // The same minutes as the live row in `flatten`.
        let live_minutes = live_at.and_then(|at| {
            let entry = self.entry(at).ok()?;
            Some(entry.net_minutes_until(live_end(at.date, now)).unwrap_or(0))
        });
        View {
            path: self.path.display().to_string(),
            today,
            filters: self.filters.clone(),
            days: day_summaries(&rows),
            accounts: account_summaries(&rows),
            totals: totals(&rows),
            hidden: total_entries.saturating_sub(rows.len()),
            rows,
            total_entries,
            invalid: validate_timesheet(&self.file)
                .into_iter()
                .map(|v| EntryRef { date: v.date, index: v.index })
                .collect(),
            warnings: collect_overlap_warnings(&self.file),
            names: self.names.clone(),
            sections: Facet::ALL.into_iter().map(|f| self.section(f)).collect(),
            labels: FilterLabels {
                month: self.filters.month_label(),
                week: self.filters.week_label(),
            },
            live: live_at,
            live_minutes,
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

    /// Where the entry with `id` is now. Ids stay valid while the session
    /// keeps the file; after [`Session::reload`] every entry has a new one, so
    /// an old id finds nothing instead of a different entry.
    pub fn find(&self, id: EntryId) -> Option<EntryRef> {
        locate(&self.file, id)
    }

    pub fn entry(&self, at: EntryRef) -> SessionResult<&TimeEntry> {
        self.file
            .days
            .get(&at.date)
            .and_then(|entries| entries.get(at.index))
            .ok_or_else(|| format!("No entry {} on {}", at.index + 1, at.date))
    }

    /// Defaults for a new entry on `date`, like `n` in the TUI: a copy of that
    /// day's last entry, else the file's most recent metadata, starting now.
    /// Nothing is saved until [`Session::save_entry`].
    pub fn new_entry(&self, date: NaiveDate) -> TimeEntry {
        let now = self.now().time();
        match last_entry_on_date(&self.file, date) {
            Some(source) => clone_entry_for_new(&source, now, false),
            None => default_new_entry(&self.file, now),
        }
    }

    /// Create (`at` is `None`) or replace the entry at `at`, storing it on `date`
    /// (which may differ from `at.date` to move it). Saves the file and returns
    /// where the entry ended up. Replacing the live entry keeps it live unless
    /// the new version has an end; a live entry stays on today.
    ///
    /// Refused without an end for the entry whose tracking ended last: a form
    /// opened while it ran would otherwise take away the end it got since.
    pub fn save_entry(&mut self, at: Option<EntryRef>, date: NaiveDate, entry: TimeEntry) -> SessionResult<EntryRef> {
        entry.try_parse_start()?;
        entry.try_parse_end()?;
        let target = match at {
            Some(at) => Some(self.entry(at)?),
            None => None,
        };
        let replaces_live = target.is_some_and(|t| self.live == Some(t.id));
        let reopens_ended = target.is_some_and(|t| t.end_time.is_some() && self.ended == Some(t.id));
        if entry.end_time.is_none() {
            if reopens_ended {
                return Err(NO_LONGER_TRACKED.to_string());
            }
            if replaces_live && date != self.now().date() {
                return Err(LIVE_ONLY_TODAY.to_string());
            }
        }
        let live = if replaces_live {
            entry.end_time.is_none().then_some(entry.id)
        } else {
            self.live
        };
        let id = entry.id;
        self.commit(live, |file| {
            if let Some(at) = at {
                remove_entry(file, at);
            }
            file.days.entry(date).or_default().push(entry);
            Ok(())
        })?;
        locate(&self.file, id).ok_or_else(|| "Saved entry not found".to_string())
    }

    /// Remove the entry at `at`, and its day when it was the last one. Saves the file.
    pub fn delete_entry(&mut self, at: EntryRef) -> SessionResult<()> {
        self.entry(at)?;
        self.update(|file| {
            remove_entry(file, at);
            Ok(())
        })
    }

    // -- Live tracking ----------------------------------------------------------

    pub fn live(&self) -> Option<EntryRef> {
        self.live.and_then(|id| locate(&self.file, id))
    }

    /// Track the entry at `at` from now on and return where the live entry
    /// is. Today's newest entry continues itself (it loses its end); any other
    /// entry gets a copy for today starting now, so past days never grow (see
    /// [`resumes_in_place`]). A different live entry is stopped first.
    pub fn start_live(&mut self, at: EntryRef) -> SessionResult<EntryRef> {
        let source = self.entry(at)?.clone();
        if self.live == Some(source.id) {
            return Ok(at);
        }
        let now = self.now();
        let previous = self.live.map(|id| (id, live_end_hm(&self.file, id, now)));
        let (live, copy) = if resumes_in_place(&self.file, at.date, at.index, now) {
            (source.id, None)
        } else {
            let copy = clone_entry_for_new(&source, now.time(), true);
            (copy.id, Some(copy))
        };
        self.commit(Some(live), |file| {
            if let Some((prev, end)) = previous {
                set_end(file, prev, Some(end));
            }
            match copy {
                Some(copy) => file.days.entry(now.date()).or_default().push(copy),
                None => set_end(file, live, None),
            }
            Ok(())
        })?;
        locate(&self.file, live).ok_or_else(|| "Live entry not found".to_string())
    }

    /// Save a new entry and track it from now on, in one write (the end of
    /// `p` in the TUI, after [`Session::switch_project`]). A different live
    /// entry is stopped. `date` must be today.
    pub fn save_new_live(&mut self, date: NaiveDate, mut entry: TimeEntry) -> SessionResult<EntryRef> {
        entry.try_parse_start()?;
        if date != self.now().date() {
            return Err(LIVE_ONLY_TODAY.to_string());
        }
        entry.end_time = None;
        let id = entry.id;
        let previous = self.live.map(|prev| (prev, live_end_hm(&self.file, prev, self.now())));
        self.commit(Some(id), |file| {
            if let Some((prev, end)) = previous {
                set_end(file, prev, Some(end));
            }
            file.days.entry(date).or_default().push(entry);
            Ok(())
        })?;
        locate(&self.file, id).ok_or_else(|| "Saved entry not found".to_string())
    }

    /// End the live entry now (at 23:59 if it is on an earlier day).
    pub fn stop_live(&mut self) -> SessionResult<()> {
        let Some(id) = self.live else {
            return Ok(());
        };
        let end = live_end_hm(&self.file, id, self.now());
        self.commit(None, |file| {
            set_end(file, id, Some(end));
            Ok(())
        })
    }

    /// `p` in the TUI: stop the live entry (saved right away) and return a draft
    /// for the next one, on today's date, starting now, with no end, the same
    /// account and tags but no project or description. Save it with
    /// [`Session::save_new_live`].
    pub fn switch_project(&mut self) -> SessionResult<(NaiveDate, TimeEntry)> {
        let now = self.now();
        let today = now.date();
        let source = match self.live() {
            Some(at) => {
                let source = self.entry(at)?.clone();
                self.stop_live()?;
                source
            }
            None => last_entry_on_date(&self.file, today)
                .unwrap_or_else(|| default_new_entry(&self.file, now.time())),
        };
        let mut entry = clone_entry_for_new(&source, now.time(), true);
        entry.project.clear();
        entry.description.clear();
        Ok((today, entry))
    }

    /// Call periodically (e.g. with [`Session::poll_external_change`]): while an
    /// entry is live, saves the file every [`LIVE_SAVE_INTERVAL`]. Returns
    /// whether it saved. A failed save is tried again after the same interval,
    /// not on every call.
    ///
    /// After midnight the live entry is split at once: it ends at 23:59 on its
    /// day and a copy for today, starting 00:00, is tracked from then on
    /// ([`live_continuation`]). After several midnights there is still only
    /// one copy, on today.
    pub fn tick(&mut self) -> SessionResult<bool> {
        let now = self.now();
        let elapsed = now - self.last_save;
        // A clock that went back (end of daylight saving time) saves at once
        // instead of waiting for the old time to come round again; so does
        // the first tick of a new day.
        let due = elapsed < TimeDelta::zero()
            || elapsed >= LIVE_SAVE_INTERVAL
            || self.last_save.date() < now.date();
        let Some(at) = self.live() else {
            return Ok(false);
        };
        if !due {
            return Ok(false);
        }
        let saved = if at.date < now.date() {
            self.split_live_at_midnight(at)
        } else {
            self.update(|_| Ok(()))
        };
        if let Err(e) = saved {
            self.last_save = self.now();
            return Err(e);
        }
        Ok(true)
    }

    /// End the live entry at `at` (on an earlier day) at 23:59 and track a
    /// copy of it on today from 00:00, in one write.
    fn split_live_at_midnight(&mut self, at: EntryRef) -> SessionResult<()> {
        let now = self.now();
        let source = self.entry(at)?.clone();
        let next = live_continuation(&source);
        let next_id = next.id;
        let end = format_hh_mm(live_end(at.date, now));
        self.commit(Some(next_id), |file| {
            set_end(file, source.id, Some(end));
            file.days.entry(now.date()).or_default().push(next);
            Ok(())
        })
    }

    /// Save the file as it is now (the live entry ending now), e.g. when the
    /// user asks for it. Refused like any save when someone else changed it.
    pub fn save(&mut self) -> SessionResult<()> {
        self.update(|_| Ok(()))
    }

    // -- Description suggestions ---------------------------------------------------

    /// Re-read the favorites file, so edits apply without a restart. Returns a
    /// message when it is broken (once per error).
    pub fn refresh_favorites(&mut self) -> Option<String> {
        self.favorites.refresh()
    }

    /// Descriptions to offer for an entry on `account`, best first: favorites,
    /// then this account's recent ones; with a `query`, every match on any
    /// account. Same ranking as the TUI's description picker.
    pub fn suggestions(&self, account: &str, query: &str) -> Vec<Suggestion> {
        let favorites = self.favorites.favorites().for_account(account);
        let ranked = rank_suggestions(&self.history, &favorites, account);
        visible_suggestions(&ranked, query)
            .into_iter()
            .map(|i| ranked[i].clone())
            .collect()
    }

    /// Every description known for an entry on `account`, ranked as in
    /// [`Session::suggestions`], for a picker that filters as the user types.
    pub fn ranked_suggestions(&self, account: &str) -> Vec<Suggestion> {
        let favorites = self.favorites.favorites().for_account(account);
        rank_suggestions(&self.history, &favorites, account)
    }

    // -- File ------------------------------------------------------------------------

    /// Read the file again, e.g. after [`Session::poll_external_change`]. Keeps
    /// the filters, and live tracking unless the live entry was deleted or
    /// moved to another day (see [`find_live_after_reload`]): changes to it,
    /// such as a corrected start, are taken over. Its end stays the session's
    /// while it runs, so whatever end the file gives it (an editor often saves
    /// a buffer a few live saves old) is replaced by the next save.
    pub fn reload(&mut self) -> SessionResult<()> {
        let live = self.live.and_then(|id| {
            let at = locate(&self.file, id)?;
            Some((at.date, self.entry(at).ok()?.clone()))
        });
        let (mut file, on_disk, mtime) = load(&self.path)?;
        self.live = live.and_then(|(date, was)| {
            let entries = file.days.get_mut(&date)?;
            let index = find_live_after_reload(self.file.days.get(&date)?, entries, &was)?;
            let entry = &mut entries[index];
            entry.end_time = None;
            Some(entry.id)
        });
        // Every entry has a new id now.
        self.ended = None;
        self.file = file;
        self.on_disk = on_disk;
        self.refresh_names();
        self.watch.note_mtime(mtime);
        Ok(())
    }

    /// Whether someone else changed the file since it was last read or saved.
    /// Reports a change once; call it periodically and [`Session::reload`] on `true`.
    pub fn poll_external_change(&mut self) -> bool {
        self.watch.poll(&self.path) == WatchEvent::Changed
    }

    fn update(&mut self, change: impl FnOnce(&mut TimesheetFile) -> SessionResult<()>) -> SessionResult<()> {
        self.commit(self.live, change)
    }

    /// Apply `change` to a copy of the file and save it with `live` as the live
    /// entry; the session only changes when the write succeeded. On disk the
    /// live entry ends now; in memory it stays open.
    fn commit(
        &mut self,
        live: Option<EntryId>,
        change: impl FnOnce(&mut TimesheetFile) -> SessionResult<()>,
    ) -> SessionResult<()> {
        let mut next = self.file.clone();
        change(&mut next)?;
        let live = live.filter(|id| locate(&next, *id).is_some());
        let live_end = live.map(|id| live_end_hm(&next, id, self.now()));
        let mut for_disk = next.clone();
        if let Some(id) = live {
            set_end(&mut for_disk, id, live_end.clone());
        }
        let save_error = |e: std::io::Error| format!("Could not save '{}': {e}", self.path.display());
        let yaml = timesheet_yaml(&mut for_disk).map_err(save_error)?;
        // Read right before writing, so a change made in the meantime (the TUI,
        // an editor, a sync client) is never overwritten.
        let current = std::fs::read_to_string(&self.path)
            .map_err(|e| format!("Error reading '{}': {e}", self.path.display()))?;
        if current != self.on_disk {
            // Make sure the change gets reported, even if the watcher took
            // its mtime for one of ours, so the front end reloads.
            self.watch.forget();
            return Err(CHANGED_ON_DISK.to_string());
        }
        std::fs::write(&self.path, &yaml).map_err(save_error)?;
        self.watch.note_own_write(&self.path, &yaml);
        sort_timesheet_by_start(&mut next);
        self.file = next;
        self.on_disk = yaml;
        if let Some(previous) = self.live.filter(|previous| live != Some(*previous)) {
            self.ended = Some(previous);
        }
        self.live = live;
        self.last_save = self.now();
        self.refresh_names();
        Ok(())
    }

    /// Pick up names added or removed since the last look (new ones start
    /// active) and the description history.
    fn refresh_names(&mut self) {
        self.history = collect_description_history(&self.file);
        let names = collect_names(&self.file);
        sync_active(&mut self.filters.accounts, &self.names.accounts, &names.accounts);
        sync_active(&mut self.filters.projects, &self.names.projects, &names.projects);
        sync_active(&mut self.filters.tags, &self.names.tags, &names.tags);
        self.names = names;
    }
}

/// The parsed file, its contents as read and its mtime from before the read
/// (a write after it then shows as a newer mtime).
fn load(path: &Path) -> SessionResult<(TimesheetFile, String, SystemTime)> {
    let mtime = file_mtime(path);
    let contents = std::fs::read_to_string(path)
        .map_err(|e| format!("Error reading '{}': {e}", path.display()))?;
    let mut file = parse_timesheet(&contents)
        .map_err(|e| format!("Error parsing '{}': {e}", path.display()))?;
    sort_timesheet_by_start(&mut file);
    Ok((file, contents, mtime))
}

fn collect_names(file: &TimesheetFile) -> Names {
    let (tags, projects, accounts, _) = collect_entry_metadata(file);
    Names { accounts, projects, tags }
}

/// The fields that say what an entry is, compared to recognize it after a
/// reload (the id is new, the end of a live entry is the session's).
fn same_fields(a: &TimeEntry, b: &TimeEntry) -> usize {
    [
        a.start == b.start,
        a.project == b.project,
        a.account == b.account,
        a.description == b.description,
        a.tags == b.tags,
        a.billable == b.billable,
        a.break_mins == b.break_mins,
    ]
    .into_iter()
    .filter(|&same| same)
    .count()
}

/// Which of the reloaded `entries` of the live entry's day is the live entry
/// `was`, given that day's `before` (in memory, so the live entry has no end).
///
/// Entries the reload left exactly as they were are someone else; among the
/// rest the live entry is the one most like `was`, if at most two of its
/// fields changed (a corrected start and description, say) and no other one
/// is as close. Not more: an entry made with `p` shares account, tags,
/// billable and break with the one before it, which must not take over when
/// the live entry is gone. `None` when it was deleted or moved to another day.
fn find_live_after_reload(before: &[TimeEntry], entries: &[TimeEntry], was: &TimeEntry) -> Option<usize> {
    const FIELDS: usize = 7;
    let mut rest: Vec<usize> = (0..entries.len()).collect();
    for other in before.iter().filter(|e| e.id != was.id) {
        let unchanged = rest.iter().position(|&i| {
            let e = &entries[i];
            same_fields(e, other) == FIELDS && e.end_time == other.end_time
        });
        if let Some(pos) = unchanged {
            rest.remove(pos);
        }
    }
    let score = |i: usize| same_fields(&entries[i], was);
    let best = rest.iter().copied().max_by_key(|&i| score(i))?;
    let close = score(best) + 2 >= FIELDS;
    let unique = rest.iter().filter(|&&i| score(i) == score(best)).count() == 1;
    (close && unique).then_some(best)
}

/// Where the entry with `id` is now (positions change when the file is sorted).
fn locate(file: &TimesheetFile, id: EntryId) -> Option<EntryRef> {
    file.days.iter().find_map(|(date, entries)| {
        entries
            .iter()
            .position(|e| e.id == id)
            .map(|index| EntryRef { date: *date, index })
    })
}

/// The end to write for the live entry `id` at `now` (see [`live_end`]).
fn live_end_hm(file: &TimesheetFile, id: EntryId, now: NaiveDateTime) -> String {
    let end = locate(file, id).map_or(now.time(), |at| live_end(at.date, now));
    format_hh_mm(end)
}

fn set_end(file: &mut TimesheetFile, id: EntryId, end: Option<String>) {
    if let Some(entry) = file.days.values_mut().flatten().find(|e| e.id == id) {
        entry.end_time = end;
    }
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
    use crate::filter::NO_VALUE;

    const EXAMPLE: &str = include_str!("../../examples/timesheet.yaml");

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2030, 1, 1).unwrap()
    }

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2030, 2, day).unwrap()
    }

    fn time(h: u32, m: u32) -> NaiveDateTime {
        today().and_hms_opt(h, m, 0).unwrap()
    }

    /// A clock the test can move forward.
    type TestClock = std::sync::Arc<std::sync::Mutex<NaiveDateTime>>;

    /// A session on a private copy of the example timesheet; the clock starts
    /// at 14:05 on [`today`].
    fn session_with_clock(name: &str) -> (Session, TestClock) {
        let dir = std::env::temp_dir().join(format!("rtime-session-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("timesheet.yaml");
        std::fs::write(&path, EXAMPLE).unwrap();
        let clock: TestClock = std::sync::Arc::new(std::sync::Mutex::new(time(14, 5)));
        let shared = clock.clone();
        let session = Session::open(path, Box::new(move || *shared.lock().unwrap())).unwrap();
        (session, clock)
    }

    fn session(name: &str) -> Session {
        session_with_clock(name).0
    }

    /// The entry with the given start on `date`, as read back from the file.
    fn disk_entry(s: &Session, date: NaiveDate, start: &str) -> TimeEntry {
        let file = parse_timesheet(&on_disk(s)).unwrap();
        file.days[&date].iter().find(|e| e.start == start).unwrap().clone()
    }

    fn first_ref(s: &Session) -> EntryRef {
        let date = *s.file.days.keys().next().unwrap();
        EntryRef { date, index: 0 }
    }

    /// Adds an entry today (10 min long, a copy of the file's first) and returns it.
    fn todays_entry(s: &mut Session, start: &str) -> EntryRef {
        let mut entry = s.entry(first_ref(s)).unwrap().clone();
        entry.id = EntryId::fresh();
        entry.start = start.into();
        entry.end_time = Some(format!("{}:10", &start[..2]));
        s.save_entry(None, today(), entry).unwrap()
    }

    fn on_disk(s: &Session) -> String {
        std::fs::read_to_string(s.path()).unwrap()
    }

    #[test]
    fn view_counts_every_entry_without_filters() {
        let s = session("view");
        let view = s.view();
        assert!(view.total_entries > 0);
        assert_eq!(view.rows.len(), view.total_entries);
        assert!(view.invalid.is_empty(), "example has no overlaps");
        assert_eq!(view.hidden, 0);
        assert_eq!(view.totals, crate::filter::totals(&view.rows));
        assert_eq!(view.totals.total_minutes, view.days.iter().map(|d| d.total_minutes).sum::<i64>());
    }

    #[test]
    fn view_reports_hidden_entries_and_live_minutes_even_when_filtered() {
        let (mut s, clock) = session_with_clock("view-live");
        let at = todays_entry(&mut s, "13:00");
        s.start_live(at).unwrap();
        *clock.lock().unwrap() = time(14, 30);
        let expected = 90 - s.entry(at).unwrap().break_mins as i64;
        let view = s.view();
        assert_eq!(view.live_minutes, Some(expected));
        let row = view.rows.iter().find(|r| (r.date, r.entry_index) == (at.date, at.index)).unwrap();
        assert_eq!(row.net_minutes, expected, "same minutes as the live row");

        // Show only an account the live entry does not have.
        let account = s.entry(at).unwrap().account.clone();
        let other = s.view().names.accounts.into_iter().find(|a| *a != account).unwrap();
        s.filters_mut().show_only(Facet::Account, &other);
        let view = s.view();
        assert!(view.hidden > 0);
        assert_eq!(view.hidden, view.total_entries - view.rows.len());
        assert_eq!(view.live_minutes, Some(expected));
    }

    #[test]
    fn moving_an_entry_to_another_day_saves_and_survives_reload() {
        let mut s = session("move");
        let at = first_ref(&s);
        let entry = s.entry(at).unwrap().clone();
        let before = s.view().total_entries;

        s.save_entry(Some(at), date(2), entry.clone()).unwrap();
        s.reload().unwrap();

        assert_eq!(s.view().total_entries, before);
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
        let mut entry = s.new_entry(date(4));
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
        let entry = s.new_entry(day);

        assert_eq!((&entry.account, &entry.project), (&last.account, &last.project));
        assert_eq!(entry.start, "14:00");
    }

    #[test]
    fn new_names_from_a_saved_entry_are_shown() {
        let mut s = session("names");
        let mut entry = s.new_entry(date(7));
        entry.account = "Brand New Account".into();
        s.save_entry(None, date(7), entry).unwrap();

        let view = s.view();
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
    fn showing_one_account_and_resetting() {
        let mut s = session("show-only");
        let account = s.names.accounts[0].clone();
        s.filters_mut().show_only(Facet::Account, &account);
        let view = s.view();
        assert!(view.rows.iter().all(|r| r.account == account));
        assert!(view.rows.len() < view.total_entries);

        s.reset_filters();
        let view = s.view();
        assert_eq!(view.rows.len(), view.total_entries);
    }

    #[test]
    fn view_sections_list_every_value_with_labels() {
        let mut s = session("sections");
        let mut entry = s.entry(first_ref(&s)).unwrap().clone();
        entry.account.clear();
        s.save_entry(None, date(9), entry).unwrap();
        s.filters_mut().show_only(Facet::Account, NO_VALUE);

        let view = s.view();
        let accounts = &view.sections[0];
        assert_eq!(accounts.facet, Facet::Account);
        assert!(accounts.restricting);
        let none = accounts.values.last().unwrap();
        assert_eq!((none.name.as_str(), none.label.as_str(), none.active), ("", "(no account)", true));
        assert_eq!(accounts.values.iter().filter(|v| v.active).count(), 1);
        assert_eq!(view.labels.month, "Jan 2030");
        assert_eq!(view.labels.week, "KW 1 (31.12.)");

        s.show_all(Facet::Account);
        assert!(!s.view().sections[0].restricting);
    }

    // -- Live tracking --------------------------------------------------------

    #[test]
    fn live_entry_runs_until_now_and_the_file_holds_the_current_end() {
        let (mut s, clock) = session_with_clock("live");
        let at = todays_entry(&mut s, "09:00");
        let start = s.entry(at).unwrap().start.clone();
        s.start_live(at).unwrap();

        assert_eq!(s.live(), Some(at));
        assert_eq!(s.entry(at).unwrap().end_time, None, "open in memory");
        assert_eq!(disk_entry(&s, at.date, &start).end_time.as_deref(), Some("14:05"));

        *clock.lock().unwrap() = time(14, 5) + TimeDelta::seconds(30);
        assert!(!s.tick().unwrap(), "no save within the interval");
        *clock.lock().unwrap() = time(14, 7);
        assert!(s.tick().unwrap());
        assert_eq!(disk_entry(&s, at.date, &start).end_time.as_deref(), Some("14:07"));

        let view = s.view();
        assert_eq!(view.live, Some(at));
        let row = view.rows.iter().find(|r| r.date == at.date && r.entry_index == at.index).unwrap();
        assert_eq!(row.end_time, "14:07");

        *clock.lock().unwrap() = time(14, 30);
        s.stop_live().unwrap();
        assert_eq!(s.live(), None);
        assert_eq!(s.entry(at).unwrap().end_time.as_deref(), Some("14:30"));
        assert!(!s.tick().unwrap(), "nothing to save without a live entry");
    }

    #[test]
    fn switch_project_stops_the_live_entry_and_drafts_the_next() {
        let (mut s, clock) = session_with_clock("switch");
        let at = todays_entry(&mut s, "09:00");
        let old = s.entry(at).unwrap().clone();
        s.start_live(at).unwrap();

        *clock.lock().unwrap() = time(15, 0);
        let (date, draft) = s.switch_project().unwrap();
        assert_eq!(s.live(), None);
        assert_eq!(s.entry(at).unwrap().end_time.as_deref(), Some("15:00"));
        assert_eq!(date, today());
        assert_eq!((draft.start.as_str(), draft.end_time.as_deref()), ("15:00", None));
        assert_eq!((&draft.account, &draft.tags), (&old.account, &old.tags));
        assert!(draft.project.is_empty() && draft.description.is_empty());

        let mut draft = draft;
        draft.project = "Next".into();
        let next = s.save_entry(None, date, draft).unwrap();
        s.start_live(next).unwrap();
        assert_eq!(s.live(), Some(next));
        assert_eq!(s.entry(next).unwrap().project, "Next");
    }

    #[test]
    fn editing_the_live_entry_keeps_it_live_until_it_gets_an_end() {
        let mut s = session("live-edit");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();

        let mut entry = s.entry(at).unwrap().clone();
        entry.id = EntryId::fresh();
        entry.description = "still running".into();
        let at = s.save_entry(Some(at), at.date, entry.clone()).unwrap();
        assert_eq!(s.live(), Some(at));

        entry.id = EntryId::fresh();
        entry.end_time = Some("23:00".into());
        s.save_entry(Some(at), at.date, entry).unwrap();
        assert_eq!(s.live(), None);
    }

    #[test]
    fn deleting_the_live_entry_ends_live_tracking() {
        let mut s = session("live-end");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();
        s.delete_entry(at).unwrap();
        assert_eq!(s.live(), None);
    }

    /// Someone else rewrites the file: `edit` changes the YAML text.
    fn external_edit(s: &Session, edit: impl FnOnce(String) -> String) {
        std::fs::write(s.path(), edit(on_disk(s))).unwrap();
    }

    #[test]
    fn a_save_never_overwrites_an_external_change() {
        let mut s = session("external");
        external_edit(&s, |yaml| yaml + "\n# edited elsewhere\n");
        let entry = s.entry(first_ref(&s)).unwrap().clone();

        assert_eq!(s.save_entry(None, date(10), entry.clone()), Err(CHANGED_ON_DISK.to_string()));
        assert_eq!(s.delete_entry(first_ref(&s)), Err(CHANGED_ON_DISK.to_string()));
        assert!(on_disk(&s).ends_with("# edited elsewhere\n"));

        s.reload().unwrap();
        s.save_entry(None, date(10), entry).unwrap();
    }

    #[test]
    fn live_saves_stop_while_the_file_has_an_external_change() {
        let (mut s, clock) = session_with_clock("external-live");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();
        external_edit(&s, |yaml| yaml + "\n# edited elsewhere\n");
        *clock.lock().unwrap() = time(14, 10);
        assert_eq!(s.tick(), Err(CHANGED_ON_DISK.to_string()));
        assert!(on_disk(&s).ends_with("# edited elsewhere\n"));
        assert_eq!(s.tick(), Ok(false), "a failed save waits for the next interval");
    }

    #[test]
    fn a_refused_save_reports_the_change_even_if_the_watcher_missed_it() {
        let mut s = session("external-missed");
        external_edit(&s, |yaml| yaml + "\n# edited elsewhere\n");
        // The race: the watcher took the external write's mtime for ours.
        let path = s.path().to_path_buf();
        s.watch.note_write(&path);
        assert!(!s.poll_external_change());

        let entry = s.entry(first_ref(&s)).unwrap().clone();
        assert_eq!(s.save_entry(None, date(10), entry), Err(CHANGED_ON_DISK.to_string()));
        s.poll_external_change();
        std::thread::sleep(std::time::Duration::from_millis(350));
        assert!(s.poll_external_change(), "the front end gets told to reload");
    }

    #[test]
    fn a_live_copy_starts_where_the_previous_live_entry_ends() {
        let (mut s, clock) = session_with_clock("live-exact");
        let older = todays_entry(&mut s, "09:00");
        let newest = todays_entry(&mut s, "11:00");
        s.start_live(newest).unwrap();

        *clock.lock().unwrap() = time(14, 8);
        let older = s.find(s.entry(older).unwrap().id).unwrap();
        let copy = s.start_live(older).unwrap();
        assert_eq!(s.entry(copy).unwrap().start, "14:08");
        let newest = s.find(s.entry(newest).unwrap().id).unwrap();
        assert_eq!(s.entry(newest).unwrap().end_time.as_deref(), Some("14:08"));
    }

    /// An editor whose buffer was loaded a few live saves ago writes the live
    /// entry with an older end that rtime wrote itself: still the same entry.
    #[test]
    fn reload_keeps_the_live_entry_when_an_editor_saves_an_older_end() {
        let (mut s, clock) = session_with_clock("reload-stale-end");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();
        *clock.lock().unwrap() = time(14, 7);
        s.tick().unwrap();
        let buffer = on_disk(&s);
        assert!(buffer.contains("end: 14:07"));

        // rtime saves on, while the editor still holds the 14:07 version.
        *clock.lock().unwrap() = time(14, 9);
        s.tick().unwrap();
        assert!(buffer.contains("Jahresabschluss Deployment"));
        std::fs::write(s.path(), buffer.replace("Jahresabschluss Deployment", "Edited elsewhere")).unwrap();

        s.reload().unwrap();
        assert_eq!(s.live(), Some(at), "still tracking");
        assert_eq!(s.entry(at).unwrap().end_time, None);
        *clock.lock().unwrap() = time(14, 11);
        assert!(s.tick().unwrap());
        assert!(on_disk(&s).contains("Edited elsewhere"));
        assert_eq!(disk_entry(&s, today(), "09:00").end_time.as_deref(), Some("14:11"));
    }

    /// Same for a buffer from before tracking resumed the entry in place: it
    /// still has the end the entry had then.
    #[test]
    fn reload_keeps_the_live_entry_when_an_editor_saves_the_end_before_tracking() {
        let (mut s, _clock) = session_with_clock("reload-pre-live-end");
        let at = todays_entry(&mut s, "09:00");
        let buffer = on_disk(&s);
        s.start_live(at).unwrap();
        std::fs::write(s.path(), buffer + "\n# edited elsewhere\n").unwrap();

        s.reload().unwrap();
        assert_eq!(s.live(), Some(at), "still tracking");
    }

    #[test]
    fn reload_keeps_the_live_entry_and_its_end_stays_the_sessions() {
        let (mut s, clock) = session_with_clock("reload-live");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();

        // An unrelated change elsewhere in the file: still live, still open.
        external_edit(&s, |yaml| yaml.replace("Jahresabschluss Deployment", "Edited elsewhere"));
        s.reload().unwrap();
        assert_eq!(s.live(), Some(at));
        assert_eq!(s.entry(at).unwrap().end_time, None);

        // An end written into the file does not stop tracking: the next save
        // writes the current one.
        *clock.lock().unwrap() = time(14, 20);
        s.tick().unwrap();
        external_edit(&s, |yaml| yaml.replacen("end: 14:20", "end: 11:00", 1));
        s.reload().unwrap();
        assert_eq!(s.live(), Some(at));
        *clock.lock().unwrap() = time(14, 22);
        assert!(s.tick().unwrap());
        assert_eq!(disk_entry(&s, today(), "09:00").end_time.as_deref(), Some("14:22"));
    }

    #[test]
    fn reload_takes_over_a_corrected_start_of_the_live_entry() {
        let (mut s, clock) = session_with_clock("reload-live-start");
        let at = todays_entry(&mut s, "09:00");
        todays_entry(&mut s, "08:00");
        let at = s.find(s.entry(EntryRef { index: at.index + 1, ..at }).unwrap().id).unwrap();
        let at = s.start_live(at).unwrap();
        assert_eq!(s.entry(at).unwrap().start, "09:00");

        let mut file = parse_timesheet(&on_disk(&s)).unwrap();
        let day = file.days.get_mut(&today()).unwrap();
        day.iter_mut().find(|e| e.start == "09:00").unwrap().start = "08:30".into();
        std::fs::write(s.path(), timesheet_yaml(&mut file).unwrap()).unwrap();
        s.reload().unwrap();
        let live = s.live().expect("still tracking");
        let entry = s.entry(live).unwrap();
        assert_eq!((entry.start.as_str(), entry.end_time.as_ref()), ("08:30", None));

        *clock.lock().unwrap() = time(14, 30);
        assert!(s.tick().unwrap());
        assert_eq!(disk_entry(&s, today(), "08:30").end_time.as_deref(), Some("14:30"));
        assert_eq!(disk_entry(&s, today(), "08:00").end_time.as_deref(), Some("08:10"), "the other one is untouched");
    }

    #[test]
    fn reload_ends_tracking_when_the_live_entry_was_deleted_or_moved() {
        let mut s = session("reload-live-deleted");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();
        let mut file = parse_timesheet(&on_disk(&s)).unwrap();
        file.days.remove(&today());
        std::fs::write(s.path(), timesheet_yaml(&mut file).unwrap()).unwrap();
        s.reload().unwrap();
        assert_eq!(s.live(), None);

        let mut s = session("reload-live-moved");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();
        let mut file = parse_timesheet(&on_disk(&s)).unwrap();
        let moved = file.days.remove(&today()).unwrap();
        file.days.insert(date(3), moved);
        std::fs::write(s.path(), timesheet_yaml(&mut file).unwrap()).unwrap();
        s.reload().unwrap();
        assert_eq!(s.live(), None);
    }

    /// A buffer from before `p` has the entry `p` stopped, but not the new
    /// one. The old entry shares account, tags and more with the new one; it
    /// must not take over tracking.
    #[test]
    fn reload_does_not_track_the_entry_before_p_when_the_new_one_is_gone() {
        let (mut s, clock) = session_with_clock("reload-before-p");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();
        *clock.lock().unwrap() = time(14, 10);
        s.tick().unwrap();
        let buffer = on_disk(&s);

        let (date, mut next) = s.switch_project().unwrap();
        next.project = "Other".into();
        next.description = "Other work".into();
        s.save_new_live(date, next).unwrap();
        std::fs::write(s.path(), buffer).unwrap();

        s.reload().unwrap();
        assert_eq!(s.live(), None);
    }

    #[test]
    fn ids_from_before_a_reload_find_nothing() {
        let mut s = session("stale-id");
        let id = s.entry(first_ref(&s)).unwrap().id;
        assert_eq!(s.find(id), Some(first_ref(&s)));
        s.reload().unwrap();
        assert_eq!(s.find(id), None);
    }

    #[test]
    fn save_new_live_stops_the_previous_entry_in_the_same_write() {
        let (mut s, clock) = session_with_clock("new-live");
        let first = todays_entry(&mut s, "09:00");
        s.start_live(first).unwrap();
        *clock.lock().unwrap() = time(15, 0);
        let (date, mut draft) = s.switch_project().unwrap();
        draft.project = "Next".into();

        let at = s.save_new_live(date, draft).unwrap();
        assert_eq!(s.live(), Some(at));
        assert_eq!(s.entry(first).unwrap().end_time.as_deref(), Some("15:00"));
    }

    fn days_later(days: u64, h: u32, m: u32) -> NaiveDateTime {
        (today() + chrono::Days::new(days)).and_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn live_tracking_continues_past_midnight_on_a_copy() {
        let (mut s, clock) = session_with_clock("midnight");
        let at = todays_entry(&mut s, "23:00");
        *clock.lock().unwrap() = time(23, 0);
        s.start_live(at).unwrap();

        *clock.lock().unwrap() = days_later(1, 0, 5);
        let view = s.view();
        let row = view.rows.iter().find(|r| r.date == today() && r.start == "23:00").unwrap();
        assert_eq!(row.end_time, "23:59", "before the split the old day stops at 23:59");

        assert_eq!(s.tick(), Ok(true), "a new day saves at once");
        assert_eq!(disk_entry(&s, today(), "23:00").end_time.as_deref(), Some("23:59"));
        let live = s.live().unwrap();
        assert_eq!(live.date, days_later(1, 0, 0).date());
        let copy = s.entry(live).unwrap().clone();
        assert_eq!(copy.start, "00:00");
        assert_eq!(copy.project, s.entry(at).unwrap().project);
        assert_eq!(s.view().live_minutes, Some(5));
        assert_eq!(disk_entry(&s, live.date, "00:00").end_time.as_deref(), Some("00:05"));
        assert_eq!(s.tick(), Ok(false), "split once, then the usual interval");
    }

    #[test]
    fn after_several_midnights_only_today_gets_a_copy() {
        let (mut s, clock) = session_with_clock("midnights");
        let at = todays_entry(&mut s, "23:00");
        *clock.lock().unwrap() = time(23, 0);
        s.start_live(at).unwrap();

        *clock.lock().unwrap() = days_later(3, 8, 0);
        assert_eq!(s.tick(), Ok(true));
        assert_eq!(s.live().unwrap().date, days_later(3, 0, 0).date());
        for skipped in 1..3 {
            assert!(!s.file.days.contains_key(&days_later(skipped, 0, 0).date()));
        }
    }

    #[test]
    fn stopping_after_midnight_ends_the_old_day_at_2359() {
        let (mut s, clock) = session_with_clock("midnight-stop");
        let at = todays_entry(&mut s, "23:00");
        *clock.lock().unwrap() = time(23, 0);
        s.start_live(at).unwrap();

        *clock.lock().unwrap() = days_later(1, 0, 5);
        s.stop_live().unwrap();
        assert_eq!(s.live(), None);
        assert_eq!(s.entry(at).unwrap().end_time.as_deref(), Some("23:59"));
        assert!(!s.file.days.contains_key(&days_later(1, 0, 0).date()), "no copy");
    }

    #[test]
    fn an_edit_form_from_before_midnight_cannot_take_the_end_away() {
        let (mut s, clock) = session_with_clock("midnight-form");
        let at = todays_entry(&mut s, "23:00");
        *clock.lock().unwrap() = time(23, 0);
        s.start_live(at).unwrap();
        // The form opens on the running entry: no end.
        let mut form = s.entry(at).unwrap().clone();
        form.description = "late".into();

        *clock.lock().unwrap() = days_later(1, 0, 5);
        s.tick().unwrap();
        let before = on_disk(&s);
        let at = s.find(form.id).unwrap();
        assert_eq!(
            s.save_entry(Some(at), today(), form.clone()),
            Err(NO_LONGER_TRACKED.to_string())
        );
        assert_eq!(on_disk(&s), before);

        form.end_time = Some("23:59".into());
        s.save_entry(Some(at), today(), form).unwrap();
        assert_eq!(disk_entry(&s, today(), "23:00").description, "late");
        assert_eq!(s.live().unwrap().date, days_later(1, 0, 0).date(), "the copy keeps running");
    }

    #[test]
    fn a_stopped_entry_keeps_its_end_but_other_entries_may_be_opened() {
        let (mut s, clock) = session_with_clock("stopped-form");
        let other = todays_entry(&mut s, "08:00");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();
        let form = s.entry(at).unwrap().clone();
        *clock.lock().unwrap() = time(14, 30);
        s.stop_live().unwrap();
        let at = s.find(form.id).unwrap();
        assert_eq!(s.save_entry(Some(at), today(), form), Err(NO_LONGER_TRACKED.to_string()));

        let other = s.find(s.entry(other).unwrap().id).unwrap();
        let mut open = s.entry(other).unwrap().clone();
        open.end_time = None;
        s.save_entry(Some(other), today(), open).unwrap();
    }

    #[test]
    fn a_live_entry_stays_on_today() {
        let mut s = session("live-today");
        let (_, mut draft) = s.switch_project().unwrap();
        draft.project = "Next".into();
        let yesterday = today().pred_opt().unwrap();
        assert_eq!(s.save_new_live(yesterday, draft.clone()), Err(LIVE_ONLY_TODAY.to_string()));
        assert_eq!(s.live(), None);

        let at = s.save_new_live(today(), draft).unwrap();
        let mut moved = s.entry(at).unwrap().clone();
        assert_eq!(s.save_entry(Some(at), yesterday, moved.clone()), Err(LIVE_ONLY_TODAY.to_string()));
        moved.end_time = Some("15:00".into());
        let at = s.save_entry(Some(at), yesterday, moved).unwrap();
        assert_eq!(at.date, yesterday);
        assert_eq!(s.live(), None);
    }

    #[test]
    fn tracking_an_entry_that_starts_later_today_starts_a_copy() {
        let mut s = session("live-planned");
        let planned = todays_entry(&mut s, "16:00");
        let planned_id = s.entry(planned).unwrap().id;
        let live = s.start_live(planned).unwrap();
        assert_ne!(s.entry(live).unwrap().id, planned_id, "a copy");
        assert_eq!(s.entry(live).unwrap().start, "14:05");
        let planned = s.find(planned_id).unwrap();
        assert_eq!(s.entry(planned).unwrap().end_time.as_deref(), Some("16:10"));
    }

    #[test]
    fn a_clock_that_goes_back_saves_at_once() {
        let (mut s, clock) = session_with_clock("dst");
        let at = todays_entry(&mut s, "09:00");
        s.start_live(at).unwrap();
        *clock.lock().unwrap() = time(13, 10);
        assert!(s.tick().unwrap());
    }

    #[test]
    fn only_todays_newest_entry_continues_others_get_a_copy() {
        let (mut s, clock) = session_with_clock("live-other");
        todays_entry(&mut s, "09:00");
        let newest = todays_entry(&mut s, "11:00");
        assert_eq!(s.start_live(newest).unwrap(), newest);

        // An older entry, today or earlier: a copy starts now, the original stays.
        *clock.lock().unwrap() = time(14, 30);
        let older = first_ref(&s);
        let original = s.entry(older).unwrap().clone();
        let copy = s.start_live(older).unwrap();
        assert_eq!(s.live(), Some(copy));
        assert_eq!(copy.date, today());
        assert_eq!(s.entry(copy).unwrap().start, "14:30");
        assert_eq!(s.entry(copy).unwrap().project, original.project);
        assert_eq!(s.entry(older).unwrap().end_time, original.end_time);
        let newest = s.find(s.entry(newest).unwrap().id).unwrap();
        assert_eq!(s.entry(newest).unwrap().end_time.as_deref(), Some("14:30"), "the previous one stopped");
    }

    // -- Suggestions ----------------------------------------------------------

    #[test]
    fn suggestions_put_favorites_first_and_search_every_account() {
        use crate::config::{Favorites, FavoritesSource};

        let mut s = session("suggest");
        let account = "ACME-WARTUNGSVERTRAG-2026";
        s.set_favorites(FavoritesSource::fixed(Favorites::from_pairs(&[("ACME*", &["Monatsreport"])])));

        let shown = s.suggestions(account, "");
        assert_eq!((shown[0].text.as_str(), shown[0].favorite), ("Monatsreport", true));
        assert!(shown[1..].iter().all(|x| x.other_account.is_none()));

        let found = s.suggestions(account, "schulung");
        assert!(!found.is_empty());
        assert!(found.iter().all(|x| x.text.to_lowercase().contains("schulung")));
    }

    #[test]
    fn a_saved_description_is_suggested_right_away() {
        let mut s = session("suggest-new");
        let mut entry = s.new_entry(date(11));
        entry.description = "Brandneue Aufgabe".into();
        let account = entry.account.clone();
        s.save_entry(None, date(11), entry).unwrap();
        assert!(s.suggestions(&account, "brandneu").iter().any(|x| x.text == "Brandneue Aufgabe"));
    }
}
