//! Which entries a view shows, and the totals over them.
//!
//! [`Filters`] holds the date range, the billable mode and the active accounts,
//! projects and tags. [`flatten`] turns a timesheet into the rows that pass them,
//! and [`totals`] / [`day_summaries`] / [`account_summaries`] total those rows up. The TUI and
//! any other front end share this, so every view reports the same numbers.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::edit::{format_hh_mm, live_end};
use crate::model::{EntryId, TimeEntry, TimesheetFile};

/// The values a filter section offers for `facet`: the known `names`, plus
/// [`NO_VALUE`] when some entry of `file` lacks the value.
pub fn offered(facet: Facet, names: &[String], file: &TimesheetFile) -> Vec<String> {
    let mut values = names.to_vec();
    if file.days.values().flatten().any(|e| facet.lacks_value(e)) {
        values.push(NO_VALUE.to_string());
    }
    values
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateFilter {
    All,
    /// The month starting at [`Filters::month`].
    Month,
    /// The Monday-to-Sunday week starting at [`Filters::week`].
    Week,
    Today,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BillableFilter {
    All,
    Billable,
    NonBillable,
}

impl BillableFilter {
    pub fn matches(self, billable: bool) -> bool {
        match self {
            Self::All => true,
            Self::Billable => billable,
            Self::NonBillable => !billable,
        }
    }
}

/// Member of an active set that stands for "no value": entries with a blank
/// account or project, or without tags. It is never part of the known-name
/// lists from [`crate::edit::collect_entry_metadata`].
pub const NO_VALUE: &str = "";

/// Active set with every name enabled, including [`NO_VALUE`].
pub fn all_active(names: &[String]) -> BTreeSet<String> {
    names
        .iter()
        .cloned()
        .chain(std::iter::once(NO_VALUE.to_string()))
        .collect()
}

/// First day of the month containing `date`.
pub fn month_start(date: NaiveDate) -> NaiveDate {
    date.with_day(1).expect("day 1 exists in every month")
}

/// Monday of the week containing `date`.
pub fn week_start(date: NaiveDate) -> NaiveDate {
    date - chrono::Duration::days(date.weekday().num_days_from_monday() as i64)
}

/// Carry an active set over to a freshly collected name list: names not in
/// `known` are enabled, names that disappeared are dropped. [`NO_VALUE`] is
/// left as the user set it.
pub fn sync_active(active: &mut BTreeSet<String>, known: &[String], current: &[String]) {
    for name in current.iter().filter(|n| !known.contains(n)) {
        active.insert(name.clone());
    }
    active.retain(|n| n == NO_VALUE || current.contains(n));
}

/// A filter section that narrows entries by one of their values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Facet {
    Account,
    Project,
    Tag,
}

impl Facet {
    pub const ALL: [Facet; 3] = [Facet::Account, Facet::Project, Facet::Tag];

    pub fn title(self) -> &'static str {
        match self {
            Self::Account => "Accounts",
            Self::Project => "Projects",
            Self::Tag => "Tags",
        }
    }

    /// Label for [`NO_VALUE`]: entries with a blank account / project, or no tags.
    pub fn none_label(self) -> &'static str {
        match self {
            Self::Account => "(no account)",
            Self::Project => "(no project)",
            Self::Tag => "(no tags)",
        }
    }

    pub fn display(self, name: &str) -> &str {
        if name == NO_VALUE { self.none_label() } else { name }
    }

    pub fn lacks_value(self, entry: &TimeEntry) -> bool {
        match self {
            Self::Account => entry.account.is_empty(),
            Self::Project => entry.project.is_empty(),
            Self::Tag => entry.tags.is_empty(),
        }
    }
}

/// Everything that decides whether an entry is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filters {
    pub date: DateFilter,
    /// First day of the month shown by [`DateFilter::Month`].
    pub month: NaiveDate,
    /// Monday of the week shown by [`DateFilter::Week`].
    pub week: NaiveDate,
    pub accounts: BTreeSet<String>,
    pub projects: BTreeSet<String>,
    pub tags: BTreeSet<String>,
    pub billable: BillableFilter,
}

impl Filters {
    /// Nothing filtered; the month and week ranges start at the ones containing `today`.
    pub fn new(today: NaiveDate, accounts: &[String], projects: &[String], tags: &[String]) -> Self {
        Self {
            date: DateFilter::All,
            month: month_start(today),
            week: week_start(today),
            accounts: all_active(accounts),
            projects: all_active(projects),
            tags: all_active(tags),
            billable: BillableFilter::All,
        }
    }

    pub fn matches_date(&self, date: NaiveDate, today: NaiveDate) -> bool {
        match self.date {
            DateFilter::All => true,
            DateFilter::Today => date == today,
            DateFilter::Month => month_start(date) == self.month,
            DateFilter::Week => week_start(date) == self.week,
        }
    }

    /// Blank accounts and projects, and entries without tags, are matched against
    /// [`NO_VALUE`], so "only ACME" really excludes entries that have no account.
    pub fn matches_entry(&self, entry: &TimeEntry) -> bool {
        if !self.billable.matches(entry.billable) {
            return false;
        }
        if !self.accounts.contains(&entry.account) || !self.projects.contains(&entry.project) {
            return false;
        }
        if entry.tags.is_empty() {
            self.tags.contains(NO_VALUE)
        } else {
            entry.tags.iter().any(|t| self.tags.contains(t))
        }
    }
}

impl Filters {
    pub fn active(&self, facet: Facet) -> &BTreeSet<String> {
        match facet {
            Facet::Account => &self.accounts,
            Facet::Project => &self.projects,
            Facet::Tag => &self.tags,
        }
    }

    pub fn active_mut(&mut self, facet: Facet) -> &mut BTreeSet<String> {
        match facet {
            Facet::Account => &mut self.accounts,
            Facet::Project => &mut self.projects,
            Facet::Tag => &mut self.tags,
        }
    }

    /// How many of `offered` are active in `facet`.
    pub fn active_count(&self, facet: Facet, offered: &[String]) -> usize {
        let active = self.active(facet);
        offered.iter().filter(|name| active.contains(*name)).count()
    }

    /// Switch one value of `facet` on or off.
    pub fn toggle(&mut self, facet: Facet, name: &str) {
        let active = self.active_mut(facet);
        if !active.remove(name) {
            active.insert(name.to_string());
        }
    }

    /// Show only `name` in `facet` (also switching off its "(no …)" entries).
    pub fn show_only(&mut self, facet: Facet, name: &str) {
        *self.active_mut(facet) = BTreeSet::from([name.to_string()]);
    }

    /// Show every value of `facet` again.
    pub fn show_all(&mut self, facet: Facet, offered: &[String]) {
        *self.active_mut(facet) = all_active(offered);
    }

    /// Keep only `name` active in `facet` — "(no account)" style entries are
    /// switched off too, so totals cover exactly that value. If it already is
    /// the only active one of `offered` (the values a front end lists), enable
    /// the whole section again.
    pub fn isolate(&mut self, facet: Facet, name: &str, offered: &[String]) {
        let only_this = self.active_count(facet, offered) == 1 && self.active(facet).contains(name);
        if only_this {
            self.show_all(facet, offered);
        } else {
            self.show_only(facet, name);
        }
    }

    /// Clear every filter: all dates, billable and non-billable, every value.
    /// The remembered month and week stay.
    pub fn reset(&mut self, accounts: &[String], projects: &[String], tags: &[String]) {
        self.date = DateFilter::All;
        self.billable = BillableFilter::All;
        self.accounts = all_active(accounts);
        self.projects = all_active(projects);
        self.tags = all_active(tags);
    }

    /// The month range's label, e.g. "Sep 2026".
    pub fn month_label(&self) -> String {
        self.month.format("%b %Y").to_string()
    }

    /// The week range's label, e.g. "KW 38 (14.09.)".
    pub fn week_label(&self) -> String {
        format!("{} ({})", self.week_number_label(), self.week.format("%d.%m."))
    }

    /// The ISO week alone, e.g. "KW 38".
    pub fn week_number_label(&self) -> String {
        format!("KW {}", self.week.iso_week().week())
    }

    /// Show the month containing `date`.
    pub fn set_month(&mut self, date: NaiveDate) {
        self.date = DateFilter::Month;
        self.month = month_start(date);
    }

    /// Show the week containing `date`.
    pub fn set_week(&mut self, date: NaiveDate) {
        self.date = DateFilter::Week;
        self.week = week_start(date);
    }

    /// Step the active week or month back (`delta < 0`) or forward. With no
    /// steppable range active (All, Today) this switches to the month filter
    /// and steps from the remembered month.
    pub fn step_period(&mut self, delta: i32) {
        if self.date == DateFilter::Week {
            self.set_week(self.week + chrono::Duration::weeks(delta as i64));
            return;
        }
        let months = chrono::Months::new(delta.unsigned_abs());
        let stepped = if delta < 0 {
            self.month.checked_sub_months(months)
        } else {
            self.month.checked_add_months(months)
        };
        self.set_month(stepped.unwrap_or(self.month));
    }
}

/// One entry that passes the filters, with its duration worked out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FlatRow {
    pub date: NaiveDate,
    /// Position of the entry within its day in the file.
    pub entry_index: usize,
    pub project: String,
    pub account: String,
    pub start: String,
    /// The entry's end, the current time for the live entry, or `"live"` for
    /// an open entry that is not being tracked.
    pub end_time: String,
    pub net_minutes: i64,
    pub break_mins: u32,
    pub billable: bool,
    pub description: String,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DaySummary {
    pub date: NaiveDate,
    pub entry_count: usize,
    pub total_minutes: i64,
    pub break_minutes: i64,
    pub billable_minutes: i64,
    pub projects: String,
}

/// The filtered entries of one account.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AccountSummary {
    /// [`NO_VALUE`] for entries without an account.
    pub account: String,
    pub entry_count: usize,
    pub total_minutes: i64,
    pub billable_minutes: i64,
    pub projects: String,
}

/// The entries of `file` that pass `filters`, in file order. `live` is the
/// entry being tracked right now and the current date and time: that entry
/// runs until then, or until 23:59 if it is on an earlier day ([`live_end`]).
pub fn flatten(
    file: &TimesheetFile,
    filters: &Filters,
    today: NaiveDate,
    live: Option<(EntryId, NaiveDateTime)>,
) -> Vec<FlatRow> {
    let mut rows = Vec::new();
    for (date, entries) in &file.days {
        if !filters.matches_date(*date, today) {
            continue;
        }
        for (entry_index, entry) in entries.iter().enumerate() {
            if !filters.matches_entry(entry) {
                continue;
            }
            let (end_time, net_minutes) = match live {
                Some((id, now)) if id == entry.id => {
                    let end = live_end(*date, now);
                    (format_hh_mm(end), entry.net_minutes_until(end).unwrap_or(0))
                }
                _ => (
                    entry.end_time.clone().unwrap_or_else(|| "live".to_string()),
                    entry.net_minutes().unwrap_or(0),
                ),
            };
            rows.push(FlatRow {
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
    rows
}

/// Minutes over all rows of a view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    pub total_minutes: i64,
    pub billable_minutes: i64,
}

impl Totals {
    pub fn non_billable_minutes(&self) -> i64 {
        self.total_minutes - self.billable_minutes
    }
}

/// Totals over all `rows`.
pub fn totals(rows: &[FlatRow]) -> Totals {
    rows.iter().fold(Totals::default(), |mut t, row| {
        t.total_minutes += row.net_minutes;
        if row.billable {
            t.billable_minutes += row.net_minutes;
        }
        t
    })
}

/// Totals per day, oldest day first.
pub fn day_summaries(rows: &[FlatRow]) -> Vec<DaySummary> {
    let mut by_date: BTreeMap<NaiveDate, (usize, i64, i64, i64, BTreeSet<String>)> =
        BTreeMap::new();
    for row in rows {
        let e = by_date.entry(row.date).or_default();
        e.0 += 1;
        e.1 += row.net_minutes;
        e.2 += row.break_mins as i64;
        if row.billable {
            e.3 += row.net_minutes;
        }
        if !row.project.is_empty() {
            e.4.insert(row.project.clone());
        }
    }
    by_date
        .into_iter()
        .map(|(date, (count, total, break_mins, bill, projs))| DaySummary {
            date,
            entry_count: count,
            total_minutes: total,
            break_minutes: break_mins,
            billable_minutes: bill,
            projects: projs.into_iter().collect::<Vec<_>>().join(", "),
        })
        .collect()
}

/// Totals per account, by name, with entries lacking an account last.
pub fn account_summaries(rows: &[FlatRow]) -> Vec<AccountSummary> {
    let mut by_account: BTreeMap<String, (usize, i64, i64, BTreeSet<String>)> = BTreeMap::new();
    for row in rows {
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
    summaries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn entry(account: &str, start: &str, end: Option<&str>, billable: bool, tags: &[&str]) -> TimeEntry {
        TimeEntry {
            id: EntryId::fresh(),
            project: format!("{account}-proj"),
            account: account.to_string(),
            start: start.to_string(),
            end_time: end.map(str::to_string),
            break_mins: 0,
            billable,
            description: String::new(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
        }
    }

    fn sheet() -> TimesheetFile {
        let mut days = BTreeMap::new();
        days.insert(
            date(2026, 9, 30),
            vec![
                entry("ACME", "08:00", Some("10:00"), true, &["dev"]),
                entry("", "10:00", Some("10:30"), false, &[]),
            ],
        );
        days.insert(date(2026, 10, 1), vec![entry("Beta", "09:00", Some("12:00"), true, &[])]);
        TimesheetFile { days }
    }

    fn unfiltered(file: &TimesheetFile) -> Filters {
        let (tags, projects, accounts, _) = crate::edit::collect_entry_metadata(file);
        Filters::new(date(2026, 9, 30), &accounts, &projects, &tags)
    }

    #[test]
    fn unfiltered_keeps_every_entry_in_file_order() {
        let file = sheet();
        let rows = flatten(&file, &unfiltered(&file), date(2026, 9, 30), None);
        let got: Vec<_> = rows.iter().map(|r| (r.date, r.entry_index, r.net_minutes)).collect();
        assert_eq!(
            got,
            vec![
                (date(2026, 9, 30), 0, 120),
                (date(2026, 9, 30), 1, 30),
                (date(2026, 10, 1), 0, 180),
            ]
        );
    }

    #[test]
    fn month_and_billable_combine() {
        let file = sheet();
        let mut filters = unfiltered(&file);
        filters.date = DateFilter::Month;
        filters.billable = BillableFilter::Billable;
        let rows = flatten(&file, &filters, date(2026, 9, 30), None);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].account, "ACME");
    }

    #[test]
    fn dropping_no_value_hides_entries_without_tags() {
        let file = sheet();
        let mut filters = unfiltered(&file);
        filters.tags.remove(NO_VALUE);
        let rows = flatten(&file, &filters, date(2026, 9, 30), None);
        assert_eq!(rows.iter().map(|r| r.account.as_str()).collect::<Vec<_>>(), ["ACME"]);
    }

    #[test]
    fn live_entry_runs_until_now() {
        let mut file = sheet();
        let open = entry("Beta", "13:00", None, true, &[]);
        let id = open.id;
        file.days.get_mut(&date(2026, 10, 1)).unwrap().push(open);
        let now = date(2026, 10, 1).and_hms_opt(14, 15, 0).unwrap();
        let rows = flatten(&file, &unfiltered(&file), date(2026, 10, 1), Some((id, now)));
        let live = rows.last().unwrap();
        assert_eq!((live.end_time.as_str(), live.net_minutes), ("14:15", 75));
    }

    #[test]
    fn a_live_entry_from_yesterday_runs_until_2359() {
        let mut file = sheet();
        let open = entry("Beta", "23:00", None, true, &[]);
        let id = open.id;
        file.days.get_mut(&date(2026, 10, 1)).unwrap().push(open);
        let now = date(2026, 10, 2).and_hms_opt(0, 5, 0).unwrap();
        let rows = flatten(&file, &unfiltered(&file), now.date(), Some((id, now)));
        let live = rows.iter().find(|r| r.start == "23:00").unwrap();
        assert_eq!((live.end_time.as_str(), live.net_minutes), ("23:59", 59));
    }

    #[test]
    fn day_and_account_totals() {
        let file = sheet();
        let rows = flatten(&file, &unfiltered(&file), date(2026, 9, 30), None);

        let days = day_summaries(&rows);
        assert_eq!(days.len(), 2);
        assert_eq!(
            (days[0].entry_count, days[0].total_minutes, days[0].billable_minutes),
            (2, 150, 120)
        );

        let accounts = account_summaries(&rows);
        let names: Vec<_> = accounts.iter().map(|a| a.account.as_str()).collect();
        assert_eq!(names, ["ACME", "Beta", NO_VALUE], "no-account row comes last");
        assert_eq!(accounts[1].total_minutes, 180);
    }

    #[test]
    fn a_day_lists_only_entries_with_a_project() {
        let mut file = sheet();
        file.days.get_mut(&date(2026, 9, 30)).unwrap()[1].project.clear();
        let rows = flatten(&file, &unfiltered(&file), date(2026, 9, 30), None);
        assert_eq!(day_summaries(&rows)[0].projects, "ACME-proj");
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn isolate_toggles_between_one_value_and_all() {
        let offered = names(&["ACME", "INT", NO_VALUE]);
        let mut f = Filters::new(date(2026, 9, 15), &names(&["ACME", "INT"]), &[], &[]);

        f.isolate(Facet::Account, "INT", &offered);
        assert_eq!(f.accounts, BTreeSet::from(["INT".to_string()]));

        f.isolate(Facet::Account, "INT", &offered);
        assert_eq!(f.accounts, all_active(&offered));
        assert!(f.accounts.contains(NO_VALUE));
    }

    #[test]
    fn toggle_switches_a_value_off_and_on() {
        let mut f = Filters::new(date(2026, 9, 15), &[], &[], &names(&["dev"]));
        f.toggle(Facet::Tag, "dev");
        assert!(!f.tags.contains("dev"));
        f.toggle(Facet::Tag, "dev");
        assert!(f.tags.contains("dev"));
    }

    #[test]
    fn step_period_crosses_the_year_and_starts_from_month() {
        let mut f = Filters::new(date(2026, 1, 15), &[], &[], &[]);
        f.step_period(-1);
        assert_eq!((f.date, f.month), (DateFilter::Month, date(2025, 12, 1)));

        f.set_week(date(2026, 1, 1));
        f.step_period(-1);
        assert_eq!((f.date, f.week), (DateFilter::Week, date(2025, 12, 22)));
    }

    #[test]
    fn reset_enables_everything_but_keeps_the_period() {
        let accounts = names(&["ACME"]);
        let mut f = Filters::new(date(2026, 9, 15), &accounts, &[], &[]);
        f.set_month(date(2026, 3, 9));
        f.billable = BillableFilter::Billable;
        f.accounts.clear();

        f.reset(&accounts, &[], &[]);
        assert_eq!((f.date, f.billable), (DateFilter::All, BillableFilter::All));
        assert_eq!(f.accounts, all_active(&accounts));
        assert_eq!(f.month, date(2026, 3, 1));
    }
}
