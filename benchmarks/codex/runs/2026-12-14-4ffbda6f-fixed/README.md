# Unpublished fixed-build comparison on Codex

Struo completed the root Codex CLI cold build in one invocation, recovering 17 stalled response bodies: 251.300 s versus Cargo's 498.478 s. Its unchanged-build median was 42.2 ms versus Cargo's 421.0 ms. Cargo still won successive CLI edits: 5.572 s versus Struo's 8.613 s, a 54.59% Struo deficit.

These measurements use an **unpublished development build**, not Struo 3.3.0. The [published-release evidence](../2026-12-14-3.3.0/README.md), including its failed cold attempt, remains unchanged. This rerun follows the maintained Struo-versus-Cargo comparison; it does not rerun Bazel or the original optional flag matrix.

## Pinned inputs and reproduction

- Workload: [OpenAI Codex](https://github.com/openai/codex) at clean commit `6837a0f91427b6e31a8b360befacdab0552bbc36`, root `codex-cli` package, binary `codex`.
- Struo source: `4ffbda6fc42f97e3a51cba63cc254a03ba781179`, clean committed source. This includes the download retry and budgeted output-capture fixes, plus upstream changes since 3.3.0. It is not an isolated before/after experiment for either fix.
- Struo build: `CARGO_TARGET_DIR=/tmp/struo-fixed-build mise exec -- cargo build --release -p struo-cli --bin struo`, using the repository's Rust 1.100.1 toolchain. The executable reports `struo 0.0.0`; SHA-256 `7854d5f36c2077b5eb62eb45448db727cdd22e57398b1accda6158246c684e18`.
- Both tools built Codex with Rust/Cargo **1.99.1**, rustc commit `58cf8f9c35b355199727627d07ae34a4e2846d67`, LLVM 23.1.1. The different compiler used to build Struo itself did not compile Codex.
- Host: Linux 6.1.155+, x86-64, 16 visible AMD EPYC CPUs, affinity 0–15, 46,313,054,208 bytes RAM, no swap. The probed cgroup CPU and memory limit files were unavailable; these are host-visible limits. Struo logged a 30,875,369,472-byte action-memory budget and 16 CPU slots.
- Storage: `/tmp` and `/dev/shm` are tmpfs, each with capacity 23,156,527,104 bytes, sharing host RAM. At preflight, `/tmp` had 22,052,921,344 bytes free, `/dev/shm` 23,156,527,104, and the workspace filesystem 7,075,237,888. Cargo's download home uses `/dev/shm`; Struo's source and build caches use `/tmp`. Both use memory-backed storage, with different cache placement and capacity requirements.
- Tools ran sequentially, Cargo first, after validation workloads stopped. Independent, initially empty homes and client download/build caches prevent cross-tool build-cache reuse. Toolchains and the clean reference checkout were already installed. The harness does not clear OS page caches, alternate order, control network/hypervisor contention, or continuously measure unrelated CPU load.

The [pre-run attestation](attestation-before.json) records the exact versions, hashes, host snapshot and environment policy. The [executed harness](run.py) SHA-256 is `61403d34c9d18797c07955714df81b0655f1f439e9380061d8f6b2c45642c986`.

The timed commands run inside each checkout's `codex-rs/` directory:

```sh
/tmp/struo-fixed-binary --format json build cargo_codex_cli_bin_codex
/home/user/.rustup/toolchains/1.99.1-x86_64-unknown-linux-gnu/bin/cargo build -p codex-cli --bin codex
```

The harness supplies a minimal environment with tool-specific `HOME`, `CARGO_HOME` and XDG roots. It puts Rust 1.99.1 first on `PATH`, retains Codex's checked-in Cargo configuration, and sets no `RUSTFLAGS`, incremental, profile, job-count or memory overrides. Cargo keeps its native development-profile incremental state; Struo keeps its native defaults and watcher.

To reproduce, install the pinned toolchains and Codex's Linux native dependencies, build the exact Struo revision, and prepare a clean Codex reference without outputs. Copy `run.py` into a new results directory. The script requires more than 21 GB free on `/tmp` and 6 GB on `/dev/shm`; its fixed download scratch directory must not exist.

```sh
BENCH_STRUO_BINARY=/absolute/path/to/struo \
BENCH_STRUO_SOURCE=/absolute/path/to/struo-checkout \
python3 /absolute/path/to/new-results/run.py \
  /absolute/path/to/new-scratch /absolute/path/to/codex-reference
```

Each tool keeps its own outputs and compiler state during warm samples. The three edits insert distinct `std::hint::black_box` strings after `codex_build_info::initialize!()` inside `main()`. They retain previous build state, so these are successive edits, not independent seeded trials. The harness deletes its own disposable checkouts and caches after recording them, but leaves the supplied reference intact.

## Results

All 16 measured invocations exited successfully. [Raw samples](samples.jsonl) retain full precision, order, environment, commands and filesystem observations; [summary.json](summary.json) retains sample counts, medians and ranges. No p95 or statistical-equivalence claim is supported.

| Scenario | Struo seconds | Cargo seconds | Samples per tool |
| --- | ---: | ---: | ---: |
| Cold, empty client downloads/build caches | 251.300475 | 498.477982 | 1 |
| Warm no-op, median | 0.042214 | 0.421019 | 3 |
| Successive CLI edits, median | 8.613222 | 5.571807 | 3 |
| Restore unedited baseline | 3.255300 | Not measured | 1 / 0 |
| Second checkout, shared local cache | 18.865146 | Not measured | 1 / 0 |

The cold ratio is 1.984× in Struo's favor; the no-op ratio of medians is 9.973×. Struo's edit median is 54.59% slower. These are native-default measurements of the selected root binary, not identical compiler-state or compilation-unit experiments.

| Raw warm samples, in execution order | Run 1 seconds | Run 2 seconds | Run 3 seconds |
| --- | ---: | ---: | ---: |
| Cargo no-op | 0.421912731003 | 0.421018705001 | 0.414261591002 |
| Cargo edit | 5.933639602001 | 5.532087549000 | 5.571807147000 |
| Struo no-op | 0.045006323002 | 0.042214446999 | 0.041384069002 |
| Struo edit | 8.657746155000 | 8.613221967000 | 8.470721596001 |

Cargo spent approximately 308.133 s before the first sampled rustc compilation and 190.345 s thereafter. Its log records Git/submodule fetching before compilation, including V8 submodules. Struo reached its first sampled compilation at 73.035 s and finished 178.265 s later. These sampled phase boundaries include preparation and graph work, and Struo overlaps further downloads with compilation. They do not isolate pure fetch or compilation time. Struo shallow-fetches the patched rusty_v8 source without Cargo's recursive submodule fetches, so the cold speedup includes different dependency-fetch behavior.

Struo's cold session completed 3,555 declared actions, all misses: 1,154 `rustc`, 115 build-script compilations, 115 build-script executions, 944 downloads, 1,182 response fetches, 10 Git acquisitions and 35 file writes. It logged 17 response-body stalls, each followed by a retry, and completed without an external restart. Cargo logged 1,120 `Compiling` units. These counts use different accounting units and do not establish equal compiler work. The 100 ms process sampler saw 1,110 Cargo and 1,045 Struo rustc invocations; it can miss short-lived processes and is not an authoritative action counter.

Each Struo edit executed one root rustc action and two short build-script actions, with three additional action hits. No-op receipts returned without executing declared actions. The second-checkout sample had 3,538 hits and 17 misses, including 13 rustc and four build-script actions. It therefore demonstrates substantial local cache reuse, not a zero-compile restore or a remote-cache result.

## Compiler and linker audit

[command-audit.json](command-audit.json) preserves the sampled root rustc and linker argument lists from the second edit. The raw archive retains the other sampled commands. Both routes use edition 2024, default opt-level 0, line-table debug information, and `embed-bitcode=no`. GCC 13.3.0's `cc`/`collect2` invokes the same Rust-bundled **LLD 23.1.1**. Both link with `--gc-sections`; neither uses `--icf=safe`. The installed system LLD 18.1.3 does not perform these links.

Cargo passes `-C incremental=...`; Struo does not. Struo passes an explicit `/usr/bin/cc` linker, remaps the checkout path, and supplies its own crate metadata identities. Library commands from both tools emit metadata and link outputs for pipelining. These observations verify selected settings and metadata emission, not identical scheduling or every compiler option. No matched-linker rerun was necessary to establish that both defaults already selected the same LLD and section-GC flag; no additional `--icf=safe` or nonincremental experiments ran.

Neither timed command builds the standalone `bwrap` binary: Cargo does not log a `codex-bwrap` unit and Struo's completed-action identifiers do not contain its target. Codex's Bazel root target declares `//codex-rs/bwrap:bwrap` as data, so that earlier target selection has an extra artifact to account for. This rerun makes no Bazel timing claim.

## Correctness and storage

Both baseline binaries and all three edited binaries per tool ran `--version` and returned `codex-cli 0.0.0`. Each edited binary contains its distinct marker and has a distinct SHA-256. Struo's restored-baseline and second-checkout hashes match its original baseline. [Validation records](validations.jsonl) retain sizes and hashes.

| Binary | Exact bytes | Decimal MB |
| --- | ---: | ---: |
| Struo baseline / restored / second checkout | 1,505,779,016 | 1,505.779016 |
| Struo edited binary | 1,505,779,128 | 1,505.779128 |
| Cargo baseline | 1,514,802,232 | 1,514.802232 |
| Cargo edited binary | 1,514,802,680 | 1,514.802680 |

Struo baseline SHA-256: `d789fa7014ca63a817cb7b9e37e6655018d5a79e4df011f8b84257403433da82`. Cargo baseline SHA-256: `0a47219b2f593908498319f951f18cf54a3e769dabd3ac18734b6768df96c8ae`. The different hashes and sizes prevent a byte-equivalence claim. Marker presence and version execution establish code generation and smoke checks, not full Codex semantic equivalence or a tested user-visible behavior change.

| Sampled whole-mount usage | Struo bytes | Cargo bytes |
| --- | ---: | ---: |
| Cold `/tmp` peak | 14,557,986,816 | 19,013,705,728 |
| Cold `/dev/shm` peak | 0 | 4,855,111,680 |
| Highest `/tmp` usage across measured samples | 18,482,929,664 | 20,661,547,008 |

The monitor samples mount usage every 100 ms. These include unrelated retained files, do not subtract the initial mount baseline, and are not per-process disk peaks. Struo's highest sample was the baseline-revert control; Cargo's was the first edit. Cargo's download mount remained at 4,855,111,680 bytes during warm samples. Final `du -sb` observations were 17,928,107,655 bytes for Cargo's tool directory and 12,644,504,678 for Struo's, at different points in their scenario sequences. The raw records retain each observation; these memory-backed figures do not predict physical-disk performance.

## The edit gap remains before rustc and after linking

The median Struo edit sample, run 2, spent 1.707699 s before spawning the root compiler, 6.132365 s in its compiler/linker command, 0.624592 s from command exit to completed cacheable action, and 0.132162 s until session completion. Startup/shutdown outside the logged session accounts for the remaining approximately 16 ms. Cargo's entire median edit took 5.571807 s, so Struo's compiler command alone also exceeded Cargo's end-to-end median in this run. Different incremental state and compiler arguments prevent attribution of that difference to one flag.

Struo's root output capture used two compression workers and borrowed two additional reservations from the resource pool. Its post-command interval was 0.625–0.629 s across the three edits, versus approximately 1.379 s in the older 3.3.0 diagnostic. The new edit median is 8.49% below the older 9.412 s observation. These historical comparisons include upstream changes and run-to-run variation; they do not isolate a causal speedup from either local fix.

Graph reuse itself succeeded. In run 2, Struo reused a 5,984-target settled graph about 148 ms after session start; its stored-graph log reports 6 ms reading, 22 ms parsing and 44 ms validating. It entered the graph-build path at 202 ms with 4,628 reachable targets, then logged the first declared-action completions at 1.392 s. The approximately 1.19 s between those events remains an unattributed graph preparation/validation interval. Two build scripts then ran for about 1 ms each. The pre-rustc interval is not all graph loading, and these event boundaries do not identify a dominant function without profiling.

Prefetched-download pure-compilation rows, Cargo nonincremental and matched-flag variants, watcher-disabled no-ops, widely depended-on edits, removed-source/compiler-option controls and remote-cache latency were not measured. Single cold observations and three successive warm samples support exploratory findings only.

## Verification and evidence

Before timing, the new download/capture regressions, the core unit suite, formatting, core all-target Clippy and the corrected doc-test run passed. The full workspace test command exited 101 with 22 failing targets. Unchanged upstream reproduced the surviving failures; capacity-safe Go controls removed disk-exhaustion artifacts, and restoring the normal library layout removed four doc-test artifacts. The full Shellspec run reported 917 examples, 57 failures and 262 skips; all 57 failed examples also failed on unchanged upstream. The [verification archive](verification-raw.tar.gz) retains those failures and baseline controls. These checks do not amount to a green full suite, and the Codex test suite did not run.

The [raw archive](raw.tar.gz) preserves the executed harness, setup commands, pre-run host snapshots, stdout/stderr, sampled compiler/linker arguments, edits, validations and Struo session logs. `checksums.json` inside it verifies its member files. No executable or dependency/build cache is committed. [The source patch](struo-fixes.patch) identifies the two local fixes relative to the unchanged upstream verification baseline `069644b5`.

To regenerate the summary, extract `raw.tar.gz` into a new directory and run `python3 summarize.py` there. The retained [summary script](summarize.py) groups the original samples and derives action counts, graph events and root-command phase intervals from the logs. It does not rerun builds or edit the raw observations.
