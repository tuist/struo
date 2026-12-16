# Forge cold-build and app-edit overhead

The earlier large Forge penalty did not reproduce consistently. In this follow-up, managed Forge and LLVM have close cold and app-edit medians, but three samples do not establish parity. About 3.5 seconds of a 4.4-second Forge app edit happens outside the final compiler command, making Struo's surrounding work the larger optimization opportunity.

## Question and scope

This unpublished diagnostic investigates the remaining cold-build and app-only edit costs after [enabling Forge incremental state](../2026-12-15-942e3c4b-forge-incremental/RESULTS.md). It uses one identical Struo executable for all four routes, then separately replays real compiler commands with phase timing enabled. There are no production-code changes in this follow-up.

The workload is Helix's `hx` executable. It does not compare Cargo or the standalone Forge CLI, measure shared-cache performance, or support a general faster-build announcement.

## Pinned inputs and reproduction

- Helix: https://github.com/helix-editor/helix at `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`.
- Forge: https://github.com/0xtlt/forge, published v0.2.0, revision `3d67651fed3d7c99d6664f549d66b2c7a3504063`. The Linux x86-64 archive passed its release SHA-256 checksum check. The installed plugin hash matches the preceding investigation.
- Struo: the same unpublished release binary used as the preceding investigation's patched executable, based on `942e3c4b9debc93a74117384b9f4830422484987` and the retained local integration. Its SHA-256 is `2856d071b0690f814d7e3ad2d1f91f333878f9a0cc4f18d7e52a6070392f5acc`. Build origin: `mise exec -- cargo build --release --bin struo`; see the preceding run's [build log](../2026-12-15-942e3c4b-forge-incremental/build-patched.log).
- rustc 1.100.1, LLVM 23.1.5, matching Forge plugin. Linux x86-64, 16 visible virtual CPUs, about 15.6 GiB visible memory. [metadata.json](metadata.json) and [host.txt](host.txt) retain exact versions, host and hashes. The cgroup CPU and memory ceilings are not exposed in this orb.
- Dev `debug=0`, locked prefetched dependencies, grammar downloading disabled, native `tokio_unstable` and `target-feature=-crt-static` flags retained. This is not a full-debug development profile.
- Eight CPU slots, a 4 GiB action-reservation budget, and a 2 GiB incremental-state storage cap. Forge receives `FORGE_LTO=0` and `FORGE_CODEGEN_THREADS=1`; build scripts, procedural macros and host dependencies remain on LLVM.
- Live tracking is enabled with a stable log-state directory. No remote cache or Forge CLI store is used. Toolchains, fetched dependencies and OS page caches remain warm.

[measure.py](measure.py) runs three rotated variant orders. Each variant starts with empty workspace outputs and isolated Struo CAS, then runs no-op and two semantic version-prefix edits. Edits and artifact checks sit outside the timer. Managed routes enable the existing workspace opt-in; stateless routes disable it globally. This differs slightly from the preceding run's Forge stateless route, which retained one host-side state directory under the old guard.

To reproduce, prepare the pinned checkout and exact toolchain at the paths in the harness, apply [setup.patch](setup.patch), copy [struo.toml](struo.toml), and install the matching Forge plugin. Supply the retained Struo source patch and new codegen module, or the binary identified above. Select a new results destination and run the harness through `mise exec -- python3` from the Struo repository. It refuses an existing destination. No other builds, profilers or renderers ran alongside the timed population.

## Results

Seconds, median [minimum–maximum], **n=3 per cell**. All 48 builds succeeded and passed exact version and help checks. No p95, equivalence or parity claim is supported.

| Scenario | LLVM managed | LLVM stateless | Forge stateless | Forge managed |
| --- | ---: | ---: | ---: | ---: |
| Cold outputs and action cache | 27.849 [27.737–43.369] | 26.997 [22.353–30.499] | 24.641 [24.545–25.559] | 28.596 [27.232–29.815] |
| Warm no-op | 0.011 [0.011–0.012] | 0.011 [0.010–0.011] | 0.011 [0.010–0.011] | 0.012 [0.011–0.013] |
| First app edit | 4.244 [4.143–4.417] | 4.417 [4.174–4.543] | 4.642 [4.217–4.897] | 4.451 [4.328–4.564] |
| Second app edit | 4.132 [4.095–4.379] | 4.413 [4.403–4.565] | 4.650 [4.124–4.958] | 4.354 [4.288–4.417] |

For managed routes, Forge/LLVM ratios of medians are 1.027 cold, 1.049 for the first edit and 1.054 for the second. The corresponding medians of within-round ratios are 1.027, 1.049 and 1.047. These are separate estimators, not guaranteed overheads.

The previous managed Forge medians, 44.4 seconds cold and 6.8–7.2 seconds per app edit, are not stable estimates of its cost here. This run's `/proc/stat` counters record host scheduling variation: the 43.369-second LLVM cold outlier coincides with 14.0% of aggregate virtual-CPU ticks reported as steal time. Most other cold samples report 0.2–3.4%. These counters demonstrate variation in this population; they do not establish what caused every earlier slow sample, whose steal counters were not recorded. No outliers were dropped or normalized away.

## App edits spend most time outside the compiler

The ordinary build logs, without phase-timing flags, separate the final compiler command from the enclosing build:

| First app edit | LLVM managed | Forge managed |
| --- | ---: | ---: |
| Whole build, median seconds, n=3 | 4.244 | 4.451 |
| Final compiler command, median seconds, n=3 | 0.804 | 0.803 |
| Everything outside that command, median seconds, n=3 | 3.440 | 3.550 |
| State preparation, median seconds, n=3 | 0.001 | 0.001 |
| Command exit to action completion, median seconds, n=3 | 0.144 | 0.111 |

The compiler-command measurement includes its shell wrapper and pipe handling. The last row is part of the outside-command time, not an additional cost. Every app edit runs the same three command actions: the executable compiler and two build-script runs. No extra product crates recompile. Struo's state preparation is not a seconds-long bottleneck in this case.

Separate serial compiler replays retain the observed arguments and selected compiler environment, use private outputs and fresh private incremental state, and then apply two successive semantic app edits. The replays run on eight CPU-affinity slots, with `-Ztime-passes` and Forge's own timing hooks. They bypass Struo's graph/cache work and are diagnostic samples, not additional end-to-end observations.

| Instrumented direct replay | LLVM | Forge |
| --- | ---: | ---: |
| App semantic edit #1, total compiler wall seconds, one observation | 0.528 | 0.436 |
| App semantic edit #2, total compiler wall seconds, one observation | 0.520 | 0.442 |
| Reported codegen-crate interval, edit #1 / #2 | 0.105 / 0.100 | 0.101 / 0.106 |
| Reported linker interval, edit #1 / #2 | 0.342 / 0.337 | 0.261 / 0.264 |

Both replayed edit sequences produced the exact expected executable version. Forge's own timing log records only about 10 milliseconds of accumulated native-code generation work for each warm edit. Its broader backend interval is about 0.114–0.116 seconds; linking is about 0.263–0.265 seconds. Native work, backend wall intervals and nested rustc timing labels must not be added together. Some generic rustc SSA labels retain names such as `LLVM_passes` even with Forge selected; they do not mean Forge secretly used LLVM code generation.

The surrounding Struo work includes graph revalidation, cache checks, build-script handling, input/output validation, capture and persistence. Logs establish the combined cost, not an exact CPU attribution to each function. Capture-build I/O samples are retained as supporting diagnostics, but those builds also touch the library and must not be presented as app-only profiles. The next investigation should profile these Struo paths without weakening validation or hiding cache publication outside the timer.

## The benchmark declares source edits as graph changes

The retained benchmark manifest puts `helix-*/src/**` in the `cargo_workspace` target's `srcs` and leaves `resolver_inputs` unset. The target-kind contract defaults resolver inputs to `srcs`, so the graph resolver reads and records the contents of those Rust sources. An edit to the executable's main source therefore invalidates the recorded graph inputs, even though it does not change the dependency graph. This is a property of this explicit benchmark configuration, not evidence that every native Cargo project takes the same path.

All 24 retained app-edit logs, across both backends and state modes, confirm the same fallback: two graph-input invalidation messages, no stored settled graph, and 149 remembered deferred graph expansions replayed. These are cached graph records, not 149 compiler invocations. The replay continues after the executable action completes.

| First semantic app edit, n=3 | LLVM managed | Forge managed |
| --- | ---: | ---: |
| Cached graph expansions, every sample | 149 | 149 |
| Target records summed across cached expansions, every sample | 5,324 | 6,685 |
| App action complete to session end, median [min–max], seconds | 0.884 [0.846–0.946] | 0.939 [0.715–1.170] |

The summed records include overlapping graph snapshots; they are not unique targets. Forge's host variants increase this replay payload by about 26%. The code path reconstructs cached targets and validates their observations before returning each hit, and the scheduler finishes all reachable work before returning. These facts explain why a smaller compiler-codegen interval can disappear inside a larger graph workload. They do not assign an exact fraction of the roughly 0.2-second backend difference to decoding or validation, nor establish that the small difference is stable.

The next controlled experiment should narrow graph-resolution inputs to the actual manifests and configuration, while retaining source files as compilation inputs, and verify source edits, added or removed targets and build-script changes before comparing timings again. This follow-up only analyzes existing evidence; it does not claim a measured speedup from that configuration change. Run `mise exec -- python3` with [analyze_replay.py](analyze_replay.py) to regenerate [graph-replay-attribution.json](graph-replay-attribution.json) directly from the unchanged raw archive.

## Cold builds pay for host variants and preparing future reuse

All cold LLVM routes execute 333 command actions; Forge routes execute 388. The net 55 additional commands come from separating LLVM host dependencies from Forge product dependencies. Identifier comparison finds 63 added host-side commands and eight replaced normal identifiers, not 55 additional packages. [cold-action-difference.json](cold-action-difference.json) retains the exact sets. This split protects build scripts and procedural macros from unsupported backend behavior; removing it indiscriminately would reverse the integration's safety policy.

Cold compilation also initializes state that later edits can reuse. A separate instrumented control compiles the same large `helix_term` library with and without `-C incremental`, using empty output/state directories and unchanged dependency artifacts:

| Single-library cold diagnostic, one observation per mode | LLVM | Forge |
| --- | ---: | ---: |
| No incremental state, seconds | 5.034 | 4.943 |
| Fresh incremental state, seconds | 5.706 | 5.566 |

The incremental mode adds about 0.6–0.7 seconds here. Its cost occurs inside rustc, including tracking and retaining reusable compiler work, rather than Struo taking seconds to open a state directory. This is a single-library diagnostic, not a decomposition of the entire cold-build difference. The whole-build Forge medians are 24.641 seconds stateless and 28.596 seconds managed. Disabling state globally to favor cold results would give up the shared-library edit benefit established in the preceding investigation.

Forge's narrower code-generation work cannot remove parsing, type checking, borrow checking, linking, additional host builds or Struo bookkeeping. The large library's direct compiler profile still spends most wall time outside its codegen-crate interval. This development workload does not demonstrate a fivefold whole-build benefit from changing backends.

## Correctness, limitations and delivery

Every timed build passed exact version and help checks after the timer, and both successive semantic prefixes appeared in the executable. All six direct app compiler replays, including their initial cold seeds, passed their exact version checks. Both library-mode controls produced the expected rlib artifacts. The [preceding state-safety checks](../2026-12-15-942e3c4b-forge-incremental/correctness.json) cover dependency changes, source removal, compiler cfg changes, backend switches and a clean rebuild; they were not rerun here because no production behavior changed.

The first untimed Forge library replay failed because the profiling harness did not create a configuration-suffixed output directory. Its failed record and diagnostics remain intact. The corrected harness creates all declared replay output parents, and the Forge diagnostics succeeded in a separate retry directory. This failure is excluded from the successful diagnostic comparisons and never entered the 48-build timed population.

No upstream Helix test suite, full-debug, release-runtime, macOS, Windows, cross-compilation or remote-cache comparison ran. Three samples, host variation and sequential diagnostic replays do not establish parity or support a general speed announcement. Keep LLVM as the default and Forge as an experimental opt-in. The next sizeable app-edit opportunity lies outside the compiler command; its precise internal CPU attribution remains open.

Only benchmark evidence and its index were added in this follow-up. The existing integration and all new evidence remain local and uncommitted. Nothing was pushed, released or announced.

## Evidence

- [metadata.json](metadata.json), [host.txt](host.txt), [struo-source.patch](struo-source.patch), [rust_codegen.star](rust_codegen.star), [rust_codegen.rs](rust_codegen.rs): executable identity, host and local integration snapshot.
- [measure.py](measure.py), [setup.patch](setup.patch), [struo.toml](struo.toml): workload, isolation, exact edits, commands and summary derivation.
- [timings.json](timings.json), [summary.json](summary.json), [paired-ratios.json](paired-ratios.json): all observations, validation status, CPU counters, medians, ranges and paired ratios.
- [phases.json](phases.json), [phase-summary.json](phase-summary.json), [analyze.py](analyze.py): log-derived attribution. Extract `raw.tar.gz` before rerunning the analyzer; it expects the original `raw` directory.
- [cold-action-difference.json](cold-action-difference.json): extra and replaced cold command identifiers.
- `compiler-diagnostics/`, `compiler-diagnostics-retry/`: captured compiler arguments, selected environment, I/O observations, phase logs, native timing TSVs and replay validation. [compiler-phase-summary.json](compiler-phase-summary.json) summarizes the logs without discarding the failed attempt.
- [profile-initial.py](profile-initial.py), [profile.py](profile.py), [cold_library.py](cold_library.py), `cold-library-modes/`: executed profiling harnesses and cold-mode controls. Invoke the corrected Forge retry with `mise exec -- python3 .../profile.py retry forge` after preparing the fixture. These scripts refuse existing destinations.
- [previous-phases.json](previous-phases.json), [analyze_previous.py](analyze_previous.py): attribution derived from the preceding population, kept separate from this run.
- `raw.tar.gz`, `raw-sha256.json`: original stdout/stderr, session logs, per-edit patches and artifact validations. Archive contents were verified against every original file hash before removing loose copies.
