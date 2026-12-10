# rtime desktop app with egui (experiment)

A desktop front end for rtime written in Rust with [egui](https://github.com/emilk/egui)
(`eframe`). It reads and writes the same timesheet YAML as the `rtime` CLI and
runs on Linux, Windows and macOS. It is a candidate to replace the Tauri app
(`tauri/`); see [docs/implement/egui.md](../docs/implement/egui.md).

**Status: experiment.** The CLI/TUI does not depend on anything in `egui/`.

## Run

```bash
cargo run -p rtime-egui                          # debug build
cargo run -p rtime-egui -- path/to/timesheet.yaml
cargo build -p rtime-egui --release              # target/release/rtime-desktop
cargo test -p rtime-egui
```

It needs Rust 1.95 or newer (egui 0.38). Linux also needs the usual windowing
libraries: `libxkbcommon`, Wayland or X11 (`libxcursor`, `libxrandr`, `libxi`)
and OpenGL.

`egui/` is a member of the root workspace but not a default member, so plain
`cargo build` / `cargo test` in the root do not build it.

The app opens `RTIME_FILE` if set, else the first argument, else the file opened
last time; otherwise use **Open…**. Description favorites come from the same
config file as the TUI (`RTIME_CONFIG`, else `~/.config/rtime/config.yaml`).

## What it does

- Day table (each day expands to its entries) and account view; a click on an
  account shows only its days.
- The TUI's filters in a sidebar: date range with month/week stepping, billable,
  accounts/projects/tags. A click shows only that value; Ctrl/⌘-click adds or
  removes it. The summary bar names every filter that hides entries.
- Totals, overlap warnings, and a messages panel for errors.
- New, edit, delete: double-click or Enter edits, **+** on a day or Ctrl/⌘+N
  creates, the context menu or Delete deletes (after a confirmation). Every
  change is saved right away.
- Live tracking: **Switch project** (Ctrl/⌘+Shift+N) stops the running entry and
  opens the next one, starting now; the context menu tracks an entry from now
  (today's newest continues once it has started, others are copied to today); **Stop** (Ctrl/⌘+.)
  ends it. The toolbar shows the running entry and its time; the file is saved
  once a minute while it runs.
- The description field suggests favorites (★) and the account's recent
  descriptions; typing searches all. ↑/↓ and Enter pick one.
- External changes reload the file. While a dialog is open the reload waits; a
  save is refused rather than overwriting someone else's change, and **Reload**
  in the dialog finds the edited entry again.
- Keyboard: ↑/↓ select, ←/→ close and open a day, Enter/Space open a day or edit
  an entry, Ctrl/⌘+R reload, Ctrl/⌘+O open, Ctrl/⌘+G days/accounts.
- Light and dark follow the system. The last file, the view settings and the
  window size are kept between runs.

## How it fits together

```
egui/src/
├── main.rs      eframe setup, window title, storing state between runs
├── app.rs       DesktopApp: session, cached view, selection, actions, timer
├── window.rs    window layout, keyboard shortcuts, delete confirmation
├── toolbar.rs   file, live tracking, view switches
├── sidebar.rs   filters
├── days.rs      day table
├── accounts.rs  account view
├── form.rs      entry dialog with description suggestions
├── status.rs    summary bar, messages panel
├── theme.rs     colour roles and the symbols the UI draws
└── tests.rs     app behaviour against a real file; UI smoke tests (egui_kittest)
```

The open file is an `rtime_core::session::Session`. Drawing code only reads the
session's `View` and returns `Action`s; `DesktopApp::apply` runs them afterwards,
so every rule stays in `rtime-core`. The view is rebuilt after each change and
once a second while an entry runs, not on every frame.

egui's bundled fonts lack many symbols (▸, ●, ✓). The ones the UI uses are in
`theme::symbol`, and a test checks every non-ASCII character in the app's string
literals against the bundled fonts.

## Not yet

Window icon, `.desktop` file, Windows resources, CI builds, release packaging
(phase 4 of the plan).
