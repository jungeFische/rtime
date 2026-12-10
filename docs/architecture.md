# rtime Developer Documentation

## Module Architecture

The repository is a Cargo workspace. **`rtime-core`** (`core/`,
imported as `rtime_core::…`) holds the timesheet model and everything a front end
needs, with no terminal code and no terminal dependencies. **`rtime`** (the root
package: `src/main.rs` + `plain.rs` + `editor.rs` + `tui/`) is the CLI and TUI built
on top of it. App front ends that need platform toolchains (Tauri, Xcode) live
outside the workspace as projects of their own and depend on `core/` by path. The
egui desktop app (`egui/`, see [egui/README.md](../egui/README.md)) needs no such
toolchain: it is a workspace member, but not a default member, so `cargo build` and
`cargo test` in the root leave it out (`-p rtime-egui` builds it).

```
core/src/          rtime-core
├── lib.rs         Crate root: declares the modules below
├── config.rs      Optional user config file (description favorites), read-only
├── edit.rs        Edit widget helpers, metadata collection, entry defaults
├── filter.rs      Filters (date range, billable, facets), FlatRow, day/account totals
├── model.rs       Shared data types and helpers
├── session.rs     Session: open file, view, safe saves; the API for app front ends
├── suggest.rs     Description history per account, suggestion ranking and search
└── watcher.rs     File modification time polling for auto-reload

src/               rtime (CLI binary)
├── main.rs        Entry point: CLI parsing, YAML loading, mode dispatch
├── editor.rs      External editor resolution and launch ($EDITOR, goto line)
├── plain.rs       Plain text output renderer
└── tui/           Interactive terminal UI (ratatui)
    ├── mod.rs       Entry point (`run`), `App::new`
    ├── state.rs     App state, sidebar, editing, save/reload
    ├── input.rs     Event loop and key handling
    ├── draw.rs      All rendering
    └── theme.rs     Style roles and light/dark presets
```

`rtime-core` never depends on the CLI; the CLI uses it through `rtime_core::…` paths.
`cargo test` in the root runs the tests of both crates (`default-members`).

### Dependency graph

```
main.rs
  ├── model.rs    (TimesheetFile, TimeEntry)
  ├── plain.rs    (evaluate)
  ├── watcher.rs  (FileWatch)
  ├── config.rs   (config_path, FavoritesSource)
  └── tui/mod.rs  (run)
          │
          ├── edit.rs   (EditWidget helpers, last_entry_defaults, collect_entry_metadata)
          ├── suggest.rs (collect_description_history, rank_suggestions, visible_suggestions)
          ├── config.rs (Favorites::for_account)
          ├── editor.rs (spawn_editor, entry_line_in_file)
          ├── model.rs  (TimesheetFile, TimeEntry, format_hm)
          ├── edit/     (EditSession, FieldWidget, form render)
          ├── filter.rs (Filters, flatten, day_summaries, account_summaries)
          ├── state.rs  (App, sidebar, recompute)
          ├── input.rs  (run_loop, handle_edit_key)
          ├── draw.rs   (draw, draw_edit_form)
          ├── theme.rs  (Theme, ThemeMode)
          └── watcher.rs (FileWatch, WatchEvent)
```

`plain.rs` and `tui/` are independent of each other — they both consume `model.rs` types but never reference each other.

### `session.rs` -- API for app front ends

`Session` owns an open timesheet, its `Filters` and a `FileWatch`. A front end asks
for a `View` (rows, day/account totals, overlaps as `EntryRef`s, warnings, the known
names for pickers, and the filter sections and month/week labels ready to render)
and changes entries through `save_entry` / `delete_entry`, which address an entry by
`EntryRef { date, index }`; `find(EntryId)` resolves a stable id, which front ends
that keep a reference across an automatic reload should use (ids change on reload,
so a stale one finds nothing instead of a neighbour). Filters change through `filters_mut()` and the
`Filters` methods, or `show_all` / `reset_filters`, which also need the values a
section offers (`offered`). Every change is
applied to a copy of the file and saved; the session only takes it over when the
write succeeded. Right before writing it compares the file with what it last read
or wrote; if someone else changed it, the save is refused with `CHANGED_ON_DISK`
instead of overwriting their change. `poll_external_change()` reports changes made by someone else, and
`reload()` reads the file again while keeping the filters.

Live tracking works as in the TUI: `start_live(at)` (today's newest entry continues once
it has started, any other entry gets a copy for today, see `edit::resumes_in_place`) / `stop_live()` and
`switch_project()` (stops the live entry and returns a draft for the next one; save
it with `save_new_live`, one write). In memory the live entry has no end; every save
writes the current time as its end, and `tick()`, called periodically, saves once a
minute (`LIVE_SAVE_INTERVAL`, at once if the clock went back) while an entry is
live. `reload()` keeps tracking unless the live entry was deleted or moved to another day:
it compares the reloaded day with the one in memory, sets aside the entries nobody
changed, and takes the closest remaining one (at most two fields changed, no tie) as
the live entry, with its changes, such as a corrected start. Its end stays the
session's while it runs: the next save replaces whatever end the file has (an editor
often saves a buffer a few live saves old), so tracking is stopped in a front end,
not by writing an end into the file. A live entry is always on today: `save_new_live` and
`save_entry` refuse another date for it. `save_entry` also refuses to save the entry whose
tracking ended last (stopped, or split at midnight) without an end, which a form opened while
it ran would do. `suggestions(account, query)` ranks descriptions like
the TUI's picker, with favorites from `set_favorites(FavoritesSource)`;
`refresh_favorites()` re-reads that file.

The session never reads the system clock: `Session::open(path, clock)` takes a
`Clock` closure (front ends pass the local time, tests a movable one). Errors are
user-facing `String`s. Every front end uses it, the TUI included: its `App` holds a
`Session` and adds only UI state (selection, open days, the entry form, messages).

---

## `model.rs` -- Data Types

### `TimesheetFile`

Root deserialization target. Uses `#[serde(flatten)]` so that the date keys sit directly at the YAML root without needing a wrapper object. All types also derive `Serialize` for write-back via `save_timesheet()`, which writes with serde-saphyr's YAML 1.2 rules (`yaml_12`, no `%YAML` directive): dates and times stay unquoted (`2026-09-01:`, `end: 12:00`), as every rtime version has written them. Every reader goes through `parse_timesheet()`, which reads with `strict_booleans`: only `true` and `false` are booleans, so a string the writer leaves unquoted under YAML 1.2 (`no`, `on`, `y`) reads back as that string. A hand-written `billable: yes` must be `true`.

```rust
struct TimesheetFile {
    days: BTreeMap<NaiveDate, Vec<TimeEntry>>,  // #[serde(flatten)]
}
```

`BTreeMap` is used instead of `HashMap` so days are always in chronological order.

### `TimeEntry`

One row of tracked time. Two fields use `#[serde(rename)]` because their natural YAML key names (`end`, `break`) are Rust reserved keywords:

| Rust field    | YAML key      | Reason for rename          |
|---------------|---------------|----------------------------|
| `end_time`    | `end`         | `end` is a Rust keyword    |
| `break_mins`  | `break`       | `break` is a Rust keyword  |

`billable` defaults to `true` via a custom default function (`default_true`), not `Default::default()` which would give `false`.

### `format_hm(minutes) -> String`

Shared helper that converts a minute count to `"Xh YYmin"` format. Used by both `plain.rs` and the TUI draw layer.

### `has_time_entries(file) -> bool`

Returns `true` when any day in `file.days` has at least one entry. Empty day keys (`2026-06-24: []`) count as having no entries.

---

## `edit.rs` -- Edit Helpers

Shared utilities used by the TUI edit/creation overlay. Kept separate from `tui/state.rs` so widget construction and metadata scanning stay testable without the full App.

| Export | Purpose |
|--------|---------|
| `last_entry_defaults(file)` | Returns `EntryDefaults` (project, account, billable, tags) from the chronologically last entry, or empty defaults with `billable: true` |
| `default_new_entry(file, now)` | Builds a `TimeEntry` with creation-flow defaults (field values from `last_entry_defaults`, times from `default_entry_times_at`) |
| `default_entry_times_at(now)` | Start/end strings: `now` rounded to nearest 15 minutes, end + 8 hours |
| `seed_today_if_empty(file, today, now)` | Inserts one `default_new_entry` for `today` when `has_time_entries(file)` is false; returns whether seeding occurred |
| `collect_entry_metadata(file)` | Scans all entries for unique tags, projects, accounts, plus the description history from `suggest::collect_description_history` |
| `build_list_items(known, current)` | Builds sorted picker list with blank + custom value (Project, Account) |
| `parse_time_field(raw)` | Parses `HH:MM` with fallback warning |
| `clamp_break_minutes` / `MAX_BREAK_MINUTES` | Break field bounds |

---

## `suggest.rs` and `config.rs` -- Description Suggestions

The Description field (`FieldWidget::DescriptionCombo`) is a text input with suggestions instead of a list picker.

- `suggest::collect_description_history(file)` keeps one `DescriptionUse` per account and description (case and surrounding whitespace ignored): latest spelling, last date, count. Nothing new is stored; the timesheet already pairs account, description, and date.
- `suggest::rank_suggestions(history, favorites, account)` orders everything once per focus: favorites, then the account's own descriptions, then other accounts', newest first; each text appears once.
- `suggest::visible_suggestions(ranked, query)` filters on every keystroke: with a query all matches (every word, any order, case-insensitive); without one the favorites plus `RECENT_LIMIT` own descriptions, falling back to other accounts' when the account has none.
- `config::FavoritesSource` holds the path from `config_path()` (`RTIME_CONFIG` → `$XDG_CONFIG_HOME/rtime/config.yaml` → `~/.config/rtime/config.yaml`). `App::refresh_favorites()` re-reads it at startup and whenever the Description field gains focus; a broken file is reported once and the last good favorites stay. rtime never writes this file.
- `Favorites::for_account(account)`: keys are account names; a trailing `*` makes a prefix pattern. Exact key first, then longer prefixes before shorter ones.

---

## `main.rs` -- CLI Dispatch

Uses `clap` derive to parse a single positional `file` argument plus the `--plain`, `--watch` and `--theme` flags. The flow:

1. Parse CLI args
2. If `--plain`: read and parse the file, call `edit::seed_today_if_empty(&mut file, today, now)` (an empty file shows one default entry for today, in memory only) and `plain::evaluate(&file)`
3. Otherwise: open a `Session` on the file with the local clock (read or parse errors end the program), give it the favorites (`FavoritesSource` for the config path resolved from the environment), resolve the theme with `resolve_theme(cli.theme, env::var_os("RTIME_THEME"))` — flag beats env var beats `ThemeMode::Auto`; an unparseable env value warns and falls back — and call `tui::run(session, watch, theme)`

---

## `plain.rs` -- Plain Text Output

Single public function `evaluate(file: &TimesheetFile)` that iterates days chronologically and prints a formatted report to stdout. Takes `&TimesheetFile` (borrows, read-only).

---

## `tui/` -- Interactive Terminal UI

The TUI is split across five modules following the standard ratatui pattern: **App state** (`state.rs`) + **event loop** (`input.rs`) + **draw functions** (`draw.rs`) + **styling** (`theme.rs`), with `mod.rs` as the entry point.

### Entry point

```rust
// tui/mod.rs
pub fn run(session: Session, watch: bool, theme_mode: ThemeMode) -> io::Result<()>
```

Builds the `App` around the session. `App::seed_if_empty()` saves one default entry for today when the file has none, then expands and selects it. `watch` turns on reloading as soon as the file changes on disk. Initializes the terminal via `ratatui::init()`, runs the event loop in `input::run_loop`, then restores the terminal via `ratatui::restore()` (even on error, since it's called unconditionally after the loop returns).

### App State

```rust
struct App {
    session: Session,               // the file, its filters, live tracking, favorites
    watch: bool,                    // `-w` / `W`: reload as soon as the file changes

    // UI state
    theme: Theme,                   // style roles, built once from ThemeMode
    focus: Panel,                   // which panel has keyboard focus
    filter_cursor: usize,           // cursor position within selectable filter items
    show_help: bool,                // `?` key binding overlay
    group_by_account: bool,         // `g`: account view instead of the day table
    account_table_state: TableState, // selection in the account view
    collapsed_table_state: TableState, // scroll/selection for the accordion table
    expanded_days: BTreeSet<NaiveDate>, // accordion-expanded days
    newest_first: bool,             // display order: true = newest day / latest start on top

    // Derived (recomputed on every change)
    filtered_rows: Vec<FlatRow>,    // all matching entries (flat list)
    day_summaries: Vec<DaySummary>, // one per date with aggregated totals
    display_rows: Vec<DisplayRow>,  // interleaved Day + expanded Entry rows

    // Editing
    edit: Option<EditSession>,      // the entry form; its draft is not in the file
    undo_slot: Option<(NaiveDate, TimeEntry)>,
    message_log: Vec<AppMessage>,          // session log for messages panel
    message_scroll_offset: usize,          // scroll position in messages panel
    message_scroll_pending: bool,          // reset scroll to top on next draw
    validation_summary: Option<String>,    // persistent overlap indicator for summary bar
}
```

`App` reads through `file()`, `filters()` / `filters_mut()`, `now()` / `today()` (the session's clock) and `live_id()`, and changes the file only through the session: `delete_entry`, `save_entry` (form save, undo), `start_live` / `stop_live` (`L`), `switch_project` + `save_new_live` (`p`), `save` (`s`) and `tick` (`tick_live()`, while no key is pressed: the minutely live save and the split at midnight). Each change is saved at once or refused, so memory and disk never disagree. When the session refuses because someone else changed the file (`CHANGED_ON_DISK`), `App::report_error()` reloads and asks to make the change again; the live save just reloads. `App::new(session, watch, theme_mode)` builds the UI state and calls `recompute()`; all days start collapsed.

### Accordion Entries Table

The Entries Table is a single accordion view — one `DaySummary` row per day, with child `FlatRow` entries shown inline when the day is expanded.

- **Day rows**: toggled with `Enter` or `Space`; `e` / `c` expand or collapse all days at once.
- **Entry rows** (visible when expanded): `Enter` opens inline field editing; `x` deletes the selected entry.
- **Sort order**: days follow `newest_first` (newest day on top by default); entries within a day are ordered by start time (ascending on disk, reversed in the UI when `newest_first` is on). Toggle with `o` (session-only).

`DisplayRow` is an enum used to build the visual row list:

```rust
enum DisplayRow {
    Day(usize),    // index into day_summaries
    Entry(usize),  // index into filtered_rows (only for expanded days)
}
```

### Filter & Recompute Pipeline

```
User toggles filter / changes date range
        │
        v
toggle_current_filter(), isolate_current_filter(), set_month_filter() /
set_week_filter() / step_period(), cycle_billable(), reset_filters(),
or direct filters.date assignment
(each delegates to Filters::toggle / isolate / set_month / set_week /
step_period / reset in rtime-core)
        │
        v
recompute()
   │     (the session keeps every day sorted by start time)
   │
   ├── filtered_rows = filter::flatten(file, filters, today, live):
   │     For each (date, entries) in file.days:
   │       ├── Filters::matches_date() (All / Month / Week / Today)
   │       └── For each entry: Filters::matches_entry() checks:
   │             ├── billable.matches(entry.billable)
   │             ├── account in accounts? (blank account = NO_VALUE)
   │             ├── project in projects? (blank project = NO_VALUE)
   │             └── any tag in tags? (no tags = NO_VALUE)
   │
   ├── rebuild_day_summaries():
   │     filter::day_summaries(filtered_rows) -> Vec<DaySummary>
   │     Each summary: date, entry_count, total_minutes, billable_minutes, projects
   │
   ├── rebuild_account_summaries():
   │     filter::account_summaries(filtered_rows) -> Vec<AccountSummary> (blank account last),
   │     clamp account_table_state
   │
   ├── rebuild_display_rows():
   │     For each DaySummary (newest-first or oldest-first per newest_first):
   │       Push DisplayRow::Day
   │       If date in expanded_days:
   │         Push DisplayRow::Entry for each matching filtered_row (reversed when newest-first)
   │
   ├── update_validation():
   │     validate_timesheet() -> validation_issues, invalid_entries
   │     Set validation_summary for summary bar
   │     Sync overlap detail lines into message_log (Validation kind)
   │
   └── clamp_selections():
         Ensure collapsed_table_state stays within bounds
```

`Filters::matches_entry()` facet logic (in `filter.rs`): accounts, projects and tags are **facets** (`Facet::{Account, Project, Tag}`, also in `filter.rs`, with their titles and `(no …)` labels). The operations on them (`toggle`, `isolate`, `reset`, `set_month`/`set_week`, `step_period`) are methods of `Filters`, so the TUI and the app front ends behave the same. A blank account or project, or an entry without tags, is matched against `NO_VALUE` (the empty string) in the facet's active set, which the sidebar shows as `(no account)` / `(no project)` / `(no tags)` — only when such entries exist. Entries with tags must have at least one tag in `filters.tags`. `NO_VALUE` never enters the `all_*` name lists, because those also feed the editor's pickers; `all_active(names)` builds a fully enabled set including it, and `sync_active()` leaves it as the user set it.

All sections are ANDed; within a checkbox section the active values are ORed. Every derived view (day summaries, summary bar totals, validation "hidden" count) reads `filtered_rows`, so the totals always match what the filters show.

`filter_summary()` describes every restricting filter (`Sep 2026 · billable · ACME`) or returns `None`; `hidden_entry_count()` is all entries minus `filtered_rows`. `draw_collapsed_table()` renders both as a `theme.filtered` badge in the "Days" title, and `draw_summary()` prefixes the totals with `FILTERED (R: reset)`, so a partial view is never mistaken for the whole file. When nothing matches, `draw_collapsed_table()` replaces the table with a `No entries match: …` hint, and `EditSession::save()` warns when the saved entry is not `entry_visible()`.

### Filter Sidebar Rendering

The filter sidebar is a single `List` widget built from `Vec<FilterItem>`. Each item has a `label` (display string), a `kind` (which filter it controls) and `restricting` (set on headings whose section currently hides entries). Sections, top to bottom: Date Range, Billable, Accounts, Projects, Tags. The list includes:

- **Section headers** (`FilterKind::Label`, non-empty) -- bold+yellow; magenta (`theme.filtered`) with an `n/m` count when `restricting`; not selectable
- **Separator lines** (`FilterKind::Label`, empty) -- not selectable
- **Radio buttons** for date range -- `◉`/`○` markers; the Month and Week labels show `filter_month` / `filter_week`
- **Radio buttons** for billable (`FilterKind::BillableRadio`) -- `◉`/`○` markers
- **Checkboxes** for accounts, projects, tags (`FilterKind::Value(Facet, name)`) -- `☑`/`☐` markers

Everything except `FilterKind::Label` is selectable. `selectable_indices()` maps the logical cursor position to the actual item index in the list. The list is rendered with a throwaway `ListState` selecting the cursor row, so the sidebar scrolls to keep the cursor visible.

### TUI Layout Tree

The TUI is composed of four named panels:

- **Filter Sidebar** (left, 22 cols fixed, scrolls with the cursor): Date range radios, billable/account/project/tag checkboxes.
- **Entries Table** (right top, fills remaining space): Accordion day summaries with inline entry rows, or one row per account in the account view (`g`).
- **Messages Panel** (right bottom, 5 rows): Session log and overlap details. Hidden when empty.
- **Summary Bar** (bottom, 1 row): Live totals + context-sensitive key binding hints.

```
draw()
  │
  ├── Layout::vertical ─────────────────────────────────────────────────────
  │     │
  │     ├── outer[0]: Min(1) ── main content area
  │     │     │
  │     │     ├── Layout::horizontal ────────────────────────────────────────
  │     │     │     │
  │     │     │     ├── main[0]: Length(22) ── FILTER SIDEBAR
  │     │     │     │     │                    draw_filters()
  │     │     │     │     │
  │     │     │     │     └── List widget (Block: "Filters", Borders::ALL)
  │     │     │     │           ├── section headers (bold yellow)
  │     │     │     │           ├── radio buttons (◉/○) for date range
  │     │     │     │           └── checkboxes (☑/☐) for tags, projects, billable
  │     │     │     │
  │     │     │     └── main[1]: Min(1) ── draw_right()
  │     │     │           │
  │     │     │           ├── Layout::vertical ──────────────────────────────
  │     │     │           │     │
  │     │     │           │     ├── chunks[0]: Min(1) ── ENTRIES TABLE
  │     │     │           │     │     │
  │     │     │           │     │     └── draw_collapsed_table()
  │     │     │           │     │           Block: "Days"
  │     │     │           │     │           Uses collapsed_table_state
  │     │     │           │     │           Rows from display_rows:
  │     │     │           │     │             ├── DisplayRow::Day  (bold, ▶/▼ marker)
  │     │     │           │     │             └── DisplayRow::Entry (indented, if expanded)
  │     │     │           │     │
  │     │     │           │     └── chunks[1]: Length(5) or 0 ── MESSAGES PANEL
  │     │     │           │           │                     draw_messages_panel()
  │     │     │           │           │  (5 = 3 content lines + border/title, or 0 if log empty)
  │     │     │           │           │
  │     │     │           │           └── List widget (Block: "Messages")
  │     │     │           │                 Session log, scroll via [ ] / PgUp/PgDn
  │     │     │
  │     └── outer[1]: Length(1) ── SUMMARY BAR
  │           │                    draw_summary()
  │           │
  │           └── Paragraph widget (single styled Line)
  │                 ├── Watch W● / Live L● indicators
  │                 ├── Total (theme.emphasis)
  │                 ├── Billable (theme.ok)
  │                 ├── Non-billable (theme.error)
  │                 ├── Entry count (theme.muted)
  │                 ├── Validation indicator (theme.warn, when overlaps exist)
  │                 └── Key hints (context-sensitive, theme.muted)
```

### Visual Mapping -- Accordion Table

```
+--------------------+--------------------------------------------+
| FILTER SIDEBAR     | DAYS TABLE (accordion)                     |
| draw_filters()     | draw_collapsed_table()                     |
| 22 cols, scrolls   | Uses collapsed_table_state                 |
|                    |                                            |
| Date Range         | Columns:                                   |
|  ◉ All             |   marker  1 char   (▶ collapsed / ▼ expanded)
|  ○ Sep 2026        |   Date   12 chars  (e.g. "Tue 24.06")     |
|  ○ KW 37 (07.09.)  |   Entries 9 chars                          |
|  ○ Today           |   Total   9 chars                          |
|                    |   Billable 9 chars (theme.ok)              |
| Billable           |   Non-bill 9 chars (theme.error)           |
|  ◉ All             |   Projects remaining (Min 10)              |
|  ○ Billable        |                                            |
|  ○ Non-billable    |                                            |
|                    | Expanded child rows (accordion):           |
| Accounts           |   indented start-end, net, $, project, desc|
|  ☑ ACME            +--------------------------------------------+
|                    | MESSAGES PANEL (hidden when empty)         |
| Projects           | draw_messages_panel()                      |
|  ☑ Alpha           |                                            |
|  ☑ Beta            |                                            |
|                    |                                            |
| Tags               |                                            |
|  ☑ backend         |                                            |
+--------------------+--------------------------------------------+
| SUMMARY BAR                                                     |
| Total | Billable | Non-billable | N entries | key hints         |
+-----------------------------------------------------------------+
```

### Event Loop

`run_loop()` uses a non-blocking poll pattern so file changes can be detected between keypresses:

```
loop {
    terminal.draw(...)                    // render current state
    event::poll(200ms)                    // wait for key or timeout
    if key ready: match key { ... }      // update App state
    else: tick_live()                     // live save once a minute, midnight split
    if watch enabled:
        session.poll_external_change()    // mtime with debounce (FileWatch)
        if changed: try_auto_reload()
}
```

There is no async runtime and no background threads. When watch mode is off, the 200ms poll timeout adds negligible latency to key response. When watch is on, external file changes trigger reload without requiring the `E` key. Without it, the next save notices the change (it compares the file's contents, not its mtime), and the TUI reloads then.

### File Watcher (`watcher.rs`)

`FileWatch` tracks the file's modification time and debounces rapid writes (~300ms) before emitting `WatchEvent::Changed`. The session tells it about its own writes (`note_own_write`) and reloads (`note_mtime`), so those do not count as external changes.

A reload keeps the filters, open days, selection and an open entry form; live tracking continues unless the live entry was deleted or moved (see `Session::reload`). `App::reload()` reports in the messages panel when the tracked entry was changed outside or tracking ended.

### Theming (`tui/theme.rs`)

`theme.rs` is the only module in the codebase that names a color; `draw.rs` and
`edit/render.rs` contain no `Color::` literals. A `Theme` is built once in
`App::new` from a `ThemeMode` and stored on `App`, so every draw function reaches it
through the `&App` it already receives. The three helpers in `edit/render.rs` that
have no `App` (`draw_focused_field`, `draw_list_popup`, `draw_tag_popup`) take
`&Theme` explicitly.

Every role is a full `Style`, not a bare `Color`, so a theme controls modifiers as
well as hue and call sites never rebuild styles by hand:

| Role | Used for |
|------|----------|
| `text` | Normal body text (entry rows, time widget) |
| `muted` | Hints, entry count, tag suffixes, unfocused labels |
| `heading` | Section and table headers |
| `emphasis` | Bold at the terminal's own color (day-summary rows, Total) |
| `accent` | Focus and info (`W●`, info messages) |
| `warn` / `error` / `ok` | Validation, errors, billable/non-billable |
| `filtered` | Active-filter badge, `FILTERED` marker, restricting sidebar headings (magenta) |
| `border_focused` / `border_idle` / `border_edit` | Panel and form borders |
| `selection` | Selected table row, filter cursor, popup highlight |
| `bar` | Title bar and summary bar backdrop |

Three presets: `Auto` (default), `Dark` and `Light`. They differ **only in `bar`** —
the one place rtime paints a background of its own. Everything else is shared,
because the accents are the non-bright ANSI colors (`Color::Yellow` is ANSI 3, not
11) that read on either background, and because `selection` uses reverse video.

### Reverse video and `Theme::adapt`

`selection` (all presets) and `Auto`'s `bar` use `Modifier::REVERSED`. Reverse video
is the only construct that guarantees contrast without knowing the terminal
background: a fixed background color cannot, because body text has no explicit
foreground to contrast against it. That is also why `text` has no `fg` outside the
`Dark` preset.

The catch is that reverse video swaps foreground and background for every cell it
covers, so anything drawn on top has to be prepared for the swap. That is
`Theme::adapt(base, accent)`, and it is the rule for all three cases:

| Accent on a reversed base | Result |
|---------------------------|--------|
| A hue (`ok`, `error`, `warn`, `accent`) | Pre-swapped onto `bg`, so the inversion lands the hue back on the glyphs as colored **text**, not a colored block |
| `muted` | Replaced with `Modifier::DIM` — grey inverted lands grey-on-dark, which is exactly where grey stops being readable |
| `text` | Not adapted at all: it carries no hue, so the plain inversion is already correct |

On a non-reversed base (`Dark`'s black bar, `Light`'s grey bar, an ordinary row)
`adapt` returns the accent untouched. `draw_collapsed_table` passes
`theme.selection` as the base for whichever row is selected and `Style::default()`
for the rest.

Without this, two bugs appear — both were caught by inspecting a rendered buffer
rather than by the assertions: billable/non-billable figures turn into colored
blocks, and the dark-grey tag suffix on the selected row disappears entirely (the
latter predates theming: the old code drew `fg(DarkGray)` tags on a
`bg(DarkGray)` selection).

`draw.rs` tests render a fixture app into a `TestBackend` and assert that no cell in
the `Auto` or `Light` presets carries a black background or white foreground. The
companion `Dark` test asserts the same render path *does* produce both, which keeps
the guard from going vacuous.

### Focus System

Three focusable panels when the messages panel is visible: `Panel::Filters`, `Panel::Entries`, and `Panel::Messages`. `Tab` / `Shift+Tab` cycles Filters → Entries → Messages → Filters. The focused panel is drawn with `theme.border_focused`; unfocused panels use `theme.border_idle`. When the message log is empty, Tab skips Messages.

Navigation keys (`Up`/`Down`/`j`/`k`) act on whichever panel has focus:
- **Filters**: moves `filter_cursor` through selectable items
- **Entries**: moves `collapsed_table_state` through display rows (day summaries + expanded entries)
- **Messages**: scrolls the message log

### Key Binding Behavior

| Key | Entries focus | Filters focus |
|---|---|---|
| `q` | Quit | Quit |
| `Esc` | Quit | Quit |
| `Space` | Toggle accordion expand/collapse (selected day) | Toggle filter |
| `Enter` | Toggle expand/collapse on day row; edit on entry row | Toggle filter |
| `e` | Expand all days | -- |
| `c` | Collapse all days | -- |
| `E` | Open file in `$EDITOR`, reload on exit | -- |
| `n` | Start creation flow (selected day or today) | -- |
| `x` | Delete selected entry | -- |
| `s` | Save to disk | -- |
| `W` | Toggle file watch | Toggle file watch |
| `↑`/`↓`/`j`/`k` | Navigate display rows | Navigate filters |

### Filter Hotkeys

These work regardless of focus (outside the edit form) and call `recompute()` immediately.

- `a` = All (no date filtering)
- `m` = current month (`set_month_filter`)
- `w` = current week, Monday through Sunday (`set_week_filter`)
- `d` = Today only
- `<` / `>` = previous / next week or month (`step_period`); from All or Today it switches to the remembered month and steps from there
- `b` = cycle billable: all → billable only → non-billable only → all (`cycle_billable`)
- `R` = reset every filter (`reset_filters`)
- `g` = toggle the account view (`toggle_account_view`); `draw_right()` then calls `draw_account_table()` instead of `draw_collapsed_table()`. Both share `table_block()` (title + filter badge) and `draw_empty_table()`. While the account view has focus, `handle_account_view_key()` in `input.rs` runs first: ↑/↓ move `account_table_state`, `Enter` drills into the account (`drill_into_selected_account`), `i` isolates it (`isolate_selected_account`), and keys that act on the day table's selection (`x`, `n`, `p`, `L`, `e`, `c`, `Space`) are swallowed, because that selection is off screen
- `i` with the days table focused shows only the selected entry's account (`isolate_selected_entry_account`)
- `?` = key binding overlay (`show_help`, drawn by `draw_help()` from the `HELP` table); the next key only closes it

With the sidebar focused, `←` / `→` step the period when the cursor is on the Month or Week radio (`step_period_at_cursor`), and `i` shows only the account/project/tag under the cursor — switching off its `NO_VALUE` entry too — or re-enables the whole section if it already is the only one (`isolate_current_filter` → `isolate_value`).

### Editor Integration

The `E` key binding uses `src/editor.rs` to resolve and launch the external editor:

**`App::open_external_editor(terminal)`** — suspends the TUI, spawns the editor, restores the TUI, and reloads on success:

1. `ratatui::restore()` — returns the terminal to normal mode
2. `editor::spawn_editor(path, line)` — resolves `RTIME_EDITOR` → `VISUAL` → `EDITOR` → `vi`, parses the command with `shlex`, auto-appends `--wait` for known GUI editors, adds goto-line args when an entry is selected, and blocks until exit
3. `*terminal = ratatui::init()` — re-enters raw mode and alternate screen
4. `App::try_auto_reload()` on success, or a messages-panel error on failure

**`App::reload()`** — re-reads the YAML file from disk and restores UI context:

1. Snapshots expanded days and selection via `snapshot_reload_context()`
2. `Session::reload()` re-reads the file; it keeps the filters (newly discovered accounts/projects/tags are enabled) and the live entry if it is unchanged
3. Restores expanded days and selection where still valid, and calls `recompute()`

### Entry form editing

Press `n` or `Enter` on an entry row to open `EditSession` — a full-form panel below the days table (`src/tui/edit/`). All nine fields are visible; `↑`/`↓`/Tab moves focus.

- **Create (`n`):** clones defaults from selected/last entry into `draft`, opens form on Project. The draft is not in the file until it is saved.
- **Edit (`Enter`):** snapshots entry into `draft`; file unchanged until `Ctrl+S` or Enter on Tags.
- **Save:** `EditSession::save()` hands the draft to `Session::save_entry` (or `save_new_live` after `p`), which writes the file. An edit finds its entry by id, or after a reload by its contents (`App::locate_original`); if someone changed or deleted it, the save is refused. When the file changed on disk, it is reloaded and the form stays open, so the next `Ctrl+S` saves the draft into the reloaded file.
- **Discard:** `Esc` drops the draft; double-Esc when modified.
- **Esc on an active field:** `App::deactivate_edit_field()` — popup widgets (`FieldWidget::is_popup()`: Project, Account, Description, Tags) are rebuilt from the draft, so the choice made in the popup is dropped; in-place adjusters (times, break, billable) keep their value.
- **Implicit activation:** `FieldWidget::activates_on(key)` decides which keys open a field without `Enter` (digits, arrows, `a`, `Space`; any typing on Description). An inactive field ignores all other keys.
- **Quick actions:** `p` switch project (ends the live entry at once; the form's draft, with project and description cleared, is tracked once saved), `u` undo delete.

See [usage.md](usage.md) for keybindings.

---

## Adding a New Feature -- Checklist

### Adding a new YAML field

1. Add the field to `TimeEntry` in `model.rs` with appropriate `#[serde(...)]` attributes
2. If it needs display in plain mode: update `plain.rs` `evaluate()`
3. If it needs display in TUI: add a column to `draw_table()` (update `widths` array), and include the field in `FlatRow`

### Adding a new filter

1. Add a variant to `FilterKind` enum in `state.rs`
2. Add the state to `Filters` in `filter.rs` (and its default to `Filters::new`)
3. Add items in `build_filter_items()`, with a `restricting` heading when the section narrows the view
4. Handle the new kind in `toggle_current_filter()`; a new per-entry value filter is best added as a `Facet` variant (in `filter.rs`), which gets the sidebar section, `i`, `R` and the badge for free
5. Add the filter check in `Filters::matches_entry()` (or `Filters::matches_date()` for date ranges)
6. Describe it in `filter_summary()` so the filtered badge and `FILTERED` marker pick it up
7. For name lists, carry new names through `refresh_metadata()` and `restore_reload_context()` (the rest of `Filters` is restored as a whole)

### Adding a new panel

1. Add a variant to `Panel` enum
2. Update the `Tab`/`BackTab` focus cycling logic in `run_loop()`
3. Add a `draw_*()` function and wire it into `draw()` layout
4. Handle navigation keys for the new panel in the key match
5. Style it with roles off `app.theme` (`theme.border_focused` / `theme.border_idle`, `theme.muted`, …) rather than `Color::` literals — see below
