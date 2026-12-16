# Helix graph reuse and Forge workers

The benchmark declared a nonexistent templates directory. Removing that empty pattern made the first development edit 3.78× faster **on the unchanged Struo binary**. Separately, four Forge workers cut the median release app edit from 2.010 to 1.316 seconds and the release library edit from 27.838 to 20.875 seconds. The development app-edit median rose. No scenario showed a 10× median improvement.

## Question and scope

This unpublished diagnostic separates a benchmark correction from a code change. All three routes build `hx` with Struo and Forge v0.2.1. The [previous native comparison](../2026-12-16-942e3c4b-forge-matched-021/RESULTS.md) used the original pattern. Its Struo edit timings include graph replay that this checkout does not need. No native Cargo, Forge CLI, LLVM or shared-cache run enters this comparison.

## Pinned inputs and reproduction

Helix [1a3fdfda](https://github.com/helix-editor/helix/commit/1a3fdfda6dfdda4567af6093a6249bb2bb422fc6), rustc/Cargo 1.100.1, [Forge 349bab09](https://github.com/0xtlt/forge/commit/349bab09df746bb4e036789a39e9a7d60cc1ce93). Both local Struo builds use revision `942e3c4b9debc93a74117384b9f4830422484987` plus unpublished changes, built with `mise exec -- cargo build --release --bin struo`. [Metadata](measure-metadata.json) records binary and plugin hashes, versions, CPU and memory. The previous comparison retains the baseline source; [this patch](struo-source.patch) and [codegen module](rust_codegen.star) identify the candidate.

On a Linux x86-64 AMD EPYC orb with 16 visible CPUs and 15.6 GiB visible memory, every build had the same eight-CPU affinity, eight action slots, 6 GiB reservation budget and 2 GiB local-state cap. Cgroup ceilings were unavailable. The [setup](setup.patch) retains native flags, disables grammar downloads, sets development debug information to zero and replaces Helix's release thin LTO with `lto=false` at opt-level 3. Host tools use LLVM. The Forge CLI store is not used.

1. Original: previous executable, [original manifest](original.toml), one worker.
2. Corrected: same executable, [corrected manifest](struo.toml), one worker. Only `helix-*/templates/**` was removed; the harness checks that those directories do not exist.
3. Four workers: corrected manifest, candidate executable, `FORGE_CODEGEN_THREADS=4` for workspace code generation. Each such action reserves four CPU slots and 2 GiB. External packages retain one worker. This does not set rustc frontend threads. The candidate also logs rejected snapshot diagnostics without changing validation.

Prepare the same disposable checkout, toolchain and plugin as the previous comparison. Copy the original binary to the `baseline` path in [compare.py](compare.py), install the candidate at its release path, apply the setup and corrected manifest, and prefetch locked dependencies. Copy the harness and original manifest to a new results directory and run `mise exec -- python3 <path>/compare.py smoke`, then `measure` from the repository root. The harness uses absolute paths. It rotates the three routes and alternates profile order. Each sequence clears workspace state, build outputs, isolated caches, Forge store and native/probe caches. Dependencies, toolchains and OS page cache remain warm. Edits within a sequence retain their own state. No other builds or profiling ran during measurement.

## Results

Elapsed seconds, median [min–max], **n=3 per cell**. All timings include cache publication and exclude output checks. No samples were dropped. These are exploratory results, with no p95 estimate.

| Development | Original | Corrected | Four workers |
| --- | ---: | ---: | ---: |
| Cold | 31.134 [25.617–33.667] | 31.941 [29.035–41.731] | 34.223 [27.458–54.279] |
| No-op | 0.011 [0.011–0.014] | 0.011 [0.011–0.015] | 0.014 [0.011–0.016] |
| First app edit | 4.496 [4.319–4.887] | 1.189 [1.166–1.211] | 1.338 [1.010–1.357] |
| Second app edit | 4.744 [4.608–4.992] | 1.332 [1.201–1.335] | 1.401 [1.061–1.405] |
| Library edit | 5.820 [5.811–6.975] | 4.173 [3.835–4.827] | 3.620 [3.409–4.387] |
| Revert | 6.269 [5.852–6.862] | 4.515 [4.312–5.409] | 4.186 [3.593–4.286] |

| Release | Original | Corrected | Four workers |
| --- | ---: | ---: | ---: |
| Cold | 53.291 [45.729–57.131] | 46.593 [45.246–49.242] | 43.452 [43.346–49.960] |
| No-op | 0.011 [0.010–0.012] | 0.011 [0.010–0.011] | 0.010 [0.010–0.013] |
| First app edit | 4.447 [4.302–5.571] | 2.010 [1.857–2.039] | 1.316 [1.314–1.604] |
| Second app edit | 4.388 [4.382–5.137] | 2.011 [1.888–2.040] | 1.332 [1.328–1.426] |
| Library edit | 28.201 [27.807–32.152] | 27.838 [25.775–28.689] | 20.875 [19.354–22.978] |
| Revert | 4.588 [4.339–5.098] | 0.663 [0.586–0.705] | 0.694 [0.596–0.699] |

For the first release app edit and library edit, corrected/four-worker ratios of medians are 1.53 and 1.33. Medians of within-round ratios are 1.41 and 1.33. The corresponding development app-edit ratios are 0.89 and 0.89. [All pairs](ratios.json) include both estimators. Cold times overlap and vary widely, including a 54.279-second development build. The cold release `helix_term` command itself fell from 19.901 to 10.147 seconds median, but reserving more CPU slots also reduces concurrent crate builds. Its speedup does not transfer directly to the whole build.

## Correctness and interpretation

All 108 timed builds and 12 candidate smoke builds passed exact version and help checks, including two distinct executable edits, a shared `helix-loader` version suffix and a return to the original output. Smoke and preliminary diagnostic builds overlapped tool compilation and are excluded from all statistics. No runtime benchmark, full Helix suite, cross-platform build or shared-cache test was run.

The original configuration replayed 150 individual expansions on all 24 edits and reverts. Both corrected routes reused the partial graph with zero individual replays on all 48. An additional candidate probe with the original manifest and default worker count recorded one `missing_source` diagnostic on `cargo`. The source pattern matched nothing. No validation was bypassed and no matching source was removed. The preliminary `glob-control` probe used only the baseline despite the inherited method description; its recorded command identifies it. The `rejection` probe ran after measurements.

Use one worker by default. Four workers helped release edits consistently here but did not improve every workload. The findings do not justify a universal speedup claim or a comparison with another tool from a different run.

## Evidence

[Timings](timings.json), [summary](summary.json), [phases](phases.json), [raw archive](raw.tar.gz), [checksums](archive-SHA256SUMS.txt), [build log](build.log) and [test log](tests.log). Extract the archive beside [analyze.py](analyze.py) and run it with `mise exec -- python3` to validate the population and regenerate phase counts and ratios. `compare.py summarize` regenerates wall-time summaries.
