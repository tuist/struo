# Helix with selective Forge parallelism

Release library edits took 23% less time, cold release builds 14% less and cold development builds 8% less. App edits saved 29 to 47 ms. These are unpublished Struo builds using the same Forge plugin, not a comparison against the Forge CLI or LLVM.

## What changed

The baseline is the [previous four-worker build](../2026-12-16-942e3c4b-forge-workers/RESULTS.md). The candidate shares compatible native libraries between host and target, checks shared definition lists once while retaining per-consumer diagnostics, and requests four rustc frontend threads for optimized workspace libraries. Both use four Forge codegen workers per workspace action and one per external crate. LLVM still compiles build scripts and procedural macros.

In the [first experiment](all-crates/summary.json), we requested frontend threads for all workspace crates. The release library edit fell from 21.706 to 18.480 s but the first release app edit rose from 1.463 to 1.800 s. We narrowed the setting and reran both binaries from scratch. Each experiment has its own baseline measurements. We did not pool them.

## Pinned inputs and reproduction

On December 16, 2026 we built [Helix](https://github.com/helix-editor/helix/commit/1a3fdfda6dfdda4567af6093a6249bb2bb422fc6) `hx` with rustc/Cargo 1.100.1 and [Forge v0.2.1](https://github.com/0xtlt/forge/commit/349bab09df746bb4e036789a39e9a7d60cc1ce93). Struo revision `942e3c4b9debc93a74117384b9f4830422484987` plus each experiment's local patch and untracked codegen module, built via `mise exec -- cargo build --release --bin struo`. [Metadata](measure-metadata.json) includes binary hashes, versions and host details. Both routes used eight CPUs on the same Linux x86-64 AMD EPYC orb, a 6 GiB scheduler budget and 2 GiB managed state limit. Cgroup ceilings were unavailable.

Use the [previous setup](../2026-12-16-942e3c4b-forge-matched-021/RESULTS.md) with this [patch](setup.patch) and [manifest](struo.toml). Keep native Rust flags, disable grammar downloads, use dev debug=0 and release opt-level=3 with LTO off. Prefetch locked dependencies. Put the baseline at `/tmp/forge-matched-021/workers` and the candidate at the release path in [compare.py](compare.py). Copy the harness into a fresh directory and run `mise exec -- python3 <dir>/compare.py smoke`, then `measure` from the repository root. Use the absolute paths in the harness.

Each round starts each profile and route with empty workspace outputs, state and local build caches. Toolchains, dependencies and OS page cache stay warm. No remote cache. Builds run sequentially, reversing route and profile order in round two. Edits retain state within a sequence. Smoke timings are excluded; the initial experiment's smoke overlapped test compilation. Neither timed run overlapped other builds.

## Final results

Median elapsed seconds [min–max], three builds per cell. The last column is the median of the three paired baseline/candidate ratios. Above 1 favors the candidate. No p95 or dropped observations.

| Scenario | Baseline | Selective | Paired ratio |
| --- | ---: | ---: | ---: |
| Dev cold | 31.095 [30.523–31.184] | 28.596 [28.328–29.121] | 1.09 |
| Dev no-op | 0.011 [0.011–0.014] | 0.014 [0.012–0.015] | 0.93 |
| Dev first app edit | 1.117 [1.105–1.126] | 1.081 [1.078–1.097] | 1.03 |
| Dev second app edit | 1.177 [1.163–1.193] | 1.136 [1.124–1.141] | 1.05 |
| Dev library edit | 3.807 [3.732–3.831] | 3.768 [3.749–3.787] | 1.01 |
| Dev revert | 3.890 [3.876–3.939] | 3.867 [3.834–3.884] | 1.01 |
| Release cold | 46.081 [44.947–46.284] | 39.715 [39.217–42.779] | 1.16 |
| Release no-op | 0.010 [0.010–0.012] | 0.011 [0.010–0.014] | 0.91 |
| Release first app edit | 1.453 [1.448–1.468] | 1.424 [1.404–1.441] | 1.02 |
| Release second app edit | 1.461 [1.445–1.462] | 1.414 [1.409–1.484] | 1.03 |
| Release library edit | 21.559 [21.227–21.918] | 16.527 [15.276–17.847] | 1.33 |
| Release revert | 0.660 [0.659–0.681] | 0.628 [0.618–0.674] | 1.07 |

## Correctness and limits

Each experiment passed 72 timed and 12 smoke checks of exact version output and help, including two distinct main edits, a shared library suffix and the revert. Both routes reused the partial graph on all 24 edits and reverts per route in the final run. No individual expansions replayed. We did not run the full Helix suite, compare edited outputs with independent clean rebuilds, measure runtime performance or test other hosts.

Each cold build ran 333 commands instead of 388, with 21 rather than 72 host-suffixed rustc invocations. Stored graph validation fell from 84 to 54 ms median across 24 edits and reverts per route. The release `helix_term` library compiler command fell from 11.318 to 9.108 s median across three library edits. The graph itself also shrank, so the validation gain cannot be assigned to one change. No-op medians rose by 1–3 ms. Three pairs on one machine do not establish a general speedup.

## Evidence

[Timings](timings.json), [summary](summary.json), [ratios](ratios.json), [phase counts](phases.json), [source patch](struo-source.patch), [codegen module](rust_codegen.star), [tests](tests.log), [raw logs and checks](raw.tar.gz). The [initial experiment](all-crates/timings.json) keeps the same files separately. In either directory verify `sha256sum -c archive-SHA256SUMS.txt`, extract `tar -xzf raw.tar.gz`, then run `mise exec -- python3 analyze.py` and `mise exec -- python3 compare.py summarize` to regenerate results.
