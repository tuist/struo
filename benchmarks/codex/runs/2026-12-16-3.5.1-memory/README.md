# Memory during warm Codex edits

Struo 3.5.1 used more memory than Cargo 1.99.1 on both edits to the root `codex` binary. The linker accounted for most of the footprint in both builds. The biggest difference was in the build tools themselves.

Each cell shows the median of three sampled peaks in MiB. The [summary](summary.txt) includes the ranges. The driver includes Struo's resident change tracker. The driver and anonymous peaks can occur at different times from the process tree peak. Don't add the columns.

| Edit | Tool | Whole tree | Driver | Anonymous, whole tree | mold at tree peak |
| --- | --- | ---: | ---: | ---: | ---: |
| CLI entry point | Struo | 7,868 | 599 | 2,646 | 6,768 |
| CLI entry point | Cargo | 7,690 | 226 | 2,488 | 6,765 |
| Shared `build-info` | Struo | 7,984 | 783 | 5,314 | 6,716 |
| Shared `build-info` | Cargo | 7,570 | 253 | 5,676 | 6,761 |

In the first CLI edit, Struo reused a graph of 5,984 targets and found 4,628 reachable from the binary. About 1.2 seconds in, the driver alone occupied 469 MiB, before the first declared command at 3.6 seconds. It still held 569 MiB at the tree peak. The tracker used 16 MiB then. This narrows the investigation to what the driver allocates during graph loading and scheduling and retains during execution. Process samples cannot identify individual allocations.

## What we measured

We built [Codex at 6837a0f](https://github.com/openai/codex/tree/6837a0f91427b6e31a8b360befacdab0552bbc36) in the development profile with the [published release and toolchain](../2026-12-16-3.5.1/README.md), rustc 1.99.1, GCC 14.2 and mold 2.37.1. Both ran on the same 16 logical CPUs with a 29.5 GiB workload limit. Each run's `meta.json` records the exact executable hashes, host and flags.

We measured Struo CLI edits, Struo shared edits, Cargo CLI edits and Cargo shared edits in that order to fit the disk. Struo started with the [16 GiB diagnostic](../2026-12-16-3.5.1-state-budget/README.md) checkout and collected its action cache to 4 GiB between rounds. No compiler state reset or eviction occurred. Cargo started with an empty checkout of build outputs and kept its native incremental state. Each tool reused its own checkout for shared edits. We excluded seeds, no-ops and recovery builds. These instrumented runs don't support paired timing or cold-build comparisons.

The driver sampled Linux `smaps_rollup` for the build process, descendants and matching resident tracker. Proportional set size (PSS) divides shared pages among processes. It includes resident mapped files and excludes unmapped filesystem cache. Reads are sequential, so a sample is approximate. We targeted 100 ms intervals, but a scan took up to 491 ms. Short peaks can escape sampling.

The workload cgroup recorded no OOM events. Its `memory.events` max counter rose by 13,415 during the Cargo CLI sequence including its fresh seed and 3,188 during the shared sequence. It didn't change during either Struo sequence. These counters cover the whole workload, including filesystem cache, and can't attribute pressure to a specific edit or process.

## Check the evidence

Extract [raw.tar.gz](raw.tar.gz) into an empty directory and run `python3 summarize.py DIRECTORY`. The [summary script](summarize.py) compares the edit patches, checks changed binary hashes and marker presence, verifies recovery of each original hash after reverting and deleting the output, and computes peaks. The [driver](run.py) also ran each binary with `--version`. We didn't run the Codex test suite.

To repeat, use the [state diagnostic command](../2026-12-16-3.5.1-state-budget/README.md) with this directory's `run.py`. Export the same fresh `EDIT_NAMESPACE` for all four invocations. Start with `--variants incremental --edit-scope cli --reuse-scratch` on the prepared Struo checkout, then switch to `--edit-scope build-info`. Use a fresh scratch path for `--variants cargo --edit-scope cli` without `--reuse-scratch` or `--cache-max-size`, then add `--reuse-scratch` for `build-info`. Name the four result directories `struo-cli`, `struo-build-info`, `cargo-cli` and `cargo-build-info` under a common parent. The `*-before` and `*-after` files are separate snapshots of the workload's `memory.events` around each invocation.
