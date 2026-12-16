# Helix Forge development-build comparison

Forge reduced Struo's median cold dev build by 8.3%, but doubled the time for a semantic shared-library edit. Keep the backend experimental; these results do not support a general faster edit-build claim.

## Question and scope

This unpublished diagnostic measures the Helix `hx` executable with Cargo + LLVM, standalone Forge v0.2.0, Struo + LLVM, and the local Struo + Forge integration. Cargo compiled 231 package units in the recorded cold log; Forge separately reports 289 compiler/store units, which is a different counting convention. This is a larger workload than the earlier ripgrep diagnostic.

The primary population uses normal live filesystem tracking and a stable log-state directory. The [earlier conservative population](../2026-12-14-942e3c4b-forge-dev/RESULTS.md) disables tracking and changes that directory per invocation; its no-op timings do not describe the default live workflow.

## Pinned inputs and reproduction

- Helix: `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`, from https://github.com/helix-editor/helix.
- Struo: local release binary built with `mise exec -- cargo build --release --bin struo`, based on `942e3c4b9debc93a74117384b9f4830422484987` plus the retained dirty-source patch and new codegen module. This is not a published Struo release.
- Forge: published v0.2.0 Linux x86-64 archive, manifest revision `3d67651fed3d7c99d6664f549d66b2c7a3504063`. Release checksums were verified before setup. The selected plugin matches rustc 1.100.1; the LLVM alternative uses LLVM 23.1.5.
- Linux x86-64, 16 AMD EPYC virtual CPUs, about 15.6 GiB visible memory. The cgroup memory ceiling is not exposed in this orb. Exact binary hashes, versions and host memory are in [metadata.json](metadata.json).
- All builds use the dev profile with `debug=0`, prefetched locked dependencies, and grammar downloading disabled. The native `tokio_unstable` and `target-feature=-crt-static` flags remain enabled. This is not the stock full-debug dev profile.
- Cargo and Forge use `-j 8`; Forge additionally receives `FORGE_MAX_MEMORY=4G`. Struo uses a 4 GiB action-reservation budget and its default CPU scheduler. These are documented policies, not identical memory or parallelism enforcement.
- Cargo retains its native incremental defaults. Struo's LLVM path enables local execution state with a 2 GiB storage cap. The current external-backend integration disables product compiler state, keeps host tools on LLVM, and uses one Forge codegen thread per action. The standalone Forge CLI keeps its own frontend, scheduling, store and fallback policies.

[measure.py](measure.py) retains the executed harness. It runs three rotated tool-order rounds. Each cold seed is followed by no-op, executable version-prefix change #1, prefix change #2, a version-constant change in the widely used `helix-loader` library, and a revert. Every build executes the expected version and help checks after the timer. Workspace outputs, local Struo CAS, Cargo output and the Forge Rust store are removed before cold timers; source edits and cache resets are outside the timer. Toolchains, fetched dependencies and OS page caches remain warm. No network cache is used.

To reproduce the primary population, prepare the pinned Helix checkout at the paths in the harness, apply [setup.patch](setup.patch), install the exact Forge release and matching plugin, copy [struo.toml](struo.toml), and run the harness from the Struo repository through `FORGE_BENCH_LIVE=1 mise exec -- python3 ...`. Choose a new output directory: the harness refuses an existing one.

## Results

Seconds, median of three observations per cell. Ranges and every observation are retained in [summary.json](summary.json) and [timings.json](timings.json). No build p95 is reported with three samples. Ratios below are ratios of medians, not paired-ratio estimates.

| Scenario | Cargo + LLVM | Standalone Forge* | Struo + LLVM | Struo + Forge |
| --- | ---: | ---: | ---: | ---: |
| Cold Rust/output state | 18.545 | 16.960* | 21.003 | 19.265 |
| No-op | 0.072 | 0.075 | 0.009 | 0.010 |
| First executable edit | 1.419 | 6.028 | 3.588 | 3.416 |
| Second executable edit | 1.433 | 1.450 | 3.661 | 3.484 |
| Shared-library edit | 2.555 | 7.737 | 4.762 | 9.882 |
| Revert both edits | 2.573 | 2.635 | 5.248 | 8.049 |

*The standalone Forge cold cell is not fully cold: its log reports four C/C++ objects reused and 38 compiled. Forge's native object cache lives under `FORGE_HOME/native-cache`, outside the Rust store reset by the original harness. Do not use 16.960 seconds as a cold comparison. A [separate corrected population](../2026-12-14-942e3c4b-forge-dev-native-cold/RESULTS.md) clears that cache too and repeats the whole standalone Forge edit sequence: cold 32.686 seconds, first executable edit 6.753, second edit 1.839, and shared-library edit 9.240. That follow-up has three samples per cell but does not interleave tools, so it is not a paired comparison. The affected original measurements remain intact here. Struo invokes the plugin directly and does not use Forge CLI's native object cache.

Within Struo, the cold median fell from 21.003 to 19.265 seconds, an 8.3% reduction. Executable edits have overlapping observed ranges, so these three samples do not establish a reliable improvement. A shared-library edit rose from 4.762 to 9.882 seconds, 2.08 times as long. Cargo + LLVM remains faster than either Struo route for actual edits in this workload. Struo's live no-op path is faster than either Cargo wrapper; that advantage is independent of the backend.

## Correctness

All 72 timed builds exited successfully and passed exact version and help checks. The semantic library change appears in the executable's version, and reverting restores the original version. These are observable changes, not comment-only invalidation tests.

The four first-round reverted binaries also passed a terminal test: open a file, insert `FORGE-check`, save, quit, and check exact file bytes and exit status. See [editor-validation.json](editor-validation.json), the retained terminal captures and [editor_check.py](editor_check.py). Standalone Forge's saved binary was subsequently refreshed from the corrected native-cache population and checked again; its origin is recorded there.

An untimed `strace` compiler-argument audit confirmed that Cargo + LLVM and both Struo routes preserve the native cfg/target-feature flags, select the expected backend for `hx`, and produce the expected separately changed version. [compiler-argv-audit.json](compiler-argv-audit.json) retains the executed compiler arguments. LLVM receives incremental-state flags; the Struo Forge product action does not. The initial parser expected the package name instead of the executable's crate name `hx`; it was corrected against the same traces. Audit builds are excluded from all timings.

The full upstream Helix test suite was not run. These checks do not prove debugger quality, complete editor behavior or equivalence of every compiler option.

## Interpretation and limitations

The current integration disables external-backend incremental compiler state. That is a concrete difference to investigate before claiming a faster edit-build loop; this experiment does not isolate it as the sole cause of the slowdown. It also does not isolate compiler backend speed from graph loading, linking, frontend settings or CLI scheduling.

Three samples on one Linux host support this diagnostic only. There are no release-build, optimized-runtime, macOS, Windows, cross-compilation, debug-info or shared-cache performance claims. For an announcement, describe an experimental backend choice with these tradeoffs, or improve and remeasure edits first. Do not claim Struo is generally faster than Forge from this population.

## Evidence

- [metadata.json](metadata.json): hashes, pinned inputs, resource policies and exact commands.
- [timings.json](timings.json), [summary.json](summary.json): all samples, validation status, medians and ranges.
- `raw.tar.gz`: original stdout/stderr, source patches per edit, session logs and per-build validation.
- [setup.patch](setup.patch), [struo.toml](struo.toml): project setup and backend selection.
- [struo-source.patch](struo-source.patch), [rust_codegen.star](rust_codegen.star), [rust_codegen.rs](rust_codegen.rs): exact local integration changes.
- [measure.py](measure.py): executed harness, including the final summary derivation in its `finally` block. Recompute each cell from successful validated entries in `timings.json`, grouping by tool/scenario and taking `statistics.median`, `min` and `max`.
- `validation-traces.tar.gz`: untimed compiler process traces. [audit.py](audit.py) retains the audit program; it reuses traces already present in its disposable workspace.

Only benchmark evidence was added in this testing task. The integration and evidence remain local and uncommitted. Nothing was pushed or announced.
