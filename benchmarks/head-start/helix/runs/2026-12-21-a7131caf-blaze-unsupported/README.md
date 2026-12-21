# Helix: Blaze cannot build it

Blaze 0.20261202.1 fails to build Helix's `hx` on macOS, with or without `--allow-unsafe`, so there is no Helix comparison between Blaze and Struo. Cargo and Struo both built it in the same run. This retains the failed attempt as evidence; it is not a timing comparison.

## Pinned inputs

- **Project:** https://github.com/helix-editor/helix at `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`, `-p helix-term --bin hx`, with `setup.patch` (grammar download disabled, `debug = 0`).
- **Struo:** the same binary as `../../../ripgrep/runs/2026-12-21-a7131caf-blaze-warm-edit` (SHA-256 `27e3b3f9…`, `a7131caf` plus the macOS local execution state port).
- **Blaze:** 0.20261202.1 (`src-c3c8603f`, `nightly-2026-10-27`), binary SHA-256 `b0034897f581763c0a4de37b4e171d4347580f3b8587ae622b0d0c4f28344356`, reset to an empty store plus `blaze warm-toolchain` before its build.
- **Host:** Tuist macOS sandbox, macOS 27.2.1, Apple M5 Pro (Virtual), 8 vCPUs, 24 GiB.
- **Command:** `RUNS=5 WARM_EDIT_PEAK_RSS=1 bash benchmarks/head-start/warm-edit.sh helix PREPARED RESULTS`. The driver stops at the first failed step, so it never reached the warm rounds and wrote no `summary.json`.

## What happened

| Seed build (cold) | Seconds | Exit | Peak RSS |
| --- | ---: | ---: | ---: |
| Cargo | 19.0 | 0 | 1.07 GiB |
| Struo | 37.7 | 0 | 0.99 GiB |
| Blaze | 112.5 | 1 | 2.63 GiB |

These are single samples, shown only to say that each tool ran; they are not a cold-build comparison.

Blaze's timed build (`raw/seed--competitor--0/stderr`) reported:

- an internal panic in macro expansion: `blaze_own: the allocator refused 8 bytes … 67108862 of its 67108864 bytes used`;
- `error[unsafe-blocked]` for proc macros including `serde_derive`, `thiserror-impl`, `tokio-macros` and `zerocopy-derive`, and for the `tree-house-bindings` build script;
- `error[unresolved] helix-core/src/diagnostic.rs:8:62 no Serialize in this scope`, following from the blocked `serde_derive`.

Cargo and Struo always allow `unsafe` code, so a separate untimed attempt passed Blaze's `--allow-unsafe` (`raw/blaze-allow-unsafe-probe.log`). It got further and still failed after 270 s and a 5.0 GB peak RSS: the native build script of `tree-house-bindings` 0.3.2, Helix's tree-sitter bindings, panicked at `build.rs:13:18` with `NotFound` while running under Blaze's build-script confinement.

## Limitations

- Only one Blaze release was tried. 0.20261202.1 is the newest that runs on Apple silicon; 0.20261203.1 has a toolchain manifest mismatch (indexable-inc/blaze#3536).
- The cause inside Blaze was not investigated further. The failures come from Blaze's own compiler and sandbox, not from the harness: the same checkout builds with Cargo and Struo.

## Evidence

`meta.json`, `samples.jsonl` (three seed samples), the executed `warm-edit.sh`, `warm-edit-summary.mjs` and `project.sh`, and `raw.tar.gz` with each seed's stdout, stderr and `time.json`, Blaze's reset log and the `--allow-unsafe` probe log.
