//! rtime core: the timesheet model and the logic shared by every front end.
//!
//! Nothing in here knows about a terminal. The `rtime` binary (`src/main.rs`,
//! `src/plain.rs`, `src/tui/`) builds the CLI and TUI on top of these modules.

pub mod config;
pub mod edit;
pub mod editor;
pub mod filter;
pub mod model;
pub mod suggest;
pub mod watcher;
