# Warm Codex edits with shared Rust dependency sets (unpublished)

Struo's driver, including its resident watcher, used 18.8% less memory than Cargo for the CLI edit and 4.7% less for the shared edit at the median. All three sampled driver peaks for each edit fell below the lowest corresponding Cargo sample. This is a memory diagnostic on the root `codex` binary, not a timing comparison.

Each cell shows the median of three sampled peak proportional set sizes in MiB. Driver and tree peaks occur at different times. The tree includes the compiler and linker, and the shared-edit tree ranges overlap slightly.

| Build | CLI driver | Shared `build-info` driver | CLI tree | Shared tree |
| --- | ---: | ---: | ---: | ---: |
| [Cargo 1.99.1](../2026-12-16-3.5.1-memory/summary.txt) | 226.4 | 253.1 | 7,690.2 | 7,570.4 |
| [Struo before these changes](../2026-12-16-memory-inputs/summary.txt) | 218.9 | 292.7 | 7,388.4 | 7,465.5 |
| [Struo with shared sets](sets.txt) | 193.2 | 249.6 | 7,296.3 | 7,382.0 |
| [Struo with shared sets and scoped replay](settled.txt) | 183.8 | 241.2 | 7,417.0 | 7,384.9 |

Rust providers share sources, library paths and compiler metadata through transitive sets. The final build also skips collecting graph expansion observations when none of the selected targets or their dependencies need expansion. The session still tracks observations for builds that expand the graph.

## What we checked

We reused the [Cargo samples and harness](../2026-12-16-3.5.1-memory/README.md) from the same 16-CPU Linux orb with a 29.5 GiB workload limit, Codex `6837a0f`, rustc 1.99.1, mold 2.37.1 and identical patches. We built both Struo variants from `a90419bd` plus their archived patches, with release optimizations, LTO disabled and 16 codegen units. We primed the checkout separately for each binary. The runs were sequential, not paired. Sampling targeted 100 ms intervals and can miss short peaks.

All six edited binaries in each variant matched the corresponding SHA-256 hashes from the [prior Struo run](../2026-12-16-memory-inputs/README.md). The final process trace captured 125 of the 126 expected rustc invocations. All captured argument lists matched the prior run. The third shared sample missed `codex_build_info` in the process trace, but the session log confirms it ran. All three shared sessions logged the same 41 action misses as before.

No edited compiler state reset. The shared edits evicted 28, 8 and 0 state directories with shared sets alone, then 30, 0 and 0 with scoped replay. Both shared sequences hit the workload memory limit without an OOM kill. The CLI sequences recorded no limit hits.

## Reproduce the summaries

Extract `cargo-cli` and `cargo-build-info` from the [baseline archive](../2026-12-16-3.5.1-memory/raw.tar.gz) into each of two directories. Add [sets.tar.gz](sets.tar.gz) to one and [settled.tar.gz](settled.tar.gz) to the other, extracting each in place. Pass each directory to the [summary script](../2026-12-16-3.5.1-memory/summarize.py). It checks identical edit patches, embedded markers, distinct binaries and restoration of the original hashes. Run the [state audit](../../audit-state.py) on each `struo-*/incremental` directory to check the session counts.
