# Helix matched warm builds with generated-directory verification fixed

## Scope and reproduction

This unpublished experiment compares `hx` builds with native Cargo and Struo on the same pinned Helix checkout. Both tools keep their own outputs and local execution state. It measures successive warm edits, not independent first edits or shared-cache restores. No Cargo-output isolation control is included: native Cargo keeps `target/` in the checkout and Struo keeps `.struo/`. There is no additional `target/` ignore rule.

- Struo base: `tuist/struo` `05254fe10260d1e055ab9f12bd56e6378f941a3f`, also [origin/main at measurement](origin-main.txt). The [exact dirty-source patch](struo-source.patch) includes the previous Cargo continuation compaction and this run's generated-directory fix.
- Helix: `helix-editor/helix` `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`; [tracked setup](raw/verified/setup.patch) disables grammar downloads and sets dev `debug = 0` for both tools. [Struo config](raw/verified/struo.toml) enables local execution state with a 2 GiB limit.
- Linux x86-64 orb with 16 logical CPUs, Cargo and rustc 1.99.0. [Arm provenance](raw/verified/provenance.txt) records the driver commands, host, exact binary and lockfile checksums. The Struo release build used `mise exec -- env CARGO_TARGET_DIR=/var/tmp/helix-05254fe1-build CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 cargo build --release --locked -p struo-cli --bin struo -j 8`.
- Prepared dependencies with `cargo fetch --locked` before timing. [Driver](run.sh) and [Helix adapter](project.sh) retain native incremental defaults. Run `mise exec -- bash run.sh WORK BINARY verified MODE 20` from the Struo repo root with the path to the retained driver, a prepared checkout at `WORK/helix`, and modes `seed`, `semantic`, then `paired`. Each warm edit puts the same new comment in both tools' checkout. Tool order alternates; the immediate repeat runs before switching tools. The leaf edits `helix-term/src/commands.rs`; the core edits `helix-core/src/lib.rs`. Exact edit patches are retained.

## Seed and correctness

Before the fix, the prior candidate on the same pinned workload reached compiler execution, then failed at 76.905 s verifying the generated `libc` build directory. The [prior run](../2026-12-01-05254fe1-deferred-build/RESULTS.md) has its raw trace. After the fix, Struo completed the fresh seed in 70.269 s and Cargo in 19.752 s, one sample each. This establishes successful completion, not a speedup against the failed attempt. Clean origin/main fails earlier on the deferred continuation argument budget and cannot give a successful warm baseline.

[The regression test](regression-before.log) failed before the fix because declaring a child output invalidates its parent's cached description, even when the captured parent is unchanged. [All 14 source-digest-cache tests passed afterward](regression-after.log). Current-disk verification now checks the captured directory bytes on a metadata miss, without reading external symlink target content. It still rejects a changed child. Ordinary output-cache lookups keep their conservative metadata-only behavior for directories.

Both seeded `hx` binaries printed `helix 25.07.1 (1a3fdfda)`. The semantic control changed that text to `helix-benchmark 25.07.1 (1a3fdfda)`, rebuilt and immediately repeated with both tools, and observed the new text from both outputs. After reverting, both tools again produced the original text. The control is separate from the warm timing population. There were no dependency, compiler-option or removed-source correctness controls in this run.

## Warm results

All 200 timed warm invocations succeeded. Both final executables still reported the original version. Times are seconds, with 20 pairs per row. The ratio is the median of per-pair Struo/Cargo ratios, not the ratio of the column medians. The nearest-rank p95 is exploratory; see the [summary](summary.txt) for ranges and the [raw samples](raw/verified/samples.tsv) for every result.

| Scenario | Cargo median / p95 | Struo median / p95 | Paired Struo/Cargo median |
| --- | ---: | ---: | ---: |
| No-op, mixed order | 0.080 / 0.089 | 14.496 / 32.030 | 168.551× |
| Leaf edit | 2.200 / 3.549 | 39.173 / 58.006 | 17.976× |
| Immediate leaf repeat | 0.089 / 0.127 | 0.010 / 0.020 | 0.110× |
| Core edit | 3.816 / 4.270 | 44.463 / 54.962 | 11.292× |
| Immediate core repeat | 0.107 / 0.120 | 0.011 / 0.016 | 0.104× |

The mixed no-op median is between two separate paths and does not describe a typical invocation: when Struo ran first it took a median of 0.007 s (10 samples, 0.007–0.010 s); after Cargo it took 30.038 s (10 samples, 28.981–32.319 s). Struo is faster on unchanged-receipt repeats, but its actual source edits remain much slower than Cargo's. The largest leaf samples also coincided with higher times for both tools; no samples were excluded. To avoid exhausting disk, a 0.34 s cleanup of the older failed run's disposable outputs overlapped Struo leaf pair 9. It changed no current inputs, outputs or caches. See [host maintenance](host-maintenance.txt).

## What the traces show

These are the exact measured builds, with no `PATH` change or additional instrumentation. The 640 MiB, one-CPU-slot scheduler lease identifies deferred work. Its wall-time union includes input gathering, memo lookup or callback evaluation, and scheduler application; it does not split those phases or imply that all time under the lease was spent on CPU.

| Struo invocation | Time before first command, or trace end if none | Time with any deferred lease held | Deferred grants | Commands |
| --- | ---: | ---: | ---: | ---: |
| No-op after Cargo, pair 1 | 29.845 s | 26.393 s | 281 | 0 |
| No-op before Cargo, pair 2 | 0.004 s | 0 s | 0 | 0 |
| Semantic edit | 31.285 s | 27.701 s | 281 | 3 |
| Immediate semantic repeat | 0.004 s | 0 s | 0 | 0 |
| Leaf edit, pair 1 | 36.898 s | 33.109 s | 281 | 4 |
| Core edit, pair 1 | 41.483 s | 37.418 s | 281 | 2 |

Each of these deferred grants logged 0 ms of admission wait. The slow no-op logged receipt validation due to `source change`; the fast no-op reused the unchanged build receipt. `source change` is the receipt's reason, not identification of a particular changed path. The matched run does not isolate which Cargo-generated paths cause that invalidation. These traces locate the remaining gap on the warm deferred path, not in compiler time or admission wait. They do not identify which deferred subphase dominates. The earlier instrumented cold-discovery prefix is a different path and cannot supply that breakdown for the matched benchmark.

## Evidence

[Raw samples](raw/verified/samples.tsv), stdout/stderr, timing files, compressed Struo session traces, setup/edit patches and binary version checks are under `raw/verified/`. Regenerate the statistics and representative trace timing from this directory with:

```sh
python3 summarize.py raw/verified \
  raw/verified/{seed-1,semantic-1,semantic-repeat-1,revert-2,no-op-1,no-op-2,leaf-1,core-1}-struo.*.log.gz
```
