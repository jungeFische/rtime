use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use chrono::NaiveDate;
use chrono::NaiveTime;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimeEntry {
    pub project: String,
    pub account: String,
    pub start: String,
    #[serde(rename = "end")]
    pub end_time: String,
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
#[serde(untagged)]
pub enum Note {
    Text(String),
    Todo {
        text: String,
        #[serde(default)]
        done: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimesheetFile {
    #[serde(default)]
    pub notes: Vec<Note>,
    #[serde(flatten)]
    pub days: BTreeMap<NaiveDate, Vec<TimeEntry>>,
}

impl TimeEntry {
    pub fn parse_start(&self) -> NaiveTime {
        NaiveTime::parse_from_str(&self.start, "%H:%M")
            .unwrap_or_else(|e| panic!("Invalid start time '{}': {}", self.start, e))
    }

    pub fn parse_end(&self) -> NaiveTime {
        NaiveTime::parse_from_str(&self.end_time, "%H:%M")
            .unwrap_or_else(|e| panic!("Invalid end time '{}': {}", self.end_time, e))
    }

    pub fn try_parse_start(&self) -> Result<NaiveTime, String> {
        NaiveTime::parse_from_str(&self.start, "%H:%M")
            .map_err(|_| format!("Invalid start time '{}', use HH:MM", self.start))
    }

    pub fn try_parse_end(&self) -> Result<NaiveTime, String> {
        NaiveTime::parse_from_str(&self.end_time, "%H:%M")
            .map_err(|_| format!("Invalid end time '{}', use HH:MM", self.end_time))
    }

    pub fn net_minutes(&self) -> i64 {
        let duration = self.parse_end() - self.parse_start();
        duration.num_minutes() - self.break_mins as i64
    }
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
        let Ok(end) = entry.try_parse_end() else {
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
        entry.end_time,
        other_index,
        other.start,
        other.end_time,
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

pub fn format_hm(total_minutes: i64) -> String {
    let h = total_minutes / 60;
    let m = total_minutes % 60;
    format!("{h}h {m:02}min")
}

pub fn save_timesheet(path: &Path, file: &TimesheetFile) -> io::Result<()> {
    let yaml = serde_saphyr::to_string(file)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    std::fs::write(path, yaml)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(start: &str, end: &str) -> TimeEntry {
        TimeEntry {
            project: "P".into(),
            account: "A".into(),
            start: start.into(),
            end_time: end.into(),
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
            notes: Vec::new(),
        };
        let warnings = collect_overlap_warnings(&file);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("24.06.2026"));
        assert!(warnings[0].contains("09:00"));
    }

    #[test]
    fn round_trip_serialization() {
        let contents = include_str!("../examples/timesheet.yaml");
        let file: TimesheetFile = serde_saphyr::from_str(contents).unwrap();
        let mut path = std::env::temp_dir();
        path.push("rtime_roundtrip_test.yaml");
        save_timesheet(&path, &file).unwrap();
        let round: TimesheetFile =
            serde_saphyr::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(file.days.len(), round.days.len());
        let _ = std::fs::remove_file(path);
    }
}
