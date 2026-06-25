# rtime Developer Documentation

## Module Architecture

```
src/
├── main.rs     Entry point: CLI parsing, YAML loading, mode dispatch
├── edit.rs     Edit widget helpers, metadata collection, entry defaults
├── editor.rs   External editor resolution and launch
├── model.rs    Shared data types and helpers
├── plain.rs    Plain text output renderer
├── tui/        Interactive terminal UI (ratatui)
│   ├── mod.rs    Entry point (`run`), `App::new`
│   ├── state.rs  App state, filters, editing, save/reload
│   ├── input.rs  Event loop and key handling
│   └── draw.rs   All rendering
└── watcher.rs  File modification time polling for auto-reload
```

### Dependency graph

```
main.rs
  ├── model.rs    (TimesheetFile, TimeEntry, Note)
  ├── plain.rs    (evaluate)
  ├── watcher.rs  (FileWatch)
  └── tui/mod.rs  (run)
          │
          ├── edit.rs   (EditWidget helpers, last_entry_defaults, collect_entry_metadata)
          ├── editor.rs (spawn_editor, entry_line_in_file)
          ├── model.rs  (TimesheetFile, TimeEntry, Note, format_hm)
          ├── state.rs  (App, EditState, filters, recompute)
          ├── input.rs  (run_loop, handle_edit_key)
          ├── draw.rs   (draw, draw_edit_overlay)
          └── watcher.rs (FileWatch, WatchEvent)
```

`plain.rs` and `tui/` are independent of each other — they both consume `model.rs` types but never reference each other.

---

## `model.rs` -- Data Types

### `TimesheetFile`

Root deserialization target. Uses `#[serde(flatten)]` so that date keys and the `notes` key coexist at the same YAML root level without needing a wrapper object. All types also derive `Serialize` for write-back via `save_timesheet()`.

```rust
struct TimesheetFile {
    notes: Vec<Note>,           // #[serde(default)] -- optional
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

### `Note`

An `#[serde(untagged)]` enum that deserializes as either:
- A bare YAML string -> `Note::Text(String)`
- A YAML map with `text` + optional `done` -> `Note::Todo { text, done }`

Serde tries variants top-to-bottom, so `Text` is listed first (plain strings are more common).

### `format_hm(minutes) -> String`

Shared helper that converts a minute count to `"Xh YYmin"` format. Used by both `plain.rs` and the TUI draw layer.

---

## `edit.rs` -- Edit Helpers

Shared utilities used by the TUI edit/creation overlay. Kept separate from `tui/state.rs` so widget construction and metadata scanning stay testable without the full App.

| Export | Purpose |
|--------|---------|
| `last_entry_defaults(file)` | Returns `EntryDefaults` (project, account, billable, tags) from the chronologically last entry, or empty defaults with `billable: true` |
| `collect_entry_metadata(file)` | Scans all entries for unique tags, projects, accounts, descriptions |
| `build_list_items(known, current)` | Builds sorted picker list with blank + custom value |
| `parse_time_field(raw)` | Parses `HH:MM` with fallback warning |
| `clamp_break_minutes` / `MAX_BREAK_MINUTES` | Break field bounds |

---

## `main.rs` -- CLI Dispatch

Uses `clap` derive to parse a single positional `file` argument and an optional `--plain` flag. The flow:

1. Parse CLI args
2. Read YAML file to string
3. Deserialize into `TimesheetFile`
4. If `--plain`: call `plain::evaluate(&file)`
5. Otherwise: call `tui::run(file, path, watch)` (takes ownership since TUI holds mutable state; path is passed for editor/reload support; `watch` enables file watcher at startup)

---

## `plain.rs` -- Plain Text Output

Single public function `evaluate(file: &TimesheetFile)` that iterates days chronologically and prints a formatted report to stdout. Takes `&TimesheetFile` (borrows, read-only).

---

## `tui/` -- Interactive Terminal UI

The TUI is split across four modules following the standard ratatui pattern: **App state** (`state.rs`) + **event loop** (`input.rs`) + **draw functions** (`draw.rs`), with `mod.rs` as the entry point.

### Entry point

```rust
// tui/mod.rs
pub fn run(file: TimesheetFile, path: PathBuf, watch: bool) -> io::Result<()>
```

Takes ownership of `TimesheetFile` and the file path. The path is stored in `App` so the TUI can re-read the file after editing. The `watch` flag initializes `FileWatch` enabled at startup. Initializes the terminal via `ratatui::init()`, runs the event loop in `input::run_loop`, then restores the terminal via `ratatui::restore()` (even on error, since it's called unconditionally after the loop returns).

### App State

```rust
struct App {
    file: TimesheetFile,            // parsed data (replaced on reload)
    path: PathBuf,                  // file path for editor and reload

    // Filter state
    date_filter: DateFilter,        // All | ThisWeek | Today
    active_tags: BTreeSet<String>,
    active_projects: BTreeSet<String>,
    show_billable: bool,
    show_non_billable: bool,

    // UI state
    focus: Panel,                   // which panel has keyboard focus
    filter_cursor: usize,           // cursor position within selectable filter items
    view: TableView,                // Collapsed | DrillIn(NaiveDate)
    table_state: TableState,        // scroll/selection for drill-in view
    collapsed_table_state: TableState, // scroll/selection for collapsed view
    expanded_days: BTreeSet<NaiveDate>, // accordion-expanded days

    // Derived (recomputed on every filter change)
    filtered_rows: Vec<FlatRow>,    // all matching entries (flat list)
    day_summaries: Vec<DaySummary>, // one per date with aggregated totals
    display_rows: Vec<DisplayRow>,  // interleaved Day + expanded Entry rows

    // Reference data (computed once at init)
    all_tags: Vec<String>,
    all_projects: Vec<String>,
    all_accounts: Vec<String>,
    all_descriptions: Vec<String>,

    // Editing
    dirty: bool,
    edit: Option<EditState>,
    quit_pending: bool,
    message_log: Vec<AppMessage>,          // session log for messages panel
    message_scroll_offset: usize,          // scroll position in messages panel
    message_scroll_pending: bool,          // reset scroll to top on next draw
    validation_summary: Option<String>,    // persistent overlap indicator for summary bar
    watch: FileWatch,               // mtime polling for auto-reload
}
```

`App::new(file, path, watch_enabled)` scans all entries to discover tags and projects, enables all filters, stores the file path for later reloading, initializes `FileWatch`, and calls `recompute()` to populate the initial data. The default view is `TableView::Collapsed`.

### Table View Modes

```rust
enum TableView {
    Collapsed,           // day summary rows (default)
    DrillIn(NaiveDate),  // single day's full entries
}
```

- **Collapsed**: the Entries Table shows one `DaySummary` row per day. Days can be accordion-expanded via `Space` to show child `FlatRow` entries inline.
- **DrillIn**: entered via `Enter`; shows only one day's entries with full columns. `Esc`/`Backspace` returns to Collapsed.

`DisplayRow` is an enum used to build the visual row list for the collapsed table:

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
toggle_current_filter() or direct date_filter assignment
        │
        v
recompute()
   ├── Build filtered_rows:
   │     For each (date, entries) in file.days:
   │       ├── Apply date_filter (All / ThisWeek / Today)
   │       └── For each entry: matches_entry() checks:
   │             ├── billable vs show_billable / show_non_billable
   │             ├── project in active_projects?
   │             └── any tag in active_tags? (entries with no tags always pass)
   │
   ├── rebuild_day_summaries():
   │     Group filtered_rows by date -> Vec<DaySummary>
   │     Each summary: date, entry_count, total_minutes, billable_minutes, projects
   │
   ├── rebuild_display_rows():
   │     For each DaySummary:
   │       Push DisplayRow::Day
   │       If date in expanded_days:
   │         Push DisplayRow::Entry for each matching filtered_row
   │
   ├── update_validation():
   │     validate_timesheet() -> validation_issues, invalid_entries
   │     Set validation_summary for summary bar
   │     Sync overlap detail lines into message_log (Validation kind)
   │
   └── clamp_selections():
         Ensure both collapsed_table_state and table_state stay within bounds
```

`matches_entry()` tag logic: entries without tags are always shown (they can't be filtered by tag). Entries with tags must have at least one tag in `active_tags`.

### Filter Sidebar Rendering

The filter sidebar is a single `List` widget built from `Vec<FilterItem>`. Each item has a `label` (display string) and a `kind` (which filter it controls). The list includes:

- **Section headers** (e.g. "Date Range", "Tags") -- rendered bold+yellow, not selectable
- **Separator lines** (empty label) -- not selectable
- **Radio buttons** for date range -- `◉`/`○` markers
- **Checkboxes** for tags, projects, billable -- `☑`/`☐` markers

`is_selectable_filter()` determines which items the cursor can land on. `selectable_indices()` maps the logical cursor position to the actual item index in the list.

### TUI Layout Tree

The TUI is composed of four named panels. The Entries Table area switches between two renderers depending on `app.view`:

- **Filter Sidebar** (left, 22 cols fixed): Date range radios, tag/project/billable checkboxes.
- **Entries Table** (right top, fills remaining space): Either collapsed day summaries or drill-in detail view.
- **Notes Panel** (right bottom, variable height): Read-only list of notes/todos. Hidden when no notes exist.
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
  │     │     │           │     │     ├── if Collapsed: draw_collapsed_table()
  │     │     │           │     │     │     Block: "Days"
  │     │     │           │     │     │     Uses collapsed_table_state
  │     │     │           │     │     │     Rows from display_rows:
  │     │     │           │     │     │       ├── DisplayRow::Day  (bold, ▶/▼ marker)
  │     │     │           │     │     │       └── DisplayRow::Entry (indented, if expanded)
  │     │     │           │     │     │
  │     │     │           │     │     └── if DrillIn(date): draw_drill_in_table()
  │     │     │           │     │           Block: "Entries — {weekday, dd.mm.yyyy}"
  │     │     │           │     │           Uses table_state
  │     │     │           │     │           Rows from filtered_rows where date matches
  │     │     │           │     │
  │     │     │           │     └── chunks[1]: Length(N) ── NOTES PANEL
  │     │     │           │           │                     draw_notes()
  │     │     │           │           │  (N = min(notes.len + 2, 8), or 0 if no notes)
  │     │     │           │           │
  │     │     │           │           └── List widget (Block: "Notes")
  │     │     │           │                 ├── "• text" for Note::Text
  │     │     │           │                 └── "☑/☐ text" for Note::Todo
  │     │     │           │
  │     │     │           │     └── chunks[2]: Length(5) or 0 ── MESSAGES PANEL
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
  │                 ├── Dirty * / Watch W● indicators
  │                 ├── Total (bold white)
  │                 ├── Billable (green)
  │                 ├── Non-billable (red)
  │                 ├── Entry count (dark gray)
  │                 ├── Validation indicator (yellow, when overlaps exist)
  │                 └── Key hints (context-sensitive, dark gray)
```

### Visual Mapping -- Collapsed View (default)

```
+--------------------+--------------------------------------------+
| FILTER SIDEBAR     | DAYS TABLE (collapsed)                     |
| draw_filters()     | draw_collapsed_table()                     |
| 22 cols fixed      | Uses collapsed_table_state                 |
|                    |                                            |
| Date Range         | Columns:                                   |
|  ◉ All             |   marker  1 char   (▶ collapsed / ▼ expanded)
|  ○ This week       |   Date   12 chars  (e.g. "Tue 24.06")     |
|  ○ Today           |   Entries 9 chars                          |
|                    |   Total   9 chars                          |
| Tags               |   Billable 9 chars (green)                 |
|  ☑ backend         |   Non-bill 9 chars (red)                   |
|  ☑ frontend        |   Projects remaining (Min 10)              |
|                    |                                            |
|                    | Expanded child rows (accordion):           |
|                    |   indented start-end, net, $, project, desc|
|                    +--------------------------------------------+
| Projects           | NOTES PANEL                                |
|  ☑ Alpha           | draw_notes()                               |
|  ☑ Beta            |                                            |
| Billable           |                                            |
|  ☑ Yes             |                                            |
|  ☑ No              |                                            |
+--------------------+--------------------------------------------+
| SUMMARY BAR                                                     |
| Total | Billable | Non-billable | N entries | key hints         |
+-----------------------------------------------------------------+
```

### Visual Mapping -- Drill-In View

```
+--------------------+--------------------------------------------+
| FILTER SIDEBAR     | ENTRIES — Tuesday, 24.06.2026              |
| (same as above)    | draw_drill_in_table()                      |
|                    | Uses table_state                           |
|                    |                                            |
|                    | Columns:                                   |
|                    |   Start   5 chars                          |
|                    |   End     5 chars                          |
|                    |   Net     9 chars                          |
|                    |   $       1 char  (✓ green / ✗ red)        |
|                    |   Project 14 chars                         |
|                    |   Account 16 chars                         |
|                    |   Desc    remaining (Min 10)               |
|                    +--------------------------------------------+
|                    | NOTES PANEL                                |
+--------------------+--------------------------------------------+
| SUMMARY BAR (hints: "q:Quit  Esc:Back  ↑↓:Nav  e:Edit  a/w/d:Date") |
+----------------------------------------------------------------------+
```

### Event Loop

`run_loop()` uses a non-blocking poll pattern so file changes can be detected between keypresses:

```
loop {
    terminal.draw(...)                    // render current state
    event::poll(200ms)                    // wait for key or timeout
    if key ready: match key { ... }      // update App state
    if watch enabled:
        FileWatch::poll(path)             // check mtime with debounce
        if Changed: try_auto_reload()     // reuse App::reload() with guards
}
```

There is no async runtime and no background threads. When watch mode is off, the 200ms poll timeout adds negligible latency to key response. When watch is on, external file changes trigger reload without requiring the `e` key.

### File Watcher (`watcher.rs`)

`FileWatch` tracks the file's modification time and debounces rapid writes (~300ms) before emitting `WatchEvent::Changed`. `note_write()` is called after `save()` and successful `reload()` to suppress self-triggered reloads.

`App::try_auto_reload()` guards against reload while inline editing or when `dirty` is set (shows a messages-panel warning instead).

### Focus System

Three focusable panels when the messages panel is visible: `Panel::Filters`, `Panel::Entries`, and `Panel::Messages`. `Tab` / `Shift+Tab` cycles Filters → Entries → Messages → Filters. The focused panel gets a cyan border; unfocused panels get dark gray borders. When the message log is empty, Tab skips Messages.

Navigation keys (`Up`/`Down`/`j`/`k`) act on whichever panel has focus:
- **Filters**: moves `filter_cursor` through selectable items
- **Entries (collapsed)**: moves `collapsed_table_state` through display rows (day summaries + expanded entries)
- **Entries (drill-in)**: moves `table_state` through the single day's entries

### Key Binding Behavior by View

| Key | Collapsed view (Entries focus) | Drill-In view (Entries focus) | Filters focus |
|---|---|---|---|
| `q` | Quit | Quit | Quit |
| `Esc` | Quit | Back to collapsed | Quit |
| `Backspace` | -- | Back to collapsed | -- |
| `Space` | Toggle accordion expand/collapse | -- | Toggle filter |
| `Enter` | Drill into selected day | Edit selected entry | Toggle filter |
| `e` | Open file in `$EDITOR`, reload on exit | same | -- |
| `n` | Start creation flow (today as tentative date) | Start creation flow (current day) | -- |
| `x` | -- | Delete selected entry | -- |
| `s` | Save to disk | Save to disk | -- |
| `W` | Toggle file watch | Toggle file watch | Toggle file watch |
| `↑`/`↓`/`j`/`k` | Navigate display rows | Navigate entry rows | Navigate filters |

### Date Filter Hotkeys

`a`/`w`/`d` set the date filter directly regardless of focus or view. They call `recompute()` immediately.

- `a` = All (no date filtering)
- `w` = This week (Monday through Sunday of the current ISO week)
- `d` = Today only

### Editor Integration

The `e` key binding uses `src/editor.rs` to resolve and launch the external editor:

**`App::open_external_editor(terminal)`** — suspends the TUI, spawns the editor, restores the TUI, and reloads on success:

1. `ratatui::restore()` — returns the terminal to normal mode
2. `editor::spawn_editor(path, line)` — resolves `RTIME_EDITOR` → `VISUAL` → `EDITOR` → `vi`, parses the command with `shlex`, auto-appends `--wait` for known GUI editors, adds goto-line args when an entry is selected, and blocks until exit
3. `*terminal = ratatui::init()` — re-enters raw mode and alternate screen
4. `App::reload()` on success, or a messages-panel error on failure

**`App::reload()`** — re-reads the YAML file from disk and restores UI context:

1. Snapshots filters, view, expanded days, and selection via `snapshot_reload_context()`
2. Re-parses the file with `serde_saphyr` and refreshes tag/project metadata
3. Restores prior filter state; newly discovered tags/projects are enabled by default
4. Restores drill-in/collapsed view, expanded days, and selection where still valid
5. Calls `recompute()` to rebuild derived rows and summaries

### Inline Field Editing

Drill-in view supports in-place editing of individual `TimeEntry` fields without leaving the TUI. Pressing `n` from collapsed or drill-in view opens the same overlay machinery in **creation mode** (see below).

**Data flow (edit existing entry):**

```
Enter on drill-in row
        │
        v
start_edit() — builds EditWidget for first field
        │
        v
Edit overlay drawn at bottom of entries panel (height varies by widget)
        │
        v
User edits → Enter/Tab commits → EditField::apply() / apply_tags() → TimeEntry updated in memory
        │
        v
dirty = true, recompute()
        │
        v
s key → save_timesheet() → serde_saphyr::to_string() → fs::write()
```

**Key types:**

```rust
enum EditField {
    Date,  // creation flow only
    Start, End, Break, Billable, Project, Account, Description, Tags,
}

enum EditWidget {
    DateInput { input: Input },  // creation flow only (tui-input)
    Time { time: NaiveTime, segment: TimeSegment, digit_buf: String },
    BreakMinutes { minutes: u32, digit_buf: String },
    BillableToggle { billable: bool },
    ListSelect { items, cursor, custom: Option<Input>, list_state },  // project, account, description
    TagSelect { items, selected, tag_order, cursor, add_input: Option<Input>, list_state },
}

struct EditState {
    date: NaiveDate,
    entry_index: usize,   // index into file.days[date]
    field: EditField,
    widget: EditWidget,
    creating: bool,       // true = draft entry, not yet dirty
}
```

`EditWidget::for_field()` (in `state.rs`) picks the widget from the field type and current entry. List pickers use `App.all_projects`, `App.all_accounts`, `App.all_descriptions`, and tag checkboxes use `App.all_tags` (all derived from file data via `edit::collect_entry_metadata()`). Tags commit via `EditField::apply_tags()` without comma-splitting.

`FlatRow` carries `entry_index` so filtered drill-in rows map back to the correct `TimeEntry` in `file.days`, even when filters hide other entries.

### Entry Creation Flow

Pressing `n` calls `App::add_entry_and_start_edit(date)`:

1. Seeds a draft `TimeEntry` via `edit::last_entry_defaults()` — project, account, billable, and tags from the chronologically last entry in the file (or empty defaults with `billable: true` on a blank sheet). Start/end always default to `09:00`–`17:00`.
2. Inserts the draft into `file.days` without setting `dirty`.
3. Opens `EditState { creating: true, field: Date, … }`.

Field order during creation: **Date → Start → … → Tags**. `EditField::prev_in_creation_flow()` makes `Shift+Tab` from Start go back to Date instead of wrapping to Tags.

**Date field** (`EditField::Date`): handled as a special branch in `commit_edit_field()` because the date lives in the `BTreeMap` key, not in `TimeEntry`. On confirm:
- Parses `YYYY-MM-DD`; invalid input stays in edit mode with an error message.
- If the date changed, `move_draft_entry()` relocates the draft (creates the target day via `Entry::or_default()` if needed).
- Switches to `TableView::DrillIn(new_date)` and advances to the Start field.
- Warns if the new date is hidden by the active date filter.

**Finalisation:** `Tab` from Tags with `creating: true` sets `dirty = true` and closes edit mode. `Esc` during creation calls `cancel_edit()`, which removes the draft entry and deletes the day key if it became empty.

Save, external editor, and auto-reload are blocked while `app.edit.is_some()` (including during creation).

See [full-creation-flow.md](full-creation-flow.md) for the original design rationale.

**Persistence:** `model::save_timesheet()` serializes `TimesheetFile` via `serde_saphyr::to_string()`. All model types derive both `Serialize` and `Deserialize`.

**Dirty tracking:** `App::dirty` is set on any in-memory edit. The summary bar shows `*` when dirty. Quitting with `q` while dirty sets `quit_pending` and requires a second `q` to discard.

---

## Adding a New Feature -- Checklist

### Adding a new YAML field

1. Add the field to `TimeEntry` in `model.rs` with appropriate `#[serde(...)]` attributes
2. If it needs display in plain mode: update `plain.rs` `evaluate()`
3. If it needs display in TUI: add a column to `draw_table()` (update `widths` array), and include the field in `FlatRow`

### Adding a new filter

1. Add a variant to `FilterKind` enum in `state.rs`
2. Add state fields to `App` struct
3. Add items in `build_filter_items()`
4. Handle the new kind in `is_selectable_filter()` and `toggle_current_filter()`
5. Add the filter check in `matches_entry()`

### Adding a new panel

1. Add a variant to `Panel` enum
2. Update the `Tab`/`BackTab` focus cycling logic in `run_loop()`
3. Add a `draw_*()` function and wire it into `draw()` layout
4. Handle navigation keys for the new panel in the key match
