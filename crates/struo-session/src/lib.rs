//! What every `struo` command shares: argument types, terminal output, cache
//! provider selection, live run reporting, and the workspace change tracker.
//!
//! Command crates depend on this one instead of on each other, so they compile
//! side by side.

pub mod argv_normalize;
pub mod bus_events;
pub mod cache_provider;
pub mod cli;
pub mod commands;
pub mod discovery;
pub mod discovery_handoff;
pub mod live_run_reporter;
pub mod progress_file;
pub mod render;
pub mod reporter;
pub mod resources;
pub mod sound;
pub mod terminal;
pub mod termination;
