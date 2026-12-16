# Shared definition inputs with managed compiler state

Six root Codex leaf edits had a 17.870532 s median with opt-in incremental Struo, compared with Cargo's 16.419431 s. The shared-input optimization does not establish an end-to-end edit win in this experiment.

## Pinned inputs and reproduction

Both routes build the root `codex` binary from openai/codex revision `6837a0f91427b6e31a8b360befacdab0552bbc36`, using Rust/Cargo 1.99.1. Struo uses unpublished revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus [source.patch](source.patch), including compiler-state compatibility, tracker transport and shared definition-input-group changes. Its executable SHA-256 is `092987b8738976dd180a32a1c36e4db3e5efa91f28d417cec06d2a34c08a1a77`.

The 16-CPU Linux orb exposes about 31 GiB RAM, a 64 GiB physical ext4 disk and no swap. Both routes use affinity 0–15 and independent workload directories on physical disk. The source-build compiler and target directory occupy RAM and stay idle during timing. [meta.json](meta.json) records the host and available cgroup information.

Use the retained [driver](run.py), pinned Codex checkout and recorded Struo executable:

```sh
taskset -c 0-15 python3 run.py /path/to/codex-reference /path/to/new-scratch /path/to/new-results \
  --struo /path/to/struo --source /path/to/struo-source \
  --rust-bin /path/to/rust-1.99.1/bin --rounds 6 \
  --variants cargo incremental --cache-max-size 4GiB --state-max-size 2GiB
```

The measured run adds `--reuse-scratch`. Preparation archived inactive stateless state, restored the preceding incremental state, and verified both archives against their files before deleting disposable copies. It preserved and removed the obsolete partial graph snapshot and position file before reseeding. Struo's untimed 533.302348 s seed rebuilt dependencies and recovered stalled downloads. Its duration is not a cold-build observation.

The incremental route adds only `[local_execution_state]` with `enabled = true` and `max_size = "2GiB"` to `codex-rs/struo.toml`. Cargo retains its native incremental defaults. Six rounds alternate route order and insert the same unique `black_box` marker into each route's CLI entry point, retaining each route's own state between edits.

## Struo remains slower on edits

| Route and scenario | n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Cargo unchanged | 6 | 1.094280 | 0.969872–4.700353 |
| Incremental Struo unchanged | 6 | 0.099927 | 0.093479–0.136507 |
| Cargo leaf edit | 6 | 16.419431 | 15.646785–46.088105 |
| Incremental Struo leaf edit | 6 | 17.870532 | 16.509060–18.993431 |

The edit ratio of medians is 1.088377, or 8.84% slower for Struo. The median within-round Struo/Cargo edit ratio is 1.067128. The first Cargo no-op and edit took 4.700353 s and 46.088105 s; both remain in the population. Preparation built Cargo before the long Struo seed, so neither the warm page-cache state nor a cause for those first-sample outliers is established. Six observations do not support tail-latency or equivalence claims.

Struo targets 4 GiB for local cache collection and caps managed compiler state at 2 GiB. Collection runs outside build timers; seed data and staging can exceed the collection target. The six collections took 3.906817 s total, with a 0.551141 s median. The median edit plus its following collection was 18.349448 s. Cargo retains native retention defaults.

The preceding [incremental pair](../2026-12-15-6a1c3bc8-paired-incremental/README.md) and the new [stateless pair](../2026-12-15-6a1c3bc8-input-groups-stateless/README.md) have different Cargo baselines and preparation histories. Do not pool them or treat differences between their Struo medians as controlled speedups or regressions. The stateless report retains the separate CPU profile of the shared-input optimization and its limitations.

## Output and compiler checks

Both routes passed seed validation, six changed-artifact checks, and a final source-revert/missing-output restore. Each edited binary contained its unique marker, differed in hash from prior artifacts and printed `codex-cli 0.0.0`. Edited Struo root actions reported cache misses. These checks cover rebuild invalidation and artifact recovery; they do not run Codex's test suite or establish full CLI semantic equivalence.

The 100 ms sampler observed Cargo compiling `codex_cli` and `codex`, and Struo compiling `codex` alone, on each measured edit. It observed no dependency recompilation during those edits. The audit confirmed matching root cfg sets and direct dependency names. Sampling can miss short-lived processes.

This experiment measures successive warm leaf edits with managed state enabled. It does not establish default-mode performance, cold-build speed, widely depended-on edit latency, independent first-edit latency, remote-cache performance or production tail latency.

## Evidence

- [Metadata](meta.json), [build provenance](build-provenance.json), [source patch](source.patch), and [executed driver](run.py).
- [Invocations](samples.jsonl), [summary](summary.json), [artifact checks](validations.jsonl), [maintenance](maintenance.jsonl), and [driver log](driver.log).
- [Raw archive](raw.tar.gz), containing both routes' build output, sampled compiler/linker commands and Struo logs.
- [Compiler audit](compiler-audit.json) and [audit script](audit.py). Extract the raw archive, then run `python3 audit.py .` to regenerate the audit.
- Shared source validation: [graph-analysis tests](../2026-12-15-6a1c3bc8-input-groups-stateless/analysis-tests.log), [scheduler tests](../2026-12-15-6a1c3bc8-input-groups-stateless/scheduler-tests.log), and [release build](../2026-12-15-6a1c3bc8-input-groups-stateless/build.log).
