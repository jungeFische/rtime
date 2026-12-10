# rtime

A command-line tool for evaluating YAML-based time tracking files. rtime provides an interactive terminal UI (TUI) and a plain-text output mode.

## Key Features

✨ **YAML-First Time Tracking**: Keep your hours in plain, human-readable files you can version-control, back up, and edit anywhere — no proprietary app, no cloud lock-in, just a timesheet that fits how developers already work.

✨ **Interactive Terminal Dashboard**: Browse days, drill into entries, and see billable vs. non-billable totals in a full-screen TUI with expandable day rows and live filters — understand where your time went at a glance, without opening a spreadsheet.

✨ **Automation-Ready Reports**: Export polished plain-text summaries with per-day and grand totals using `--plain` — ideal for piping into scripts, invoices, or CI pipelines when you need numbers, not a UI.

✨ **Smart Overlap Detection**: Catch conflicting time entries before they turn into billing errors — overlaps are highlighted in the TUI with clear details, or flagged in plain mode so automated checks can fail fast.

✨ **Edit Your Way**: Add entries through a guided in-terminal flow, tweak fields inline, or jump straight to your editor at the right line in VS Code or Cursor — with optional file watch to stay in sync when you edit the YAML externally.
## Quick start

```bash
rtime examples/timesheet.yaml
rtime --plain examples/timesheet.yaml
rtime --watch examples/timesheet.yaml
rtime --theme light examples/timesheet.yaml
```

The example spans several months and accounts, so it doubles as a playground for
the date, billable, and account filters and the account view —
[docs/usage.md](docs/usage.md#try-it-examplestimesheetyaml) walks through it with
the expected numbers.

The TUI adapts to light and dark terminals on its own. Override with `--theme
auto|dark|light` or `RTIME_THEME` — see [docs/usage.md](docs/usage.md#color-theme).

## Installation

Team members can install pre-built binaries from GitLab:

```bash
curl -fsSL "https://gitlab.puzzle.ch/pitcde/theos-spielwiese/rtime/-/raw/main/scripts/install.sh" \
  | RTIME_GITLAB_PROJECT=pitcde/theos-spielwiese/rtime bash
```

For private projects, see [docs/installation.md](docs/installation.md).

Developers with Rust installed can also run:

```bash
cargo install --git git@gitlab.puzzle.ch:pitcde/theos-spielwiese/rtime.git --tag v0.1.0
```

## Reporting issues

Use the issue templates when opening a GitLab issue:

- [Report a bug](https://gitlab.puzzle.ch/pitcde/theos-spielwiese/rtime/-/issues/new?issue%5Bdescription_template%5D=Bug_Report)
- [Request a feature](https://gitlab.puzzle.ch/pitcde/theos-spielwiese/rtime/-/issues/new?issue%5Bdescription_template%5D=Feature_Request)

Agile planning templates (Epic, User Story, Task) are available in the **Choose a template** dropdown when creating an issue.

## Documentation

- [Installation guide](docs/installation.md) — team install
- [Release guide](docs/releasing.md) — versioning, changelog, CI releases
- [Usage guide](docs/usage.md) — YAML format, TUI keys, entry creation flow, VS Code snippets
- [Architecture](docs/architecture.md) — developer reference
- [Desktop app](tauri/README.md) — experimental Tauri app for Linux, Windows and macOS
- [egui desktop app](egui/README.md) — experimental Rust-only desktop app, a candidate to replace the Tauri app
- [Mac app](apple/README.md) — experimental SwiftUI app on the same core
- [Pushing entries to PuzzleTime](docs/puzzletime-push.md) — upload a timesheet.yaml via `scripts/push_puzzletime.py`
- [PuzzleTime dev setup](docs/puzzletime-dev-setup.md) — PuzzleTime internals and running a local test instance

## License

Copyright (C) 2026 Theo Thomas Weiss <theo@m1theo.org>

rtime is free software: you can redistribute it and/or modify it under the
terms of the GNU General Public License as published by the Free Software
Foundation, either version 3 of the License, or (at your option) any later
version. See [LICENSE](LICENSE) for the full text.
