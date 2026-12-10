//! The app against a real file with a movable clock: actions, the entry form,
//! external changes and live tracking. The rules themselves are tested in
//! `rtime-core`; these tests cover what the app adds on top.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use rtime_core::filter::{DateFilter, Facet};
use rtime_core::session::{CHANGED_ON_DISK, EntryRef};

use crate::app::{Action, DesktopApp, Persisted, Selection, initial_file};
use crate::form::{FormMode, FormOutcome};

const EXAMPLE: &str = include_str!("../../examples/timesheet.yaml");

struct Fixture {
    app: DesktopApp,
    path: PathBuf,
    clock: Arc<Mutex<NaiveDateTime>>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rtime-egui-tests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.yaml"));
        std::fs::write(&path, EXAMPLE).unwrap();
        let clock = Arc::new(Mutex::new(at("2026-10-10 12:00")));
        let shared = clock.clone();
        let mut app = DesktopApp::new(
            Persisted::default(),
            Box::new(move || {
                let shared = shared.clone();
                Box::new(move || *shared.lock().unwrap())
            }),
            None,
        );
        app.open(&path);
        assert!(app.session.is_some(), "{:?}", app.messages);
        Self { app, path, clock }
    }

    fn advance(&self, minutes: i64) {
        *self.clock.lock().unwrap() += TimeDelta::minutes(minutes);
    }

    fn on_disk(&self) -> String {
        std::fs::read_to_string(&self.path).unwrap()
    }

    /// The first entry on `date`.
    fn first(&self, date: &str) -> EntryRef {
        EntryRef {
            date: day(date),
            index: 0,
        }
    }
}

fn at(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
}

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

// -- Filters ---------------------------------------------------------------------

#[test]
fn a_filter_click_narrows_the_view_and_reset_brings_everything_back() {
    let mut f = Fixture::new("filters");
    f.app.apply(Action::ShowOnly(Facet::Account, "PRJ-ALPHA".into()));
    let view = f.app.view().unwrap();
    assert!(view.hidden > 0);
    assert!(view.rows.iter().all(|r| r.account == "PRJ-ALPHA"));
    assert_eq!(f.app.shown.as_ref().unwrap().filter_summary().as_deref(), Some("PRJ-ALPHA"));

    f.app.apply(Action::ResetFilters);
    assert_eq!(f.app.view().unwrap().hidden, 0);
    assert_eq!(f.app.shown.as_ref().unwrap().filter_summary(), None);
}

#[test]
fn stepping_a_month_selects_the_month_range() {
    let mut f = Fixture::new("months");
    f.app.apply(Action::StepPeriod(DateFilter::Month, -1));
    let view = f.app.view().unwrap();
    assert_eq!(view.filters.date, DateFilter::Month);
    assert_eq!(view.labels.month, "Sep 2026");
    assert!(view.rows.iter().all(|r| r.date.format("%Y-%m").to_string() == "2026-09"));
}

#[test]
fn the_account_view_drills_down_into_the_day_table() {
    let mut f = Fixture::new("drill");
    f.app.apply(Action::SetGrouping(true));
    f.app.apply(Action::DrillDownAccount("INT-HR".into()));
    assert!(!f.app.ui.group_by_account);
    assert!(f.app.view().unwrap().rows.iter().all(|r| r.account == "INT-HR"));
}

// -- Entry form --------------------------------------------------------------------

#[test]
fn a_new_entry_is_saved_selected_and_its_day_opened() {
    let mut f = Fixture::new("new");
    f.app.apply(Action::NewEntry(day("2026-10-12")));
    let form = f.app.form.as_mut().unwrap();
    assert_eq!(form.mode, FormMode::New);
    form.start = "8:15".into();
    form.end = "09:45".into();
    form.project = " Projekt Gamma ".into();
    form.description = "Kickoff".into();
    form.tags = "meeting, , planning".into();
    f.app.apply_form(FormOutcome::Save);

    assert!(f.app.form.is_none());
    let disk = f.app.on_disk_contains("2026-10-12:");
    assert!(disk);
    assert!(f.on_disk().contains("project: Projekt Gamma\n"));
    assert!(f.on_disk().contains("start: 08:15\n"));
    assert!(f.app.ui.expanded_days.contains(&day("2026-10-12")));
    assert!(matches!(f.app.selection, Some(Selection::Entry(_))));
    let saved = f.app.view().unwrap().rows.iter().find(|r| r.description == "Kickoff").unwrap();
    assert_eq!(saved.tags, ["meeting", "planning"]);
}

#[test]
fn an_invalid_time_keeps_the_form_open_and_saves_nothing() {
    let mut f = Fixture::new("invalid");
    let before = f.on_disk();
    f.app.apply(Action::EditEntry(f.first("2026-10-10")));
    f.app.form.as_mut().unwrap().end = "25:99".into();
    f.app.apply_form(FormOutcome::Save);
    let form = f.app.form.as_ref().unwrap();
    assert!(form.error.as_deref().unwrap().starts_with("End must be"));
    assert_eq!(f.on_disk(), before);
}

#[test]
fn editing_replaces_the_entry_and_can_move_it_to_another_day() {
    let mut f = Fixture::new("move");
    f.app.apply(Action::EditEntry(f.first("2026-10-10")));
    let form = f.app.form.as_mut().unwrap();
    form.date = jiff::civil::date(2026, 10, 9);
    form.description = "Rufbereitschaft (verschoben)".into();
    f.app.apply_form(FormOutcome::Save);
    assert!(f.app.form.is_none(), "{:?}", f.app.form.as_ref().and_then(|f| f.error.clone()));
    let disk = f.on_disk();
    assert!(disk.contains("2026-10-09:\n"));
    assert!(!disk.contains("2026-10-10:"));
    assert_eq!(disk.matches("Rufbereitschaft").count(), 1);
}

#[test]
fn deleting_asks_first() {
    let mut f = Fixture::new("delete");
    f.app.apply(Action::AskDelete(f.first("2026-10-10")));
    assert!(f.app.confirm_delete.is_some());
    assert!(f.on_disk().contains("Rufbereitschaft"));
    f.app.apply(Action::ConfirmDelete);
    assert!(f.app.confirm_delete.is_none());
    assert!(!f.on_disk().contains("Rufbereitschaft"));
}

#[test]
fn cancelling_a_delete_keeps_the_entry() {
    let mut f = Fixture::new("cancel-delete");
    f.app.apply(Action::AskDelete(f.first("2026-10-10")));
    f.app.apply(Action::CancelDelete);
    assert!(f.app.confirm_delete.is_none());
    assert!(f.on_disk().contains("Rufbereitschaft"));
}

// -- External changes ------------------------------------------------------------

const ELSEWHERE: &str = "2026-10-11:\n- project: Elsewhere\n  account: X\n  start: 09:00\n  end: 10:00\n";

#[test]
fn an_external_change_reloads_at_once_without_a_dialog() {
    let mut f = Fixture::new("external-now");
    std::fs::write(&f.path, format!("{EXAMPLE}{ELSEWHERE}")).unwrap();
    f.app.on_external_change();
    assert!(!f.app.pending_reload);
    assert!(f.app.view().unwrap().rows.iter().any(|r| r.project == "Elsewhere"));
}

#[test]
fn an_external_change_waits_for_the_form_and_never_gets_overwritten() {
    let mut f = Fixture::new("external-form");
    f.app.apply(Action::EditEntry(f.first("2026-10-10")));
    std::fs::write(&f.path, format!("{EXAMPLE}{ELSEWHERE}")).unwrap();
    f.app.on_external_change();
    assert!(f.app.pending_reload);
    assert!(f.app.form.is_some());

    f.app.form.as_mut().unwrap().description = "Rufbereitschaft Nacht".into();
    f.app.apply_form(FormOutcome::Save);
    assert_eq!(f.app.form.as_ref().unwrap().error.as_deref(), Some(CHANGED_ON_DISK));
    assert!(f.on_disk().contains("Elsewhere"));

    // The form's Reload button: the entry is found again, so Save replaces it.
    f.app.apply_form(FormOutcome::Reload);
    let form = f.app.form.as_ref().unwrap();
    assert!(matches!(form.mode, FormMode::Edit { .. }));
    assert_eq!(form.description, "Rufbereitschaft Nacht");
    assert!(!f.app.pending_reload);
    f.app.apply_form(FormOutcome::Save);
    assert!(f.app.form.is_none());
    let disk = f.on_disk();
    assert!(disk.contains("Elsewhere"));
    assert!(disk.contains("Rufbereitschaft Nacht"));
    assert!(!disk.contains("description: Rufbereitschaft\n"));
}

#[test]
fn an_entry_changed_elsewhere_is_saved_as_a_new_one() {
    let mut f = Fixture::new("external-edit");
    f.app.apply(Action::EditEntry(f.first("2026-10-10")));
    let changed = EXAMPLE.replace("description: Rufbereitschaft", "description: Rufbereitschaft (fremd)");
    std::fs::write(&f.path, changed).unwrap();
    f.app.apply_form(FormOutcome::Reload);
    let form = f.app.form.as_ref().unwrap();
    assert_eq!(form.mode, FormMode::New);
    assert!(form.notice.is_some());
    f.app.apply_form(FormOutcome::Save);
    let disk = f.on_disk();
    assert!(disk.contains("Rufbereitschaft (fremd)"));
    assert_eq!(disk.matches("Rufbereitschaft").count(), 2);
}

#[test]
fn cancelling_the_form_runs_the_waiting_reload() {
    let mut f = Fixture::new("external-cancel");
    f.app.apply(Action::NewEntry(day("2026-10-10")));
    std::fs::write(&f.path, format!("{EXAMPLE}{ELSEWHERE}")).unwrap();
    f.app.on_external_change();
    f.app.apply_form(FormOutcome::Cancel);
    assert!(!f.app.pending_reload);
    assert!(f.app.view().unwrap().rows.iter().any(|r| r.project == "Elsewhere"));
}

#[test]
fn a_file_opened_by_a_relative_path_is_remembered_absolute() {
    let mut f = Fixture::new("relative");
    // The fixture's file, reached from the working directory through `..`.
    let cwd = std::env::current_dir().unwrap();
    let up: PathBuf = cwd.components().skip(1).map(|_| "..").collect();
    let relative = up.join(f.path.strip_prefix("/").unwrap());
    assert!(relative.is_relative() && relative.is_file());
    f.app.open(&relative);
    assert!(f.app.session.is_some(), "{:?}", f.app.messages);
    let last = f.app.persisted().last_file.unwrap();
    assert!(last.is_absolute(), "{}", last.display());
    assert!(last.is_file());
}

#[test]
fn the_selection_follows_its_entry_across_a_reload() {
    let mut f = Fixture::new("reload-selection");
    let id = f.app.shown.as_ref().unwrap().id_at(f.first("2026-10-10")).unwrap();
    f.app.apply(Action::Select(Selection::Entry(id)));
    std::fs::write(&f.path, format!("{EXAMPLE}{ELSEWHERE}")).unwrap();
    f.app.apply(Action::Reload);
    let Some(Selection::Entry(new_id)) = f.app.selection else { panic!("selection lost") };
    assert_ne!(new_id, id);
    assert_eq!(f.app.session.as_ref().unwrap().find(new_id), Some(f.first("2026-10-10")));
}

#[test]
fn the_selection_stays_on_its_entry_when_an_earlier_one_is_added_elsewhere() {
    let mut f = Fixture::new("reload-selection-shift");
    let id = f.app.shown.as_ref().unwrap().id_at(f.first("2026-10-10")).unwrap();
    f.app.apply(Action::Select(Selection::Entry(id)));
    let earlier = "2026-10-10:\n- project: Early\n  account: X\n  start: 08:00\n  end: 09:00\n";
    std::fs::write(&f.path, EXAMPLE.replace("2026-10-10:\n", earlier)).unwrap();
    f.app.on_external_change();
    let Some(Selection::Entry(new_id)) = f.app.selection else { panic!("selection lost") };
    let session = f.app.session.as_ref().unwrap();
    let at = session.find(new_id).unwrap();
    assert_eq!(at, EntryRef { date: day("2026-10-10"), index: 1 });
    assert_eq!(session.entry(at).unwrap().start, "10:00");
}

#[test]
fn a_selected_entry_changed_elsewhere_is_no_longer_selected() {
    let mut f = Fixture::new("reload-selection-changed");
    let id = f.app.shown.as_ref().unwrap().id_at(f.first("2026-10-10")).unwrap();
    f.app.apply(Action::Select(Selection::Entry(id)));
    let changed = EXAMPLE.replace("description: Rufbereitschaft", "description: Rufbereitschaft (fremd)");
    std::fs::write(&f.path, changed).unwrap();
    f.app.on_external_change();
    assert_eq!(f.app.selection, None);
    assert_eq!(f.app.selected(), None);
}

// -- Live tracking ---------------------------------------------------------------

#[test]
fn switch_project_opens_the_next_live_entry_and_tracks_it_once_saved() {
    let mut f = Fixture::new("switch");
    f.app.apply(Action::SwitchProject);
    let form = f.app.form.as_mut().unwrap();
    assert_eq!(form.mode, FormMode::NewLive);
    assert_eq!(form.start, "12:00");
    assert!(form.project.is_empty() && form.description.is_empty());
    form.project = "Projekt Alpha".into();
    form.description = "Hotfix".into();
    f.app.apply_form(FormOutcome::Save);
    assert!(f.app.form.is_none());

    let view = f.app.view().unwrap();
    let live = view.live.expect("tracking");
    assert_eq!(live.date, day("2026-10-10"));
    assert_eq!(view.live_minutes, Some(0));

    f.advance(25);
    f.app.refresh();
    assert_eq!(f.app.view().unwrap().live_minutes, Some(25));

    f.app.apply(Action::StopLive);
    assert_eq!(f.app.view().unwrap().live, None);
    assert!(f.on_disk().contains("start: 12:00\n  end: 12:25\n"));
}

#[test]
fn tracking_an_older_entry_again_copies_it_to_today() {
    let mut f = Fixture::new("track-again");
    f.app.apply(Action::StartLive(f.first("2026-10-08")));
    let view = f.app.view().unwrap();
    let live = view.live.unwrap();
    assert_eq!(live.date, view.today);
    assert!(matches!(f.app.selection, Some(Selection::Entry(_))));
    assert!(f.app.ui.expanded_days.contains(&view.today));
}

#[test]
fn the_poll_saves_the_live_entry_every_minute() {
    let mut f = Fixture::new("tick");
    f.app.apply(Action::StartLive(f.first("2026-10-10")));
    let start = std::time::Instant::now();
    f.advance(2);
    f.app.poll(start);
    assert!(f.on_disk().contains("end: 12:02"), "{}", f.on_disk());
}

// -- Startup -----------------------------------------------------------------------

#[test]
fn the_initial_file_is_the_first_that_exists() {
    let f = Fixture::new("initial");
    let missing = PathBuf::from("/does/not/exist.yaml");
    assert_eq!(initial_file(Some(missing.clone()), Some(f.path.clone()), None), Some(f.path.clone()));
    assert_eq!(initial_file(None, None, Some(f.path.clone())), Some(f.path.clone()));
    assert_eq!(initial_file(Some(PathBuf::new()), Some(missing), None), None);
}

#[test]
fn a_missing_file_is_reported_not_opened() {
    let mut f = Fixture::new("missing");
    f.app.open("/does/not/exist.yaml");
    assert!(f.app.messages[0].error);
    assert_eq!(f.app.view().unwrap().path, f.path.display().to_string());
}

// -- Drawing (egui_kittest) ----------------------------------------------------------

fn harness(app: DesktopApp) -> Harness<'static, DesktopApp> {
    let mut harness = Harness::builder()
        .with_size(eframe::egui::vec2(1200.0, 800.0))
        .build_ui_state(|ui, app: &mut DesktopApp| app.show(ui), app);
    harness.run_steps(3);
    harness
}

#[test]
fn without_a_file_the_window_offers_to_open_one() {
    let app = DesktopApp::new(Persisted::default(), Box::new(|| Box::new(|| at("2026-10-10 12:00"))), None);
    let harness = harness(app);
    harness.get_by_label("Open a timesheet YAML file to start.");
}

#[test]
fn the_window_shows_totals_and_a_sidebar_click_filters() {
    let f = Fixture::new("ui-filter");
    let mut harness = harness(f.app);
    harness.get_by_label_contains("Total ");
    harness.get_by_label("INT-HR").click();
    harness.run_steps(2);
    let view = harness.state().view().unwrap();
    assert!(view.hidden > 0);
    assert!(view.rows.iter().all(|r| r.account == "INT-HR"));
    harness.get_by_label_contains("FILTERED: INT-HR");
}

#[test]
fn the_new_entry_shortcut_opens_the_form_and_escape_closes_it() {
    let f = Fixture::new("ui-shortcut");
    let mut harness = harness(f.app);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::N);
    harness.run_steps(2);
    assert!(harness.state().form.is_some());
    harness.get_by_label("New entry");
    harness.key_press(Key::Escape);
    harness.run_steps(2);
    assert!(harness.state().form.is_none());
}

#[test]
fn arrow_keys_select_days_and_enter_opens_them() {
    let f = Fixture::new("ui-keys");
    let mut harness = harness(f.app);
    harness.key_press(Key::ArrowDown);
    harness.run_steps(2);
    let newest = day("2026-10-10");
    assert_eq!(harness.state().selection, Some(Selection::Day(newest)));
    harness.key_press(Key::Enter);
    harness.run_steps(2);
    assert!(harness.state().ui.expanded_days.contains(&newest));
}

impl DesktopApp {
    fn on_disk_contains(&self, text: &str) -> bool {
        let path = self.session.as_ref().unwrap().path();
        std::fs::read_to_string(path).unwrap().contains(text)
    }
}

/// egui's bundled fonts lack many symbols (▸, ●, ✓). Every non-ASCII character
/// in a string literal of the app has to be in them, so the UI never shows a box
/// even where the system fonts are not available.
#[test]
fn every_character_the_ui_writes_is_in_the_bundled_fonts() {
    const SOURCES: [&str; 10] = [
        include_str!("accounts.rs"),
        include_str!("app.rs"),
        include_str!("days.rs"),
        include_str!("form.rs"),
        include_str!("main.rs"),
        include_str!("sidebar.rs"),
        include_str!("status.rs"),
        include_str!("theme.rs"),
        include_str!("toolbar.rs"),
        include_str!("window.rs"),
    ];
    let mut used = std::collections::BTreeSet::new();
    for source in SOURCES {
        for line in source.lines().filter(|l| !l.trim_start().starts_with("//")) {
            // Text between quotes: the string literals.
            used.extend(line.split('"').skip(1).step_by(2).flat_map(str::chars).filter(|c| !c.is_ascii()));
        }
    }
    let ctx = eframe::egui::Context::default();
    let mut output = ctx.run_ui(Default::default(), |_| {});
    output.textures_delta.clear();
    let font = eframe::egui::FontId::proportional(14.0);
    assert!(used.contains(&'⌘'), "the scan finds the literals");
    let missing: String = used.into_iter().filter(|c| !ctx.fonts_mut(|f| f.has_glyph(&font, *c))).collect();
    assert!(missing.is_empty(), "not in egui's fonts: {missing}");
}

#[test]
fn typing_a_description_shows_suggestions_and_enter_picks_one() {
    let f = Fixture::new("ui-suggest");
    let mut harness = harness(f.app);
    harness.state_mut().apply(Action::EditEntry(EntryRef {
        date: day("2026-10-05"),
        index: 1,
    }));
    harness.run_steps(2);
    harness.get_all_by_value("Sprint Review").next().unwrap().focus();
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    harness.get_all_by_value("Sprint Review").next().unwrap().type_text("Retr");
    harness.run_steps(3);
    harness.get_by_label("Retro");
    harness.key_press(Key::ArrowDown);
    harness.run_steps(1);
    harness.key_press(Key::Enter);
    harness.run_steps(2);
    let form = harness.state().form.as_ref().expect("Enter picks, the form stays open");
    assert_eq!(form.description, "Retro");
}

#[test]
fn enter_in_the_description_saves_when_no_suggestion_is_highlighted() {
    let f = Fixture::new("ui-enter-saves");
    let mut harness = harness(f.app);
    harness.state_mut().apply(Action::EditEntry(EntryRef {
        date: day("2026-10-05"),
        index: 1,
    }));
    harness.run_steps(2);
    harness.get_all_by_value("Sprint Review").next().unwrap().focus();
    harness.run_steps(1);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run_steps(1);
    harness.get_all_by_value("Sprint Review").next().unwrap().type_text("Retr");
    harness.run_steps(3);
    harness.get_by_label("Retro");
    harness.key_press(Key::Enter);
    harness.run_steps(2);
    assert!(harness.state().form.is_none(), "one Enter saves");
    assert!(harness.state().on_disk_contains("description: Retr\n"));
}
