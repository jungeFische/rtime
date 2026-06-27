# rtime Usage Guide

rtime is a command-line tool that evaluates YAML-based time tracking files. It provides both an interactive terminal UI (TUI) and a plain text output mode.

## Installation

For team installs (pre-built binaries, private GitLab repos, and release publishing), see [installation.md](installation.md).

Quick options:

```bash
# Pre-built binary (recommended for team members)
curl -fsSL "https://gitlab.puzzle.ch/pitcde/theos-spielwiese/rtime/-/raw/main/scripts/install.sh" \
  | RTIME_GITLAB_PROJECT=pitcde/theos-spielwiese/rtime bash

# From source (developers)
cargo build --release
# Binary at target/release/rtime
```

## Quick Start

```bash
# Interactive TUI (default)
rtime examples/timesheet.yaml

# TUI with automatic reload when the file changes on disk
rtime --watch examples/timesheet.yaml

# Plain text output
rtime --plain examples/timesheet.yaml

# Help
rtime --help
```

### Empty timesheets

If the file has **no time entries** — an empty `{}`, notes only, or day keys with empty lists — rtime automatically seeds **today** with one default entry when it starts. The defaults match the `n` creation flow:

- Project and account blank on a fresh sheet; `billable: true`
- Start/end from the current time rounded to the nearest 15 minutes, plus an 8-hour span

The seed is **in memory only**. In the TUI the dirty indicator (`*`) appears until you save with `s`. With `--plain`, the seeded entry is included in that run's output; nothing is written to disk.

---

## YAML File Format

The timesheet file uses dates as top-level keys, each mapping to a list of time entries. An optional `notes` section can be added alongside the date keys.

### Time Entry Fields

| Field         | Type       | Required | Default | Description                          |
|---------------|------------|----------|---------|--------------------------------------|
| `project`     | string     | yes      | —       | Project name                         |
| `account`     | string     | yes      | —       | Billing/cost center code             |
| `start`       | string     | yes      | —       | Start time (`"HH:MM"`)              |
| `end`         | string     | yes      | —       | End time (`"HH:MM"`)                |
| `break`       | integer    | no       | `0`     | Break duration in minutes            |
| `billable`    | boolean    | no       | `true`  | Whether the entry is billable        |
| `description` | string     | no       | `""`    | Free-text description of the work    |
| `tags`        | list       | no       | `[]`    | Tags for categorization              |

### Notes Section

The `notes` key at the root level accepts a list of items. Each item can be either:

- A **plain string** for free-form notes
- A **todo object** with `text` and an optional `done` flag (defaults to `false`)

### Full Example

```yaml
---
2026-06-24:
  - project: "Projekt Alpha"
    account: "PRJ-2026-ALPHA"
    start: "08:00"
    end: "12:30"
    break: 30
    billable: true
    description: "API Refactoring"
    tags: [backend]
  - project: "Intern"
    account: "INT-ORGA"
    start: "13:00"
    end: "14:15"
    break: 0
    billable: false
    description: "Daily Standup"

2026-06-23:
  - project: "Projekt Alpha"
    account: "PRJ-2026-ALPHA"
    start: "09:00"
    end: "12:00"
    break: 0
    billable: true
    description: "Code Review"
    tags: [backend]

notes:
  - "Meeting rescheduled to next week"
  - text: "Send invoice to client A"
    done: false
  - text: "Plan Friday deployment"
    done: true
```

### Minimal Entry

Only `project`, `account`, `start`, and `end` are required. Everything else has sensible defaults:

```yaml
2026-06-24:
  - project: "Quick Task"
    account: "MISC"
    start: "09:00"
    end: "10:00"
```

This defaults to `break: 0`, `billable: true`, empty description, no tags.

### Validation

Overlapping time entries on the same day are treated as invalid. rtime uses half-open intervals `[start, end)`, so back-to-back entries that share a boundary minute are allowed — e.g. `09:00–12:00` followed by `12:00–13:00` is valid, but `09:00–12:00` and `11:00–13:00` is not.

In the **TUI**, overlapping entries are highlighted in red. A short summary appears in the summary bar; full overlap details (date and times for each pair) appear in the **messages panel**. Saving is not blocked — fix overlaps via inline editing or an external editor.

In **plain mode**, overlap warnings are printed to stderr and the process exits with code `1` when overlaps exist. The report is still printed to stdout.

---

## Plain Text Mode

```bash
rtime --plain examples/timesheet.yaml
```

Produces grouped output by date (chronologically sorted), with per-day and grand totals:

```
═══ Tuesday, 23.06.2026 ═══
  09:00 – 12:00  3h 00min  ✓ Projekt Alpha (PRJ-2026-ALPHA) [backend]
                             └─ Code Review
  ─────────────────────────────────────────
  Total: 3h 00min  (billable: 3h 00min | non-billable: 0h 00min)

═══ Wednesday, 24.06.2026 ═══
  08:00 – 12:30  4h 00min  ✓ Projekt Alpha (PRJ-2026-ALPHA) [backend]
                             └─ API Refactoring
  13:00 – 14:15  1h 15min  ✗ Intern (INT-ORGA)
                             └─ Daily Standup
  ─────────────────────────────────────────
  Total: 5h 15min  (billable: 4h 00min | non-billable: 1h 15min)

═══════════════════════════════════════════
Grand total: 8h 15min  (billable: 7h 00min | non-billable: 1h 15min)

📋 Notes
  • Meeting rescheduled to next week
  ☐ Send invoice to client A
  ☑ Plan Friday deployment
```

- `✓` = billable, `✗` = non-billable
- Tags shown in brackets after the account
- Net time = `end - start - break`
- Overlapping entries produce warnings on stderr and exit code `1` (see [Validation](#validation))

---

## Interactive TUI Mode

```bash
rtime examples/timesheet.yaml
```

Launches a full-screen terminal interface built around a single **accordion table** — day summary rows that expand inline to show individual entries.

```
 rtime 0.1.0
┌──────────────────┬──────────────────────────────────────────┐
│ Filters          │ Days                                     │
│                  │    Date       Entries  Total  Bill  ...  │
│ Date Range       │ ▶ Tue 24.06   3       7h45   6h30  ...  │
│  ◉ All           │   Mon 23.06   2       5h30   3h00  ...  │
│  ○ This week     │                                          │
│  ○ Today         │                                          │
│                  ├──────────────────────────────────────────┤
│ Tags             │ Notes                                    │
│  ☑ backend       │  • Meeting rescheduled                   │
│  ☑ frontend      │  ☐ Send invoice                          │
│                  │  ☑ Plan deployment                       │
├──────────────────┴──────────────────────────────────────────┤
│ Total: 13h15  │  Billable: 9h30  │  Non-billable: 3h45     │
└─────────────────────────────────────────────────────────────┘
```

All days start **collapsed** (one summary row per day). Press `Enter` or `Space` on a day row to expand or collapse its entries inline:

```
│ ▼ Tue 24.06   3       7h45   6h30  ...   │
│     08:00 – 12:30   4h00  ✓  Alpha  ...  │
│     13:00 – 14:15   1h15  ✗  Intern ...  │
│     14:30 – 17:00   2h30  ✓  Beta   ...  │
│ ▶ Mon 23.06   2       5h30   3h00  ...    │
```

Multiple days can be expanded at once. `▼` marks expanded days, `▶` marks collapsed ones. Use `e` to expand all days and `c` to collapse all.

### Panels

| Panel          | Description                                                         |
|----------------|---------------------------------------------------------------------|
| **Title**      | Top bar showing app name and version (`rtime 0.1.0`)                |
| **Filters**    | Left sidebar with date range, tags, projects, and billable filters  |
| **Days/Entries** | Accordion table — day summaries with inline expandable entry rows |
| **Notes**      | Read-only list of notes/todos (shown below entries if present)      |
| **Summary**    | Bottom bar with totals, validation indicator, and key binding hints |
| **Messages**   | Session log under Notes: overlap details, save/reload/errors; hidden when empty |

### Key Bindings

| Key                   | Entries panel                 | Filters panel  | Messages panel |
|-----------------------|-------------------------------|----------------|----------------|
| `q`                   | Quit                          | Quit           | Quit           |
| `Esc`                 | Quit                          | Quit           | Quit           |
| `Ctrl+C`              | Quit                          | Quit           | Quit           |
| `Tab` / `Shift+Tab`   | Focus: Filters ↔ Entries ↔ Messages (when visible) | same | same |
| `↑`/`↓` or `k`/`j`   | Navigate day and entry rows   | Navigate filters | Scroll messages |
| `Enter`               | Toggle expand/collapse on day row; edit on entry row | Toggle filter | — |
| `Space`               | Toggle expand/collapse on selected day | Toggle filter | — |
| `e`                   | Expand all days               | —              | —              |
| `c`                   | Collapse all days             | —              | —              |
| `E`                   | Open file in `$EDITOR`        | —              | —              |
| `n`                   | Add new entry (creation flow) | —              | —              |
| `x`                   | Delete selected entry         | —              | —              |
| `s`                   | Save to disk                  | —              | —              |
| `a`                   | Date filter: All              | same           | —              |
| `w`                   | Date filter: This week        | same           | —              |
| `d`                   | Date filter: Today            | same           | —              |
| `W`                   | Toggle file watch on/off      | same           | —              |
| `[` / `]` or `PgUp`/`PgDn` | —                        | —              | Scroll messages |

### Summary bar

The summary bar (always one row) shows:

- `*` when there are unsaved in-memory edits
- `W●` when file watch mode is active
- Filtered totals (total, billable, non-billable) and entry count
- **Validation indicator** when overlapping entries exist — persistent while overlaps remain, independent of other messages
- Context-specific key binding hints

### Messages panel

The messages panel appears below Notes when there are overlap validation details or session messages. **Session messages** (cyan/yellow/red) log save/reload confirmations, edit errors, and similar events — newest at the top. **Overlap details** (yellow) are listed below; scroll down to see them. Each message is numbered (`1 │ …`); wrapped continuation lines use `│` without a number. The panel title shows the visible line range when scrolling (e.g. `4-6/12`). Three lines are visible at a time. Press `Tab` until the panel border turns cyan, then scroll with `↑`/`↓` or `[`/`]`. New session messages reset the view to the top.

### Filters

All filters are **live** — the entries table and summary bar update immediately when any filter changes.

- **Tags** (checkboxes): Toggle individual tags. Only entries with at least one active tag are shown. Entries without tags are always shown.
- **Projects** (checkboxes): Toggle individual projects.
- **Billable** (checkboxes): Toggle visibility of billable / non-billable entries independently.

Filters are auto-populated from the data — every unique tag and project found in the YAML file gets its own checkbox, enabled by default.

### Editing

There are two ways to edit the timesheet from the TUI:

#### Adding a new entry (creation flow)

Press `n` with focus on the Entries panel. This opens a guided, field-by-field **creation flow** that reuses the same edit overlay as inline editing.

- If a day row is selected, that day's date is pre-filled (editable).
- Otherwise, today's date is pre-filled.

The flow walks through nine fields in order: **Date → Start → End → Break → Billable → Project → Account → Description → Tags**.

**Default values** for a new entry:

| Field | Default |
|-------|---------|
| Date | Today, or the selected day if a day row is highlighted |
| Start / End | Current time rounded to the nearest 15 minutes, plus 8 hours |
| Break | `0` |
| Project, account, billable, tags | Copied from the chronologically last entry in the file |
| Description | Empty |

On an empty timesheet, project and account start blank and billable defaults to `true`.

**Draft semantics** — the entry is not committed until you finish the flow:

- In-memory changes during creation do **not** set the dirty flag (`*`) until you complete the last step.
- `Esc` **discards** the draft entry. If the draft was the only entry on a newly created day, that day is removed from the model.
- `Tab` / `Shift+Tab` — commit the current field and move to the next / previous field. During creation, `Shift+Tab` from **Start** goes back to **Date** (instead of wrapping to Tags).
- `Enter` — commit the current field and stay on it.
- On the **Tags** field, `Tab` **finishes** the entry and marks the timesheet dirty.

**Date field** — type a date in `YYYY-MM-DD` format, then press `Tab` or `Enter` to confirm. Confirming a date that is not yet in the YAML creates that day automatically, expands it in the accordion, and selects the new entry. If the chosen date is hidden by the active date filter (`This week` or `Today`), a warning appears in the messages panel — press `a` to show all dates.

Save (`s`), external editor (`E`), and file-watcher reload are blocked while the creation overlay is open.

#### Inline field editing

1. Expand a day with `Enter` or `Space` (or use `e` to expand all days)
2. Select an entry row and press `Enter` to edit its fields
3. A field-specific overlay appears at the bottom of the entries panel
4. Edit the value, then:
   - `Enter` — save the field and exit edit mode
   - `Tab` / `Shift+Tab` — save and move to the next / previous field
   - `Esc` — cancel without saving (in project/tag sub-modes, returns to the list first)

Editable fields when editing an existing entry: start, end, break, billable, project, account, description, tags. (The date field is only available during creation.)

Field-specific controls:

| Field | Widget | Keys |
|-------|--------|------|
| Date (creation only) | Text input (`YYYY-MM-DD`) | Type date, `Tab`/`Enter` confirm |
| Start / End | Time stepper (`[HH]:MM`) | `←`/`→` switch hour/minute, `↑`/`↓` adjust (+5 min; Shift: +1 min), `0-9` type digits |
| Break | Minute stepper | `↑`/`↓` adjust (+5 min; Shift: +1 min), `0-9` type digits |
| Billable | Yes/No toggle | `Space` or arrow keys toggle |
| Project / Account / Description | Scrollable list of known values | `↑`/`↓` select, `a` add a new/custom value, `Enter` save |
| Tags | Checkbox multi-select | `↑`/`↓` navigate, `Space` toggle, `a` add new tag, `Enter` save |

The summary bar shows context-specific key hints while editing. During creation, the overlay title reads **Creating Entry** and the Esc hint reads **Discard & cancel**; on the Tags field, Tab is labeled **Finish & save**.

Additional entry keys:

- `n` — start the creation flow for a new entry
- `x` — delete the selected entry
- `s` — write changes to disk

A `*` in the summary bar indicates unsaved changes. Pressing `q` with unsaved changes requires a second `q` to confirm quitting without saving.

#### File watcher

Use `--watch` (or `-w`) at startup, or press `W` during the session, to enable automatic reload when the YAML file changes on disk. This is useful when editing the file in an external editor without suspending the TUI via `E`.

When watch mode is active, a `W●` indicator appears in the summary bar.

- Changes are detected via file modification time, with a short debounce to handle multi-step editor saves.
- If you have unsaved in-memory edits (`*`), external changes are not applied automatically — a warning appears in the messages panel instead.
- Saving with `s` does not trigger a spurious reload.
- Inline field editing is not interrupted; reload is deferred until edit mode ends.

#### External editor

Press `E` (with focus on the entries panel) to open the YAML file in your editor. The TUI suspends while the editor is open. When the editor exits, `rtime` re-reads and re-parses the file, refreshes derived data, and restores your view, filters, and selection where possible.

Editor resolution order:

1. `RTIME_EDITOR` — rtime-specific override
2. `VISUAL`
3. `EDITOR`
4. `vi` (fallback)

The editor command is parsed like a shell command, so flags work directly:

```sh
export EDITOR="code --wait"
export RTIME_EDITOR="cursor --wait"
export EDITOR=nvim
```

For GUI editors (`code`, `cursor`, `codium`, `subl`), rtime automatically appends `--wait` when it is not already present.

When a day or entry is selected, rtime opens the file at that location:

| Editor | Jump argument |
|--------|---------------|
| VS Code / Cursor | `file:line:1` via `--goto` |
| vim / nvim | `+line` |
| emacs | `+line:1` |
| Sublime Text | `file:line` |

Errors (editor not found, non-zero exit, invalid YAML on reload) appear in the messages panel.

##### VS Code (macOS)

1. Install the VS Code CLI: **Cmd+Shift+P** → **Shell Command: Install 'code' command in PATH**.
2. Set `$EDITOR` in your shell config (e.g. `~/.zshrc`):

   ```sh
   export EDITOR="code --wait"
   ```

`--wait` blocks until you close the editor tab. rtime adds it automatically if you omit it (`export EDITOR=code`).

On macOS, rtime also adds `--new-window`, launches the editor through the shell, and brings VS Code to the foreground with `open -a`. If VS Code still opens in the background, check whether **Secure Keyboard Entry** is enabled in your terminal (Terminal → Secure Keyboard Entry, or the equivalent in iTerm/Cursor) and turn it off.

##### Cursor

```sh
export EDITOR="cursor --wait"
```

Or use `RTIME_EDITOR` if you want a different global `$EDITOR`.

##### Terminal editors

```sh
export EDITOR=nvim
```

---

## Project Structure

```
src/
├── main.rs       # CLI argument parsing (clap), dispatches to plain or TUI
├── edit.rs       # Edit widgets, metadata helpers, last-entry defaults
├── editor.rs     # External editor resolution, launch, and goto-line helpers
├── model.rs      # Data types: TimeEntry, Note, TimesheetFile, format_hm()
├── plain.rs      # Plain text rendering (evaluate + print_notes)
├── tui/
│   ├── mod.rs    # Entry point, App::new
│   ├── state.rs  # App state, filters, editing, persistence
│   ├── input.rs  # Event loop and key handling
│   └── draw.rs   # Rendering
└── watcher.rs    # File mtime polling for auto-reload in watch mode
```

## Dependencies

| Crate          | Purpose                                    |
|----------------|--------------------------------------------|
| `serde`        | Serialization/deserialization derive macros |
| `serde-saphyr` | YAML parsing (safe, pure-Rust)             |
| `chrono`       | Date/time parsing and arithmetic           |
| `clap`         | CLI argument parsing                       |
| `ratatui`      | Terminal UI framework (crossterm backend)   |
| `tui-input`    | Text input widget for inline field editing  |
