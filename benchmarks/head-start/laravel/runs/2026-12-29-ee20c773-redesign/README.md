# Laravel Rust Cold Fresh-Clone Benchmark (Selection-Aware + Jobserver Redesign)

- Struo commit: `ee20c773` (unpublished local branch: Phase 1 jobserver CPU scheduling `21bbda53` + Phase 2 selection-aware Cargo workspace feature resolution `ee20c773`)
- Target project: `laravel/rust-framework` commit `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`, leaf edit in `src/lib.rs` (`VERSION` -> `0.7.0-leaf`)
- Build target: Struo `cargo_laravel_rust` (default `cargo_workspace` settings, no `build_script_jobs` override) vs Cargo `cargo build --locked -p laravel-rust --lib --features database-sqlite`
- Toolchain: `rustc 1.100.1` (`RUSTUP_TOOLCHAIN=1.100.1`), 4 pinned vCPUs (`taskset -c 0-3`), empty `$CARGO_HOME`, `.struo`, `XDG_CACHE_HOME`, `XDG_STATE_HOME` before every run
- Order: 8 ABBA-alternating pairs (`cold-1`, `cargo-1`, `cargo-2`, `cold-2`, ...)

## Summary

- Struo wins: **8/8** pairs (exact two-sided sign test p = 0.0078)
- Struo median: **42.712 s** (range 40.522–45.993 s, mean 42.813 s)
- Cargo median: **44.115 s** (range 40.701–47.629 s, mean 43.988 s)
- Paired difference (Cargo - Struo): median **+1.067 s** (mean +1.176 s, min +1 ms, max +2650 ms)
- Correctness: 0/1,158 cache hits on every Struo run (320 rustc + 40 build-script-rustc + 40 build-script = 400 spawned commands), all 8 Struo `.rlib` outputs byte-identical (`1b59c71e639a9bff86a07df92fa6d0a7cfbe93e32d0be8d302489ccc93305331`), every library contains `"0.7.0-leaf"`.
- Host steal: 0.10%–0.84% across all 16 runs.
