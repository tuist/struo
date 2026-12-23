# Building OpenAI's Codex with Struo and Cargo

The workload is the root `codex` CLI binary from [openai/codex](https://github.com/openai/codex) at `6837a0f91427b6e31a8b360befacdab0552bbc36`, built from its existing Cargo manifests. It includes the TUI, app server, and core crates, rather than the smaller `codex-execpolicy` tool.

## Published Struo 3.5.1 comparison

The [December 16 release comparison](runs/2026-12-16-3.5.1/README.md) uses the published Struo 3.5.1 executable and Cargo 1.99.1 with the same Rust compiler, development profile, mold flags, 16-CPU affinity and 29.5 GiB workload memory limit. It keeps separate populations for default stateless compilation and opt-in managed compiler state, and for CLI entry-point and shared-library edits. The report retains all samples, compiler audits, collection-inclusive medians and reproduction instructions.

Struo finished its single cold observation sooner and had lower unchanged-build medians. Cargo won all four source-edit comparisons, including the twenty-pair managed-state CLI confirmation. The earlier unpublished edit win below did not hold in this release comparison. These measurements use nondefault Struo cache/state budgets and Cargo's native retention; the report describes those differences and the cold dependency-fetching differences. It also preserves an aborted disk-capacity attempt separately from the completed rerun.

The older release measurements and optimization diagnostics below remain historical evidence. Do not substitute their samples for the 3.5.1 results.

## Unpublished memory comparison

The [warm-edit memory diagnostic](runs/2026-12-16-memory-sets/README.md) compares the driver, including Struo's resident watcher, and the whole build process tree. It uses the same Codex edits as the [3.5.1 memory baseline](runs/2026-12-16-3.5.1-memory/README.md). These samples measure memory, not build speed.

The [compiler search path rerun](runs/2026-12-16-search-paths/README.md) measures both tools again after pruning redundant Rust dependency directories. Struo had a lower CLI edit median, but Cargo finished every shared edit sooner. The runs were sequential and instrumented.

## Earlier Struo 3.3.0 comparison

The [Struo 3.3.0 comparison](runs/2026-12-14-3.3.0/README.md) uses the published Linux release, with its identity and the executed harnesses attested before timing. The record retains every observation, including a failed Struo cold attempt and Cargo runs that exhausted the output filesystem before a successful capacity-safe rerun.

| Root Codex CLI | Struo 3.3.0 | Cargo 1.99.1 |
| --- | ---: | ---: |
| Cold, empty client downloads/build caches, one invocation | Failed at 35.826 s | 568.628 s |
| Warm no-op, median of 3 | 0.044818 s | 0.426200 s |
| Successive CLI leaf edits, median of 3 | 9.411910 s | 6.434249 s |

Struo's no-op ratio of medians is 9.51× faster; its edit median is 46.28% slower. A separate Struo-only second-checkout local-cache check took 19.999 s, with 3,538 hits and 17 misses. Struo's failed cold invocation and successful 224.876 s resume do not establish a cold-build speedup. Both tools used native defaults on the same 16-CPU host and compiler; Cargo kept incremental state. Storage was memory-backed for both, but Cargo's successful rerun put downloads on a separate mount. See the retained run for exact commands, differences and limits.

The [development-build diagnostic](runs/2026-12-14-development/README.md) retains earlier observations, failures, raw logs, and their limitations. It is not a benchmark of a published Struo release. Its numbers must not be substituted for missing cells in the release run.

## Unpublished download and output-capture fixes

The [fixed-build rerun](runs/2026-12-14-4ffbda6f-fixed/README.md) measures source revision `4ffbda6f`, including bounded download retries and budgeted parallel output capture. It completed the cold build in one invocation despite 17 recovered response-body stalls. These are separate unpublished measurements, not replacements for the 3.3.0 record.

| Root Codex CLI | Unpublished Struo `4ffbda6f` | Cargo 1.99.1 |
| --- | ---: | ---: |
| Cold, empty client downloads/build caches, one invocation | 251.300475 s | 498.477982 s |
| Warm no-op, median of 3 | 0.042214 s | 0.421019 s |
| Successive CLI leaf edits, median of 3 | 8.613222 s | 5.571807 s |

Struo's cold ratio is 1.984× faster and its no-op ratio of medians is 9.973× faster. Its edit median remains 54.59% slower than Cargo. Both routes use Rust 1.99.1, line-table debug information, the same bundled LLD 23.1.1, and section garbage collection. Cargo retains incremental compiler state; Struo does not. Cargo's recursive dependency fetching also differs. The run report preserves these differences, raw timings, binary validation, sampled storage usage, verification failures and the remaining edit-path breakdown.

Each retained run keeps its actual harness and reproduction instructions. Copy the harness into a new results directory before running it; never run it in a retained evidence directory. The machines need enough space for dependency checkouts as well as build outputs. On this Codex revision, a 23.2 GB output-and-dependency filesystem was insufficient for Cargo's default incremental development build.

These are exploratory runs, with single cold observations and three successive warm samples per scenario. They do not establish tail latency, full semantic equivalence, remote-cache performance, or performance across Cargo workspaces.

## Comparing local incremental state

`warm-edit.py` compares Cargo's defaults with the same Struo executable in stateless and managed-incremental modes. All three routes build the root CLI from separate checkouts and caches. The incremental route adds only `[local_execution_state]` with `enabled = true` and a `16GiB` disk budget to `codex-rs/struo.star`. The script clears inherited compiler/profile overrides and puts the supplied Rust toolchain first on `PATH`.

Prepare a clean checkout at the pinned Codex revision, install Rust 1.99.1 and its native dependencies, and build Struo from the recorded source revision. Use a Linux host with enough physical disk for all three sets of outputs, downloads and incremental state together. Keep other builds and profiling off the host while timing. A CPU-affinity restriction on the driver applies to every route; record the host's CPU and memory limits alongside the results.

```sh
taskset -c 0-3 python3 benchmarks/codex/warm-edit.py \
  /absolute/path/to/clean-codex-reference \
  /absolute/path/to/new-scratch \
  /absolute/path/to/new-results \
  --struo /absolute/path/to/struo \
  --source /absolute/path/to/struo-source \
  --rust-bin /absolute/path/to/rust-1.99.1/bin
```

Seeds run sequentially outside the warm comparison. Fresh scratch starts with empty client download and build caches, which the driver verifies and records; those seed durations can describe individual cold observations. Reused seeds are preparation, not cold observations. Six rounds cycle through every ordering of the selected tools, retaining each route's own compiler state between successive edits. Each edit inserts the same distinct `black_box` marker into the CLI entry point. Use `--edit-scope build-info` to edit the shared runtime build-info library instead. A namespace recorded in the run metadata makes markers unique across experiments, including scratch reuse. Edited Struo root actions must report a cache miss, so a prior experiment's cached edit cannot stand in for compilation. The driver checks the marker, a changed binary hash and `--version`, then restores the original source, removes the final CLI artifact outside the timer and rebuilds. Those final restore controls are separate from warm samples. It retains raw timings, sampled compiler/linker commands and response files, Struo logs, source patches, executable checksums, host metadata and medians/ranges. It requires a new results directory and, unless reusing scratch explicitly, a new scratch directory. It leaves scratch intact for separate profiling.

These checks do not run Codex's test suite or establish semantic equivalence. Neither edit represents all source changes. The driver does not measure independent seeded first edits or remote caching. Managed incremental mode is opt-in; report it separately from Struo's default mode. Never combine samples from different hosts or executables into one result cell.

For a follow-up on retained state, pass `--reuse-scratch` with the same scratch path and a new results directory. The driver checks the pinned revision, clean tracked files and expected incremental configuration, then reseeds and validates all three routes before timing. This avoids repeating dependency downloads; the resulting seed durations are not cold-build observations.

Use `--variants cargo incremental` or `--variants cargo stateless` for separate paired comparisons when three simultaneous workload states do not fit. Each pair alternates tool order. Archive the inactive workload outside timing, keep active workload storage equivalent, and retain separate results directories and Cargo baselines. Do not pool these independent pairs into a three-tool experiment. When reusing state across Struo executables, check that the current graph snapshot is reusable: an obsolete partial snapshot can prevent a new derivation from being stored. Disclose any cache reset performed during preparation.

`--cache-max-size 4GiB` sets the collection target for each Struo route. Explicit collection runs between rounds, outside build timers; `maintenance.jsonl` records commands, durations and reclaimed bytes. Cargo keeps its native retention policy. Report both the build times and the cost of collection.

`--state-max-size` controls a separate disk budget for rustc incremental state. The driver sets 16 GiB unless overridden. Struo itself requires an explicit budget when you enable this feature. **Do not use 2 GiB to measure warm shared-library edits on this Codex revision.** In the 3.5.1 comparison, every shared edit reset all 41 compiler-state directories. The CLI-only edits had no resets.

Run `python3 benchmarks/codex/audit-state.py RESULTS/incremental` after a managed run, or point it at the `incremental/` directory extracted from a retained `raw.tar.gz`. It matches sampled compiler timestamps to session logs, excluding preparation, no-ops and recovery builds. The sum of committed bytes counts each directory at commit time, even if Struo later evicted it. A reset means the compiler started without that state. No reset means the state was available, not that rustc reused every object.

Include new production files in the source patch with `git add -N` before running; the driver refuses untracked files under `crates` rather than silently omitting them from executable provenance.

### Larger-orb local-edit measurements

Two separate six-round pairs completed on a 16-CPU Linux orb with about 31 GiB RAM, physical ext4 workload storage and Rust 1.99.1. Both use unpublished Struo revision `6a1c3bc8` plus retained compiler-state compatibility and tracker transport fixes.

| Separate experiment | Cargo edit median | Struo edit median | Struo/Cargo ratio of medians |
| --- | ---: | ---: | ---: |
| [Opt-in managed incremental](runs/2026-12-15-6a1c3bc8-paired-incremental/README.md) | 15.910082 s | 16.938313 s | 1.064628 |
| [Default stateless](runs/2026-12-15-6a1c3bc8-paired-stateless/README.md) | 18.370357 s | 23.495843 s | 1.279009 |

Struo remains slower on these semantic leaf edits and faster on unchanged builds. These pairs have separate Cargo baselines; do not pool them or treat the two Struo medians as a controlled mode comparison. The reports retain ranges, paired ratios, compiler audits, preparation resets, failures and raw evidence. Struo uses nondefault 4 GiB local cache budgets, with a 2 GiB compiler-state budget in the managed route. Cache collection runs outside build timers; the reports include its cost. Six observations do not support tail-latency claims.

A [separate CPU diagnostic](runs/2026-12-15-6a1c3bc8-input-layers-diagnostic/README.md) identifies inherited-input traversal as a remaining hotspot. The tested empty-wrapper optimization did not establish a gain and was removed; its failed comparison control, source patch and profiles remain available.

The next optimization shares unchanged definition-input groups across targets. Its separate profile attributes 18.67% of CPU samples to visited-layer insertion and flattening, compared with 40.88% in the earlier baseline profile. Those single profiles do not establish a paired wall-time speedup. Two new six-round comparisons retain the remaining edit losses:

| Shared-input-group experiment | Cargo edit median | Struo edit median | Struo/Cargo ratio of medians |
| --- | ---: | ---: | ---: |
| [Default stateless](runs/2026-12-15-6a1c3bc8-input-groups-stateless/README.md) | 17.718693 s | 23.465427 s | 1.324332 |
| [Opt-in managed incremental](runs/2026-12-15-6a1c3bc8-input-groups-incremental/README.md) | 16.419431 s | 17.870532 s | 1.088377 |

These unpublished pairs preserve separate Cargo baselines, the same compiler and physical workload storage, alternating route order, unique marker edits, and artifact recovery checks. Both target 4 GiB for between-round cache collection; the incremental route caps managed state at 2 GiB. The reports retain collection costs, first-sample outliers, recovered preparation download stalls and all raw observations. Neither pair establishes an end-to-end edit speedup from the optimization.

A [Cargo-source and process-lifetime diagnostic](runs/2026-12-15-6a1c3bc8-cargo-source-diagnostic/README.md) separates Struo's remaining engine overhead from compiler/linker work. It retains three instrumented pairs, the initial observer's limitation, and Cargo's build-script dirty-reason trace. At the observed costs, a 5× edit speedup requires reducing compiler/linker time as well as graph overhead; these diagnostic samples do not replace the six-round comparisons above.

The [linker and scheduler diagnostic](runs/2026-12-15-6a1c3bc8-linker-scheduler-diagnostic/README.md) replays identical Codex objects: bundled LLD took a median 8.589 s and mold 3.593 s, with three measured observations each. Cargo can use the same linker, so this is not a Struo-over-Cargo result. A scheduler lookup reduction improved its synthetic loop, but six pairs of actual graph validation measured medians of 3.593 s before and 3.556 s after, too small and variable to establish a reliable wall-time gain. The report retains a rejected eager-compaction experiment and a corrected executable-specific snapshot protocol. Defaults remain unchanged; these diagnostics establish no new end-to-end edit speedup.

### The same mold flags in both tools

The [matched mold comparison](runs/2026-12-15-6a1c3bc8-mold-incremental/README.md) applies the same compiler, `/usr/bin/cc`, mold 2.37.1 and `--threads=16` to Cargo and opt-in incremental Struo on the 16-CPU orb. Six successive root Codex edits had medians of 10.998245 s for Cargo and 12.898658 s for Struo, a 17.28% loss for Struo. Unchanged medians were 0.991476 s and 0.099839 s respectively. These are unpublished measurements with the same nondefault 4 GiB cache and 2 GiB compiler-state budgets described above.

Use `warm-edit.py --rustflags='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16'` to apply the same explicit override to every selected route, including seeds and restore controls. The report retains the compiler/linker audit, maintenance costs and one Struo edit with additional dependency compilation. It also retains separate semantic-edit and missing-output CPU profiles. The latter exposed a redundant local file-staging copy; neither profile belongs to the timed comparison population.

### One-pass local output restoration

The [restoration comparison](runs/2026-12-15-6a1c3bc8-local-stream-fixed/README.md) isolates that copy on the same 1.94 GB Codex binary. Across six alternating pairs, the median CLI restore fell from 9.672904 s to 7.084796 s, a 26.76% reduction, after explicit untimed graph priming. Linux filesystem-output counts fell by 49.35%. Each timed session visited exactly one cached root action and restored the original bytes and executable version. This is an unpublished Struo-only local-cache experiment; it does not remeasure semantic edits or close the Cargo edit gap above.

The report retains an [order-dependent preparation diagnostic](runs/2026-12-15-6a1c3bc8-local-stream/README.md) and a [disk-space failure](runs/2026-12-15-6a1c3bc8-local-stream-priming-failure/README.md). The completed run clears build receipts before each untimed graph primer and starts with sufficient headroom for the baseline's two temporary copies. No active-cache collection runs between its measurements.

### Keeping watcher history after an output check

The [receipt-to-restore diagnostic](runs/2026-12-15-6a1c3bc8-receipt-position/README.md) reproduces the avoidable graph-cache fallback: reconciling an unchanged output with unsettled metadata could erase the saved watcher position. Preserving that position reduced the affected Codex restore median from 13.218239 s to 7.510334 s across six alternating pairs, a 43.18% reduction. Each patched restore visited one cached action instead of 3,555 and restored identical bytes. This unpublished experiment forces timestamp revalidation; it does not measure fallback frequency or remeasure the Cargo semantic-edit comparison. The report retains both ordinary sequences that did not reproduce the issue, the forced reproduction, all observations and the automatic cache-collection log.

### Cargo comparison with the restoration and watcher fixes

Two new comparisons build the root Codex CLI with the same Rust 1.99.1 compiler, mold flags and 16-CPU affinity. Struo uses the unpublished restoration and watcher-position fixes plus opt-in managed compiler state. The experiments keep separate populations and Cargo baselines:

| Experiment | Cargo edit median | Struo edit median | Struo edit plus following collection median | Struo edit wins |
| --- | ---: | ---: | ---: | ---: |
| [Initial six pairs](runs/2026-12-15-6a1c3bc8-mold-receipt/README.md) | 12.648062 s | 12.183529 s | 12.867344 s | 4/6 |
| [Twenty-pair confirmation](runs/2026-12-15-6a1c3bc8-mold-receipt-20/README.md) | 14.407701 s | 12.921545 s | 12.993267 s | 19/20 |

The confirmation has a 10.32% shorter build median for Struo and unchanged medians of 1.117500 s for Cargo and 0.102246 s for Struo. The initial six-pair lead does not survive adding its following collection. Both reports retain all observations, overlapping ranges, paired ratios, collection costs and marker/version/revert checks. Both use Struo's nondefault 4 GiB cache and 2 GiB compiler-state budgets; Cargo keeps native retention defaults. These successive entry-point edits do not establish a general Cargo speedup, a default-Struo edit win or a 5× edit improvement. Comparing historical medians does not isolate either fix's effect.

### Rejected fingerprint-check and compression candidates

The [next Struo-only diagnostic](runs/2026-12-16-6a1c3bc8-fingerprint-batch/README.md) found no improvement from batching inherited-input fingerprint checks: six alternating root Codex edit pairs measured medians of 12.271342 s before and 12.485140 s after. The candidate won two pairs and was removed. A separate four-observation-per-setting codec probe found no useful compression-time reduction for 21–67% more stored bytes, so compression settings also remain unchanged. The report retains graph controls, CPU profiles, dependency-rebuilding preparation costs, marker/version/byte checks and all raw observations. It does not remeasure Cargo or supersede the comparison above.
