# Codex shared edits with room for compiler state

In the [paired 3.5.1 run](../2026-12-16-3.5.1/README.md), the 2 GiB limit forced Struo to discard compiler state as fast as rustc produced it. All six shared edits reset all 41 state directories. With a 16 GiB limit, the same release reset none in three new edits. **This is a Struo-only diagnostic.** We did not rerun Cargo or change the engine.

| Managed state | Shared edits | Median (s) | Range (s) | Resets per edit | Budget evictions per edit |
| --- | ---: | ---: | ---: | ---: | ---: |
| [2 GiB, earlier paired run](incremental-shared-state.json) | 6 | 325.086 | 310.264–343.828 | 41 | 41 |
| [16 GiB, separate run](16g-audit.json) | 3 | 85.213 | 78.438–86.839 | 0 | 0 |

The earlier run committed about 4.65 GiB of state per shared edit, summed across directories at commit time. This is not peak disk usage. In contrast, [all 20 CLI entry-point edits](incremental-cli-rerun-state.json) committed about 259 MiB each, with no reset or eviction. A bigger budget does not explain the CLI-only gap.

At 16 GiB, the three unchanged builds took 0.103–0.108 s (median 0.106 s). Including the following explicit collection in each edit raises the edit median to 88.480 s. The two experiments used separate checkouts and different preparation and execution orders. The six earlier pairs alternated with Cargo, while these three edits ran on Struo alone. Do not pool samples or compare the new median against the old Cargo median as a head-to-head result.

## Reproduction

Use the [same Codex revision, release executable and Rust toolchain](../2026-12-16-3.5.1/README.md) on Linux. The host had 16 logical CPUs, a 31,675,383,808-byte workload memory limit, ext4 and mold 2.37.1. The [executed driver](run.py) differs from the paired driver only in accepting a single route. Supply a clean Codex checkout, new scratch and result paths, the extracted Struo release with its guards, a clean Struo checkout at `131f97104504a3f9c3f834772e4910a3f398726c` and the Rust 1.99.1 toolchain bin directory.

```sh
taskset -c 0-15 python3 benchmarks/codex/runs/2026-12-16-3.5.1-state-budget/run.py \
  "$CODEX" "$SCRATCH" "$RESULTS" --struo "$STRUO" --source "$SOURCE" --rust-bin "$RUST_BIN" \
  --rounds 3 --variants incremental --edit-scope build-info --cache-max-size 4GiB --state-max-size 16GiB \
  --rustflags='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16'
python3 benchmarks/codex/audit-state.py "$RESULTS/incremental"
```

The [raw archive](raw.tar.gz) contains compiler samples, patches, logs and command output. Extract it to a new directory and run the audit on `incremental/`. For the earlier audits, extract each paired run's archive separately and use the `incremental/` directory under its top-level folder. The audit matches timestamps to build sessions and counts resets, not rustc query hits.

The [metadata](meta.json) identifies the binary and environment. Take the median of the three `edit-*` durations in [samples](samples.jsonl), adding the corresponding [collection](maintenance.jsonl) duration before taking the inclusive median. The [validations](validations.jsonl) show three distinct edited hashes, the requested marker in each executable and successful `--version` checks. Reverting the edit and deleting the executable produced the original hash with no marker. We did not run the Codex test suite.
