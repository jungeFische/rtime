# Plan: egui desktop front end

Status: phases 0–3 implemented (not committed yet); phase 4 and 5 open.
See [egui/README.md](../../egui/README.md) for what the app does.

### Notes from the implementation

- **egui 0.38** (pinned), which needs Rust 1.95. It requires `smallvec ≥ 1.16`,
  which serde-saphyr 0.0.x excluded, so the core moved to **serde-saphyr 3**.
  Its default output quotes dates and times (`"2026-09-01":`, `end: "12:00"`);
  `timesheet_yaml` therefore writes with `yaml_12` and `no_lang_directive`, which
  gives byte-identical files to 0.0.28 (checked on `examples/timesheet.yaml`).
  YAML 1.2 leaves `no`, `on`, `y` unquoted, so `parse_timesheet` reads with
  `strict_booleans`; serde-saphyr 3 needs Rust 1.89.
  The Tauri and Apple projects pick this up through `core/` on their next build.
- **Fonts**: egui 0.38 bundles only Ubuntu-Light and a few icons unless the
  `monochrome_emoji_fonts` feature is on; even then ▸ ▾ ● ✓ are missing. The UI
  uses ⏵ ⏷ ⏺ ⚠ ★ (in `theme::symbol`), and a test checks every non-ASCII
  character in the app's string literals. `system_fonts` covers user data.
- **Popups in the dialog** (description suggestions, the ▾ pickers) are made
  sublayers of the dialog: a click into the dialog moves it to the top, which
  would otherwise hide them.
- `FlatRow` carries no entry id, so `Shown` keeps an id per (date, index) for
  the selection.
- The filter summary (`Sep 2026 · billable · ACME`) is rebuilt from the `View`;
  the TUI has its own in `tui/state.rs`. A shared one in the core would serve both.
- Phase 0 numbers: release binary 13 MB (macOS arm64, not stripped). The
  comparison with Tauri on Linux and Windows is still to do.

## Goal and positioning

A desktop front end for Linux and Windows (macOS works too) written in pure Rust
with [egui](https://github.com/emilk/egui) / `eframe`, on top of
`rtime_core::session::Session`, the same way `tauri/` and `apple/` use it.

It covers the same ground as the Tauri app. Two desktop GUIs for the same
platforms double the work for every core feature, so this plan treats egui as a
**candidate replacement for `tauri/`**, not as a fourth permanent front end:

1. Build a spike (phase 0) and compare it with the Tauri app.
2. Decide: go on to parity, or drop the spike.
3. Once egui reaches parity, delete `tauri/` (phase 5).

Why egui might be the better fit:

- One language, no Node/Vite/Svelte toolchain, no webview (no WebKitGTK on Linux).
- One small native binary that starts fast.
- No IPC: the UI reads the core's `View` directly instead of JSON over Tauri commands.
- The core already prepares everything for rendering (`View::sections`, `labels`,
  `totals`, `hidden`, `live_minutes`). An immediate-mode UI only has to draw it.
- It can join the Cargo workspace, so `cargo check`/`clippy` in the root covers it.

Known downsides, which the spike must judge:

- It does not look native. Accessibility (AccessKit) and IME text input are
  weaker than in a webview.
- Tables, popups and a date picker take more hand-written code than HTML/CSS.

## Layout

```
egui/
├── Cargo.toml        package rtime-egui, binary rtime-desktop
├── assets/           icon (from assets/logo.png), .desktop file
└── src/
    ├── main.rs       startup: initial file, eframe::run_native, window options
    ├── app.rs        DesktopApp: session, cached View, UI state, update loop, actions
    ├── sidebar.rs    filter sidebar from View::sections / labels / filters
    ├── days.rs       day table (accordion) with entry rows
    ├── accounts.rs   account view
    ├── form.rs       entry form (create/edit/delete), description suggestions
    ├── toolbar.rs    open/reload, live tracking controls, view toggles
    ├── status.rs     summary bar and messages panel
    └── theme.rs      colour roles like the TUI's (emphasis, ok, error, warn, filtered, muted)
```

### Workspace membership

Recommendation: a **workspace member, but not a default member**.

```toml
[workspace]
members = ["core", "egui"]
default-members = [".", "core"]
```

- It shares `Cargo.lock`, `target/` and the workspace dependencies (`chrono`, `serde`).
- `cargo build` / `cargo test` in the root stay as fast as today. The app is built
  with `cargo run -p rtime-egui`, and CI checks it with `cargo clippy --workspace`.
- Unlike Tauri and Xcode it needs no platform toolchain. On Linux it needs only a
  few system libraries (see "Packaging").

This changes `CLAUDE.md`, which belongs in the first egui commit after an OK:

- Layout: `egui/` is a workspace member that is not built by default.
- Commit scopes: add `egui` ("egui desktop app (`egui/`)").

Fallback if the dependency tree turns out to bother the root build (lock-file
churn, MSRV): its own workspace like `tauri/src-tauri`.

### Dependencies

| Crate | Purpose |
|-------|---------|
| `eframe` (default features: glow renderer, persistence) | window, event loop, storing UI state |
| `egui_extras` (features `datepicker`) | `TableBuilder`, `DatePickerButton` |
| `rfd` | native open-file dialog |
| `rtime-core` (path), `chrono` | model and session |

Use the current eframe release when starting. Pin it in `egui/Cargo.toml`
(egui makes breaking changes in minor versions). Use glow, not wgpu: it gives a
smaller binary and runs on more machines. Add `egui_kittest` as a dev-dependency
for UI tests (see "Tests").

## Architecture

### State

```rust
struct DesktopApp {
    session: Option<Session>,
    view: Option<View>,             // cached, see "When to recompute the View"
    ui: UiState,
    form: Option<EntryForm>,
    messages: Vec<Message>,         // errors and notices, newest first
    pending_reload: bool,           // external change seen while the form was open
    last_poll: Instant,
}

struct UiState {                    // persisted with eframe::Storage
    group_by_account: bool,
    newest_first: bool,
    expanded_days: BTreeSet<NaiveDate>,
    selected: Option<EntryId>,      // stable across re-sorting; stale after reload
}
```

There is a single thread with no mutex. Unlike Tauri, no watcher thread is
needed: `update()` polls on a timer.

### Actions, not mutation while drawing

Drawing borrows `&View`, while changes need `&mut Session`. Each draw function
therefore returns what the user did as an `Action`:

```rust
enum Action {
    Open(PathBuf), Reload,
    SetDateRange(DateFilter), StepPeriod(DateFilter, i32), SetBillable(BillableFilter),
    Toggle(Facet, String), ShowOnly(Facet, String), ShowAll(Facet), ResetFilters,
    EditEntry(EntryRef), NewEntry(NaiveDate),
    Save { at: Option<EntryRef>, date: NaiveDate, entry: TimeEntry }, Delete(EntryRef),
    StartLive(EntryRef), StopLive, SwitchProject,
    ToggleDay(NaiveDate), ExpandAll, CollapseAll, ToggleOrder, ToggleGrouping,
}
```

After drawing, `apply(actions)` runs them against the session, using the same
calls as the Tauri commands in `tauri/src-tauri/src/main.rs`. Errors go to
`messages` (or to the form, when it is open). The View is rebuilt only when
something changed. This keeps all rules in the core, and each draw module stays
a pure function of `(&View, &UiState) -> Vec<Action>`.

### When to recompute the View

`Session::view()` flattens, totals and validates the whole file. That is fine
per change, but not 60 times a second. Recompute:

- after every action that changes the session,
- after `reload()`,
- while an entry is live: once per second via `ctx.request_repaint_after(1s)`
  (the live row and `live_minutes` move with the clock).

When nothing is live, the app repaints only on input and on the poll timer.

### Timer: external changes and live saving

On every `update()`, if at least 500 ms (as in Tauri) have passed since the last poll:

1. `session.poll_external_change()`: if true and no form is open, `reload()` and
   recompute. If a form is open, set `pending_reload` and show a banner. The app
   reloads when the form closes, as the Apple app does.
2. `session.tick()`: saves the live entry once a minute. Errors go to `messages`.

Then call `ctx.request_repaint_after(500ms)`, so the timer also runs while the
window is idle. eframe throttles background windows, which is acceptable here.

### Stable references

`EntryRef { date, index }` is only valid for the current file. The form and the
selection keep the `EntryId` of the entry (`TimeEntry::id`) and resolve it with
`session.find(id)` just before saving or deleting. After a reload ids change, so
a stale id finds nothing. The form then shows "entry no longer exists" instead
of overwriting a neighbour. A save refused with `CHANGED_ON_DISK` keeps the form
open with a **Reload** button. The user's input stays in the form.

## UI

The design follows the Tauri and Apple apps, so users see the same thing everywhere:

```
┌ Toolbar: [Open…] [Reload]  file path   ● live: ACME · 1h 12min [Stop] [Switch project] ┐
├──────────────┬──────────────────────────────────────────────────────────────────────────┤
│ Date range   │ Days (FILTERED: Sep 2026 · billable)          [Days | Accounts] [↓ newest]│
│ ◉ All        │ ▶ Mo 14.09.  3 entries  7h 30min  billable 6h  ACME, Intern          [+]  │
│ ○ Month ◀ ▶  │ ▼ Tu 15.09.  2 entries  8h 00min  …                                  [+]  │
│ ○ Week  ◀ ▶  │     08:00–12:00  ACME  Website  4h 00min  ✓  "Review"  dev, meeting       │
│ ○ Today      │     13:00–17:00  …                                                         │
│ Billable …   │                                                                            │
│ Accounts     │                                                                            │
│ Projects     │                                                                            │
│ Tags         ├────────────────────────────────────────────────────────────────────────────┤
│              │ Messages / overlap warnings (only when present)                            │
├──────────────┴──────────────────────────────────────────────────────────────────────────┤
│ Total 15h 30min · billable 14h · non-billable 1h 30min · 5 entries (3 hidden) · ⚠ 1 overlap│
└──────────────────────────────────────────────────────────────────────────────────────────┘
```

- **Sidebar** (`SidePanel::left`, resizable, scrollable): radio buttons for the
  date range with ◀ ▶ next to Month/Week (`labels.month`, `labels.week`) and for
  billable. Below them one checkbox list per `FacetSection`. A click on a label
  calls `ShowOnly`; Ctrl/⌘+click or a click on the checkbox calls `Toggle`;
  "All" calls `ShowAll`. Headings of restricting sections use the `filtered`
  colour.
- **Day table** (`egui_extras::TableBuilder`, virtualised rows): one row per
  `DaySummary`, expandable. Build the entry rows of a day once per View (group
  `rows` by date). Overlapping entries (`View::invalid`) get the warn colour;
  the live row gets a ● marker. Double-click edits, the context menu offers
  edit / delete / continue tracking. If nothing matches the filters, show a hint
  with a **Reset filters** button.
- **Account view**: one row per `AccountSummary`. A double-click drills down via
  `ShowOnly(Facet::Account, …)`, as in Tauri.
- **Summary bar** (`TopBottomPanel::bottom`): `totals`, `total_entries`/`hidden`,
  and a "FILTERED" badge with a reset button.
- **Entry form** (`egui::Modal`): the fields are date (`DatePickerButton`),
  start/end (text, `HH:MM`, checked with `edit::parse_time_field`), an empty end
  for an open entry, break (`DragValue`, clamped with `edit::clamp_break_minutes`),
  project/account (text with a dropdown of `names`), description (text with a
  suggestion popup from `session.suggestions(account, query)`; favorites marked
  ★; ↑/↓/Enter to pick), tags (comma separated, known tags clickable), and
  billable. New entries come from `session.new_entry(date)`. Delete asks for
  confirmation in the dialog. Esc cancels.
- **Theme**: follows the system (`ThemePreference::System`), with the colour
  roles from `theme.rs` for light and dark, like the TUI's presets.

### Keyboard

| Key | Action |
|-----|--------|
| Ctrl/⌘+O | open file |
| Ctrl/⌘+R | reload |
| Ctrl/⌘+N | new entry today |
| Ctrl/⌘+Shift+N | switch project (live) |
| Ctrl/⌘+. | stop live tracking |
| Ctrl/⌘+G | days / accounts |
| Enter / Delete | edit / delete the selected entry |
| ↑ ↓ ← → | move the selection, collapse/expand a day |

## Startup and persistence

- Initial file: `RTIME_FILE`, else the first argument, else the file stored last
  time (as in Tauri). If none of them exists, show an empty state with **Open…**.
- `Session::open(path, Box::new(|| Local::now().naive_local()))`, then
  `set_favorites(FavoritesSource::new(config_path(...)))`, the same config file
  as the TUI.
- The last file, `UiState` and the window size go to `eframe::Storage`
  (`persistence` feature, stored in the platform's app data directory).

## Phases

Each phase ends usable and gets its own commit or pull request (scope `egui`).

### Phase 0: spike and decision (≈ 1–2 days)

- Crate skeleton, workspace entry, window, open file (argument/`RTIME_FILE`/dialog).
- Read only: sidebar with all filters, day table with expandable days, summary bar.
- Compare with `tauri/` on Linux and Windows: binary size, start time, memory,
  look, text input (umlauts, IME), screen reader basics, and how much code each
  part takes.
- **Decision**: continue with egui and plan to remove Tauri, or drop the spike.

### Phase 1: read-only parity

- Account view, overlap warnings, messages panel, "no match" hint.
- Timer: external changes reload the file.
- Persistence (last file, UI state, window), theme.
- Keyboard navigation in the table.

### Phase 2: editing

- Entry form for create, edit and delete, with all checks from the core.
- Stale references via `EntryId`, `CHANGED_ON_DISK` handling, deferred reload
  while the form is open.

### Phase 3: live tracking and suggestions

- Toolbar with the running entry and its time, Stop, Switch project
  (`switch_project` → form → `save_new_live`), continue tracking from the
  context menu (`start_live`).
- `tick()` in the timer, a per-second repaint while live.
- Description suggestions and favorites in the form, `refresh_favorites()` when
  the field gains focus.

This brings it past the Tauri app, which has neither live tracking nor suggestions.

### Phase 4: release readiness

- Icon (window and executable), `.desktop` file for Linux, Windows resource via
  `embed-resource` or `winresource`.
- GitHub Actions: `cargo clippy -p rtime-egui`, `cargo test -p rtime-egui`, and a
  Linux release build as an artifact. Add a Windows build (runner or
  cross-compile with `cargo-xwin`) once the app is meant for users.
- Decide whether `scripts/release.sh` ships the binary. Until then it is built manually.
- Docs: `egui/README.md` (run, build, scope), the egui section in
  `docs/architecture.md`, and `CLAUDE.md` (layout and scope, see above).

### Phase 5: remove Tauri

- Once egui does everything the Tauri app does: delete `tauri/`, and update
  `CLAUDE.md` (layout, scope `tauri`), `docs/architecture.md` and the README.

## Core changes

None are needed: the Session API covers everything the Tauri app uses, plus live
tracking and suggestions. Candidates that may come up and belong in `core/`
(scope `core`, adapting all front ends in the same commit):

- Undo of the last change (the TUI has one, `Session` does not): only if users
  ask for it in the apps.
- Per-day grouping of `rows` in the `View`, if both egui and Apple end up building it.

## Tests

- The core logic is already tested in `core/`, so it is not tested again.
- `app.rs`: unit tests for `apply(actions)` against a temporary file with a
  movable clock (as the session tests do). They cover filters, save, delete, a
  stale `EntryId`, `CHANGED_ON_DISK` and the deferred reload.
- `egui_kittest`: a few smoke tests that find widgets by their accessibility
  label (open file → day count, click a filter → totals change, open the form
  → save). Add no screenshot snapshots at first; they are fragile across
  platforms.

## Packaging

- Linux system libraries for building and running: `libxkbcommon`, `libwayland`
  / X11 (`libxcursor`, `libxrandr`, `libxi`), and OpenGL. Document them in the README.
- Windows: a single `.exe` with `windows_subsystem = "windows"` in release builds.
- macOS: runs, but `apple/` stays the app for the Mac. Do not build bundles or
  sign for macOS.

## Risks

| Risk | Mitigation |
|------|------------|
| IME and text input in egui are weaker than in a webview | test in phase 0, the decision point |
| egui API breaks on minor versions | pin the version, upgrade on purpose |
| two desktop GUIs at once (Tauri + egui) | Tauri is frozen during the work and removed in phase 5 |
| `View` recomputed too often | cache it, recompute only on change and once per second while live |
| Linux library and driver differences (glow/OpenGL) | the CI build plus a manual test on X11 and Wayland |

## Open questions

- Directory and binary name: `egui/` + `rtime-desktop`, or simply `desktop/`?
  (`egui/` matches `tauri/` and `apple/`, `desktop/` would outlive a toolkit switch.)
- Should the app ship with releases (`scripts/release.sh`, CI artifacts), and from which phase?
- Does Windows need an installer (MSI/NSIS), or is a portable `.exe` enough?
