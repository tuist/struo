# Codex linker and scheduler diagnostic

Replaying the same Codex linker inputs took a median 8.589 seconds with bundled LLD and 3.593 seconds with mold. This identifies about five seconds of potential linker savings in this experiment. Cargo can use the same linker, so this is not a Struo-over-Cargo speedup.

This unpublished diagnostic also tests a scheduler lookup optimization and retains a rejected input-layer experiment. The linker replay, synthetic scheduler model and unchanged-source graph validation measure different work. Do not combine their ratios or substitute them for the [six-round Cargo comparison](../2026-12-15-6a1c3bc8-input-groups-incremental/README.md), where Struo remained slower on edits.

## Pinned inputs and reproduction

- Workload: the root Codex CLI from [openai/codex at 6837a0f91427b6e31a8b360befacdab0552bbc36](https://github.com/openai/codex/tree/6837a0f91427b6e31a8b360befacdab0552bbc36), compiled with Rust 1.99.1. The preceding [Cargo-source diagnostic](../2026-12-15-6a1c3bc8-cargo-source-diagnostic/README.md) describes setup, compiler flags and managed incremental state.
- Struo: source revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus [source.patch](source.patch). The baseline uses [baseline-source.patch](baseline-source.patch); the rejected eager-compaction executable uses [rejected-source.patch](rejected-source.patch). [binaries.sha256](binaries.sha256) identifies all three executables.
- Source build: `MISE_AUTO_INSTALL=0 CARGO_TARGET_DIR="$PWD/.struo/benchmarks/struo-build" "$HOME/.local/bin/mise" exec rust@1.100.1 -- cargo build --release -p struo-cli`. The resulting executable was copied to `.struo/benchmarks/bin/struo-scheduler-lookup`. This compiler builds Struo; Rust 1.99.1 builds Codex.
- Host: Linux x86-64, 16 logical CPUs, about 31 GiB RAM, physical ext4 workload storage, no swap. Source-build tooling occupies about 5.6 GiB of memory-backed storage. [prior-host-meta.json](prior-host-meta.json) retains host details; [meta.json](meta.json) records affinity, executable hashes and the workload environment.
- Linkers: bundled LLD 23.1.1 and Debian mold 2.37.1. The driver restricts all runs to CPUs 0–15. No builds, tests or profiling ran alongside the measured linker replay or graph-validation runs. Capturing linker inputs overlapped a Struo source build, so the capture duration supports no timing claim.

The raw archive retains the executed capture/replay/comparison scripts, exact commands, input hashes, temporary object files, workload edit and restoration checks. Other linker inputs remain in the prepared workload or Rust/sysroot/native-library installation. Reproduction needs those exact files at the paths recorded in `inputs.jsonl`, or a new capture with its own provenance. This archive is not a standalone Codex build.

From the repository root with the recorded prepared workload and executables, the comparison commands were:

```sh
PYTHONDONTWRITEBYTECODE=1 taskset -c 0-15 python3 \
  .amp/in/orb-backup/replay-codex-link.py \
  .amp/in/orb-backup/codex-linker-capture-all \
  .amp/in/orb-backup/codex-linker-replay-v3

PYTHONDONTWRITEBYTECODE=1 taskset -c 0-15 python3 \
  .amp/in/orb-backup/compare-scheduler-lookup-isolated.py \
  .amp/in/orb-backup/codex-scheduler-lookup-isolated
```

Both drivers refuse existing destinations. Their retained copies are [replay.py](replay.py) and [compare.py](compare.py); the comparison reads the prior retained diagnostic's allowlisted environment and command. Use new destinations when repeating the experiment.

## Identical-input linking was faster with mold

Each case has one preparation run and three measured runs, with rotated order. The driver hashes inputs before running, which warms their file pages. Native/system libraries and compiler output remain fixed between cases. The table reports seconds; three samples do not establish tail latency.

| Linker configuration | Measured n | Median | Range |
| --- | ---: | ---: | ---: |
| LLD, default thread selection | 3 | 8.588929 | 8.372854–9.250269 |
| mold, 16 threads | 3 | 3.593014 | 3.495991–3.707855 |
| LLD, 1 thread | 3 | 12.475973 | 11.459416–12.505022 |
| LLD, 4 threads | 3 | 7.368834 | 7.033790–7.789387 |

The LLD-default/mold ratio of medians is about 2.39. Four LLD threads also beat default thread selection here. Neither result establishes the best setting for other projects, hosts, cold filesystem caches or concurrent linking. Struo's defaults remain unchanged.

The separate LLD preparation trace records 1.779 seconds parsing inputs, 1.558 seconds writing the output and 1.310 seconds scanning relocations. These spans can overlap or contain child spans; do not add them. The trace and perf captures support investigating linker work beyond section garbage collection alone.

## The scheduler avoids a second lookup for each dependency edge

The new loop uses the existing dependents map to test reachability and obtain the list to update. That map contains exactly the reachable targets. The change preserves dependency counts, edge ordering and duplicate edges without adding a collection.

A synthetic model constructs 2.4 million edges, including dependencies that already have outcomes and a dependency outside the reachable set. It checks unfinished-dependency counts and ordered parent lists. Twelve measured alternating observations per version, after one preparation round, gave these subphase durations:

| Scheduler edge-construction model | Measured n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Separate reachability and dependent-list lookups | 12 | 0.239233 | 0.237454–0.248647 |
| One dependent-list lookup | 12 | 0.153060 | 0.144316–0.161146 |

That is about 36% less time in this synthetic loop. It does not establish the same percentage reduction in graph validation or local edits. [scheduler-model.rs](scheduler-model.rs), its manifest/lockfile and the raw observations retain the experiment. The manifest also names an unrelated scratch model; to rerun this one, create a disposable package containing the retained source and dependencies, then select `scheduler-lookup-model` in release mode.

The real-workload comparison removes only the root build receipt before each invocation, leaving sources unchanged and retaining action/output caches. It requires a root cache hit, the same artifact hash as that route's preparation, unchanged source and successful `--version` output. This forces graph validation while avoiding a compiler/linker measurement. It is neither a warm receipt-hit no-op nor a semantic-edit comparison against Cargo. [engine-summary.json](engine-summary.json) and [summary.json](summary.json) retain its six observations per executable and paired ratios.

| Root Codex graph validation | Measured n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Baseline shared-input-group executable | 6 | 3.592784 | 3.555557–4.074916 |
| Scheduler lookup executable | 6 | 3.555510 | 3.374191–3.742123 |

The ratio of medians is about 0.990; the median of paired patched/baseline ratios is 0.982264. Three pairs favor each executable. This small, variable difference does not establish a reliable wall-time improvement, despite the synthetic loop result. The optimization remains a local reduction in lookup work, not a demonstrated Codex edit speedup.

## Executable-specific snapshots must stay separate

The first scheduler comparison shared one workspace graph snapshot. That snapshot's derivation key includes executable identity. The newer executable could not reuse it, and the guard in `ReplayState::finish` preserves a partial snapshot belonging to another derivation instead of overwriting it. Preparation alone therefore did not make the comparison fair. The six-sample medians were 3.950480 seconds for the baseline and 44.794481 seconds for the newer executable. The raw archive retains this completed population under `codex-scheduler-lookup-comparison`; its results do not measure the scheduler change in isolation.

The corrected driver archives the initial graph snapshots, seeds each executable without the other's snapshots and restores each executable's own graph/position files outside the timer when switching. It then prepares the route again before measuring. It keeps action/output caches shared and the working path fixed. The archive retains those snapshots, commands, session logs and artifact checks under `codex-scheduler-lookup-isolated`. This diagnostic does not change the product's cross-derivation snapshot policy.

## Eager input-group compaction did not justify keeping it

The earlier experiment flattened shared definition groups into complete entry vectors. It duplicated overlapping inputs and increased materialization/sorting work. Its first comparison failed a preparation cache-hit assertion after recompiling dependencies and the root. That attempt is not a paired timing population.

A later instrumented edit took 91.258 seconds with that experiment; the earlier baseline profile took 24.890 seconds. Different graph/restoration state and profiler overhead prevent attributing the whole difference to compaction or deriving a slowdown ratio. The source change was removed. The archive preserves both profiles, commands and source patches, including the failed replay attempts that led to capturing all temporary object files.

The rejected experiment's profile contains substantial cached-output path-comparison and canonicalization work. It identifies another candidate for investigation; its CPU percentages do not establish that hotspot's share of the current production executable's wall time. The current `has_ancestor` implementation already walks candidate ancestors with set lookups.

## Correctness and limitations

All sixteen linker invocations returned success, retained the inserted semantic marker and produced `codex-cli 0.0.0` from `--version`. Every LLD output, across thread settings, matched the captured executable's SHA-256. mold produced its own output layout and passed the marker/version checks. These checks do not replace Codex's test suite or establish full runtime equivalence, so this diagnostic does not adopt mold as a default.

The scheduler change passed the graph-analysis suite: 338 passed and 7 ignored. The optimized Struo build succeeded. The randomized input-layer precedence test now also exercises shared groups. The unchanged-source graph comparison checks cache hits, output/source hashes and executable behavior; it does not cover semantic edits, widely shared dependency edits, removed sources or compiler-option invalidation. Earlier retained runs cover separate state-compatibility controls, not those controls on this exact executable.

These experiments establish no 5× end-to-end edit speedup and do not overturn the retained Cargo comparison. A fair follow-up with mold must give Cargo the same linker and resource settings.

## Retained evidence

- [summary.json](summary.json), [linker-summary.json](linker-summary.json), [engine-summary.json](engine-summary.json), [linker-validations.jsonl](linker-validations.jsonl) and [scheduler-model.jsonl](scheduler-model.jsonl).
- [raw.tar.gz](raw.tar.gz): all measured/preparation samples, stdout/stderr, linker input manifests/objects, traces, executed drivers, isolated graph snapshots and failed/rejected attempts. The archive omits the 1.5 GiB replayed executable; validations retain its checksums.
- [source.patch](source.patch), [baseline-source.patch](baseline-source.patch), [rejected-source.patch](rejected-source.patch) and [binaries.sha256](binaries.sha256).
- [tests.log](tests.log), [build.log](build.log), [linker-driver.log](linker-driver.log), [isolated-snapshot-driver.log](isolated-snapshot-driver.log), [shared-snapshot-driver.log](shared-snapshot-driver.log) and [rejected-hotpaths.txt](rejected-hotpaths.txt).
- [archives.sha256](archives.sha256). The retention command compared the archive against the source files after creating it.

To regenerate the combined summary, extract `raw.tar.gz` into a new scratch directory and run `python3 summarize.py /absolute/path/to/extracted-data`. The [summarizer](summarize.py) also checks sample counts, exit statuses, linker validation records, matching LLD hashes and root cache-hit/artifact records. The [retention script](retain.sh) records the original packaging commands.
