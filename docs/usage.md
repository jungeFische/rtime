# rtime Usage Guide

rtime is a command-line tool that evaluates YAML-based time tracking files. It provides both an interactive terminal UI (TUI) and a plain text output mode.

## Installation

For all install options (pre-built binaries, cargo, building from source), see [installation.md](installation.md).

Quick options:

```bash
# Pre-built binary (recommended)
curl -fsSL "https://raw.githubusercontent.com/jungeFische/rtime/main/scripts/install.sh" | bash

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

If the file has **no time entries** — an empty `{}` or day keys with empty lists — rtime automatically seeds **today** with one default entry when it starts. The defaults match the `n` creation flow:

- Project and account blank on a fresh sheet; `billable: true`
- Start/end from the current time rounded to the nearest 15 minutes, plus 15 minutes

The seed is written to disk automatically when the TUI starts (write-through save). With `--plain`, the seeded entry is included in that run's output only.

---

## YAML File Format

The timesheet file uses dates as top-level keys, each mapping to a list of time entries.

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

Produces grouped output by date (chronologically sorted), with per-day and grand totals. For the example file it starts like this:

```
═══ Wednesday, 31.12.2025 ═══
  09:00 – 12:00  3h 00min  ✓ Projekt Alpha (PRJ-ALPHA) [backend]
                             └─ Jahresabschluss Deployment
  ─────────────────────────────────────────
  Total: 3h 00min  (billable: 3h 00min | non-billable: 0h 00min)

═══ Friday, 02.01.2026 ═══
  09:00 – 11:30  2h 30min  ✓ Projekt Alpha (PRJ-ALPHA) [support]
                             └─ Monitoring nach Release
  13:00 – 14:00  1h 00min  ✗ Intern (INT-ORGA) [meeting]
                             └─ Jahresplanung
  ─────────────────────────────────────────
  Total: 3h 30min  (billable: 2h 30min | non-billable: 1h 00min)

…

═══════════════════════════════════════════
Grand total: 87h 15min  (billable: 69h 15min | non-billable: 18h 00min)
```

- `✓` = billable, `✗` = non-billable
- Tags shown in brackets after the account
- A blank project or account prints as `(no project)` / `(no account)`, as in the TUI filters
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
│ Filters          │ Days ↓ ▐Sep 2026 · billable · 23 hidden▌ │
│                  │    Date       Entries  Total  Bill  ...  │
│ Date Range       │ ▶ Wed 30.09   1       3h00   3h00  ...   │
│  ○ All           │   Fri 25.09   1       2h00   2h00  ...   │
│  ◉ Sep 2026      │   Tue 22.09   2       6h00   6h00  ...   │
│  ○ KW 41 (05.10.)│   Thu 17.09   2       1h30   1h30  ...   │
│  ○ Today         │   Mon 14.09   2       8h00   8h00  ...   │
│                  │   ...                                    │
│ Billable         │                                          │
│  ○ All           │                                          │
│  ◉ Billable      │                                          │
│  ○ Non-billable  │                                          │
│                  │                                          │
│ Accounts         │                                          │
│  ☑ ACME-WARTUNGS…│                                          │
│  ☑ INT-HR        │                                          │
│  …               │                                          │
├──────────────────┴──────────────────────────────────────────┤
│ FILTERED (R: reset)  Total: 38h30  │  Billable: 38h30       │
└─────────────────────────────────────────────────────────────┘
```

Here the view is narrowed to September 2026 and billable time only; the magenta badge in the table title and `FILTERED` in the summary bar say so, and `R` clears every filter at once (see [Filters](#filters)).

All days start **collapsed** (one summary row per day). Press `Enter` or `Space` on a day row to expand or collapse its entries inline:

```
│ ▼ Tue 01.09   3       6h30   4h00  ...   │
│     08:00 – 12:00   4h00  ✓  Alpha  ...  │
│     13:00 – 15:00   2h00  ✗  Alpha  ...  │
│     15:00 – 15:30   0h30  ✗  Intern ...  │
│ ▶ Fri 28.08   2       2h30   2h00  ...   │
```

Multiple days can be expanded at once. `▼` marks expanded days, `▶` marks collapsed ones. Use `e` to expand all days and `c` to collapse all.

### Panels

| Panel          | Description                                                         |
|----------------|---------------------------------------------------------------------|
| **Title**      | Top bar showing app name and version (`rtime 0.1.0`)                |
| **Filters**    | Left sidebar with date range, billable, account, project, and tag filters; scrolls with the cursor |
| **Days/Entries** | Accordion table — day summaries with inline expandable entry rows (newest-first by default; press `o` to toggle). `g` switches to the **account view** |
| **Summary**    | Bottom bar with totals, validation indicator, and key binding hints (`?` shows all keys) |
| **Messages**   | Session log below the days table: overlap details, save/reload/errors; hidden when empty |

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
| `i`                   | Only the selected entry's account (again: all) | Only this account/project/tag (again: all) | — |
| `g`                   | Toggle days ↔ account view    | same           | —              |
| `←` / `→`             | —                             | Previous/next month or week (on that radio) | — |
| `e`                   | Expand all days               | —              | —              |
| `c`                   | Collapse all days             | —              | —              |
| `E`                   | Open file in `$EDITOR`        | —              | —              |
| `n`                   | Add new entry (creation flow) | —              | —              |
| `x`                   | Delete selected entry         | —              | —              |
| `s`                   | Save now                      | —              | —              |
| `a`                   | Date filter: All              | same           | —              |
| `m`                   | Date filter: current month    | same           | —              |
| `w`                   | Date filter: current week     | same           | —              |
| `d`                   | Date filter: Today            | same           | —              |
| `<` / `>`             | Previous/next month or week (from All/Today: month) | same | — |
| `b`                   | Billable filter: all → billable → non-billable | same | — |
| `R`                   | Reset all filters             | same           | —              |
| `?`                   | Show all key bindings (any key closes) | same | same |
| `W`                   | Toggle file watch on/off      | same           | —              |
| `o`                   | Toggle sort order (newest/oldest first) | same | —              |
| `[` / `]` or `PgUp`/`PgDn` | —                        | —              | Scroll messages |

### Summary bar

The summary bar (always one row) shows:

- `*` when there are unsaved in-memory edits
- `W●` when file watch mode is active
- `FILTERED (R: reset)` (magenta) when any filter hides entries — the totals then cover only the visible entries
- Filtered totals (total, billable, non-billable) and entry count
- **Validation indicator** when overlapping entries exist — persistent while overlaps remain, independent of other messages
- Context-specific key binding hints; `?` opens an overlay with every key

### Messages panel

The messages panel appears below the days table when there are overlap validation details or session messages. **Session messages** (cyan/yellow/red) log save/reload confirmations, edit errors, and similar events — newest at the top. **Overlap details** (yellow) are listed below; scroll down to see them. Each message is numbered (`1 │ …`); wrapped continuation lines use `│` without a number. The panel title shows the visible line range when scrolling (e.g. `4-6/12`). Three lines are visible at a time. Press `Tab` until the panel border turns cyan, then scroll with `↑`/`↓` or `[`/`]`. New session messages reset the view to the top.

### Filters

All filters are **live** and **combine** — an entry is shown only if it passes every section. The entries table and summary bar update immediately when any filter changes.

The sidebar sections, top to bottom:

- **Date Range** (radios): All, a **month**, a **week** (ISO calendar week, Monday–Sunday, labelled `KW 37 (07.09.)`), or Today. `m` / `w` jump to the current month / week; `<` / `>` (or `←` / `→` on the radio) step to the previous / next one.
- **Billable** (radios): All, Billable, or Non-billable; `b` cycles through them.
- **Accounts** (checkboxes): Toggle individual accounts.
- **Projects** (checkboxes): Toggle individual projects.
- **Tags** (checkboxes): Toggle individual tags. An entry with tags is shown if at least one of its tags is active.

Account, project, and tag sections are auto-populated from the data — every unique value found in the YAML file gets its own checkbox, enabled by default. Entries that have no account, no project, or no tags are covered by an extra **`(no account)`** / **`(no project)`** / **`(no tags)`** checkbox, which appears only when such entries exist.

Press `i` on a value to show **only** that value — this also switches off the `(no …)` checkbox, so the totals really cover just that account. Press `i` again to re-enable the whole section. `R` resets every filter at once.

**Filtered views are marked in magenta** so you never mistake a partial view for the whole file:

- The table title shows a badge listing every active restriction and how many entries are hidden, e.g. `Sep 2026 · billable · ACME · 12 hidden`.
- The summary bar shows `FILTERED (R: reset)` before the totals.
- If nothing matches, the table says so (`No entries match: …`) instead of staying empty.
- If an entry you just saved is hidden by the filters, a warning in the messages panel names them.
- Sidebar sections that hide entries get a magenta heading with a count, e.g. `Accounts 1/5`.

`i` also works in the days table: on an entry row it shows only that entry's account, without a trip to the sidebar.

### Account view

Press `g` to replace the days table with one row per account: number of entries, total, billable, and non-billable time, and the projects booked on it. The view uses the same filters as the days table, so with a month selected it is that month's billing overview. Entries without an account are listed last as `(no account)`.

| Key | Account view |
|-----|--------------|
| `↑`/`↓` or `k`/`j` | Select an account |
| `Enter` | Show that account's entries in the days table (keeps date and billable filters) |
| `i` | Only this account (again: all) |
| `g` | Back to the days table |

Keys that act on a selected day or entry (`x`, `n`, `p`, `L`, `e`, `c`, `Space`) do nothing in the account view, because that selection is not on screen.

#### Example: billing a month

1. `m` — current month; `<` to go back to the month you are billing.
2. `b` — billable only.
3. `g` — the account view lists the billable time of every account for that month.
4. `Enter` on an account to see its entries; `g` back to the overview.

#### Try it: `examples/timesheet.yaml`

[`examples/timesheet.yaml`](../examples/timesheet.yaml) is built to exercise every filter. It is stored in rtime's own save format, so working in it only changes the file when you actually edit entries — still, copy it first if you want to experiment freely:

```bash
cp examples/timesheet.yaml /tmp/timesheet.yaml && rtime /tmp/timesheet.yaml
```

Some entries deliberately lack an account or a project (their descriptions say so), to show how filters treat them. For the YAML format itself, see the [Full Example](#full-example).

| What it contains | What to try |
|------------------|-------------|
| Aug, Sep, Oct 2026 plus 31.12.2025 / 02.01.2026 | `m`, then `<` / `>` through the months and across the year boundary |
| ISO week 1 of 2026 spans 29.12.2025–04.01.2026; KW 40 spans 30.09.–01.10. | `w`, then `<` / `>`: a week can cross a month or a year, a month cannot |
| Sun 13.09. and Mon 14.09. | the week ends on Sunday: KW 37 shows the 13th, KW 38 starts with the 14th |
| Entries on 10.10.2026 and in the week of 05.10. | `d` and `w` show something when run on that day |
| Billable and non-billable time, also within one account (PRJ-ALPHA, 01.09.) | `b` to cycle; compare the summary bar |
| A billable entry with neither account nor project (07.09.), one with a project but no account, one with an account but no project (17.09.), entries without tags | the `(no account)` / `(no project)` / `(no tags)` checkboxes; `i` on an account drops them from the total |
| Five accounts, five projects, six tags, one long account name | the sidebar scrolls with the cursor; `Accounts 1/6` style counts |

Expected numbers for **September 2026** (`m`, then `<` until `Sep 2026`):

- All entries: total 48h 30min, billable 38h 30min, non-billable 10h 00min.
- With `b` (billable only), the account view (`g`) shows ACME-WARTUNGSVERTRAG-2026 6h 30min, PRJ-ALPHA 18h 30min, PRJ-BETA 12h 00min, and 1h 30min under `(no account)`.
- `i` on PRJ-ALPHA: the summary bar shows 18h 30min billable — the two entries without an account are no longer counted.

### Editing

Changes are saved to disk automatically when you save an entry, delete, or toggle live tracking; while an entry is tracked, the file is saved once a minute. The `s` key saves right away (useful to update the end of the tracked entry).

rtime never overwrites a change someone else made to the file (an editor, a sync client, one of the desktop apps). Before every save it checks that the file still holds what rtime last read or wrote. If not, the save is refused, the file is reloaded, and a message asks you to make your change again; an open entry form keeps what you typed, so `Ctrl+S` saves it into the reloaded file. This works with and without the file watcher.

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
| `Esc` in an open picker | Close it without taking the choice made in it (Project, Account, Description, Tags) |
| `Esc` | Discard (creation: remove draft; edit: restore original). Press `Esc` twice if modified. |

**Quick actions:**

| Key | Action |
|-----|--------|
| `n` | New entry (form on Project) |
| `p` | Switch project: end live entry, start new live entry with empty project and description, form on Project |
| `x` | Delete selected entry (saved immediately) |
| `u` | Undo last delete |
| `L` | Toggle live tracking on selected entry. Today's newest entry continues once it has started; any other entry is tracked as a copy for today starting now, so past entries keep their times |

Tags appear in the Description column as `[tag1,tag2]` and in the form's Tags field.

#### Description: search and favorites

The Description field is a text input with suggestions. Press `Enter`, or just start typing.

```
┌ Description — INT-ORGA ────────────────────────────────┐
│▶ Sprint Review                                         │
│  ★ Daily                                     01.09.  1×│
│  ★ Weekly                                    28.08.  1×│
│    Sprint Review                             05.10.  1×│
│    Zeiterfassung geprüft                     30.09.  1×│
│Type:Search  ↑↓:Select  →:Edit  Enter:Accept  Esc:Cancel│
└────────────────────────────────────────────────────────┘
```

| Key | Description picker |
|-----|--------------------|
| typing | Search. Case is ignored and words may come in any order: `4711 ticket` finds "Ticket 4711 analysiert" |
| `Enter` | Take the highlighted line. Right after typing that is the input line, so `Enter` keeps exactly what you typed |
| `↓` / `↑` | Highlight a suggestion (`↑` from the first one returns to the input line) |
| `→` | Copy the highlighted suggestion into the input line to edit it, e.g. "Datenmigration" → "Datenmigration Teil 3" |
| `Backspace` | On the pre-filled description: clear it |
| `Esc` | Close without changing the description |

The current description is pre-filled and selected: the first character you type replaces it; `←` / `→` keep it for editing.

Which suggestions appear:

- **Without typing:** favorites for the entry's account (★), then the 10 descriptions most recently used on that account. Descriptions from other accounts are left out, unless the account has none at all yet.
- **While typing:** every description ever used, on any account. Those from another account show its name.
- Each suggestion shows the date of its last use and how often it was used.
- Descriptions that differ only in case or surrounding spaces count as one; the most recent spelling wins. Descriptions are trimmed when you take them.

Old one-off descriptions drop out of the list without typing, but stay findable by search; nothing is removed from the timesheet.

##### Favorites

Favorites come from an optional configuration file. rtime only reads it, so edit it with any editor; changes apply the next time you move to the Description field, without a restart.

```yaml
# ~/.config/rtime/config.yaml
favorites:
  INT-ORGA:
    - Daily
    - Weekly
    - Retro
  PRJ-ALPHA:
    - Datenmigration
    - Code Review
  "ACME-*":             # every account starting with ACME-
    - Rufbereitschaft
    - Patch eingespielt
  "*":                  # every account
    - Dokumentation
```

- Keys are account names. A key ending in `*` matches every account that starts with the rest of the key, which keeps favorites working when a yearly account is renamed (`ACME-WARTUNGSVERTRAG-2026` → `-2027`). Quote such keys.
- When several keys match, the exact key comes first, then patterns from the longest to `*`.
- Favorites appear even if they were never used, e.g. for a new account.

rtime looks for the file in this order:

1. `RTIME_CONFIG`
2. `$XDG_CONFIG_HOME/rtime/config.yaml`
3. `~/.config/rtime/config.yaml`

A missing file means no favorites. If the file cannot be read or parsed, including unknown keys such as a misspelled `favourites:`, a warning appears in the messages panel and the last good favorites stay in use.

Favorites live outside the timesheet on purpose: the timesheet has only dates at its top level, and tools that read it rely on that.

A reload (file watcher or `E`) keeps the form open with what you typed. External editor (`E`) is always available.

#### File watcher

Use `--watch` (or `-w`) at startup, or press `W` during the session, to enable automatic reload when the YAML file changes on disk. This is useful when editing the file in an external editor without suspending the TUI via `E`.

When watch mode is active, a `W●` indicator appears in the summary bar.

- Changes are detected via file modification time, with a short debounce to handle multi-step editor saves.
- An open entry form stays open across a reload; save it with `Ctrl+S` as usual.
- Live tracking continues across a reload. Changes to the tracked entry (a corrected start, another description) are taken over; its end stays rtime's while it runs, so an end written into the file is replaced by the next save; stop tracking with `L` or `p`. Tracking ends only when the entry is deleted or moved to another day. Either way a message tells you.
- Saving does not trigger a spurious reload.
- Without the watcher, an external change is still never overwritten: the next save notices it and reloads instead.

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
Cargo.toml        # workspace: the rtime CLI (this package) + core/
core/             # rtime-core: model, filters, editing helpers, suggestions, config, file watch
src/              # rtime CLI: argument parsing, --plain output, editor launch, tui/
```

[architecture.md](architecture.md) describes every module.

## Dependencies

| Crate          | Used by | Purpose                                     |
|----------------|---------|---------------------------------------------|
| `serde`        | core    | Serialization/deserialization derive macros |
| `serde-saphyr` | both    | YAML parsing (safe, pure-Rust)              |
| `chrono`       | both    | Date/time parsing and arithmetic            |
| `clap`         | CLI     | CLI argument parsing                        |
| `ratatui`      | CLI     | Terminal UI framework (crossterm backend)   |
| `tui-input`    | CLI     | Text input widget for inline field editing  |
| `shlex`        | CLI     | Splitting `$EDITOR` into program and args   |
