# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/).

## [Unreleased]

## [0.7.0] - 2026-12-10

### Changed
- **BREAKING:** only `true` and `false` are read as booleans. A hand-written `billable: yes` or `billable: no` no longer loads; replace it with `true` or `false`. Files written by rtime are not affected and are still written byte for byte as before.
- `L` continues an entry in place only if it is today's newest entry and has already started. On any other entry it tracks a copy for today starting now, so past entries no longer grow by the hours until now.
- `p` always starts the next entry on today, also when another day is selected.
- A new entry (`n`, `p`) appears in the table once its form is saved, not while it is being filled in.
- Every change is saved at once or not at all, so the `!` marker for a failed save is gone and quitting is never blocked; `s` saves right away, e.g. to update the end of the tracked entry.
- Building from source needs Rust 1.89 or newer.

### Fixed
- Saving never overwrites a change that another program (an editor, a sync client, one of the apps) made to the file, with or without `--watch`: rtime checks the file before every save, including the minutely save while tracking. If it changed, rtime reloads it instead and asks you to make your change again; an open entry form keeps what you typed, and `Ctrl+S` saves it into the reloaded file.
- A reload (with `--watch`, after `E`, or after a refused save) no longer stops live tracking or closes an open entry form. Changes made outside to the tracked entry, such as a corrected start, are taken over; its end stays rtime's while it runs, so stop tracking with `L` or `p`. Tracking ends only when the entry is deleted or moved to another day, with a message saying so.
- Live tracking across midnight: the running entry ends at 23:59 and a copy starting 00:00 on the new day takes over, instead of ending at 00:05 on the previous day with negative time.
- A new live entry starts at the current minute, where the previous one ends, instead of the rounded quarter hour (no overlap, no negative time).
- Day rows no longer show an empty name (`, Intern, ...`) for entries without a project.

### Other
- The UI-free code (model, filters, editing, suggestions, file watching) moved into its own crate, `rtime-core`, with a `Session` API that the TUI and the app front ends share: saving, live tracking and reloading work the same everywhere. Three experimental desktop apps in this repository build on it: an egui app (`egui/`), a Tauri app for Linux and Windows (`tauri/`) and a SwiftUI app for macOS (`apple/`). They are not part of this release; see their READMEs.

## [0.6.0] - 2026-10-10

### Removed
- **BREAKING:** the notes feature. Timesheets that still contain a top-level `notes:` section no longer load; delete that section before upgrading.

### Added
- Date filter for a month or an ISO week (`m` / `w`, `<` / `>` to step), an account filter, and filtered views marked in magenta.
- Filter totals you can trust: `i` shows only one value (also on an entry row), and every filter state explains how to get out of it (`R` resets).
- Account view (`g`): one row per account with total, billable and non-billable time, for billing a month.
- Description field with search and suggestions: typing filters (any word order, case ignored), suggestions are ranked by account and recency, and per-account favorites come from the optional `~/.config/rtime/config.yaml`.

### Changed
- `p` (switch project) starts the new entry with an empty description.
- `Esc` in the Project, Account and Tags pickers now cancels the choice made in them.

### Fixed
- The PuzzleTime push script skips entries without an account instead of booking them onto a guessed work item.
- Plain mode prints `(no project)` / `(no account)` instead of empty parentheses.

## [0.5.0] - 2026-09-21

### Added
- add PuzzleTime push script and docs
- add light/dark theme support

### Fixed
- increase account column width

### ⚙️ Miscellaneous
- implement cookie login

## [0.4.1] - 2026-07-14

### Fixed
- order daily entries by start time in file and UI
- prevent data loss when adding entries and saving live time
- remap stale entry indices across every day re-sort

## [0.4.0] - 2026-07-13

### Added
- add sort toggle for days/entries table

### Fixed
- shrink table when edit form is open

## [0.3.0] - 2026-07-07

### Added
- replace edit overlay with full-form editor panel
- allow RTIME_FILE as fallback input path

## [0.2.0] - 2026-06-29

### ⚙️ Miscellaneous
- Seed empty timesheets with today's default entry on startup.
- Align Days table columns for day summaries and entry rows.
- Show the active field in create-entry overlay titles.
- Split the summary bar into two lines so hints are not clipped.

## [0.1.0] - 2026-06-27

### Added

- Initial release
