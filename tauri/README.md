# rtime desktop app (experiment)

A [Tauri 2](https://tauri.app) desktop front end for rtime, with a
[Svelte](https://svelte.dev) UI built by Vite. It reads and writes the same
timesheet YAML as the `rtime` CLI.

**Status: experiment.** The CLI/TUI in the repository root does not depend on
anything in `tauri/`; deleting this directory removes the app completely.

## How it fits together

```
tauri/
├── src/              Svelte UI (App.svelte, lib/*.svelte)
└── src-tauri/        Rust backend: Tauri commands on top of rtime-core
```

The backend depends on the shared core (`rtime-core = { path = "../../core" }`),
not on the CLI, so none of the terminal crates end up in the app. The open file
is an `rtime_core::session::Session`: it computes the `View` (rows, totals,
overlaps, filter names) with the same filters as the TUI, saves every change
safely and notices external edits. `src-tauri/src/main.rs` only adds the Tauri
commands, remembering the last file and the thread that tells the UI about
external changes. The UI never computes totals itself; every command returns a
fresh `View`.

`src-tauri` is its own Cargo workspace with its own `Cargo.lock` and `target/`,
so `cargo build` / `cargo test` in the repository root never touch it.

## Run

Prerequisites: Rust, Node.js, and on macOS the Xcode Command Line Tools
(Linux: `webkit2gtk-4.1` dev packages, see the Tauri prerequisites).

```bash
cd tauri
npm install
npm run tauri dev     # dev window with hot reload
npm run tauri build   # .app / .dmg in src-tauri/target/release/bundle/
```

The icons in `src-tauri/icons/` are the clock from `assets/logo.png`. To
regenerate them (macOS):

```bash
sips -c 1000 1060 --cropOffset 95 854 ../assets/logo.png --out /tmp/crop.png
sips --padToHeightWidth 1060 1060 --padColor FAF3E1 /tmp/crop.png --out /tmp/icon.png
npm run tauri icon /tmp/icon.png   # then delete android/, ios/ and the Square*/StoreLogo files
```

The app opens the first of these that exists: `RTIME_FILE`, the first argument,
the file opened last time; otherwise use **Open…**.

## Scope

Works: day table with totals, account view, date/billable/account/project/tag
filters, overlap warnings, create/edit/delete entries, reload on external change.

Not yet: live tracking, description suggestions and favorites, undo, CI builds,
code signing (unsigned builds trigger a Gatekeeper warning on other Macs).
