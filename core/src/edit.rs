use std::collections::BTreeSet;

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

use crate::model::{EntryId, TimeEntry, TimesheetFile, has_time_entries};
use crate::suggest::{collect_description_history, DescriptionUse};

/// Seed values carried into a freshly-created TimeEntry.
#[derive(Debug, Default)]
pub struct EntryDefaults {
    pub project: String,
    pub account: String,
    pub billable: bool,
    pub description: String,
    pub tags: Vec<String>,
}

/// Returns field values from the chronologically last entry in `file`,
/// or safe defaults when the sheet is empty.
pub fn last_entry_defaults(file: &TimesheetFile) -> EntryDefaults {
    file.days
        .values()
        .next_back()
        .and_then(|v| v.last())
        .map(|e| EntryDefaults {
            project: e.project.clone(),
            account: e.account.clone(),
            billable: e.billable,
            description: e.description.clone(),
            tags: e.tags.clone(),
        })
        .unwrap_or_else(|| EntryDefaults {
            billable: true,
            ..Default::default()
        })
}

/// Default span between start and end for a new entry.
pub const DEFAULT_ENTRY_DURATION_MINS: i64 = 15;

/// Upper bound for break minutes (one full day).
pub const MAX_BREAK_MINUTES: u32 = 24 * 60;

/// Rounds `time` to the nearest 15-minute mark (seconds included in the tie-break).
pub fn round_to_nearest_quarter_hour(time: NaiveTime) -> NaiveTime {
    let total_mins = time.num_seconds_from_midnight() as f64 / 60.0;
    let rounded_mins = (total_mins / 15.0).round() as i64 * 15;
    let wrapped = rounded_mins.rem_euclid(24 * 60) as u32;
    NaiveTime::from_hms_opt(wrapped / 60, wrapped % 60, 0).unwrap()
}

pub fn format_hh_mm(time: NaiveTime) -> String {
    format!("{:02}:{:02}", time.hour(), time.minute())
}

/// The end a live entry on `date` has at `now`: the current minute, or 23:59
/// once its day is over (HH:MM has no 24:00).
pub fn live_end(date: NaiveDate, now: NaiveDateTime) -> NaiveTime {
    if date < now.date() {
        NaiveTime::from_hms_opt(23, 59, 0).unwrap()
    } else {
        now.time()
    }
}

/// At midnight a live entry on an earlier day is split: it ends at 23:59 and
/// this copy for today, starting 00:00, takes over live tracking.
pub fn live_continuation(source: &TimeEntry) -> TimeEntry {
    clone_entry_for_new(source, NaiveTime::MIN, true)
}

/// Start/end strings for a brand-new entry anchored at `now`.
pub fn default_entry_times_at(now: NaiveTime) -> (String, String) {
    let start = round_to_nearest_quarter_hour(now);
    let end = start + Duration::minutes(DEFAULT_ENTRY_DURATION_MINS);
    (format_hh_mm(start), format_hh_mm(end))
}

/// Whether live tracking may continue the entry itself: only the newest entry
/// of today, and only once it has started. Any other entry would grow by the
/// hours until now, and one that starts later would end before its start, so
/// tracking starts a copy of it for today instead (`L` in the TUI, Track from
/// now in the apps).
pub fn resumes_in_place(file: &TimesheetFile, date: NaiveDate, index: usize, now: NaiveDateTime) -> bool {
    // Compare parsed times: as strings "9:00" would beat "13:00", and an entry
    // whose start does not parse is never the newest.
    date == now.date()
        && file
            .days
            .get(&date)
            .and_then(|entries| {
                entries
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| e.try_parse_start().ok().map(|start| (i, start)))
                    .max_by_key(|&(_, start)| start)
            })
            .is_some_and(|(newest, start)| newest == index && start <= now.time())
}

/// Last entry on a specific day, if any.
pub fn last_entry_on_date(file: &TimesheetFile, date: NaiveDate) -> Option<TimeEntry> {
    file.days.get(&date).and_then(|entries| entries.last().cloned())
}

/// Clone an entry for quick creation: copies metadata fields and sets start to now.
/// A live entry starts at the current minute, where the previous live entry
/// ends, so the two neither overlap nor leave a gap; otherwise the start is
/// rounded to the quarter hour and the entry gets the default duration.
pub fn clone_entry_for_new(source: &TimeEntry, now: NaiveTime, live: bool) -> TimeEntry {
    let (start, end_time) = if live {
        (format_hh_mm(now), None)
    } else {
        let start = round_to_nearest_quarter_hour(now);
        let end = start + Duration::minutes(DEFAULT_ENTRY_DURATION_MINS);
        (format_hh_mm(start), Some(format_hh_mm(end)))
    };
    TimeEntry {
        id: EntryId::fresh(),
        project: source.project.clone(),
        account: source.account.clone(),
        start,
        end_time,
        break_mins: 0,
        billable: source.billable,
        description: source.description.clone(),
        tags: source.tags.clone(),
    }
}

/// Builds a new `TimeEntry` with the same defaults as the TUI creation flow (`n`).
pub fn default_new_entry(file: &TimesheetFile, now: NaiveTime) -> TimeEntry {
    let defaults = last_entry_defaults(file);
    let (start, end_time) = default_entry_times_at(now);
    TimeEntry {
        id: EntryId::fresh(),
        project: defaults.project,
        account: defaults.account,
        start,
        end_time: Some(end_time),
        break_mins: 0,
        billable: defaults.billable,
        description: defaults.description,
        tags: defaults.tags,
    }
}

/// When `file` has no time entries, inserts one default entry for `today`.
pub fn seed_today_if_empty(
    file: &mut TimesheetFile,
    today: NaiveDate,
    now: NaiveTime,
) -> bool {
    if has_time_entries(file) {
        return false;
    }
    let entry = default_new_entry(file, now);
    file.days.entry(today).or_default().push(entry);
    true
}

pub fn clamp_break_minutes(minutes: u32) -> u32 {
    minutes.min(MAX_BREAK_MINUTES)
}

pub fn parse_time_field(raw: &str) -> (NaiveTime, Option<String>) {
    match NaiveTime::parse_from_str(raw, "%H:%M") {
        Ok(t) => (t, None),
        Err(_) => (
            NaiveTime::from_hms_opt(9, 0, 0).unwrap(),
            Some(format!(
                "Invalid time '{raw}', use HH:MM — editing as 09:00"
            )),
        ),
    }
}

pub fn build_list_items(known: &[String], current: &str) -> (Vec<String>, usize) {
    let mut items = vec![String::new()];
    for v in known {
        if !v.is_empty() && !items.iter().any(|x| x == v) {
            items.push(v.clone());
        }
    }
    if !current.is_empty() && !items.iter().any(|p| p == current) {
        items.push(current.to_string());
    }
    let cursor = items.iter().position(|p| p == current).unwrap_or(0);
    (items, cursor)
}

pub fn collect_entry_metadata(
    file: &TimesheetFile,
) -> (Vec<String>, Vec<String>, Vec<String>, Vec<DescriptionUse>) {
    let mut tags = BTreeSet::new();
    let mut projects = BTreeSet::new();
    let mut accounts = BTreeSet::new();
    for entries in file.days.values() {
        for entry in entries {
            for tag in &entry.tags {
                if !tag.is_empty() {
                    tags.insert(tag.clone());
                }
            }
            if !entry.project.is_empty() {
                projects.insert(entry.project.clone());
            }
            if !entry.account.is_empty() {
                accounts.insert(entry.account.clone());
            }
        }
    }
    (
        tags.into_iter().collect(),
        projects.into_iter().collect(),
        accounts.into_iter().collect(),
        collect_description_history(file),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeSegment {
    Hour,
    Minute,
}

pub fn adjust_time(time: NaiveTime, segment: TimeSegment, delta: i32, fine: bool) -> NaiveTime {
    match segment {
        TimeSegment::Hour => {
            let h = (time.hour() as i32 + delta).rem_euclid(24) as u32;
            time.with_hour(h).unwrap_or(time)
        }
        TimeSegment::Minute => {
            let step = if fine { 1 } else { 5 };
            let total = (time.hour() * 60 + time.minute()) as i32 + delta * step;
            let wrapped = total.rem_euclid(24 * 60) as u32;
            NaiveTime::from_hms_opt(wrapped / 60, wrapped % 60, 0).unwrap_or(time)
        }
    }
}

pub fn ordered_selected_tags(
    tag_order: &[String],
    items: &[String],
    selected: &BTreeSet<String>,
) -> Vec<String> {
    let mut tags: Vec<String> = tag_order
        .iter()
        .filter(|t| selected.contains(*t))
        .cloned()
        .collect();
    for t in items {
        if selected.contains(t) && !tags.iter().any(|x| x == t) {
            tags.push(t.clone());
        }
    }
    tags
}

pub fn apply_pending_tag_add(
    items: &mut Vec<String>,
    selected: &mut BTreeSet<String>,
    tag_order: &mut Vec<String>,
    value: &str,
) -> Option<usize> {
    let tag = value.trim().to_string();
    if tag.is_empty() {
        return None;
    }
    if !items.iter().any(|t| t == &tag) {
        items.push(tag.clone());
    }
    if !tag_order.iter().any(|t| t == &tag) {
        tag_order.push(tag.clone());
    }
    selected.insert(tag);
    Some(items.len().saturating_sub(1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    use chrono::NaiveDate;

    use crate::model::TimeEntry;

    fn sample_entry() -> TimeEntry {
        TimeEntry {
            id: EntryId::fresh(),
            project: "Alpha".into(),
            account: "ACC-1".into(),
            start: "09:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 30,
            billable: true,
            description: "Work".into(),
            tags: vec!["backend".into(), "dev".into()],
        }
    }

    #[test]
    fn parse_time_field_accepts_valid_hh_mm() {
        let (t, warn) = parse_time_field("14:30");
        assert_eq!(t, NaiveTime::from_hms_opt(14, 30, 0).unwrap());
        assert!(warn.is_none());
    }

    #[test]
    fn parse_time_field_warns_on_invalid() {
        let (t, warn) = parse_time_field("25:99");
        assert_eq!(t, NaiveTime::from_hms_opt(9, 0, 0).unwrap());
        assert!(warn.unwrap().contains("25:99"));
    }

    #[test]
    fn clamp_break_minutes_caps_at_one_day() {
        assert_eq!(clamp_break_minutes(30), 30);
        assert_eq!(clamp_break_minutes(9999), MAX_BREAK_MINUTES);
    }

    #[test]
    fn build_list_items_puts_none_first_and_selects_empty_current() {
        let known = vec!["Beta".into(), "Alpha".into()];
        let (items, cursor) = build_list_items(&known, "");
        assert_eq!(items[0], "");
        assert_eq!(cursor, 0);
        assert!(items.contains(&"Alpha".to_string()));
    }

    #[test]
    fn build_list_items_includes_unknown_current_value() {
        let known = vec!["Alpha".into()];
        let (items, cursor) = build_list_items(&known, "Custom");
        assert_eq!(cursor, items.iter().position(|p| p == "Custom").unwrap());
    }

    #[test]
    fn collect_entry_metadata_skips_empty_strings() {
        let mut days = BTreeMap::new();
        days.insert(
            NaiveDate::from_ymd_opt(2026, 6, 24).unwrap(),
            vec![TimeEntry {
                project: String::new(),
                account: String::new(),
                description: String::new(),
                tags: vec![String::new(), "dev".into()],
                ..sample_entry()
            }],
        );
        let file = TimesheetFile {
            days,
        };
        let (tags, projects, accounts, descriptions) = collect_entry_metadata(&file);
        assert!(!projects.iter().any(|s| s.is_empty()));
        assert!(!accounts.iter().any(|s| s.is_empty()));
        assert!(descriptions.is_empty());
        assert!(!tags.iter().any(|s| s.is_empty()));
        assert!(tags.iter().any(|t| t == "dev"));
        assert!(projects.is_empty());
    }

    #[test]
    fn adjust_time_minute_step_wraps_midnight() {
        let t = NaiveTime::from_hms_opt(23, 58, 0).unwrap();
        let adjusted = adjust_time(t, TimeSegment::Minute, 1, false);
        assert_eq!(adjusted, NaiveTime::from_hms_opt(0, 3, 0).unwrap());
    }

    #[test]
    fn ordered_selected_tags_preserves_entry_order() {
        let tag_order = vec!["port".into(), "dev".into(), "bench".into()];
        let items = vec![
            "backend".into(),
            "bench".into(),
            "dev".into(),
            "port".into(),
        ];
        let selected: BTreeSet<String> = ["port", "bench"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            ordered_selected_tags(&tag_order, &items, &selected),
            vec!["port", "bench"]
        );
    }

    #[test]
    fn ordered_selected_tags_appends_newly_selected() {
        let tag_order = vec!["dev".into()];
        let items = vec!["dev".into(), "new".into()];
        let selected: BTreeSet<String> = ["dev", "new"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            ordered_selected_tags(&tag_order, &items, &selected),
            vec!["dev", "new"]
        );
    }

    #[test]
    fn apply_pending_tag_add_inserts_and_returns_cursor() {
        let mut items = vec!["dev".into()];
        let mut selected = BTreeSet::new();
        let mut tag_order = vec!["dev".into()];
        let cursor = apply_pending_tag_add(&mut items, &mut selected, &mut tag_order, "  new  ");
        assert_eq!(cursor, Some(1));
        assert!(selected.contains("new"));
        assert_eq!(tag_order, vec!["dev", "new"]);
        assert_eq!(items, vec!["dev", "new"]);
    }

    #[test]
    fn apply_pending_tag_add_ignores_blank() {
        let mut items = vec!["dev".into()];
        let mut selected = BTreeSet::new();
        let mut tag_order = vec!["dev".into()];
        assert!(apply_pending_tag_add(&mut items, &mut selected, &mut tag_order, "   ").is_none());
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn round_to_nearest_quarter_hour_rounds_to_closest_interval() {
        let t = |h, m, s| NaiveTime::from_hms_opt(h, m, s).unwrap();
        assert_eq!(round_to_nearest_quarter_hour(t(10, 7, 0)), t(10, 0, 0));
        assert_eq!(round_to_nearest_quarter_hour(t(10, 8, 0)), t(10, 15, 0));
        assert_eq!(round_to_nearest_quarter_hour(t(10, 22, 0)), t(10, 15, 0));
        assert_eq!(round_to_nearest_quarter_hour(t(10, 23, 0)), t(10, 30, 0));
    }

    #[test]
    fn default_entry_times_at_applies_default_duration() {
        let now = NaiveTime::from_hms_opt(10, 8, 0).unwrap();
        let (start, end) = default_entry_times_at(now);
        assert_eq!(start, "10:15");
        assert_eq!(end, "10:30");
    }

    #[test]
    fn last_entry_defaults_returns_empty_sheet_fallback() {
        let file = TimesheetFile {
            days: BTreeMap::new(),
        };
        let d = last_entry_defaults(&file);
        assert_eq!(d.project, "");
        assert_eq!(d.account, "");
        assert!(d.billable);
        assert!(d.description.is_empty());
        assert!(d.tags.is_empty());
    }

    #[test]
    fn last_entry_defaults_uses_last_date_and_last_entry() {
        let mut days = BTreeMap::new();
        days.insert(
            NaiveDate::from_ymd_opt(2026, 6, 23).unwrap(),
            vec![TimeEntry {
                project: "Old".into(),
                account: "OLD".into(),
                billable: false,
                tags: vec!["legacy".into()],
                ..sample_entry()
            }],
        );
        days.insert(
            NaiveDate::from_ymd_opt(2026, 6, 24).unwrap(),
            vec![
                TimeEntry {
                    project: "First".into(),
                    account: "ACC-A".into(),
                    billable: true,
                    tags: vec!["a".into()],
                    ..sample_entry()
                },
                TimeEntry {
                    project: "Latest".into(),
                    account: "ACC-B".into(),
                    billable: false,
                    tags: vec!["x".into(), "y".into()],
                    ..sample_entry()
                },
            ],
        );
        let file = TimesheetFile {
            days,
        };
        let d = last_entry_defaults(&file);
        assert_eq!(d.project, "Latest");
        assert_eq!(d.account, "ACC-B");
        assert!(!d.billable);
        assert_eq!(d.description, "Work");
        assert_eq!(d.tags, vec!["x", "y"]);
    }

    #[test]
    fn default_new_entry_uses_empty_sheet_fallback() {
        let file = TimesheetFile {
            days: BTreeMap::new(),
        };
        let now = NaiveTime::from_hms_opt(10, 8, 0).unwrap();
        let entry = default_new_entry(&file, now);
        assert!(entry.project.is_empty());
        assert!(entry.account.is_empty());
        assert!(entry.billable);
        assert!(entry.tags.is_empty());
        assert_eq!(entry.start, "10:15");
        assert_eq!(entry.end_time, Some("10:30".into()));
    }

    #[test]
    fn seed_today_if_empty_inserts_entry_on_today() {
        let mut file = TimesheetFile {
            days: BTreeMap::new(),
        };
        let today = NaiveDate::from_ymd_opt(2026, 6, 28).unwrap();
        let now = NaiveTime::from_hms_opt(9, 0, 0).unwrap();
        assert!(seed_today_if_empty(&mut file, today, now));
        assert_eq!(file.days[&today].len(), 1);
        assert_eq!(file.days[&today][0].start, "09:00");
    }

    #[test]
    fn seed_today_if_empty_noop_when_entries_exist() {
        let mut days = BTreeMap::new();
        days.insert(
            NaiveDate::from_ymd_opt(2026, 6, 27).unwrap(),
            vec![sample_entry()],
        );
        let mut file = TimesheetFile {
            days,
        };
        let today = NaiveDate::from_ymd_opt(2026, 6, 28).unwrap();
        assert!(!seed_today_if_empty(&mut file, today, NaiveTime::from_hms_opt(9, 0, 0).unwrap()));
        assert!(!file.days.contains_key(&today));
    }

    #[test]
    fn only_todays_newest_entry_resumes_in_place() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
        let entry = |start: &str| TimeEntry {
            id: EntryId::fresh(),
            project: "P".into(),
            account: "A".into(),
            start: start.into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let mut file = TimesheetFile { days: Default::default() };
        file.days.insert(today, vec![entry("13:00"), entry("09:00")]);
        file.days.insert(today.pred_opt().unwrap(), vec![entry("09:00")]);
        let now = today.and_hms_opt(14, 0, 0).unwrap();

        assert!(resumes_in_place(&file, today, 0, now), "13:00 is the newest, wherever it sits");
        assert!(!resumes_in_place(&file, today, 1, now));
        assert!(!resumes_in_place(&file, today.pred_opt().unwrap(), 0, now));
    }

    #[test]
    fn an_entry_that_starts_later_today_does_not_resume_in_place() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
        let mut planned = TimeEntry {
            id: EntryId::fresh(),
            project: "P".into(),
            account: "A".into(),
            start: "16:00".into(),
            end_time: Some("17:00".into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let mut file = TimesheetFile { days: Default::default() };
        file.days.insert(today, vec![planned.clone()]);

        assert!(!resumes_in_place(&file, today, 0, today.and_hms_opt(14, 5, 0).unwrap()));
        assert!(resumes_in_place(&file, today, 0, today.and_hms_opt(16, 0, 0).unwrap()), "it has started");

        planned.start = "14:05".into();
        file.days.insert(today, vec![planned]);
        assert!(resumes_in_place(&file, today, 0, today.and_hms_opt(14, 5, 30).unwrap()));
    }

    #[test]
    fn newest_entry_is_found_by_time_not_by_text() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
        let entry = |start: &str| TimeEntry {
            id: EntryId::fresh(),
            project: "P".into(),
            account: "A".into(),
            start: start.into(),
            end_time: None,
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        let mut file = TimesheetFile { days: Default::default() };
        file.days.insert(today, vec![entry("9:00"), entry("13:00"), entry("bad")]);
        let now = today.and_hms_opt(14, 0, 0).unwrap();

        assert!(resumes_in_place(&file, today, 1, now), "13:00 is later than 9:00");
        assert!(!resumes_in_place(&file, today, 0, now));
        assert!(!resumes_in_place(&file, today, 2, now), "an unparsable start is never the newest");
    }

    #[test]
    fn a_live_entry_ends_at_2359_once_its_day_is_over() {
        let day = NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
        let now = day.succ_opt().unwrap().and_hms_opt(0, 5, 30).unwrap();
        assert_eq!(format_hh_mm(live_end(day, now)), "23:59");
        assert_eq!(format_hh_mm(live_end(now.date(), now)), "00:05");
    }

    #[test]
    fn live_continuation_starts_at_midnight_with_the_same_fields() {
        let mut source = sample_entry();
        source.break_mins = 30;
        let next = live_continuation(&source);
        assert_eq!(next.start, "00:00");
        assert_eq!(next.end_time, None);
        assert_eq!(next.break_mins, 0);
        assert_ne!(next.id, source.id);
        assert_eq!(
            (&next.project, &next.account, &next.description, &next.tags, next.billable),
            (&source.project, &source.account, &source.description, &source.tags, source.billable)
        );
    }

    #[test]
    fn live_clone_starts_at_the_current_minute() {
        let source = sample_entry();
        let now = NaiveTime::from_hms_opt(14, 8, 42).unwrap();
        let live = clone_entry_for_new(&source, now, true);
        assert_eq!(live.start, "14:08");
        assert_eq!(live.end_time, None);
        let draft = clone_entry_for_new(&source, now, false);
        assert_eq!(draft.start, "14:15");
        assert!(draft.end_time.is_some());
    }
}
