# rtime for Mac (experiment)

A native macOS front end for rtime: SwiftUI on top of the shared Rust core
(`core/`), connected with [UniFFI](https://mozilla.github.io/uniffi-rs/). It reads
the same timesheet YAML as the `rtime` CLI. An iOS app may follow and would
reuse the bridge.

**Status: experiment.** It shows the day table (each day expands to its
entries) and the account view, with the same filters as the TUI's sidebar
(date range with month/week stepping, billable, accounts/projects/tags where
a click shows only that value and ⌘-click adds or removes one), the same totals, overlap warnings, and reloads when the file changes
on disk. Entries can be created (⌘N, or + on a day, prefilled like `n` in the
TUI), edited (double-click) and deleted (context menu or ⌫); every change is
saved to the file right away. If the file changes on disk while the entry
dialog is open, the app reloads once the dialog closes.

Live tracking works as in the TUI: **Switch Project** (⇧⌘N, `p` in the TUI) stops
the running entry and opens a new one starting now. The context menu continues
today's newest entry once it has started, tracks any other entry again as a copy for today, or stops
tracking; ⌘. stops it. The toolbar shows the running entry and
its time, and the file is saved once a minute while it runs. The description
field suggests favorites (★, from the same `~/.config/rtime/config.yaml` as the
TUI) and recent descriptions of the entry's account; typing searches all. The CLI/TUI does not depend on anything in `apple/`;
deleting this directory removes the app completely.

## How it fits together

```
apple/
├── bridge/                  Rust crate rtime-apple: Swift-facing API (UniFFI)
│   ├── src/lib.rs           Timesheet object, Overview/DayRow/FilterState records
│   └── uniffi-bindgen.rs    Binding generator, run by the build script
├── scripts/build-bridge.sh  Builds the bridge, generates the Swift bindings
├── Rtime/                   SwiftUI app: TimesheetModel, ContentView, FilterSidebar,
│                            DayTable, AccountTable, EntryFormView
└── project.yml              XcodeGen spec for Rtime.xcodeproj
```

`bridge/` depends on `rtime-core` by path and wraps `rtime_core::session::Session`
in a `Timesheet` object. UniFFI generates `Generated/rtime_apple.swift` plus a C
header and module map from the `#[uniffi::export]` items; the app compiles the
Swift file and links `librtime_apple.a` statically.

`bridge/` is its own Cargo workspace, so `cargo` in the repository root never
builds it. `Rtime.xcodeproj`, `Generated/`, `build/` and `bridge/target/` are
generated and not checked in.

## Build and run

Prerequisites: Xcode, Rust with the `aarch64-apple-darwin` target, and
[XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`).

```bash
cd apple
xcodegen                    # writes Rtime.xcodeproj
open Rtime.xcodeproj        # or build on the command line:
xcodebuild -project Rtime.xcodeproj -scheme Rtime -derivedDataPath build build
open build/Build/Products/Debug/rtime.app
```

Xcode runs `build-bridge.sh` before every build, so changes in `core/` or
`bridge/` are picked up automatically. Run `xcodegen` again after adding or
removing Swift files.

The app opens `RTIME_FILE` if set, else the file opened last time; otherwise use
**Open…**.

## Limits of the spike

- Apple silicon only (`ARCHS = arm64`); an Intel or universal build needs the
  `x86_64-apple-darwin` target and `lipo`.
- No App Sandbox, ad-hoc signed: fine locally, not for distribution.
- Live tracking ends when the app quits or the file is reloaded after an
  external change (the file keeps the last saved end), as in the TUI.
