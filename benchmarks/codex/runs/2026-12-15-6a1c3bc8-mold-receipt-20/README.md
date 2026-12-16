# Twenty-pair Cargo confirmation after the receipt fix

Struo's twenty successive root Codex edits had a 12.921545 s median, compared with Cargo's 14.407701 s. Struo wins 19 of 20 pairs; including its following explicit cache collection raises its median to 12.993267 s. These unpublished measurements support a lead for this warm leaf-edit sequence with opt-in compiler state. They do not establish a general Cargo speedup or a 5× edit improvement.

## Pinned inputs and reproduction

Both tools build the root `codex` CLI from [openai/codex](https://github.com/openai/codex) revision `6837a0f91427b6e31a8b360befacdab0552bbc36`. They use Rust/Cargo 1.99.1, GCC 14.2.0 and mold 2.37.1. Struo uses source revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus [source.patch](source.patch), including the watcher-position and one-pass restoration fixes. Its release executable SHA-256 is `85f5fc422a2a6d08f54399b307684c1c3a5f9e275cc6b0bd5a79256a28bb03b3`; the source patch's SHA-256 is `c9899f687aacd73556ea426340995f5352d419ba015ef9d60c4d066be55eb6fa`.

The [build script](build.sh) records `mise exec rust@1.100.1 -- cargo build --release -p struo-cli` and source-patch checks. [source-compiler.txt](source-compiler.txt) identifies Struo's build compiler; both tools compile Codex with Rust 1.99.1. The [launch script](launch.sh) records the executed command and resource checks.

Both routes run sequentially on one Linux x86-64 orb, with affinity to CPUs 0–15, physical ext4 workload storage and no swap. The host exposes about 31 GiB RAM. The shared workload cgroup caps memory at 31,675,383,808 bytes; Struo additionally applies its default two-thirds memory admission budget. Shared host limits do not imply identical scheduling. About 8.1 GiB of shared memory holds idle source-build files. The preparation archive records the ancestor cgroup limit, which the runner's cgroup-root memory field misses.

Cargo retains its native incremental defaults. Struo opts into managed compiler state with a 2 GiB budget and uses `STRUO_CACHE_MAX_SIZE=4GiB`. Explicit collection targets 4 GiB between rounds, outside build timers. Both routes, seeds and restore controls receive the same mold flags. Root compiler invocations retain the project's debug profile, including line-table debug information.

To run another twenty-pair comparison, copy [run.py](run.py) outside this retained evidence directory and use a clean checkout at the pinned Codex revision:

```sh
taskset -c 0-15 python3 run.py /path/to/codex-reference /path/to/new-scratch /path/to/new-results \
  --struo /path/to/struo --source /path/to/struo-source \
  --rust-bin /path/to/rust-1.99.1/bin --rounds 20 \
  --variants cargo incremental --cache-max-size 4GiB --state-max-size 2GiB \
  --rustflags='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16'
```

The measured launch also used `--reuse-scratch`. It follows the [six-pair run](../2026-12-15-6a1c3bc8-mold-receipt/README.md) with unchanged code, flags, resources and harness, while retaining each route's resulting state. It begins with sequential untimed seeds, without another snapshot intervention. A fresh scratch directory will have a different preparation history. Neither seed duration is a cold-build comparison.

The driver alternates tool order. In each round it inserts the same unique `black_box` marker into both checkouts' `codex-rs/cli/src/main.rs`, then builds the root CLI. These observations measure successive edits with retained state, not twenty independent first edits. The confirmation stops at the planned twenty pairs; its results remain separate from the initial six.

## Struo leads this warm edit sequence

| Route and scenario | n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Cargo unchanged | 20 | 1.117500 | 1.024095–1.582222 |
| Incremental Struo unchanged | 20 | 0.102246 | 0.088203–0.428088 |
| Cargo leaf edit | 20 | 14.407701 | 12.548231–16.081174 |
| Incremental Struo leaf edit | 20 | 12.921545 | 11.722965–15.074377 |

The edit ratio of medians is 0.896850, a 10.32% shorter build median for Struo. The median within-round Struo/Cargo ratio is 0.918520. Struo wins 19 of 20 edit pairs and loses round 13, which remains included. The unchanged ratio of medians is 10.929554 in Struo's favor. The ranges overlap; twenty successive samples do not establish production tail latency or equivalence.

The twenty explicit Struo collections took 1.896279 s total, with a 0.036115 s median and a 0.027114–0.642197 s range. The median edit plus its following collection was 12.993267 s, below Cargo's 14.407701 s build median in this run. Cargo keeps its native retention defaults. The build timers include maintenance the tools perform during a build; the separate collection figures account only for the harness's following `cache gc` command.

The six-pair run had a smaller build-only lead, and Struo lost when adding its following collection. Do not pool the populations or omit that result. Cargo's median also differs from earlier comparisons; historical medians cannot isolate the watcher-position fix's effect. The [forced fallback diagnostic](../2026-12-15-6a1c3bc8-receipt-position/README.md) measures that narrower before/after question.

## Compiler and output checks

Both routes passed seed validation, twenty unique edited-artifact checks and a source-revert/missing-output restore. Each edited executable contained its round's marker, changed its hash and printed `codex-cli 0.0.0`. Struo's root action reported a cache miss on each edit. Both checkouts ended with original tracked sources. These checks do not run Codex's test suite or prove full semantic equivalence.

The [compiler audit](compiler-audit.json) compares root cfg sets and direct dependency names by round and checks the explicit mold flags. Both routes use line-table debug information, disabled embedded bitcode and incremental state. Each edited build has a sampled mold invocation with `--threads=16`. Both final binaries' ELF comments identify mold 2.37.1, rustc 1.99.1 and GCC 14.2.0. Metadata and compiler-state paths differ between tools.

Cargo's process samples contain `codex_cli` and `codex` in each edit; Struo's contain `codex` alone. Cargo round 4 also has the same root compiler command under a second PID. The sampler cannot distinguish a repeated compilation from a fork awaiting exec, so this report does not count that observation as another compilation. The audit compares configurations by round and retains both observations. Sampling every 100 ms can miss short-lived processes.

This run covers warm CLI-entry-point edits and unchanged builds with opt-in Struo compiler state and nondefault cache budgets. It has no widely depended-on edit, compiler-option change, removed-source control, cold build or remote-cache measurement. It establishes neither a default-Struo edit win nor a whole-project or cross-project speedup. Compiler and dependency-name checks cover the root invocations, not exhaustive equivalence of all dependency compilations.

## Evidence

- [Metadata](meta.json), [source patch](source.patch), [executed driver](run.py), [launch](launch.sh), [build](build.sh) and [driver log](driver.log).
- [Samples](samples.jsonl), [summary](summary.json), [artifact checks](validations.jsonl), [maintenance](maintenance.jsonl) and [completion record](completed.json).
- [Compiler audit](compiler-audit.json), [audit script](audit.py), [Cargo ELF comments](cargo-elf-comment.txt) and [Struo ELF comments](struo-elf-comment.txt).
- [Summary script](summarize.py), [raw archive](raw.tar.gz), [checksums](checksums.sha256) and [retention script](retain.sh).

Run `python3 summarize.py .` to regenerate the summary. Extract the raw archive outside this directory and run `python3 audit.py /path/to/extracted/codex-mold-receipt-20` to regenerate the compiler and maintenance audit. The archive preserves per-round patches, output, sampled process arguments, session logs and launch/resource records. Session logs include prior activity; use the experiment's UTC start and build records when attributing sessions.
