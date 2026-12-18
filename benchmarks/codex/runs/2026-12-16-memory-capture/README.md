# Warm Codex edits with smaller capture buffers (unpublished)

The Struo driver, including its resident change tracker, used 8.1 MiB less than Cargo for the CLI edit and 43.2 MiB more for the shared edit. Each cell is the median of three sampled peak proportional set sizes in MiB. The [ranges](summary.txt) include all three observations per tool and edit. Driver and whole-tree peaks can occur at different times.

| Edit | Struo driver | Cargo driver | Struo tree | Cargo tree |
| --- | ---: | ---: | ---: | ---: |
| CLI entry point | 218.3 | 226.4 | 7,473.5 | 7,690.2 |
| Shared `build-info` | 296.3 | 253.1 | 7,435.5 | 7,570.4 |

Compared with the [previous local build](../2026-12-16-memory-unpublished/README.md), we reduced the zstd job, window and output buffer sizes and fixed glibc's mmap threshold at 128 KiB. Driver medians fell by 8.6 and 7.6 MiB respectively. Whole-tree medians rose by 14.3 and 32.5 MiB. The linker dominates the tree peak, so changes in the tree don't isolate the driver's contribution.

We reused the [Cargo samples and harness](../2026-12-16-3.5.1-memory/README.md) on the same 16-CPU Linux orb with the same 29.5 GiB limit, Codex revision, development profile, rustc 1.99.1, mold 2.37.1 and edit patches. We built Struo from `a90419bd` plus the archived patch in release mode with LTO disabled and 16 codegen units, then primed the checkout before measuring. These sequential runs don't establish a speedup or measure cold builds.

Each CLI edit committed one compiler state family and each shared edit committed 41. No family reset. The shared edits evicted 31, 6 and 0 state directories under the disk budget. Both sequences hit the cgroup memory limit without an OOM kill.

Extract `cargo-cli` and `cargo-build-info` from the [baseline archive](../2026-12-16-3.5.1-memory/raw.tar.gz) and the [Struo samples](raw.tar.gz) into one directory. Pass that directory to the [summary script](../2026-12-16-3.5.1-memory/summarize.py) to check matching patches, distinct changed binaries, embedded markers and restoration of the original hashes. Run the [state audit](../../audit-state.py) on each `struo-*/incremental` directory to reproduce the session counts.
