# rtime Usage Guide

rtime is a command-line tool that evaluates YAML-based time tracking files. It provides both an interactive terminal UI (TUI) and a plain text output mode.

## Installation

```bash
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

---

## Interactive TUI Mode

```bash
rtime examples/timesheet.yaml
```

Launches a full-screen terminal interface. The default view is a **collapsed day-summary table**.

### Table View Modes

The Entries Table has three modes:

**1. Collapsed (default)** — one row per day showing summary info:

```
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

**2. Accordion** — press `Space` on a day to expand/collapse its entries inline:

```
│ ▼ Tue 24.06   3       7h45   6h30  ...   │
│     08:00 – 12:30   4h00  ✓  Alpha  ...  │
│     13:00 – 14:15   1h15  ✗  Intern ...  │
│     14:30 – 17:00   2h30  ✓  Beta   ...  │
│ ▶ Mon 23.06   2       5h30   3h00  ...    │
```

Multiple days can be expanded simultaneously. `▼` marks expanded days, `▶` marks collapsed ones.

**3. Drill-In** — press `Enter` on a day to see its full entries in a dedicated view:

```
│ Entries — Tuesday, 24.06.2026             │
│ Start  End    Net      $  Project   ...   │
│ 08:00  12:30  4h 00min ✓  Alpha    ...   │
│ 13:00  14:15  1h 15min ✗  Intern   ...   │
│ 14:30  17:00  2h 30min ✓  Beta     ...   │
```

Press `Esc` or `Backspace` to return to the collapsed view.

### Panels

| Panel          | Description                                                         |
|----------------|---------------------------------------------------------------------|
| **Filters**    | Left sidebar with date range, tags, projects, and billable filters  |
| **Days/Entries** | Collapsed day summaries, accordion-expandable, or drill-in detail |
| **Notes**      | Read-only list of notes/todos (shown below entries if present)      |
| **Summary**    | Bottom bar with totals and key binding hints                        |

### Key Bindings

| Key                   | Collapsed / Accordion         | Drill-In              | Filters panel  |
|-----------------------|-------------------------------|-----------------------|----------------|
| `q`                   | Quit                          | Quit                  | Quit           |
| `Esc`                 | Quit                          | Back to collapsed     | Quit           |
| `Backspace`           | —                             | Back to collapsed     | —              |
| `Ctrl+C`              | Quit                          | Quit                  | Quit           |
| `Tab` / `Shift+Tab`   | Focus: Filters <-> Entries    | Focus: Filters <-> Entries | same      |
| `↑`/`↓` or `k`/`j`   | Navigate day rows             | Navigate entry rows   | Navigate filters |
| `Space`               | Expand/collapse selected day  | —                     | Toggle filter  |
| `Enter`               | Drill into selected day       | Edit selected entry   | Toggle filter  |
| `e`                   | Open file in `$EDITOR`        | Open file in `$EDITOR`| —              |
| `n`                   | —                             | Add new entry         | —              |
| `x`                   | —                             | Delete selected entry | —              |
| `s`                   | Save to disk                  | Save to disk          | —              |
| `a`                   | Date filter: All              | Date filter: All      | same           |
| `w`                   | Date filter: This week        | Date filter: This week| same           |
| `d`                   | Date filter: Today            | Date filter: Today    | same           |
| `W`                   | Toggle file watch on/off      | Toggle file watch on/off | same        |

### Filters

All filters are **live** — the entries table and summary bar update immediately when any filter changes.

- **Date Range** (radio): Show all dates, only the current week (Mon-Sun), or only today.
- **Tags** (checkboxes): Toggle individual tags. Only entries with at least one active tag are shown. Entries without tags are always shown.
- **Projects** (checkboxes): Toggle individual projects.
- **Billable** (checkboxes): Toggle visibility of billable / non-billable entries independently.

Filters are auto-populated from the data — every unique tag and project found in the YAML file gets its own checkbox, enabled by default.

### Editing

There are two ways to edit the timesheet from the TUI:

#### Inline field editing (drill-in view)

1. Drill into a day with `Enter`
2. Select an entry row and press `Enter` again to edit its fields
3. A field-specific overlay appears at the bottom of the entries panel
4. Edit the value, then:
   - `Enter` — save the field and exit edit mode
   - `Tab` / `Shift+Tab` — save and move to the next / previous field
   - `Esc` — cancel without saving (in project/tag sub-modes, returns to the list first)

Editable fields: start, end, break, billable, project, account, description, tags.

Field-specific controls:

| Field | Widget | Keys |
|-------|--------|------|
| Start / End | Time stepper (`[HH]:MM`) | `←`/`→` switch hour/minute, `↑`/`↓` adjust (+5 min; Shift: +1 min), `0-9` type digits |
| Break | Minute stepper | `↑`/`↓` adjust (+5 min; Shift: +1 min), `0-9` type digits |
| Billable | Yes/No toggle | `Space` or arrow keys toggle |
| Project / Account / Description | Scrollable list of known values | `↑`/`↓` select, `a` add a new/custom value, `Enter` save |
| Tags | Checkbox multi-select | `↑`/`↓` navigate, `Space` toggle, `a` add new tag, `Enter` save |

The summary bar shows context-specific key hints while editing.

Additional drill-in keys:

- `n` — add a new blank entry to the current day
- `x` — delete the selected entry
- `s` — write changes to disk

A `*` in the summary bar indicates unsaved changes. Pressing `q` with unsaved changes requires a second `q` to confirm quitting without saving.

#### File watcher

Use `--watch` (or `-w`) at startup, or press `W` during the session, to enable automatic reload when the YAML file changes on disk. This is useful when editing the file in an external editor without suspending the TUI via `e`.

When watch mode is active, a `W●` indicator appears in the summary bar.

- Changes are detected via file modification time, with a short debounce to handle multi-step editor saves.
- If you have unsaved in-memory edits (`*`), external changes are not applied automatically — a status warning is shown instead.
- Saving with `s` does not trigger a spurious reload.
- Inline field editing is not interrupted; reload is deferred until edit mode ends.

#### External editor

Press `e` (with focus on the entries panel) to open the YAML file in your editor. The TUI suspends while the editor is open. When the editor exits, `rtime` re-reads and re-parses the file, refreshes derived data, and restores your view, filters, and selection where possible.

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

Errors (editor not found, non-zero exit, invalid YAML on reload) appear in the status bar.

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
├── main.rs    # CLI argument parsing (clap), dispatches to plain or TUI
├── editor.rs  # External editor resolution, launch, and goto-line helpers
├── model.rs   # Data types: TimeEntry, Note, TimesheetFile, format_hm()
├── plain.rs   # Plain text rendering (evaluate + print_notes)
├── tui.rs     # Interactive TUI (ratatui): app state, rendering, event loop
└── watcher.rs # File mtime polling for auto-reload in watch mode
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
