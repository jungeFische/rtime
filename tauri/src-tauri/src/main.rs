//! Desktop front end for rtime (experiment).
//!
//! The open timesheet is an `rtime_core::session::Session`; the Svelte front end
//! only ever sees the [`View`] it computes, so its numbers match the TUI's. This
//! file adds what is specific to Tauri: the commands, remembering the last file
//! and a thread that reports external changes to the UI.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use chrono::{Local, NaiveDate};
use tauri::{AppHandle, Emitter, Manager, State};

use rtime_core::filter::{BillableFilter, DateFilter, Facet};
use rtime_core::model::TimeEntry;
use rtime_core::session::{EntryRef, Session, SessionResult, View};

const FILE_ENV_VAR: &str = "RTIME_FILE";
const LAST_FILE: &str = "last-file";
const WATCH_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Default)]
struct AppState(Mutex<Option<Session>>);

fn open_session(path: impl Into<PathBuf>) -> SessionResult<Session> {
    Session::open(path, Box::new(|| Local::now().naive_local()))
}

fn lock(state: &AppState) -> SessionResult<std::sync::MutexGuard<'_, Option<Session>>> {
    state.0.lock().map_err(|_| "State lock poisoned".to_string())
}

/// Run `f` on the open session and return the refreshed view.
fn with_session(
    state: &State<AppState>,
    f: impl FnOnce(&mut Session) -> SessionResult<()>,
) -> SessionResult<View> {
    let mut guard = lock(state)?;
    let session = guard.as_mut().ok_or("No timesheet open")?;
    f(session)?;
    Ok(session.view())
}

// -- Commands ----------------------------------------------------------------

#[tauri::command]
fn current(state: State<AppState>) -> SessionResult<Option<View>> {
    Ok(lock(&state)?.as_ref().map(|s| s.view()))
}

#[tauri::command]
fn open_file(app: AppHandle, state: State<AppState>, path: String) -> SessionResult<View> {
    let session = open_session(&path)?;
    let view = session.view();
    *lock(&state)? = Some(session);
    remember_last_file(&app, &path);
    Ok(view)
}

#[tauri::command]
fn reload(state: State<AppState>) -> SessionResult<View> {
    with_session(&state, Session::reload)
}

// Filters: each command changes one thing and returns the new view. The rules
// (what "only" or "reset" means) live in rtime-core, shared with the TUI.

#[tauri::command]
fn set_date_range(state: State<AppState>, range: DateFilter) -> SessionResult<View> {
    with_session(&state, |s| {
        s.filters_mut().date = range;
        Ok(())
    })
}

/// Select `range` (month or week) and step it back (`-1`) or forward (`1`).
#[tauri::command]
fn step_period(state: State<AppState>, range: DateFilter, delta: i32) -> SessionResult<View> {
    with_session(&state, |s| {
        let filters = s.filters_mut();
        filters.date = range;
        filters.step_period(delta);
        Ok(())
    })
}

#[tauri::command]
fn set_billable(state: State<AppState>, billable: BillableFilter) -> SessionResult<View> {
    with_session(&state, |s| {
        s.filters_mut().billable = billable;
        Ok(())
    })
}

#[tauri::command]
fn toggle_value(state: State<AppState>, facet: Facet, name: String) -> SessionResult<View> {
    with_session(&state, |s| {
        s.filters_mut().toggle(facet, &name);
        Ok(())
    })
}

/// Only `name` in this section (a plain click; also the account view's drill-down).
#[tauri::command]
fn show_only(state: State<AppState>, facet: Facet, name: String) -> SessionResult<View> {
    with_session(&state, |s| {
        s.filters_mut().show_only(facet, &name);
        Ok(())
    })
}

/// Every value of this section (its "All" choice).
#[tauri::command]
fn show_all(state: State<AppState>, facet: Facet) -> SessionResult<View> {
    with_session(&state, |s| {
        s.show_all(facet);
        Ok(())
    })
}

#[tauri::command]
fn reset_filters(state: State<AppState>) -> SessionResult<View> {
    with_session(&state, |s| {
        s.reset_filters();
        Ok(())
    })
}

#[tauri::command]
fn get_entry(state: State<AppState>, at: EntryRef) -> SessionResult<TimeEntry> {
    let guard = lock(&state)?;
    let session = guard.as_ref().ok_or("No timesheet open")?;
    session.entry(at).cloned()
}

#[tauri::command]
fn new_entry(state: State<AppState>, date: NaiveDate) -> SessionResult<TimeEntry> {
    let guard = lock(&state)?;
    let session = guard.as_ref().ok_or("No timesheet open")?;
    Ok(session.new_entry(date))
}

#[tauri::command]
fn save_entry(
    state: State<AppState>,
    at: Option<EntryRef>,
    date: NaiveDate,
    entry: TimeEntry,
) -> SessionResult<View> {
    with_session(&state, |s| s.save_entry(at, date, entry).map(|_| ()))
}

#[tauri::command]
fn delete_entry(state: State<AppState>, at: EntryRef) -> SessionResult<View> {
    with_session(&state, |s| s.delete_entry(at))
}

// -- Startup and file watching -------------------------------------------------

fn last_file_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join(LAST_FILE))
}

fn remember_last_file(app: &AppHandle, path: &str) {
    if let Some(store) = last_file_path(app) {
        let _ = std::fs::create_dir_all(store.parent().unwrap_or(Path::new(".")));
        let _ = std::fs::write(store, path);
    }
}

/// `RTIME_FILE`, else the first argument, else the file opened last time:
/// the first of them that exists.
fn initial_file(app: &AppHandle) -> Option<PathBuf> {
    let last = last_file_path(app)
        .and_then(|store| std::fs::read_to_string(store).ok())
        .map(|stored| PathBuf::from(stored.trim()));
    first_existing([
        std::env::var_os(FILE_ENV_VAR).map(PathBuf::from),
        std::env::args_os().nth(1).map(PathBuf::from),
        last,
    ])
}

fn first_existing(candidates: [Option<PathBuf>; 3]) -> Option<PathBuf> {
    candidates
        .into_iter()
        .flatten()
        .find(|p| !p.as_os_str().is_empty() && p.is_file())
}

/// Poll the open file and tell the front end when someone else changed it.
fn spawn_watcher(app: AppHandle) {
    std::thread::spawn(move || loop {
        std::thread::sleep(WATCH_INTERVAL);
        let state = app.state::<AppState>();
        let changed = match state.0.lock() {
            Ok(mut guard) => guard.as_mut().is_some_and(Session::poll_external_change),
            Err(_) => return,
        };
        if changed {
            let _ = app.emit("file-changed", ());
        }
    });
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState::default())
        .setup(|app| {
            let handle = app.handle().clone();
            if let Some(path) = initial_file(&handle) {
                match open_session(path) {
                    Ok(session) => *app.state::<AppState>().0.lock().unwrap() = Some(session),
                    Err(e) => eprintln!("{e}"),
                }
            }
            spawn_watcher(handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            current,
            open_file,
            reload,
            set_date_range,
            step_period,
            set_billable,
            toggle_value,
            show_only,
            show_all,
            reset_filters,
            get_entry,
            new_entry,
            save_entry,
            delete_entry,
        ])
        .run(tauri::generate_context!())
        .expect("error while running rtime");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_falls_back_to_the_next_candidate() {
        let existing = std::env::temp_dir().join(format!("rtime-tauri-test-{}.yaml", std::process::id()));
        std::fs::write(&existing, "").unwrap();
        let missing = PathBuf::from("/nonexistent/old/path.yaml");
        assert_eq!(
            first_existing([Some(missing), Some(PathBuf::new()), Some(existing.clone())]),
            Some(existing.clone())
        );
        assert_eq!(first_existing([None, None, None]), None);
        let _ = std::fs::remove_file(existing);
    }
}
