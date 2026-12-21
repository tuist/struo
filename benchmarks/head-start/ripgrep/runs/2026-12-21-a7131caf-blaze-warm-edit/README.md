# ripgrep: Cargo, Struo and Blaze warm edits on macOS

Struo builds ripgrep faster than Blaze in every scenario measured here, cold and warm. Cargo is still faster than both. This is an unpublished diagnostic of an unreleased Struo binary, 10 paired rounds per cell, so it reports medians and ranges, not a p95 or a parity claim.

Blaze (https://github.com/indexable-inc/blaze) is a Rust compiler that replaces Cargo and rustc. It caches per item, not per crate, and its `blaze build` emits a launcher that compiles each function the first time it is called. Every timed step therefore builds the program and then runs it, so a tool that defers compilation to the first run pays for it inside the timer.

## Pinned inputs and reproduction

- **Date:** 2026-12-21, `meta.json` has the start time.
- **Project:** https://github.com/BurntSushi/ripgrep at `af60c2de9d85e7f3d81c78601669468cf02dabab` (15.1.0), binary `rg`, dev profile without PCRE2. `setup.patch` sets `debug = 0` in the dev profile for every tool.
- **Struo:** `cargo build --release` of `a7131caf` plus the uncommitted macOS local execution state port (crates and docs diff SHA-256 `b73d3415…`, retained in `harness-source.patch`). Binary SHA-256 `27e3b3f9e323eda3edcfdf18ea885796797564f63606d114899fa2e8aa3af5c0`. `patched-struo.toml` enables `[local_execution_state]` with a 2 GiB budget.
- **Blaze:** 0.20261202.1 (`src-c3c8603f`, `nightly-2026-10-27`). This is the newest release that works on Apple silicon: 0.20261203.1 ships a toolchain manifest mismatch (indexable-inc/blaze#3536). Binary SHA-256 `b0034897f581763c0a4de37b4e171d4347580f3b8587ae622b0d0c4f28344356`, launcher `3260264da914fc25e90396dd70c6a5b440dd103feaf421cd952e3f577a9b8731`.
- **Cargo:** `native-version.txt`; rustc in `rustc-version.txt`.
- **Host:** Tuist macOS sandbox, macOS 27.2.1 (26B131), arm64, Apple M5 Pro (Virtual), 8 vCPUs, 24 GiB. Nothing else ran on it during the run.
- **Command:** `RUNS=10 WARM_EDIT_COLD=1 WARM_EDIT_PEAK_RSS=1 bash benchmarks/head-start/warm-edit.sh ripgrep PREPARED RESULTS`, with `STRUO_BINARY` set to the Struo binary above. `project.sh`, `warm-edit.sh` and `warm-edit-summary.mjs` here are the executed copies.

Each tool keeps its own state, which the driver snapshots and restores around every scenario: Cargo's `target`, Struo's `.struo` and cache directory, and Blaze's build-state folders under `~/.blaze` (listed in `meta.json`). Before its seed build, Blaze's state is emptied and `blaze warm-toolchain` runs, so it starts with only the standard library's records, as Cargo and Struo start with a prebuilt standard library. Blaze's change-journal daemon is killed before each restore, and the driver waits, untimed, for `blaze gc --background` to finish before each snapshot and restore.

Each round edits two files the same way for every tool (`raw/*.patch` are byte-identical across tools). The leaf edit adds a `black_box` call to `search_parallel` in `crates/core/main.rs`. The core edit adds one to `Match::new` in `crates/matcher/src/lib.rs`, which most of the workspace depends on. Inside the timer, each tool then runs `rg --version` and `rg -j2 --count-matches 'fn [a-z_]+\(' crates`, which reaches both edited functions.

## Results

Medians of 10 rounds in seconds, with the paired ratio to Cargo in the same round. `RESULTS.md` has ranges and peak RSS; `summary.json` has every sample.

| Scenario | Cargo | Struo | Blaze | Struo / Cargo | Blaze / Cargo |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cold | 3.233 | 6.032 | 78.564 | 1.86 | 24.1 |
| No-op | 0.072 | 0.269 | 18.062 | 3.71 | 251 |
| Leaf edit, first | 0.372 | 0.829 | 18.910 | 2.22 | 50.7 |
| Leaf edit, sequence | 0.373 | 0.839 | 18.048 | 2.25 | 48.3 |
| Core edit, first | 0.609 | 1.292 | 18.167 | 2.11 | 29.9 |
| Core edit, sequence | 0.608 | 1.292 | 16.828 | 2.15 | 27.7 |

Median peak RSS was about 340 MiB for a cold Struo build and 220 MiB for its edits, against about 1.9 GiB and 850 to 910 MiB for Blaze.

Blaze's own `built … ms` line in each `stdout` splits its time between the build and the first run. Its build step alone has medians of 29.5 s cold, 4.2 s for a no-op and 3.4 to 4.6 s for edits; the rest is compiling functions on first call. **Struo's whole step, build and run together, is faster than Blaze's build step alone in every scenario.**

A companion run without snapshots, `../2026-12-21-a7131caf-blaze-live`, keeps each tool's checkout, daemons and caches alive across rounds and gives the same picture (Blaze 16.7 to 17.8 s, Struo 0.27 to 1.09 s).

## Correctness

- All 183 timed steps exited 0. Every run of the built `rg` printed the same 79 match counts, for all three tools (SHA-256 of those lines `86561a49…`, checked separately from `raw/*/stdout`).
- Source patches were compared across tools in every round by the driver.
- The `black_box` edits do not change `rg`'s output, so the output check does not prove that each tool rebuilt. Edit times well above each tool's no-op time suggest it, but that was not checked separately.

## Interpretation and limitations

- Blaze does not reach its README's 62 ms ripgrep rebuild here. Its build step alone took 3.4 s or more after an edit on this machine, and each rebuilt launcher recompiles functions on first call (about 13 to 15 s for this search). Running the same launcher again without a rebuild takes about 2.5 s, so that cost repeats on every edit.
- The Blaze release is a pinned nightly with its own compiler. Newer releases may be faster; the newest stable macOS release could not run at all.
- Snapshot restores round-trip Blaze's store through tar. The live run rules this out as the cause of Blaze's times.
- Cargo is still about 2× faster than Struo on warm edits and 1.9× cold.
- No remote-cache scenario: Blaze's remote cache is read only and off by default, and uploading needs a special build, so there is no supported way to compare a shared cache.
- Ten rounds support medians only. OS page caches were not flushed.

## Failed attempts, not retained

- A first run stopped after Blaze's seed took 24 s instead of 74 s: state from earlier experiments was still in its store. The driver now resets the competitor before seeding.
- A second run failed when a snapshot caught `blaze gc --background` mid-compaction, and Blaze then reported a missing store segment. The driver now waits for that work.
- A third run was stopped because its exercise used `--sort path`, which forces one thread and skips `search_parallel`, so the leaf edit never ran and Blaze never compiled it. This run uses `-j2` instead.

## Evidence

`meta.json`, `samples.jsonl`, `summary.json` and `RESULTS.md` come from the runner. `raw.tar.gz` holds every step's stdout, stderr, session logs, edit patch and `time.json`. Regenerate the summary by extracting `raw.tar.gz` and running `node warm-edit-summary.mjs summarize .` in this directory.
