# Root Codex CLI: Cargo and stateless Struo

This unpublished development-build experiment measures six successive semantic leaf edits to the root Codex CLI. Cargo's edit median was 18.370357 s; default stateless Struo's was 23.495843 s. Struo remains slower on these edits.

## Pinned inputs and reproduction

Both routes build `codex` from openai/codex revision `6837a0f91427b6e31a8b360befacdab0552bbc36` with Rust/Cargo 1.99.1. Struo uses revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus [source.patch](source.patch), including compiler-state compatibility and long socket-path fixes. Its executable SHA-256 is `fce6f4cd157261ea71162ac08e7bcb8e2bb7b732aad5a8dedc80012c3d6994ea`. This is not a published-release benchmark.

The larger Linux orb exposes 16 logical CPUs and about 31 GiB RAM, with a 64 GiB physical ext4 disk and no swap. Both routes use CPU affinity 0–15, separate checkouts and caches on physical disk, the same compiler, and minimal environments without inherited compiler/profile overrides. The source-build compiler and target directory occupy RAM but stay idle during timing. The driver could not read `memory.max` or `cpu.max`; [meta.json](meta.json) records the visible host, affinity and available cgroup data.

Use the retained [run.py](run.py), a clean checkout at the pinned Codex revision, the recorded Struo source/executable, and a new results directory:

```sh
taskset -c 0-15 python3 run.py /path/to/codex-reference /path/to/new-scratch /path/to/new-results \
  --struo /path/to/struo --source /path/to/struo-source \
  --rust-bin /path/to/rust-1.99.1/bin --rounds 6 \
  --variants cargo stateless --cache-max-size 4GiB --state-max-size 2GiB
```

The measured run reused prepared scratch with `--reuse-scratch`; the commands and environments for each invocation appear in [samples.jsonl](samples.jsonl). Seeds precede timing. The driver alternates route order, inserts the same unique `black_box` marker into each route's CLI entry point, and retains each route's own state across successive edits. Cargo retains incremental compiler state; stateless Struo does not.

## Six edit pairs retain the remaining loss

| Route and scenario | n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Cargo unchanged | 6 | 1.207238 | 1.046192–3.558012 |
| Struo unchanged | 6 | 0.120559 | 0.105623–0.139942 |
| Cargo leaf edit | 6 | 18.370357 | 16.778606–31.742748 |
| Struo leaf edit | 6 | 23.495843 | 21.791050–25.066284 |

The edit ratio of medians is 1.279009, or 27.90% slower for Struo. The median of the six within-round Struo/Cargo edit ratios is 1.265219. These are different statistics. Six observations do not support a tail-latency or equivalence claim; the 31.742748 s Cargo observation remains in the population.

Struo's local CAS budget is 4 GiB. Explicit cache collection between rounds took 3.325247 s total, with a median of 0.266941 s. The median Struo edit plus its following collection was 23.877484 s. Build timers exclude collection; [maintenance.jsonl](maintenance.jsonl) retains its cost. Cargo retains native retention defaults. The 2 GiB managed-state setting does not affect this stateless route.

## Correctness and compiler checks

Both routes passed seed validation, six changed-artifact checks, and a final source-revert/missing-output restore. The driver checks the changed binary's hash, embedded edit marker and successful `codex-cli 0.0.0` output. Edited Struo root actions were cache misses. These checks do not run Codex's test suite or establish full semantic equivalence.

The 100 ms process sampler observed Cargo compiling `codex_cli` and `codex` on each edit, and Struo compiling `codex` only. It observed no dependency recompilation. The root compiler commands share line-table debugging, disabled bitcode, empty cfg sets and the same 78 direct dependency names; all sampled links use the bundled rust-lld. Sampling can miss short-lived processes. See [compiler-audit.json](compiler-audit.json).

## Preparation and limits

Earlier three-route attempts exhausted storage and Cargo's linker exited with SIGBUS. Disk pressure is a plausible explanation, not a proven cause. The [preceding failed attempt](../2026-12-15-6a1c3bc8-local-edits/README.md) also reused semantic markers, so its cache-hit edits cannot join this population.

Preparation preserved and removed obsolete partial graph snapshots from disposable Struo state. Their keys differed from the current resolution metadata seed keys, preventing replacement by another derivation; the initial derived graph also exceeded the snapshot size limit. Fresh seeds produced reusable partial snapshots of about 9.1 MiB. This reset is preparation, not a production cache-policy fix. The inactive incremental workload was archived outside timing so active workload storage fit on the host.

This measures a leaf-edit sequence with warm dependencies under the stated retention budget. It does not measure cold builds, widely depended-on edits, independently restored first edits, remote caching, or production tail latency. The [incremental comparison](../2026-12-15-6a1c3bc8-paired-incremental/README.md) is a separate experiment with its own Cargo baseline. Do not pool the runs or compare their Struo medians as a controlled mode comparison.

## Evidence

- [Metadata](meta.json), [build provenance](build-provenance.json), [source patch](source.patch), and [executed harness](run.py).
- [All timed invocations](samples.jsonl), [summary](summary.json), [output validations](validations.jsonl), [maintenance](maintenance.jsonl), and [driver log](driver.log).
- [Raw archive](raw.tar.gz) retains `cargo/` and `stateless/` build output, Struo session logs, sampled compiler/linker arguments and response files. All 153 archived files passed SHA-256 comparison against their originals before cleanup.
- [Compiler and maintenance audit](compiler-audit.json), regenerated by extracting `raw.tar.gz` and running `python3 audit.py .` from this directory.
- Compiler-state and socket before/after regression logs, plus `semantic-smoke.log`, retain the separate fix validation. These are not timing samples.
