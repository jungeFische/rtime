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

# Force a color theme (default: auto)
rtime --theme light examples/timesheet.yaml

# Help
rtime --help
```

### Empty timesheets

If the file has **no time entries** — an empty `{}`, notes only, or day keys with empty lists — rtime automatically seeds **today** with one default entry when it starts. The defaults match the `n` creation flow:

- Project and account blank on a fresh sheet; `billable: true`
- Start/end from the current time rounded to the nearest 15 minutes, plus 15 minutes

The seed is written to disk automatically when the TUI starts (write-through save). With `--plain`, the seeded entry is included in that run's output only.

---

## YAML File Format

The timesheet file uses dates as top-level keys, each mapping to a list of time entries. An optional `notes` section can be added alongside the date keys.

Entries within a day are stored in ascending start-time order (`HH:MM`). rtime normalizes order on load and save.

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
| **Days/Entries** | Accordion table — day summaries with inline expandable entry rows (newest-first by default; press `o` to toggle) |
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
| `o`                   | Toggle sort order (newest/oldest first) | same | —              |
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

Changes are saved to disk automatically when you save an entry, delete, toggle live tracking, or edit notes. The `s` key still flushes manually; `!` in the summary bar means the last save failed.

#### Entry form (create and edit)

Press `n` to create a new entry or `Enter` on an entry row to edit. Both open the **entry form** below the days table — all fields visible at once.

**New entry (`n`):**

- Clones project, account, billable, description, and tags from the selected entry, or the last entry of that day, or the last entry in the file.
- Start time is set to now (rounded to 15 minutes); end defaults to start + 15 minutes.
- Form opens with focus on **Project** so you can type the new project immediately.
- Open fields with `Enter`; save with `Ctrl+S`.

**Edit existing entry (`Enter` on a row):**

- Opens the form with a snapshot of the entry; nothing is written until you save.
- **Date** is editable — move an entry to another day by changing the date and saving.

**Form keys:**

| Key | Action |
|-----|--------|
| `↑` / `↓` / `Tab` / `Shift+Tab` | Move between fields |
| Field-specific keys | Same as before (time stepper, list pickers, tag toggles) |
| `Ctrl+S` | Save entry and write to disk |
| `Enter` | Open/accept focused field interaction (Tags opens popup picker) |
| `Esc` | Discard (creation: remove draft; edit: restore original). Press `Esc` twice if modified. |

**Quick actions:**

| Key | Action |
|-----|--------|
| `n` | New entry (form on Project) |
| `p` | Switch project: end live entry, start new live entry, form on Project |
| `x` | Delete selected entry (saved immediately) |
| `u` | Undo last delete |
| `L` | Toggle live tracking on selected entry |

Tags appear in the Description column as `[tag1,tag2]` and in the form's Tags field.

File-watcher reload is deferred while the form is open. External editor (`E`) is always available.

#### File watcher

Use `--watch` (or `-w`) at startup, or press `W` during the session, to enable automatic reload when the YAML file changes on disk. This is useful when editing the file in an external editor without suspending the TUI via `E`.

When watch mode is active, a `W●` indicator appears in the summary bar.

- Changes are detected via file modification time, with a short debounce to handle multi-step editor saves.
- Reload is deferred while the entry form is open.
- If the file changes externally while a reload is deferred, the next in-app save wins: the external change is overwritten and a warning appears in the messages panel.
- Saving does not trigger a spurious reload.

#### Color theme

The TUI ships three themes, chosen with `--theme` or the `RTIME_THEME` environment
variable (the flag wins):

| Theme | Behavior |
|-------|----------|
| `auto` (default) | Draws with the terminal's own default foreground and the ANSI palette, and uses reverse video for the title and summary bars. Readable on light and dark terminals without being told which is which. |
| `dark` | Black title and summary bars, white body text. |
| `light` | Light gray title and summary bars. |

The three differ only in those two bars — the one place rtime paints a background of
its own. Everything else, including the selected row, is drawn so that it works on
any background.

```sh
rtime --theme light timesheet.yaml
export RTIME_THEME=dark
```

`auto` deliberately inherits your terminal's color scheme rather than overriding it,
so rtime follows along when you switch terminal profiles. Pick `dark` or `light`
explicitly if your terminal uses an unusual palette and the automatic result reads
poorly. An unrecognized `RTIME_THEME` value prints a warning and falls back to
`auto`; an unrecognized `--theme` value is an error.

Plain text mode (`--plain`) emits no color and ignores the theme.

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
