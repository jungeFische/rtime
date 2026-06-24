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

    pub fn net_minutes(&self) -> i64 {
        let duration = self.parse_end() - self.parse_start();
        duration.num_minutes() - self.break_mins as i64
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
