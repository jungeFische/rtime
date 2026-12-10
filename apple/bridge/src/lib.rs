//! Swift-facing API of rtime-core for the Apple apps.
//!
//! UniFFI generates the Swift side from the `#[uniffi::export]` items below.
//! The types here mirror the core's view types in shapes Swift can take
//! (dates as ISO strings, sets as sorted lists); all logic stays in
//! `rtime_core::session::Session` and `rtime_core::filter::Filters`.

use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{Local, NaiveDate};
use rtime_core::config::{self, FavoritesSource};
use rtime_core::edit::resumes_in_place;
use rtime_core::filter::{BillableFilter, DateFilter, Facet, Filters, FlatRow};
use rtime_core::model::{EntryId, TimeEntry};
use rtime_core::session::{EntryRef, Session};

uniffi::setup_scaffolding!();

// -- Errors --------------------------------------------------------------------

#[derive(Debug, uniffi::Error)]
pub enum RtimeError {
    /// A message meant for the user (file not found, parse error, …).
    Message { message: String },
}

impl std::fmt::Display for RtimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Message { message } => f.write_str(message),
        }
    }
}

impl std::error::Error for RtimeError {}

impl From<String> for RtimeError {
    fn from(message: String) -> Self {
        Self::Message { message }
    }
}

// -- Filters -------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DateRange {
    All,
    Month,
    Week,
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum Billable {
    All,
    Billable,
    NonBillable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FilterFacet {
    Account,
    Project,
    Tag,
}

impl From<DateRange> for DateFilter {
    fn from(r: DateRange) -> Self {
        match r {
            DateRange::All => DateFilter::All,
            DateRange::Month => DateFilter::Month,
            DateRange::Week => DateFilter::Week,
            DateRange::Today => DateFilter::Today,
        }
    }
}

impl From<FilterFacet> for Facet {
    fn from(f: FilterFacet) -> Self {
        match f {
            FilterFacet::Account => Facet::Account,
            FilterFacet::Project => Facet::Project,
            FilterFacet::Tag => Facet::Tag,
        }
    }
}

/// One checkbox of a filter section.
#[derive(uniffi::Record)]
pub struct FacetValue {
    /// Empty for "(no account)" etc.; pass it back unchanged.
    pub name: String,
    pub label: String,
    pub active: bool,
}

#[derive(uniffi::Record)]
pub struct FacetSection {
    pub facet: FilterFacet,
    pub title: String,
    pub values: Vec<FacetValue>,
    /// Some values are switched off.
    pub restricting: bool,
}

#[derive(uniffi::Record)]
pub struct FilterState {
    pub date: DateRange,
    /// e.g. "Sep 2026"
    pub month_label: String,
    /// e.g. "KW 38 (14.09.)"
    pub week_label: String,
    pub billable: Billable,
    pub sections: Vec<FacetSection>,
    /// Entries hidden by the filters.
    pub hidden: u32,
}

// -- View ----------------------------------------------------------------------

/// Identifies an entry while the file stays loaded. After a reload every
/// entry gets a new id, so an old key finds nothing rather than a different
/// entry that moved into its place.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct EntryKey {
    pub id: u64,
    /// ISO date (`2026-11-09`) of the entry's day.
    pub date: String,
}

#[derive(uniffi::Record)]
pub struct EntryRow {
    pub key: EntryKey,
    pub start: String,
    pub end: String,
    pub project: String,
    pub account: String,
    pub description: String,
    pub tags: Vec<String>,
    pub net_minutes: i64,
    pub break_minutes: u32,
    pub billable: bool,
    /// Overlaps another entry on the same day.
    pub invalid: bool,
    /// Being tracked right now; `end` is the current time.
    pub live: bool,
    /// Today's newest entry: tracking continues it. Any other entry is
    /// tracked as a copy for today.
    pub continues_live: bool,
}

#[derive(uniffi::Record)]
pub struct DayRow {
    /// ISO date (`2026-11-09`).
    pub date: String,
    /// e.g. "Mon 09.11.2026"
    pub label: String,
    pub is_today: bool,
    pub entry_count: u32,
    pub total_minutes: i64,
    pub billable_minutes: i64,
    pub break_minutes: i64,
    pub projects: String,
    /// In file order (by start time).
    pub entries: Vec<EntryRow>,
}

#[derive(uniffi::Record)]
pub struct AccountRow {
    /// Empty for entries without an account; pass it back unchanged.
    pub account: String,
    pub label: String,
    pub entry_count: u32,
    pub total_minutes: i64,
    pub billable_minutes: i64,
    pub projects: String,
}

/// One entry as the edit form shows it.
#[derive(uniffi::Record)]
pub struct EntryDraft {
    /// ISO date (`2026-11-09`); changing it moves the entry to that day.
    pub date: String,
    /// `HH:MM`
    pub start: String,
    /// `HH:MM`, or empty for an open entry.
    pub end: String,
    pub break_minutes: u32,
    pub billable: bool,
    pub project: String,
    pub account: String,
    pub description: String,
    pub tags: Vec<String>,
}

/// Every account, project and tag used in the file, for pickers.
#[derive(uniffi::Record)]
pub struct KnownNames {
    pub accounts: Vec<String>,
    pub projects: Vec<String>,
    pub tags: Vec<String>,
}

/// The entry being tracked, shown even when the filters hide it.
#[derive(uniffi::Record)]
pub struct LiveEntry {
    pub key: EntryKey,
    pub project: String,
    pub account: String,
    pub description: String,
    pub start: String,
    /// Tracked so far, without the break.
    pub minutes: i64,
}

/// A description the entry form can offer.
#[derive(uniffi::Record)]
pub struct DescriptionSuggestion {
    pub text: String,
    /// From the favorites in the rtime config file.
    pub favorite: bool,
    /// Set when it was last used on a different account.
    pub other_account: Option<String>,
    pub count: u32,
}

#[derive(uniffi::Record)]
pub struct Overview {
    pub path: String,
    /// ISO date of today, the default for new entries.
    pub today: String,
    pub names: KnownNames,
    pub total_entries: u32,
    /// Totals over the entries that pass the filters.
    pub total_minutes: i64,
    pub billable_minutes: i64,
    /// Newest day first.
    pub days: Vec<DayRow>,
    pub accounts: Vec<AccountRow>,
    pub warnings: Vec<String>,
    pub filters: FilterState,
    pub live: Option<LiveEntry>,
}

// -- Timesheet -----------------------------------------------------------------

/// An open timesheet file.
#[derive(uniffi::Object)]
pub struct Timesheet {
    session: Mutex<Session>,
}

fn local_now() -> chrono::NaiveDateTime {
    Local::now().naive_local()
}

impl Timesheet {
    fn session(&self) -> MutexGuard<'_, Session> {
        // A panic while holding the lock leaves the session usable.
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn change_filters(&self, change: impl FnOnce(&mut Filters)) {
        change(self.session().filters_mut());
    }
}

#[uniffi::export]
impl Timesheet {
    #[uniffi::constructor]
    pub fn open(path: String) -> Result<Arc<Self>, RtimeError> {
        let mut session = Session::open(path, Box::new(local_now))?;
        // Same config file as the CLI: RTIME_CONFIG, else ~/.config/rtime/config.yaml.
        session.set_favorites(FavoritesSource::new(config::config_path(
            std::env::var_os(config::CONFIG_ENV_VAR),
            std::env::var_os("XDG_CONFIG_HOME"),
            std::env::var_os("HOME"),
        )));
        Ok(Arc::new(Self { session: Mutex::new(session) }))
    }

    pub fn overview(&self) -> Overview {
        let session = self.session();
        build_overview(&session)
    }

    /// Call every few seconds: while an entry is live, saves the file once a
    /// minute so it holds the time tracked so far. Returns whether it saved.
    pub fn tick(&self) -> Result<bool, RtimeError> {
        Ok(self.session().tick()?)
    }

    pub fn reload(&self) -> Result<(), RtimeError> {
        Ok(self.session().reload()?)
    }

    /// Whether someone else changed the file; reported once per change.
    pub fn poll_external_change(&self) -> bool {
        self.session().poll_external_change()
    }

    // Filters. Each returns nothing; call `overview()` afterwards.

    pub fn set_date_range(&self, range: DateRange) {
        self.change_filters(|f| f.date = range.into());
    }

    /// Select `range` (month or week) and step it back (`-1`) or forward (`1`).
    pub fn step_period(&self, range: DateRange, delta: i32) {
        self.change_filters(|f| {
            f.date = range.into();
            f.step_period(delta);
        });
    }

    pub fn set_billable(&self, billable: Billable) {
        self.change_filters(|f| {
            f.billable = match billable {
                Billable::All => BillableFilter::All,
                Billable::Billable => BillableFilter::Billable,
                Billable::NonBillable => BillableFilter::NonBillable,
            }
        });
    }

    pub fn toggle_value(&self, facet: FilterFacet, name: String) {
        self.change_filters(|f| f.toggle(facet.into(), &name));
    }

    /// Only `name` in this section (a plain click; also the account view's drill-down).
    pub fn show_only(&self, facet: FilterFacet, name: String) {
        self.change_filters(|f| f.show_only(facet.into(), &name));
    }

    /// Every value of this section (its "All" choice).
    pub fn show_all(&self, facet: FilterFacet) {
        self.session().show_all(facet.into());
    }

    pub fn reset_filters(&self) {
        self.session().reset_filters();
    }

    // Entries. Changes are saved to the file right away.

    pub fn entry(&self, key: EntryKey) -> Result<EntryDraft, RtimeError> {
        let session = self.session();
        let at = resolve(&session, &key)?;
        Ok(draft(at.date, session.entry(at)?))
    }

    /// Defaults for a new entry on `date`, like `n` in the TUI: a copy of
    /// that day's last entry, else the most recent values, starting now.
    pub fn new_entry(&self, date: String) -> Result<EntryDraft, RtimeError> {
        let date = parse_date(&date)?;
        let entry = self.session().new_entry(date);
        Ok(draft(date, &entry))
    }

    /// Create (`key` is `None`) or replace the entry at `key`; returns where
    /// it ended up.
    pub fn save_entry(&self, key: Option<EntryKey>, draft: EntryDraft) -> Result<EntryKey, RtimeError> {
        let mut session = self.session();
        let at = key.map(|k| resolve(&session, &k)).transpose()?;
        let date = parse_date(&draft.date)?;
        let at = session.save_entry(at, date, time_entry(draft))?;
        Ok(entry_key(&session, at))
    }

    /// Save a new entry and track it from now on, in one write: the end of
    /// Switch Project.
    pub fn save_new_live(&self, draft: EntryDraft) -> Result<EntryKey, RtimeError> {
        let mut session = self.session();
        let date = parse_date(&draft.date)?;
        let at = session.save_new_live(date, time_entry(draft))?;
        Ok(entry_key(&session, at))
    }

    pub fn delete_entry(&self, key: EntryKey) -> Result<(), RtimeError> {
        let mut session = self.session();
        let at = resolve(&session, &key)?;
        Ok(session.delete_entry(at)?)
    }

    // Live tracking, as in the TUI.

    /// Track from now on: today's newest entry continues, any other entry
    /// gets a copy for today. Stops any other live entry. Returns the live one.
    pub fn start_live(&self, key: EntryKey) -> Result<EntryKey, RtimeError> {
        let mut session = self.session();
        let at = resolve(&session, &key)?;
        let live = session.start_live(at)?;
        Ok(entry_key(&session, live))
    }

    pub fn stop_live(&self) -> Result<(), RtimeError> {
        Ok(self.session().stop_live()?)
    }

    /// `p` in the TUI: stops the live entry and returns a draft for the next
    /// one (today, starting now, no end, same account, no project or
    /// description). Save it with `save_new_live`.
    pub fn switch_project(&self) -> Result<EntryDraft, RtimeError> {
        let (date, entry) = self.session().switch_project()?;
        Ok(draft(date, &entry))
    }

    // Description suggestions, as in the TUI's description picker.

    /// Re-read the favorites file (call when an entry form opens). Returns a
    /// message when it is broken.
    pub fn refresh_favorites(&self) -> Option<String> {
        self.session().refresh_favorites()
    }

    /// Favorites and recent descriptions for `account`; with a `query`, every
    /// match on any account.
    pub fn suggestions(&self, account: String, query: String) -> Vec<DescriptionSuggestion> {
        self.session()
            .suggestions(account.trim(), &query)
            .into_iter()
            .map(|s| DescriptionSuggestion {
                text: s.text,
                favorite: s.favorite,
                other_account: s.other_account,
                count: s.count as u32,
            })
            .collect()
    }
}

fn entry_key(session: &Session, at: EntryRef) -> EntryKey {
    let id = session.entry(at).map(|e| e.id.raw()).unwrap_or_default();
    EntryKey { id, date: at.date.to_string() }
}

fn resolve(session: &Session, key: &EntryKey) -> Result<EntryRef, RtimeError> {
    session.find(EntryId::from_raw(key.id)).ok_or_else(|| {
        RtimeError::from(
            "This entry changed in the meantime (the file was reloaded). Nothing was changed; please try again."
                .to_string(),
        )
    })
}

fn parse_date(iso: &str) -> Result<NaiveDate, RtimeError> {
    iso.parse()
        .map_err(|_| RtimeError::from(format!("Invalid date '{iso}', use YYYY-MM-DD")))
}

fn draft(date: NaiveDate, e: &TimeEntry) -> EntryDraft {
    EntryDraft {
        date: date.to_string(),
        start: e.start.clone(),
        end: e.end_time.clone().unwrap_or_default(),
        break_minutes: e.break_mins,
        billable: e.billable,
        project: e.project.clone(),
        account: e.account.clone(),
        description: e.description.clone(),
        tags: e.tags.clone(),
    }
}

/// Trims what a form field may carry around; an empty end means "open".
fn time_entry(d: EntryDraft) -> TimeEntry {
    let end = d.end.trim();
    TimeEntry {
        id: EntryId::fresh(),
        project: d.project.trim().to_string(),
        account: d.account.trim().to_string(),
        start: d.start.trim().to_string(),
        end_time: (!end.is_empty()).then(|| end.to_string()),
        break_mins: d.break_minutes,
        billable: d.billable,
        description: d.description.trim().to_string(),
        tags: d
            .tags
            .iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect(),
    }
}

fn build_overview(session: &Session) -> Overview {
    let view = session.view();
    let today = view.today;
    let now = session.now();
    let filters = session.filters();
    let invalid: std::collections::HashSet<(NaiveDate, usize)> =
        view.invalid.iter().map(|r| (r.date, r.index)).collect();
    // Rows come in date order: one pass groups them by day.
    let rows_by_date: std::collections::HashMap<NaiveDate, &[FlatRow]> =
        view.rows.chunk_by(|a, b| a.date == b.date).map(|rows| (rows[0].date, rows)).collect();

    let days = view
        .days
        .iter()
        .rev()
        .map(|d| DayRow {
            date: d.date.to_string(),
            label: d.date.format("%a %d.%m.%Y").to_string(),
            is_today: d.date == today,
            entry_count: d.entry_count as u32,
            total_minutes: d.total_minutes,
            billable_minutes: d.billable_minutes,
            break_minutes: d.break_minutes,
            projects: d.projects.clone(),
            entries: rows_by_date
                .get(&d.date)
                .copied()
                .unwrap_or_default()
                .iter()
                .map(|r| EntryRow {
                    key: entry_key(session, EntryRef { date: r.date, index: r.entry_index }),
                    start: r.start.clone(),
                    end: r.end_time.clone(),
                    project: r.project.clone(),
                    account: r.account.clone(),
                    description: r.description.clone(),
                    tags: r.tags.clone(),
                    net_minutes: r.net_minutes,
                    break_minutes: r.break_mins,
                    billable: r.billable,
                    invalid: invalid.contains(&(r.date, r.entry_index)),
                    live: view.live == Some(EntryRef { date: r.date, index: r.entry_index }),
                    continues_live: resumes_in_place(session.file(), r.date, r.entry_index, now),
                })
                .collect(),
        })
        .collect();

    let accounts = view
        .accounts
        .iter()
        .map(|a| AccountRow {
            account: a.account.clone(),
            label: Facet::Account.display(&a.account).to_string(),
            entry_count: a.entry_count as u32,
            total_minutes: a.total_minutes,
            billable_minutes: a.billable_minutes,
            projects: a.projects.clone(),
        })
        .collect();

    let sections = view
        .sections
        .iter()
        .map(|section| FacetSection {
            facet: match section.facet {
                Facet::Account => FilterFacet::Account,
                Facet::Project => FilterFacet::Project,
                Facet::Tag => FilterFacet::Tag,
            },
            title: section.title.clone(),
            restricting: section.restricting,
            values: section
                .values
                .iter()
                .map(|v| FacetValue { name: v.name.clone(), label: v.label.clone(), active: v.active })
                .collect(),
        })
        .collect();

    Overview {
        path: view.path,
        today: today.to_string(),
        names: KnownNames {
            accounts: view.names.accounts.clone(),
            projects: view.names.projects.clone(),
            tags: view.names.tags.clone(),
        },
        total_entries: view.total_entries as u32,
        total_minutes: view.totals.total_minutes,
        billable_minutes: view.totals.billable_minutes,
        days,
        accounts,
        live: view.live.and_then(|at| {
            let entry = session.entry(at).ok()?;
            Some(LiveEntry {
                key: entry_key(session, at),
                project: entry.project.clone(),
                account: entry.account.clone(),
                description: entry.description.clone(),
                start: entry.start.clone(),
                minutes: view.live_minutes.unwrap_or(0),
            })
        }),
        warnings: view.warnings,
        filters: FilterState {
            date: match filters.date {
                DateFilter::All => DateRange::All,
                DateFilter::Month => DateRange::Month,
                DateFilter::Week => DateRange::Week,
                DateFilter::Today => DateRange::Today,
            },
            month_label: view.labels.month.clone(),
            week_label: view.labels.week.clone(),
            billable: match filters.billable {
                BillableFilter::All => Billable::All,
                BillableFilter::Billable => Billable::Billable,
                BillableFilter::NonBillable => Billable::NonBillable,
            },
            sections,
            hidden: view.hidden as u32,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXAMPLE: &str = include_str!("../../../examples/timesheet.yaml");

    fn open(name: &str) -> Arc<Timesheet> {
        let dir = std::env::temp_dir().join(format!("rtime-apple-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("timesheet.yaml");
        std::fs::write(&path, EXAMPLE).unwrap();
        Timesheet::open(path.display().to_string()).unwrap()
    }

    fn first_key(t: &Timesheet) -> EntryKey {
        t.overview().days[0].entries[0].key.clone()
    }

    #[test]
    fn edited_draft_is_saved_trimmed_and_tags_cleaned() {
        let t = open("edit");
        let key = first_key(&t);
        let mut d = t.entry(key.clone()).unwrap();
        d.description = "  Review  ".into();
        d.tags = vec![" dev ".into(), "".into()];
        d.end = " ".into();

        let key = t.save_entry(Some(key), d).unwrap();
        let saved = t.entry(key).unwrap();
        assert_eq!(saved.description, "Review");
        assert_eq!(saved.tags, vec!["dev".to_string()]);
        assert_eq!(saved.end, "", "blank end means an open entry");
    }

    #[test]
    fn new_entry_on_an_empty_day_is_added_there() {
        let t = open("new");
        let before = t.overview().total_entries;
        let d = t.new_entry("2030-05-06".into()).unwrap();
        assert_eq!(d.date, "2030-05-06");

        t.save_entry(None, d).unwrap();
        let o = t.overview();
        assert_eq!(o.total_entries, before + 1);
        assert_eq!(o.days[0].date, "2030-05-06");
    }

    #[test]
    fn bad_input_is_an_error_and_nothing_changes() {
        let t = open("bad");
        let key = first_key(&t);
        let mut d = t.entry(key.clone()).unwrap();
        d.start = "9".into();
        assert!(t.save_entry(Some(key.clone()), d).is_err());

        let mut d = t.entry(key.clone()).unwrap();
        d.date = "tomorrow".into();
        assert!(t.save_entry(Some(key), d).is_err());
        assert!(t.new_entry("2030-13-01".into()).is_err());
    }

    #[test]
    fn delete_removes_the_entry() {
        let t = open("delete");
        let before = t.overview().total_entries;
        t.delete_entry(first_key(&t)).unwrap();
        assert_eq!(t.overview().total_entries, before - 1);
    }

    #[test]
    fn switch_project_then_start_live_shows_the_running_entry() {
        let t = open("switch");
        let mut d = t.switch_project().unwrap();
        assert!(d.end.is_empty() && d.project.is_empty() && d.description.is_empty());
        d.project = "Next".into();

        let key = t.save_new_live(d).unwrap();
        let o = t.overview();
        let live = o.live.expect("live entry");
        assert_eq!((live.key, live.project.as_str()), (key.clone(), "Next"));
        let row = o.days[0].entries.iter().find(|e| e.key == key).unwrap();
        assert!(row.live);

        t.stop_live().unwrap();
        assert!(t.overview().live.is_none());
        assert!(!t.entry(key).unwrap().end.is_empty());
    }

    #[test]
    fn suggestions_offer_descriptions_used_before() {
        let t = open("suggest");
        let found = t.suggestions("".into(), "schulung".into());
        assert!(found.iter().any(|s| s.text == "Security-Schulung"));
    }

    #[test]
    fn keys_from_before_a_reload_change_nothing() {
        let t = open("stale");
        let key = first_key(&t);
        let before = t.overview().total_entries;
        t.reload().unwrap();
        assert!(t.delete_entry(key.clone()).is_err());
        assert!(t.entry(key).is_err());
        assert_eq!(t.overview().total_entries, before);
    }
}
