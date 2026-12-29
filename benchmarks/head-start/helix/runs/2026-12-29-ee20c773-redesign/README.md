# Helix Cold Fresh-Clone Benchmark (Selection-Aware + Jobserver Redesign)

- Struo commit: `ee20c773` (unpublished local branch: Phase 1 jobserver CPU scheduling `21bbda53` + Phase 2 selection-aware Cargo workspace feature resolution `ee20c773`)
- Target project: `helix-editor/helix` commit `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6` with `HELIX_DISABLE_AUTO_GRAMMAR_BUILD = "1"` in `.cargo/config.toml`, `debug = 0` in `[profile.dev]` in `Cargo.toml`, and leaf edit in `helix-term/src/main.rs` (`helix-leaf`)
- Build target: Struo `cargo_helix_term_bin_hx` (default native Cargo auto-discovery, no `build_script_jobs` override) vs Cargo `cargo build --locked --quiet -p helix-term --bin hx`
- Toolchain: `rustc 1.100.1` (`RUSTUP_TOOLCHAIN=1.100.1`), 4 pinned vCPUs (`taskset -c 0-3`), empty `$CARGO_HOME`, `.struo`, `XDG_CACHE_HOME`, `XDG_STATE_HOME` before every run
- Order: 8 ABBA-alternating pairs (`cold-1`, `cargo-1`, `cargo-2`, `cold-2`, ...)

## Summary

- Struo wins: **7/8** pairs (exact two-sided sign test p = 0.0703; 7/8 wins, losing only pair 1 by 1.634 s)
- Struo median: **29.413 s** (range 25.765–35.632 s, mean 29.709 s)
- Cargo median: **31.738 s** (range 30.509–39.732 s, mean 33.627 s)
- Paired difference (Cargo - Struo): median **+4.381 s** (mean +3.918 s, min -1634 ms, max +8055 ms)
- Correctness: 0/859 cache hits on every Struo run (255 rustc + 41 build-script-rustc + 41 build-script = 337 spawned compiler/script actions vs Cargo's 253 rustc + 36 build-script-rustc + 36 build-script = 325 units), all 8 Struo `hx` binaries byte-identical (`d9d16f30b1c821fb4f8f46e437912f83267d62ddd859ed3d323d0fba2f4e831c`), every binary prints `helix-leaf 25.07.1 (e8cffaf7)` and passes `hx --health rust`.
