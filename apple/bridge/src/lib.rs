//! Swift-facing API of rtime-core for the Apple apps.
//!
//! UniFFI generates the Swift side from the `#[uniffi::export]` items below.
//! Types here are plain records shaped for SwiftUI; the logic stays in
//! `rtime_core::session::Session`.

use std::sync::{Arc, Mutex, MutexGuard};

use chrono::Local;
use rtime_core::session::Session;

uniffi::setup_scaffolding!();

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

/// One day of the filtered view.
#[derive(uniffi::Record)]
pub struct DayRow {
    /// ISO date (`2026-11-09`).
    pub date: String,
    pub entry_count: u32,
    pub total_minutes: i64,
    pub billable_minutes: i64,
    pub projects: String,
}

#[derive(uniffi::Record)]
pub struct Overview {
    pub path: String,
    pub total_entries: u32,
    pub total_minutes: i64,
    /// Newest day first.
    pub days: Vec<DayRow>,
    pub warnings: Vec<String>,
}

/// An open timesheet file.
#[derive(uniffi::Object)]
pub struct Timesheet {
    session: Mutex<Session>,
}

impl Timesheet {
    fn session(&self) -> MutexGuard<'_, Session> {
        // A panic while holding the lock leaves the session usable.
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[uniffi::export]
impl Timesheet {
    #[uniffi::constructor]
    pub fn open(path: String) -> Result<Arc<Self>, RtimeError> {
        let session = Session::open(path, Local::now().date_naive())?;
        Ok(Arc::new(Self { session: Mutex::new(session) }))
    }

    pub fn overview(&self) -> Overview {
        let view = self.session().view(Local::now().date_naive());
        Overview {
            path: view.path,
            total_entries: view.total_entries as u32,
            total_minutes: view.days.iter().map(|d| d.total_minutes).sum(),
            days: view
                .days
                .iter()
                .rev()
                .map(|d| DayRow {
                    date: d.date.to_string(),
                    entry_count: d.entry_count as u32,
                    total_minutes: d.total_minutes,
                    billable_minutes: d.billable_minutes,
                    projects: d.projects.clone(),
                })
                .collect(),
            warnings: view.warnings,
        }
    }

    pub fn reload(&self) -> Result<(), RtimeError> {
        Ok(self.session().reload()?)
    }

    /// Whether someone else changed the file; reported once per change.
    pub fn poll_external_change(&self) -> bool {
        self.session().poll_external_change()
    }
}
