//! The `struo` executable. Everything it runs lives in the library, which can
//! compile before its dependencies finish generating code; a binary cannot.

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
    struo_cli::main()
}
