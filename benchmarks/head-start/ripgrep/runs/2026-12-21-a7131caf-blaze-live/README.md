# ripgrep: Cargo, Struo and Blaze, live checkouts on macOS

Struo builds and runs ripgrep faster than Blaze after every edit and no-op when each tool keeps its own checkout, daemons and caches for the whole run, as in daily use. Cargo is still faster than both. This is an unpublished diagnostic with 10 rounds per cell.

This run complements `../2026-12-21-a7131caf-blaze-warm-edit`, which has the full description of the inputs, binaries, host and exercise. It checks one possible bias in that run: those snapshots round-trip Blaze's machine-wide store through tar, which could discard in-memory or inode-keyed state Blaze relies on.

## What differs from the snapshot run

- **Command:** `RUNS=10 WARM_EDIT_LIVE=1 WARM_EDIT_PEAK_RSS=1 bash benchmarks/head-start/warm-edit.sh ripgrep PREPARED RESULTS`, with the same Struo binary (SHA-256 `27e3b3f9…`), Blaze 0.20261202.1, host and prepared checkout.
- Each tool builds in its own checkout and, for Struo, its own cache directory. Nothing is restored after the seed build.
- Edits accumulate: round N adds the Nth `black_box` call to the file, after rounds 1 to N−1, so rounds are not independent. There is no cold scenario.
- The driver waits, untimed, for `blaze gc --background` before every timed step, so Blaze's background work never overlaps another tool's timer.

## Results

Medians of 10 rounds in seconds, with the paired ratio to Cargo. `RESULTS.md` has ranges and peak RSS.

| Scenario | Cargo | Struo | Blaze | Struo / Cargo | Blaze / Cargo |
| --- | ---: | ---: | ---: | ---: | ---: |
| No-op | 0.076 | 0.265 | 16.699 | 3.48 | 221 |
| Leaf edit | 0.373 | 0.745 | 17.835 | 1.99 | 47.8 |
| Core edit | 0.607 | 1.092 | 16.828 | 1.80 | 27.8 |

Blaze's times match the snapshot run within about 1.5 s, so restoring its store was not what made it slow. Each rebuilt launcher recompiles functions on its first run.

## Correctness

All 93 timed steps exited 0, and every run of the built `rg` printed the same 79 match counts for all three tools. The driver compared each round's source patch across tools.

## Evidence

`meta.json`, `samples.jsonl`, `summary.json`, `RESULTS.md`, the executed `warm-edit.sh`, `warm-edit-summary.mjs` and `project.sh`, and `raw.tar.gz` with every step's output, logs, patch and timing.
