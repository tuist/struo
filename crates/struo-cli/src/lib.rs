//! `struo` CLI entry point. Parses arguments via [`cli`], dispatches
//! to the verb modules under [`commands`], and propagates the
//! resulting exit code.

mod commands;
mod dispatch;
mod errors;
mod logging;
mod native_invocation;
mod provision;
mod reference;
mod sound;
mod startup;

use std::process::ExitCode;

use struo_session::{
    bus_events, cache_provider, cli, live_run_reporter, progress_file, render, reporter, terminal,
    termination,
};

/// Runs the command line this process was started with.
pub fn main() -> ExitCode {
    struo_sandboxes::install();
    if let Some(code) = struo_core::worker::maybe_run_helper()
        .or_else(struo_core::maybe_run_read_only_helper)
        .or_else(struo_core::maybe_run_agent_sandbox_helper)
        .or_else(struo_sandboxes::maybe_run_machine_guard)
    {
        return ExitCode::from(code.to_le_bytes()[0]);
    }
    // Keep glibc's native codec buffers from raising the mmap threshold and
    // leaving large allocations in idle arenas between concurrent captures.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[allow(unsafe_code)]
    // SAFETY: configure glibc with an integer option before starting workers.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
    }
    dispatch::take_bootstrap_environment();
    startup::run()
}
