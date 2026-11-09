//! rtime-core: the timesheet model and the logic shared by every front end.
//!
//! Nothing in here knows about a terminal or a window. The `rtime` CLI/TUI in
//! the repository root and the app front ends build on these modules.

pub mod config;
pub mod edit;
pub mod filter;
pub mod model;
pub mod session;
pub mod suggest;
pub mod watcher;
