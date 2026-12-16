# Six-pair Cargo comparison after the receipt fix

Struo's six successive root Codex edits had a 12.183529 s median, compared with Cargo's 12.648062 s. The ranges overlap, Struo wins four pairs, and including its following cache collection raises its median to 12.867344 s. This small run does not establish a reliable edit advantage. The [separate twenty-pair confirmation](../2026-12-15-6a1c3bc8-mold-receipt-20/README.md) keeps its own population and baseline.

## Pinned inputs and reproduction

Both tools build the root `codex` CLI from [openai/codex](https://github.com/openai/codex) revision `6837a0f91427b6e31a8b360befacdab0552bbc36`. They use Rust/Cargo 1.99.1, GCC 14.2.0 and mold 2.37.1. The unpublished Struo release executable uses source revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus [source.patch](source.patch), including the watcher-position and one-pass restoration fixes. Its SHA-256 is `85f5fc422a2a6d08f54399b307684c1c3a5f9e275cc6b0bd5a79256a28bb03b3`; the source patch's SHA-256 is `c9899f687aacd73556ea426340995f5352d419ba015ef9d60c4d066be55eb6fa`.

The [build script](build.sh) records the release build command, `mise exec rust@1.100.1 -- cargo build --release -p struo-cli`, and its source-patch checks. [source-compiler.txt](source-compiler.txt) identifies the compiler used to build Struo; both tools compile Codex with Rust 1.99.1. The [launch script](launch.sh) records the executed benchmark command.

Both routes run sequentially on the same Linux x86-64 orb, with CPU affinity 0–15, physical ext4 workload storage and no swap. The host exposes about 31 GiB RAM; the shared workload cgroup caps memory at 31,675,383,808 bytes. Struo also applies its default two-thirds memory admission budget. The tools share the host limits, not identical scheduler policies. Source-build files occupy about 8.1 GiB of shared memory and remain idle during timing. The raw preparation archive records the ancestor cgroup limits; the runner's cgroup-root memory field alone misses that limit.

Cargo keeps its native incremental defaults. Struo opts into managed compiler state with a 2 GiB budget and uses `STRUO_CACHE_MAX_SIZE=4GiB`. Explicit cache collection runs after each edit pair, outside build timers. The same override applies to both routes, seeds and restore controls:

```text
-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16
```

The driver alternates tool order and inserts the same unique `black_box` marker into each checkout's `codex-rs/cli/src/main.rs` in each round. Each route retains its own compiler and build state. These are successive warm leaf edits, not independent first edits. Untimed preparation selects graph snapshots compatible with the tested executable; the archive preserves both the displaced and selected snapshots. Sequential seed builds follow that preparation. Their durations do not measure cold builds.

For a new run, use [run.py](run.py) with the pinned reference checkout, new scratch/results directories, the recorded executable and workload compiler. The twenty-pair report gives a standalone command; use `--rounds 6` for this population. The measured launch used `--reuse-scratch`, whose prior state a fresh reproduction will not share.

## The small edit lead does not survive adding collection

| Route and scenario | n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Cargo unchanged | 6 | 1.018989 | 0.964998–1.059600 |
| Incremental Struo unchanged | 6 | 0.103675 | 0.099340–0.107955 |
| Cargo leaf edit | 6 | 12.648062 | 11.428004–27.273830 |
| Incremental Struo leaf edit | 6 | 12.183529 | 11.616990–14.162615 |

The edit ratio of medians is 0.963272, a 3.67% shorter build median for Struo. The median within-round Struo/Cargo ratio is 0.938516. Struo wins four of six edit pairs. The unchanged ratio of medians is 9.828692 in Struo's favor. All observations remain, including Cargo's first 27.273830 s edit; this experiment does not identify the cause of that slower sample. Six observations do not support tail-latency claims.

The six explicit Struo collections took 4.896253 s total, with a 0.452307 s median and a 0.288543–2.458901 s range. The median edit plus its following collection was 12.867344 s, above Cargo's build-only median. Cargo retains its native disk policy. This comparison does not equalize retention policies or measure a complete working day.

## Compiler and output checks

Both routes passed seed validation, six unique edited-artifact checks and the original-source/missing-output restore control. Each edited binary contained its round's marker, changed its hash and printed `codex-cli 0.0.0`. Struo reported a root action cache miss for each edit. Both checkouts ended with their original tracked sources.

The [compiler audit](compiler-audit.json) checks root cfg sets and direct dependency names by round, plus the explicit mold flags. Both root compilers use line-table debug information, disabled embedded bitcode and incremental state. Sampled mold commands include `--threads=16`. Cargo's samples contain `codex_cli` and `codex`; Struo's contain `codex` alone. Metadata names and compiler-state paths differ. The 100 ms sampler can miss short-lived processes.

These checks do not run Codex's test suite or establish full semantic equivalence. This run has no widely depended-on edit, compiler-option change, removed-source control, cold build or remote-cache measurement. It compares the complete root CLI output but edits only its entry point. Earlier binaries and preparation histories differ, so comparing historical medians does not isolate the last fix's speedup.

## Evidence

- [Metadata](meta.json), [source patch](source.patch), [executed driver](run.py), [launch](launch.sh), [build](build.sh) and [driver log](driver.log).
- [Samples](samples.jsonl), [summary](summary.json), [artifact checks](validations.jsonl), [maintenance](maintenance.jsonl) and [completion record](completed.json).
- [Compiler audit](compiler-audit.json), [audit script](audit.py), [summary script](summarize.py), [raw archive](raw.tar.gz), [checksums](checksums.sha256) and [retention script](retain.sh).

Run `python3 summarize.py .` to regenerate the summary. Extract the raw archive outside this directory and run `python3 audit.py /path/to/extracted/codex-mold-receipt` to regenerate the compiler and maintenance audit. The archive retains per-round patches, output, sampled process arguments, session logs and preparation state. Session logs include earlier activity; use the experiment's UTC start and build records when attributing sessions.
