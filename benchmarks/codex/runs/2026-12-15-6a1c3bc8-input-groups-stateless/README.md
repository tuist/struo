# Shared definition inputs on root Codex builds

Sharing inherited definition-input groups reduced their share of sampled CPU in a separate graph diagnostic. It did not establish a faster stateless leaf-edit build: six Struo edits had a 23.465427 s median, compared with Cargo's 17.718693 s.

## Pinned workload and reproduction

Both routes build the root `codex` binary from openai/codex revision `6837a0f91427b6e31a8b360befacdab0552bbc36`, using Rust/Cargo 1.99.1 and the bundled LLD. Struo uses unpublished revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus [source.patch](source.patch). The patch includes the earlier compiler-state compatibility and tracker transport fixes, followed by the shared-input-group optimization. The executable SHA-256 is `092987b8738976dd180a32a1c36e4db3e5efa91f28d417cec06d2a34c08a1a77`.

The same larger Linux orb exposes 16 logical CPUs and about 31 GiB RAM, with a 64 GiB physical ext4 disk and no swap. Both routes use affinity 0–15 and independent checkouts and caches on physical disk. The source-build compiler and build directory occupy RAM and remain idle during measurement. [meta.json](meta.json) records the host, toolchains, affinity, storage and available cgroup information.

Run the retained [driver](run.py) with the pinned Codex checkout, the recorded Struo executable and a new results directory:

```sh
taskset -c 0-15 python3 run.py /path/to/codex-reference /path/to/new-scratch /path/to/new-results \
  --struo /path/to/struo --source /path/to/struo-source \
  --rust-bin /path/to/rust-1.99.1/bin --rounds 6 \
  --variants cargo stateless --cache-max-size 4GiB --state-max-size 2GiB
```

This run adds `--reuse-scratch` to reuse the preceding experiment's prepared workload. Preparation preserved and removed the partial graph snapshot and its position file before changing executables, allowing Struo to retain the new derivation. Both routes then completed untimed seeds. The driver alternates tool order, applies the same unique `black_box` marker to each route's CLI entry point, and retains each route's state across successive edits. Cargo keeps its default incremental compiler state; stateless Struo does not.

## The edit comparison retains the loss

| Route and scenario | n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Cargo unchanged | 6 | 1.159533 | 0.982151–1.255021 |
| Struo unchanged | 6 | 0.109441 | 0.105928–0.118650 |
| Cargo leaf edit | 6 | 17.718693 | 15.957362–28.362025 |
| Struo leaf edit | 6 | 23.465427 | 22.340413–24.611468 |

Struo's edit ratio of medians is 1.324332, or 32.43% slower. The median within-round Struo/Cargo edit ratio is 1.344137. Six observations do not support a tail-latency or equivalence claim. The first Cargo edit took 28.362025 s and remains in the population.

Struo targets 4 GiB for local cache collection between rounds. Collection takes place outside build timers; seed data and temporary staging can exceed that target. Six collections took 3.743740 s in total, with a 0.555354 s median. The median edit plus its following collection was 24.029378 s. Cargo retains its native retention policy. The 2 GiB managed-state parameter does not affect this stateless route.

The preceding, separate [stateless comparison](../2026-12-15-6a1c3bc8-paired-stateless/README.md) measured a 23.495843 s Struo edit median. Its Cargo baseline differs. The two runs do not establish an end-to-end speedup from this optimization.

## The graph diagnostic shows less traversal CPU

The graph snapshot contains 5,984 targets and 1,243 definition lists, plus 1,182 common definitions. One list serves 1,875 targets and another serves 970. The scheduler now shares an input-layer group for unchanged members of the same definition list. Traversal can skip that whole group after visiting it once. The scheduler still reads each dependency edge to preserve reader counts, providers and action digests, and replaces a group when its members change.

A separate unchanged-source profile, with only the root build receipt removed, completed in 3.718978 s with a root cache hit. Visited-layer set insertion accounted for 13.17% of CPU samples, and flattening itself for 5.50%. The preceding [baseline profile](../2026-12-15-6a1c3bc8-input-layers-diagnostic/baseline-perf.txt) recorded 28.75% and 12.13%, respectively, with a 4.151562 s invocation. These are separate single profiles with different preparation histories, not a paired wall-time speedup measurement. CPU sample shares are not wall-time percentages.

The graph-analysis test run passed 338 tests and skipped seven ignored tests. Coverage includes input precedence, shared definition lists, early-to-final output replacement, cached outcomes, randomized layered graphs and a 300,000-layer flatten/drop case. The production release build and formatting check also succeeded.

## Output and compiler checks

Both routes passed seed checks, six changed-artifact checks and the final source-revert/missing-output restore. Each edit produced a different artifact hash containing its unique marker, and each artifact printed `codex-cli 0.0.0`. Edited Struo root actions reported cache misses. These checks test rebuild invalidation and artifact recovery; they do not establish full CLI semantic equivalence or run Codex's test suite.

The 100 ms process sampler observed Cargo compiling `codex_cli` and `codex`, and Struo compiling `codex` alone, on each edit. It observed no dependency recompilation. The compiler audit confirmed matching root cfg sets and direct dependency names. Sampling can miss short-lived processes.

This experiment covers successive warm leaf edits and no-ops. It does not measure cold builds, widely depended-on edits, independent first edits, remote caching, or published-release performance.

## Evidence

- [Metadata](meta.json), [build provenance](build-provenance.json), [source patch](source.patch), and [executed driver](run.py).
- [Invocations](samples.jsonl), [summary](summary.json), [output checks](validations.jsonl), [cache maintenance](maintenance.jsonl), and [driver log](driver.log).
- [Compiler audit](compiler-audit.json) and [audit script](audit.py). Extract the raw archive, then run `python3 audit.py .` to regenerate the audit.
- [Raw build evidence](raw.tar.gz), containing both routes' compiler observations, output and Struo session logs.
- [Graph CPU report](graph-perf.txt), [profile archive](graph-profile.tar.gz), [profile driver](profile.py), [analysis tests](analysis-tests.log), [scheduler tests](scheduler-tests.log), and [release build](build.log).
