use std::collections::BTreeMap;

use chrono::NaiveDate;
use chrono::NaiveTime;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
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

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Note {
    Text(String),
    Todo {
        text: String,
        #[serde(default)]
        done: bool,
    },
}

#[derive(Debug, Deserialize)]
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
