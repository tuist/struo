# Warm Codex edits with borrowed dependency inputs (unpublished)

The driver, including the resident change tracker, peaked at a median of 292.7 MiB on shared `build-info` edits. That is 3.6 MiB below the [previous local build](../2026-12-16-memory-capture/README.md) and 39.6 MiB above Cargo. The CLI driver median rose by 0.6 MiB. These small differences come from sequential runs, not paired trials.

Each cell is the median of three sampled peak proportional set sizes in MiB. The [summary](summary.txt) gives the ranges. Driver and whole-tree peaks can occur at different times.

| Edit | Struo driver | Cargo driver | Struo tree | Cargo tree |
| --- | ---: | ---: | ---: | ---: |
| CLI entry point | 218.9 | 226.4 | 7,388.4 | 7,690.2 |
| Shared `build-info` | 292.7 | 253.1 | 7,465.5 | 7,570.4 |

Struo now moves the inherited input map into the action runner and compares outputs against borrowed paths. It releases dependency digests after computing the outcome key. Targets that start on early outputs wait for final digests before computing that key.

We built `a90419bd` plus the archived patch in release mode with LTO disabled and 16 codegen units. We primed the checkout and reused the [Cargo samples and method](../2026-12-16-3.5.1-memory/README.md) from the same 16-CPU Linux orb with a 29.5 GiB workload limit, the same Codex revision, development profile, rustc 1.99.1, mold 2.37.1 and identical edits. These runs don't measure cold builds or establish a speedup.

Each shared edit committed 41 compiler state families. The first two evicted 14 and 16 state directories under the disk budget. The third evicted none and still showed a driver peak above Cargo. No compiler state reset. The shared sequence hit the cgroup memory limit without an OOM kill.

Extract `cargo-cli` and `cargo-build-info` from the [baseline archive](../2026-12-16-3.5.1-memory/raw.tar.gz) and the [Struo samples](raw.tar.gz) into one directory. Pass it to the [summary script](../2026-12-16-3.5.1-memory/summarize.py) to verify matching patches, distinct edited binaries, embedded markers and restoration of original binary hashes. Run the [state audit](../../audit-state.py) on each `struo-*/incremental` directory to reproduce the session counts.
