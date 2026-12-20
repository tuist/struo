//! `struo` CLI entry point. Parses arguments via [`cli`], dispatches
//! to the verb modules under [`commands`], and propagates the
//! resulting exit code.

mod argv_normalize;
mod bus_events;
mod cache_provider;
mod cli;
mod commands;
mod discovery;
mod dispatch;
mod errors;
mod live_run_reporter;
mod logging;
mod native_invocation;
mod progress_file;
mod provision;
mod reference;
mod render;
mod reporter;
mod sound;
mod startup;
mod terminal;
mod termination;

use std::process::ExitCode;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

// `tikv-jemalloc-sys` reads this C-string pointer before `main` via its
// prefixed `_rjem_malloc_conf` symbol. Keeping the arena count and page decay
// windows small prevents transient graph-analysis heaps from lingering across
// the rest of the build while keeping allocation contention low.
#[cfg(any(target_os = "linux", target_os = "macos"))]
#[allow(unsafe_code)]
mod jemalloc_conf {
    use std::ffi::c_char;

    #[repr(transparent)]
    pub struct ConfPtr(*const c_char);

    // SAFETY: points to a `'static` null-terminated byte literal.
    unsafe impl Sync for ConfPtr {}

    #[unsafe(export_name = "_rjem_malloc_conf")]
    #[used]
    pub static MALLOC_CONF: ConfPtr =
        ConfPtr(c"dirty_decay_ms:50,muzzy_decay_ms:0,narenas:2,tcache_max:4096".as_ptr());
}

fn main() -> ExitCode {
    if let Some(code) = struo_core::worker::maybe_run_helper()
        .or_else(struo_core::maybe_run_read_only_helper)
        .or_else(struo_core::maybe_run_agent_sandbox_helper)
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
