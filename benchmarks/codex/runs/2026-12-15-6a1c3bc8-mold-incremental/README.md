# Cargo and Struo with the same mold linker

Struo's six root Codex leaf edits had a 12.898658 s median with mold, compared with Cargo's 10.998245 s. Struo remains slower on these edits. Its unchanged-build median was 0.099839 s, compared with Cargo's 0.991476 s.

## Pinned inputs and reproduction

Both routes build the root `codex` CLI from openai/codex revision `6837a0f91427b6e31a8b360befacdab0552bbc36`. They use Rust/Cargo 1.99.1, GCC 14.2.0 and mold 2.37.1. Struo uses unpublished revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus [source.patch](source.patch), including the tracker, shared-input-group, compiler-state compatibility and scheduler lookup changes. Its release executable SHA-256 is `cd4983a72b8919b452051b3a6a0f936d029044b8f41a49ed858ce4ca6d53cf29`.

The 16-CPU Linux orb exposes about 31 GiB RAM, a 64 GiB physical ext4 disk and no swap. Both routes use CPU affinity 0–15 and separate workload directories on that disk. The source-build compiler and build outputs occupy RAM and remain idle during timing. [meta.json](meta.json) records the host and cgroup information. The source build used `mise exec rust@1.100.1 -- cargo build --release -p struo-cli`, with the separate source-build target directory.

The [executed driver](run.py) accepts an explicit `--rustflags` override and applies it to both tools, their seeds and their restore controls. Copy it outside this retained evidence directory, then run:

```sh
taskset -c 0-15 python3 run.py /path/to/codex-reference /path/to/new-scratch /path/to/new-results \
  --struo /path/to/struo --source /path/to/struo-source \
  --rust-bin /path/to/rust-1.99.1/bin --rounds 6 \
  --variants cargo incremental --cache-max-size 4GiB --state-max-size 2GiB \
  --rustflags='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16'
```

The measured command also used `--reuse-scratch`. Preparation removed disposable Cargo build outputs and stale Struo object files to fit both mold seeds on disk. During untimed preparation, it archived incompatible prior graph snapshots before storing a reusable mold snapshot; the raw archive retains those snapshots and the reset timestamp. Neither seed duration is a cold-build comparison.

Cargo retains its native incremental defaults. Struo opts into managed compiler state with a 2 GiB budget. Six rounds alternate tool order and insert the same unique `black_box` marker into each route's CLI entry point. Each route retains its own state between successive edits. This is a warm edit sequence, not six independent first edits.

## Matching linkers does not erase the edit gap

| Route and scenario | n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Cargo unchanged | 6 | 0.991476 | 0.932392–3.930128 |
| Incremental Struo unchanged | 6 | 0.099839 | 0.091841–0.114105 |
| Cargo leaf edit | 6 | 10.998245 | 10.368341–18.866459 |
| Incremental Struo leaf edit | 6 | 12.898658 | 12.171807–16.744078 |

The edit ratio of medians is 1.172792, or 17.28% slower for Struo. The median within-round Struo/Cargo ratio is 1.209569. The unchanged ratio of medians is 9.930769 in Struo's favor. All samples remain in the population, including Cargo's first 18.866459 s edit and Struo's sixth 16.744078 s edit. Six observations do not establish tail latency or equivalence.

Struo targets 4 GiB for between-round cache collection and caps managed state at 2 GiB. Cargo keeps native retention defaults. The six explicit collections took 7.426362 s total, with a 0.627352 s median. The median edit plus its following collection was 13.748279 s. These timings measure builds under the recorded retention policies; they exclude collection from the build timer.

Earlier LLD runs used other binaries and preparation histories. Comparing their medians with these mold medians does not isolate a linker speedup. The [identical-object linker replay](../2026-12-15-6a1c3bc8-linker-scheduler-diagnostic/README.md) answers that narrower question. Mold is available to both Cargo and Struo; this run changes neither tool's defaults.

## Compiler and output checks

Both routes passed seed validation, six changed-artifact checks and a source-revert/missing-output restore. Each edited binary contained its unique marker, changed its hash and printed `codex-cli 0.0.0`. Edited Struo root actions reported cache misses. These controls do not run Codex's test suite or prove full semantic equivalence.

The [compiler audit](compiler-audit.json) confirms matching root cfg sets and direct dependency names. Root invocations use line-table debug information, disabled embedded bitcode, incremental state and the same explicit linker flags. Sampled `mold`/`ld.mold` invocations in each measured edit include `--threads=16`. Both resulting binaries' ELF comments identify mold 2.37.1 and rustc 1.99.1. Metadata names and compiler-state paths differ between tools.

Cargo compiled `codex_cli` and `codex` in all six sampled edits. Struo compiled `codex` alone in edits 1–5. In edit 6 it also compiled two CLI build-script targets and `codex_cli`. The session log records cache-variant misses for these extra actions after the preceding collection removed 6,198 entries. The retained data does not identify which entries collection deleted, so it does not establish eviction as the cause of each miss. The slower sample remains included. The 100 ms process sampler can miss short-lived processes.

## Separate profiles guide the next optimization

An instrumented semantic edit took 14.930171 s; an instrumented missing-root-output restore took 9.760467 s. Both passed artifact validation. They are diagnostics collected after timing, not additional benchmark observations.

The edit profile attributes 5.69% of sampled process-tree CPU inclusively to inherited-input flattening and 6.46% self CPU to a zstd fast-compression symbol. The missing-output profile attributes 18.02% inclusively to flattening and 13.40% to the sampled zstd decompression path. Percentages describe sampled CPU, not portions of elapsed time. The root output is about 1.94 GB, so avoiding another full staging copy is a separate target from reducing graph work.

A proposed ancestor-path lookup optimization passed 256,000 randomized differential cases and improved its synthetic workload. The representative edit profile did not show that path above its 0.1% inclusive reporting threshold. The experiment was removed; its [model](rejected-path-model.rs) and [observations](rejected-path-model.jsonl) remain available. A synthetic gain alone does not justify adding engine complexity.

## Evidence

- [Metadata](meta.json), [source patch](source.patch), [executed driver](run.py) and [driver log](driver.log).
- [Samples](samples.jsonl), [summary](summary.json), [artifact validation](validations.jsonl) and [maintenance](maintenance.jsonl).
- [Compiler audit](compiler-audit.json), [audit script](audit.py), [Cargo ELF comments](cargo-elf-comment.txt) and [Struo ELF comments](struo-elf-comment.txt).
- [Edit flat profile](edit-profile-flat.txt), [edit inclusive profile](edit-profile-inclusive.txt), [missing-output flat profile](missing-profile-flat.txt) and [missing-output inclusive profile](missing-profile-inclusive.txt).
- [Raw archive](raw.tar.gz), containing both routes' output, sampled compiler/linker commands, Struo logs, preparation snapshots and separate CPU profiles; [archive checksum](archives.sha256) and [retention script](retain.sh).

Run `python3 summarize.py .` to regenerate the summary from retained samples. Extract the raw archive outside this directory and run `python3 audit.py /path/to/extracted/codex-mold-incremental` to regenerate the compiler audit.
