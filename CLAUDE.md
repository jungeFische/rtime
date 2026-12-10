# CLAUDE.md

## Git

- Commit only after asking first. Before every commit, show what would be committed
  (files, commit message) and wait for an explicit OK, even if a plan mentions
  committing.
- Never push; the user pushes and finishes releases themselves.
- One repository, one long-lived branch (`main`). Work happens on short-lived
  branches that are merged back soon; no long-lived branch per front end.

## Layout

- `core/` – `rtime-core`, the shared library (no terminal or UI dependencies).
- `src/` – the `rtime` CLI/TUI; root `Cargo.toml` is its package and the workspace.
- `tauri/`, `apple/` – app front ends, each its own project outside the Cargo
  workspace; they depend on `core/` by path. `cargo test` in the root does not
  build them.
- `egui/` – egui desktop app (`rtime-egui`). A workspace member, but not a
  default member: build and test it with `-p rtime-egui`.
- The root `[package]` must keep a plain `version = "…"` line: CI and
  `scripts/release.sh` read the release version from it.

## Commit messages

Conventional commits with the component as scope:

| Scope   | Covers                                                  |
|---------|---------------------------------------------------------|
| `core`  | shared library (model, filter, edit, session, …)        |
| `tui`   | interactive terminal UI                                 |
| `cli`   | argument parsing, `--plain` output                      |
| `tauri` | Tauri desktop app for Linux/Windows (`tauri/`)          |
| `egui`  | egui desktop app (`egui/`)                              |
| `apple` | macOS and iOS apps and the Swift bridge (`apple/`)      |

Example: `feat(apple): show day totals in the sidebar`. A change to the core that
also adapts front ends goes into one commit/merge request, scoped `core`.
