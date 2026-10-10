# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/).

## [Unreleased]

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
