# Root Codex CLI: Struo 3.5.1 and Cargo

This comparison uses the published Struo 3.5.1 Linux executable and Cargo 1.99.1 to build the root Codex CLI. It separates default Struo compiler-state policy from opt-in managed incremental state, and CLI entry-point edits from shared-library edits. These measurements describe this Codex revision and configuration, not Rust projects in general.

## Pinned inputs and reproduction

- Codex: `6837a0f91427b6e31a8b360befacdab0552bbc36` from <https://github.com/openai/codex>.
- Struo: published [3.5.1 release](https://github.com/tuist/struo/releases/tag/3.5.1), source `131f97104504a3f9c3f834772e4910a3f398726c`, clean production source. The Linux archive SHA-256 is `0b6caf483051acf157df53f2863b4eaf796c172f51dfecda19c751b089625f12`; the executable SHA-256 is `8118542c35fafc02ab071fb817fc22bd39a5e95793f3284e0bc96c8786743be9`. The release metadata, tag target and guard checksums sit beside this report.
- Both routes: Rust 1.99.1, GCC 14.2, mold 2.37.1, native Codex development profile and identical `RUSTFLAGS=-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16`. Compiler checksums and sampled arguments remain in each population.
- Host: x86_64 Linux, affinity to logical CPUs 0–15, workload memory limit 31,675,383,808 bytes (29.5 GiB), no swap, physical ext4 workload storage. Struo keeps its default two-thirds memory admission policy. Idle source-build files remained on tmpfs and consumed RAM throughout; no other build, renderer or profiler ran alongside timed work. Metadata retains the CPU model, memory snapshots and cgroup limits.
- Native command: `cargo build -p codex-cli --bin codex`. Struo command: `struo --format json build cargo_codex_cli_bin_codex`, each from its own `codex-rs` checkout and isolated home/cache directories.

The [public driver](../../warm-edit.py) accepts a clean pinned reference, new scratch/results directories, the extracted release executable and guards, a clean Struo source checkout at the release revision, and the Rust toolchain directory. Run it on an idle host through `taskset -c 0-15`, with `--variants cargo stateless --rounds 6` for default policy or `--variants cargo incremental --rounds 20` for managed state. Add `--edit-scope build-info --rounds 6` for the shared library, and the exact `--rustflags` above. This run uses `--cache-max-size 4GiB --state-max-size 2GiB`. `--reuse-scratch` retains the matching clean checkouts and each route's state between populations. Use new destinations; never execute a driver inside retained evidence.

The original [launcher](launch.sh) first reuses the separately retained Cargo cold state and builds Struo from empty client downloads/build caches. After the default-policy populations, it removes that disposable Struo route outside timing and creates the incremental route. That route starts empty too, but its seed is not another paired cold comparison because Cargo reuses its existing state. The original incremental CLI attempt stopped on a disk-capacity failure. Its [partial evidence](capacity-failure/README.md) remains separate from the completed populations.

The [rerun launcher](rerun.sh) reseeds and validates the existing Cargo and incremental Struo states before running 20 new CLI pairs, followed by six shared-library pairs. No partial sample enters the rerun. Before restarting, we compressed and verified unrelated historical diagnostics and old engine binaries to recover disk space, without purging either tool's active state. The [cleanup script](compact-scratch.sh) records that operation. Do not pool preparation durations across modes or with warm samples. `preparation/` and `rerun-preparation/` retain resource, disk, process and service snapshots. `cold-cargo/run.py` records the separately executed native cold preparation.

## Results

| Population | Pairs | Cargo no-op (s) | Struo no-op (s) | Cargo edit (s) | Struo edit (s) | Struo edit + collection (s) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| [default-cli](default-cli/README.md) | 6 | 1.313796 | 0.115604 | 12.522353 | 17.720726 | 18.841253 |
| [default-shared](default-shared/README.md) | 6 | 2.348388 | 0.119399 | 78.222908 | 265.164135 | 265.537498 |
| [incremental-cli](incremental-cli/README.md) | 20 | 1.039073 | 0.099676 | 12.636456 | 13.812698 | 13.891490 |
| [incremental-shared](incremental-shared/README.md) | 6 | 2.124276 | 0.106746 | 89.990608 | 325.086127 | 325.327123 |

One cold observation per tool: Cargo **1057.474164 s**; Struo with default compiler-state policy **437.767046 s**.

Each warm population retains its own Cargo baseline. Do not pool them or treat differences between populations as isolated effects of compiler-state policy. The pairs alternate tool order and keep each route's own state across successive unique semantic edits. These are edit sequences, not independent seeded first edits. Six observations support exploratory medians and ranges, not tail-latency claims. The twenty-pair cell also does not establish production tail latency or equivalence.

The edit-plus-collection column adds each Struo edit's following explicit cache collection before calculating the median. Each Struo route uses a nondefault 4 GiB cache collection target; managed compiler state uses a nondefault 2 GiB limit instead of its 16 GiB default. Cargo keeps native incremental compilation and retention. Collection runs outside build timers; its commands, costs and reclaimed bytes remain in every `maintenance.jsonl`. These differences matter when interpreting either a win or a loss.

Cold means an installed toolchain and empty client dependency downloads and build outputs. Both cold commands completed in one invocation. Network conditions and OS page caches were uncontrolled, and Cargo ran first. The dependency work differs: Cargo fetched the patched V8 repository and submodules, while Struo shallow-fetched the repository without its submodules; neither compiled V8 for this artifact. Struo's recovered stalled downloads remain in its seed stderr. The cold observations include this preparation and do not isolate compiler or engine speed.

## Correctness and limits

Each edit inserts an identical, unique `black_box` marker into either `cli/src/main.rs` or the shared `build-info/src/lib.rs`. The driver checks that the resulting binary contains the marker, has a previously unseen hash within that route, and prints `codex-cli 0.0.0` for `--version`. Every edited Struo root reports a cache miss. After each population, the driver reverts the source, deletes each final CLI artifact, rebuilds and checks that the marker has gone and `--version` still succeeds. These separate recovery controls are not warm samples.

The tools do not execute identical action graphs. The compiler audits retain every sampled crate name, root feature/configuration set, extern-crate name and mold thread setting. Cargo's CLI library and build-script freshness policy can cause additional compilation on entry-point edits; the [earlier source diagnostic](../2026-12-15-6a1c3bc8-cargo-source-diagnostic/README.md) explains that behavior. All extra compilation stays in the measurements. Pipelining, incremental state, path remapping and artifact contents can differ. Matching requested output, compiler, profile, linker and resource limits does not prove identical internals or full semantic equivalence.

We did not run the Codex test suite. Marker/hash/version/revert checks establish the narrower controls above. The experiment also does not measure remote-cache service latency, cross-machine reuse, arbitrary source edits, removed dependencies, changed compiler flags or every Cargo feature. Separate Struo regression tests cover state compatibility and output recovery; they are not substitute Codex behavioral tests.

## Evidence

The four linked populations keep every completed warm observation, including outliers, raw commands, source patches, validation results, compiler observations and session logs. Their READMEs explain summary regeneration and checksums. `combined-summary.json` collects their medians and ranges without pooling populations. `cold-cargo/` retains the native cold command, environment, raw logs and artifact validation; the Struo default CLI seed supplies its cold observation. The incomplete disk-capacity attempt remains in `capacity-failure/` and contributes no performance statistic. No slower observation has been removed from the completed populations.
