use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::NaiveDate;
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

/// In-memory identity of a time entry. Never serialized; every entry gets a
/// fresh id when constructed or parsed. All app state that needs to refer to
/// an entry across mutations (live tracking, undo, the edit session) stores
/// an `EntryId` and resolves it to a position on demand, so re-sorting a
/// day's `Vec<TimeEntry>` can never invalidate a reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntryId(u64);

impl EntryId {
    pub fn fresh() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// The id as a number, for front ends that hand it across a language
    /// boundary and back ([`EntryId::from_raw`]).
    pub fn raw(self) -> u64 {
        self.0
    }

    /// Only for numbers obtained from [`EntryId::raw`]; never invent ids.
    pub fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimeEntry {
    #[serde(skip, default = "EntryId::fresh")]
    pub id: EntryId,
    pub project: String,
    pub account: String,
    pub start: String,
    #[serde(rename = "end")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_time: Option<String>,
    #[serde(default, rename = "break")]
    pub break_mins: u32,
    #[serde(default = "default_true")]
    pub billable: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimesheetFile {
    #[serde(flatten)]
    pub days: BTreeMap<NaiveDate, Vec<TimeEntry>>,
}

impl TimeEntry {
    pub fn try_parse_start(&self) -> Result<NaiveTime, String> {
        NaiveTime::parse_from_str(&self.start, "%H:%M")
            .map_err(|_| format!("Invalid start time '{}', use HH:MM", self.start))
    }

    pub fn try_parse_end(&self) -> Result<Option<NaiveTime>, String> {
        match &self.end_time {
            None => Ok(None),
            Some(end) => NaiveTime::parse_from_str(end, "%H:%M")
                .map(Some)
                .map_err(|_| format!("Invalid end time '{end}', use HH:MM")),
        }
    }

    /// Net minutes when `end` is known. Returns `None` if start is invalid or arithmetic overflows.
    pub fn net_minutes_until(&self, end: NaiveTime) -> Option<i64> {
        let start = self.try_parse_start().ok()?;
        let duration_mins = (end - start).num_minutes();
        duration_mins.checked_sub(self.break_mins as i64)
    }

    /// Net minutes for a completed entry (`end_time` set). In-progress entries return `None`.
    pub fn net_minutes(&self) -> Option<i64> {
        let end = self.try_parse_end().ok()??;
        self.net_minutes_until(end)
    }
}

fn format_end_display(end_time: &Option<String>) -> String {
    end_time
        .clone()
        .unwrap_or_else(|| "live".to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationKind {
    Overlap { other_index: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryValidation {
    pub date: NaiveDate,
    pub index: usize,
    pub kind: ValidationKind,
}

struct ParsedEntry {
    index: usize,
    start: NaiveTime,
    end: NaiveTime,
}

pub fn validate_timesheet(file: &TimesheetFile) -> Vec<EntryValidation> {
    file.days
        .iter()
        .flat_map(|(date, entries)| validate_day(*date, entries))
        .collect()
}

fn validate_day(date: NaiveDate, entries: &[TimeEntry]) -> Vec<EntryValidation> {
    let mut parsed = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let Ok(start) = entry.try_parse_start() else {
            continue;
        };
        let Ok(Some(end)) = entry.try_parse_end() else {
            continue;
        };
        if end <= start {
            continue;
        }
        parsed.push(ParsedEntry { index, start, end });
    }

    parsed.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then(a.end.cmp(&b.end))
            .then(a.index.cmp(&b.index))
    });

    let mut issues = Vec::new();
    for i in 0..parsed.len() {
        for j in (i + 1)..parsed.len() {
            let a = &parsed[i];
            let b = &parsed[j];
            if b.start >= a.end {
                break;
            }
            if a.start < b.end && b.start < a.end {
                issues.push(EntryValidation {
                    date,
                    index: a.index,
                    kind: ValidationKind::Overlap {
                        other_index: b.index,
                    },
                });
                issues.push(EntryValidation {
                    date,
                    index: b.index,
                    kind: ValidationKind::Overlap {
                        other_index: a.index,
                    },
                });
            }
        }
    }
    issues
}

pub fn format_overlap_detail(
    date: NaiveDate,
    index: usize,
    entry: &TimeEntry,
    other_index: usize,
    other: &TimeEntry,
) -> String {
    format!(
        "Overlap on {}: entry {} ({}–{}) overlaps entry {} ({}–{})",
        date.format("%a %d.%m.%Y"),
        index,
        entry.start,
        format_end_display(&entry.end_time),
        other_index,
        other.start,
        format_end_display(&other.end_time),
    )
}

pub fn collect_overlap_warnings(file: &TimesheetFile) -> Vec<String> {
    let issues = validate_timesheet(file);
    let mut warnings = Vec::new();
    for issue in &issues {
        let ValidationKind::Overlap { other_index } = issue.kind;
        if issue.index >= other_index {
            continue;
        }
        let Some(entries) = file.days.get(&issue.date) else {
            continue;
        };
        let Some(entry) = entries.get(issue.index) else {
            continue;
        };
        let Some(other) = entries.get(other_index) else {
            continue;
        };
        warnings.push(format_overlap_detail(
            issue.date,
            issue.index,
            entry,
            other_index,
            other,
        ));
    }
    warnings
}

pub fn validation_status_summary(issues: &[EntryValidation]) -> String {
    let mut days: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    for issue in issues {
        *days.entry(issue.date).or_default() += 1;
    }
    let entry_count = issues
        .iter()
        .map(|i| (i.date, i.index))
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    if days.len() == 1 {
        let (date, _) = days.iter().next().unwrap();
        format!(
            "{entry_count} overlapping entries on {}",
            date.format("%a %d.%m.%Y")
        )
    } else {
        format!(
            "{entry_count} overlapping entries across {} days",
            days.len()
        )
    }
}

pub fn has_time_entries(file: &TimesheetFile) -> bool {
    file.days.values().any(|entries| !entries.is_empty())
}

fn compare_entries_by_start(a: &TimeEntry, b: &TimeEntry) -> std::cmp::Ordering {
    match (a.try_parse_start(), b.try_parse_start()) {
        (Ok(ta), Ok(tb)) => ta.cmp(&tb),
        (Ok(_), Err(_)) => std::cmp::Ordering::Less,
        (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
        (Err(_), Err(_)) => std::cmp::Ordering::Equal,
    }
}

/// Sort entries ascending by start time. Stable, so equal (or equally
/// unparseable) start times keep their file order and repeated sorts are
/// the identity. Entry identity lives in `TimeEntry::id`, so no remap is
/// needed — nothing may hold a positional index across this call.
pub fn sort_day_entries_by_start(entries: &mut [TimeEntry]) {
    entries.sort_by(compare_entries_by_start);
}

pub fn sort_timesheet_by_start(file: &mut TimesheetFile) {
    for entries in file.days.values_mut() {
        sort_day_entries_by_start(entries);
    }
}

pub fn format_hm(total_minutes: i64) -> String {
    let h = total_minutes / 60;
    let m = total_minutes % 60;
    format!("{h}h {m:02}min")
}

pub fn save_timesheet(path: &Path, file: &mut TimesheetFile) -> io::Result<()> {
    std::fs::write(path, timesheet_yaml(file)?)
}

/// Parses timesheet file contents. Every reader of a timesheet goes through
/// here: only `true` and `false` are booleans, as in the YAML 1.2 rules
/// [`timesheet_yaml`] writes with, so a value it leaves unquoted (`no`, `on`,
/// `y`) reads back as the same string.
pub fn parse_timesheet(contents: &str) -> Result<TimesheetFile, serde_saphyr::Error> {
    let mut options = serde_saphyr::Options::default();
    options.strict_booleans = true;
    serde_saphyr::from_str_with_options(contents, options)
}

/// The file contents [`save_timesheet`] writes (it sorts `file` first).
pub fn timesheet_yaml(file: &mut TimesheetFile) -> io::Result<String> {
    sort_timesheet_by_start(file);
    // YAML 1.2 rules: dates and times stay unquoted (`2026-09-01:`, `end: 12:00`),
    // as every rtime version has written them; no `%YAML` directive.
    let mut options = serde_saphyr::SerializerOptions::default();
    options.yaml_12 = true;
    options.no_lang_directive = true;
    serde_saphyr::to_string_with_options(file, options)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(start: &str, end: &str) -> TimeEntry {
        TimeEntry {
            id: EntryId::fresh(),
            project: "P".into(),
            account: "A".into(),
            start: start.into(),
            end_time: Some(end.into()),
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        }
    }

    fn overlap_indices(issues: &[EntryValidation]) -> Vec<usize> {
        let mut indices: Vec<_> = issues.iter().map(|i| i.index).collect();
        indices.sort_unstable();
        indices.dedup();
        indices
    }

    #[test]
    fn validate_day_no_overlap() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let entries = vec![entry("09:00", "12:00"), entry("13:00", "17:00")];
        assert!(validate_day(date, &entries).is_empty());
    }

    #[test]
    fn validate_day_partial_overlap() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let entries = vec![entry("09:00", "12:00"), entry("11:00", "13:00")];
        assert_eq!(overlap_indices(&validate_day(date, &entries)), vec![0, 1]);
    }

    #[test]
    fn validate_day_one_contains_another() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let entries = vec![entry("09:00", "17:00"), entry("10:00", "12:00")];
        assert_eq!(overlap_indices(&validate_day(date, &entries)), vec![0, 1]);
    }

    #[test]
    fn validate_day_touching_boundary_ok() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let entries = vec![entry("09:00", "12:00"), entry("12:00", "13:00")];
        assert!(validate_day(date, &entries).is_empty());
    }

    #[test]
    fn validate_day_middle_overlaps_both() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let entries = vec![
            entry("09:00", "11:00"),
            entry("10:00", "12:00"),
            entry("11:30", "13:00"),
        ];
        assert_eq!(overlap_indices(&validate_day(date, &entries)), vec![0, 1, 2]);
    }

    #[test]
    fn validate_day_skips_unparseable_time() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let entries = vec![entry("bad", "12:00"), entry("11:00", "13:00")];
        assert!(validate_day(date, &entries).is_empty());
    }

    #[test]
    fn validation_status_summary_single_day() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let issues = vec![
            EntryValidation {
                date,
                index: 0,
                kind: ValidationKind::Overlap { other_index: 1 },
            },
            EntryValidation {
                date,
                index: 1,
                kind: ValidationKind::Overlap { other_index: 0 },
            },
        ];
        let summary = validation_status_summary(&issues);
        assert!(summary.contains("2 overlapping entries"));
        assert!(summary.contains("24.06.2026"));
    }

    #[test]
    fn validation_status_summary_multi_day() {
        let day1 = NaiveDate::from_ymd_opt(2026, 6, 23).unwrap();
        let day2 = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let issues = vec![
            EntryValidation {
                date: day1,
                index: 0,
                kind: ValidationKind::Overlap { other_index: 1 },
            },
            EntryValidation {
                date: day1,
                index: 1,
                kind: ValidationKind::Overlap { other_index: 0 },
            },
            EntryValidation {
                date: day2,
                index: 0,
                kind: ValidationKind::Overlap { other_index: 1 },
            },
            EntryValidation {
                date: day2,
                index: 1,
                kind: ValidationKind::Overlap { other_index: 0 },
            },
        ];
        let summary = validation_status_summary(&issues);
        assert!(summary.contains("4 overlapping entries"));
        assert!(summary.contains("2 days"));
    }

    #[test]
    fn collect_overlap_warnings_lists_pairs() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let mut days = BTreeMap::new();
        days.insert(
            date,
            vec![entry("09:00", "12:00"), entry("11:00", "13:00")],
        );
        let file = TimesheetFile {
            days,
        };
        let warnings = collect_overlap_warnings(&file);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("24.06.2026"));
        assert!(warnings[0].contains("09:00"));
    }

    #[test]
    fn net_minutes_none_when_end_missing() {
        let entry = TimeEntry {
            id: EntryId::fresh(),
            project: "P".into(),
            account: "A".into(),
            start: "09:00".into(),
            end_time: None,
            break_mins: 0,
            billable: true,
            description: String::new(),
            tags: Vec::new(),
        };
        assert_eq!(entry.net_minutes(), None);
    }

    #[test]
    fn validate_day_skips_in_progress_entry() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let mut in_progress = entry("09:00", "12:00");
        in_progress.end_time = None;
        let entries = vec![in_progress, entry("13:00", "17:00")];
        assert!(validate_day(date, &entries).is_empty());
    }

    #[test]
    fn round_trip_serialization_without_end() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let mut days = BTreeMap::new();
        days.insert(
            date,
            vec![TimeEntry {
                id: EntryId::fresh(),
                project: "P".into(),
                account: "A".into(),
                start: "09:00".into(),
                end_time: None,
                break_mins: 0,
                billable: true,
                description: String::new(),
                tags: Vec::new(),
            }],
        );
        let file = TimesheetFile {
            days,
        };
        let yaml = serde_saphyr::to_string(&file).unwrap();
        assert!(!yaml.contains("end:"));
        let round = parse_timesheet(&yaml).unwrap();
        assert_eq!(round.days[&date][0].end_time, None);
    }

    #[test]
    fn round_trip_serialization() {
        let contents = include_str!("../../examples/timesheet.yaml");
        let mut file = parse_timesheet(contents).unwrap();
        let mut path = std::env::temp_dir();
        path.push("rtime_roundtrip_test.yaml");
        save_timesheet(&path, &mut file).unwrap();
        let saved = std::fs::read_to_string(&path).unwrap();
        let round = parse_timesheet(&saved).unwrap();
        assert_eq!(file.days.len(), round.days.len());
        // The example is kept in rtime's own save format, so opening it in the
        // TUI and saving does not leave a formatting diff behind.
        assert_eq!(
            saved, contents,
            "examples/timesheet.yaml is not in rtime's save format; open it in rtime and press s"
        );
        let _ = std::fs::remove_file(path);
    }

    /// Strings a YAML reader could take for something else. Saved and read
    /// back, each must come back as the same string.
    #[test]
    fn round_trip_keeps_ambiguous_strings() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let values = [
            "no", "yes", "y", "n", "Y", "N", "on", "off", "On", "OFF", "NO", "Yes", "true",
            "True", "false", "null", "~", "", "1_000", "0b101", "017", "0o17", "0x1F", "1:20",
            "12:00", "2026-09-01", "2026-09-01 10:00:00", "<<", "=", "1.5", ".inf", "-.inf",
            ".nan", "1e3", "+1", "nan", "inf",
        ];
        for value in values {
            let mut e = entry("09:00", "12:00");
            e.project = value.into();
            e.account = value.into();
            e.description = value.into();
            e.tags = vec![value.into()];
            let mut file = TimesheetFile {
                days: BTreeMap::from([(date, vec![e])]),
            };
            let yaml = timesheet_yaml(&mut file).unwrap();
            let round = parse_timesheet(&yaml)
                .unwrap_or_else(|err| panic!("{value:?} does not read back: {err}\n{yaml}"));
            let e = &round.days[&date][0];
            assert_eq!(
                (e.project.as_str(), e.account.as_str(), e.description.as_str()),
                (value, value, value),
                "{yaml}"
            );
            assert_eq!(e.tags, vec![value.to_string()], "{yaml}");
        }
    }

    #[test]
    fn parse_timesheet_reads_true_and_false() {
        let yaml = "2026-06-24:\n- project: P\n  account: A\n  start: 09:00\n  billable: false\n- project: P\n  account: A\n  start: 10:00\n  billable: true\n";
        let file = parse_timesheet(yaml).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        assert!(!file.days[&date][0].billable);
        assert!(file.days[&date][1].billable);
    }

    #[test]
    fn has_time_entries_false_when_days_empty() {
        let file = TimesheetFile {
            days: BTreeMap::new(),
        };
        assert!(!has_time_entries(&file));
    }

    #[test]
    fn has_time_entries_false_when_day_lists_empty() {
        let mut days = BTreeMap::new();
        days.insert(NaiveDate::from_ymd_opt(2026, 6, 24).unwrap(), vec![]);
        let file = TimesheetFile {
            days,
        };
        assert!(!has_time_entries(&file));
    }

    #[test]
    fn has_time_entries_true_when_any_entry_exists() {
        let mut days = BTreeMap::new();
        days.insert(
            NaiveDate::from_ymd_opt(2026, 6, 24).unwrap(),
            vec![entry("09:00", "17:00")],
        );
        let file = TimesheetFile {
            days,
        };
        assert!(has_time_entries(&file));
    }

    #[test]
    fn sort_day_entries_by_start_reorders_unsorted() {
        let mut entries = vec![entry("13:00", "17:00"), entry("09:00", "12:00")];
        sort_day_entries_by_start(&mut entries);
        assert_eq!(entries[0].start, "09:00");
        assert_eq!(entries[1].start, "13:00");
    }

    #[test]
    fn sort_day_entries_by_start_stable_tie() {
        let mut first = entry("09:00", "12:00");
        first.project = "First".into();
        let mut second = entry("09:00", "13:00");
        second.project = "Second".into();
        let mut entries = vec![first, second];
        sort_day_entries_by_start(&mut entries);
        assert_eq!(entries[0].project, "First");
        assert_eq!(entries[1].project, "Second");
    }

    #[test]
    fn sort_day_entries_by_start_invalid_start_at_end() {
        let mut entries = vec![entry("bad", "12:00"), entry("09:00", "12:00")];
        sort_day_entries_by_start(&mut entries);
        assert_eq!(entries[0].start, "09:00");
        assert_eq!(entries[1].start, "bad");
    }

    #[test]
    fn sort_day_entries_by_start_preserves_identity() {
        let mut entries = vec![entry("13:00", "17:00"), entry("09:00", "12:00")];
        let moved_id = entries[0].id;
        sort_day_entries_by_start(&mut entries);
        assert_eq!(entries[1].id, moved_id, "id must travel with the entry");
    }

    #[test]
    fn parsed_entries_get_distinct_ids() {
        let yaml = "2026-06-24:\n  - project: P\n    account: A\n    start: \"09:00\"\n  - project: P\n    account: A\n    start: \"13:00\"\n";
        let file = parse_timesheet(yaml).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        assert_ne!(file.days[&date][0].id, file.days[&date][1].id);
    }

    #[test]
    fn save_timesheet_writes_sorted_entries() {
        let date = NaiveDate::from_ymd_opt(2026, 6, 24).unwrap();
        let mut days = BTreeMap::new();
        days.insert(
            date,
            vec![entry("13:00", "17:00"), entry("09:00", "12:00")],
        );
        let mut file = TimesheetFile {
            days,
        };
        let mut path = std::env::temp_dir();
        path.push("rtime_sort_save_test.yaml");
        save_timesheet(&path, &mut file).unwrap();
        let saved = parse_timesheet(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(saved.days[&date][0].start, "09:00");
        assert_eq!(saved.days[&date][1].start, "13:00");
        assert_eq!(file.days[&date][0].start, "09:00");
        let _ = std::fs::remove_file(path);
    }
}
