# Development-build diagnostic, December 14, 2026

These exploratory observations preceded the published-release comparison. They include failures and a locally modified executable, so they cannot establish release performance or an across-the-board speedup over Cargo.

## Pinned workload and provenance

- Codex: `6837a0f91427b6e31a8b360befacdab0552bbc36`, root `codex-cli` package's `codex` binary, 176 workspace packages.
- Host: Linux 6.1.155+, x86_64, 16 visible AMD EPYC CPUs, approximately 43 GiB host-visible RAM, no swap. The exact EPYC SKU and container memory limit were not retained. Struo logged 16 CPU slots and an action memory budget of 30,875,369,472 bytes in an edit invocation.
- Both `/tmp` and `/dev/shm` were tmpfs. Outputs and caches consumed shared memory; these observations do not represent disk-backed storage performance. Cargo's cache moved from `/tmp` to `/dev/shm` after a disk-full failure, while its output path stayed unchanged.
- Compiler: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`; Cargo: `1.99.1 (5f94df478 2026-08-27)`; default development profile, `opt-level=0`, line-table debug information, bundled `rust-lld`. Compiler command captures are in the raw archive. Matching selected flags is not proof of identical compilation units or all flags.
- Surviving Struo executable SHA-256: `66515c35e6b52b3a1dcb48de91f15023246e792825278fff4d0887e337242abd`.
- Struo source recorded during preservation: `3c11e0b0ee52d7ee3262cb77e43879733fa20113` plus [the dirty patch](struo-dirty.patch). Build command: `CARGO_TARGET_DIR=/tmp/struo-build mise exec -- cargo build --release -p struo-cli --bin struo`. The source state and hash were captured afterward, not contemporaneously with compilation. This is incomplete build-time source attestation.

Both tools ran on the same host, sequentially rather than in randomized pairs. Continuous contention monitoring was not retained. Installed toolchains were available before timing. OS page caches were not reset.

Commands, from each checkout's `codex-rs/` directory:

```sh
struo --format json build cargo_codex_cli_bin_codex
cargo build -p codex-cli --bin codex
```

## Results include the losses and failures

Cold, prefetched, and second-checkout timings are single observations. Warm rows contain three successive samples, retaining each tool's state, and report their median. Times include CLI startup.

| Scenario | Struo seconds | Cargo seconds |
| --- | ---: | ---: |
| Empty application caches | Failed at 34.980; resume 231.658 | 525.966 |
| Dependencies available, no compiler action hits | 238.034 | 193.098 default; 172.062 nonincremental |
| Second checkout, warm local shared cache | 20.310 | Not measured |
| Warm no-op | 0.042 (0.043, 0.042, 0.042) | 0.396 (0.402, 0.396, 0.395) |
| Warm no-op, Struo watcher disabled | 3.534 (3.611, 3.534, 3.524) | Same Cargo samples above |
| Successive leaf edits | 9.352 (11.979, 9.352, 9.289) | 5.772 (5.795, 5.584, 5.772) |
| Successive leaf edits, Cargo nonincremental | Same Struo samples above | 7.829 (7.829, 8.544, 7.516) |

The edits inserted a distinct `let _ = std::hint::black_box("bench_<id>");` inside the CLI's `main`, after `codex_build_info::initialize!();`. These force code generation and linking; the harness did not execute an observable changed behavior or run Codex's test suite. Cargo used its default development-profile incremental state, not an explicit `CARGO_INCREMENTAL=1` override. Nonincremental runs explicitly used `CARGO_INCREMENTAL=0`. Struo's captured top-level compiler arguments contain no incremental flag; this was not an audit of every invocation.

The failed-plus-resumed Struo time sums to 266.638 seconds. It is not a successful single-shot cold run. Another empty-cache attempt had already failed at 35.121 seconds before state was reset for the 34.980-second attempt. The timeout's cause remains unresolved; the earlier attribution to origin-gate queue waits was not established.

Cargo's cold invocation spent 331.781 seconds before compilation, mostly fetching the unused patched V8 Git repository and submodules, followed by 194.185 seconds compiling and linking. Its first leaf-edit set failed with `No space left on device`: 3.205, 1.146, and 1.117 seconds, all exit 101. The successful set above followed cache relocation and a settling build. These are excluded from successful medians, not discarded as evidence.

Struo's prefetched observation retained 1,182 index-response and 954 source action records, excluding 4,024 build action records. The preparation hardlinked all 7,304 CAS blobs, including potentially compiled blobs; it did not wipe all CAS or retain only reachable source blobs. The session independently confirms 2,136 source/index hits and 1,419 misses, including all 1,154 rustc, 115 build-script compilation, and 115 build-script execution actions. There were zero compiler action hits. Cargo's prefetched observations deleted `target/` in its original checkout and kept `CARGO_HOME`, then built with `--offline`. They were not second-checkout measurements.

Struo's second checkout reused 3,536 of 3,555 actions. Some outputs embedded checkout paths, requiring recompilation and relinking. This was local-cache reuse on the same host, with no remote service or network shaping. A separate edit trace attributed 6.04 seconds to compilation/linking and 1.40 seconds to hashing the binary; these diagnostic phase times are not independent benchmark cells.

Additional flag experiments remain in the archive. A Struo RUSTFLAGS-switch sequence produced a 55.983-second median affected by stale graph state; clearing that state produced 9.768 seconds (9.768, 9.649, 10.688). These configurations are separate from the default-mode table. No phases have been subtracted from end-to-end times to manufacture a speedup.

## Validation and limits

Both output binaries reported `codex-cli 0.0.0`. The recorded sizes were 1,505,779,016 bytes for Struo and 1,514,010,624 bytes for Cargo. The binaries were deleted before evidence preservation, so their SHA-256 values are unavailable. Matching `--version` does not establish semantic equivalence. Action counts also differ between tools and must not be interpreted as interchangeable compile-unit counts.

Observed outputs plus caches occupied approximately 13.05 GB for Struo and 22.18 GB for Cargo with incremental state. These were snapshots, not continuously sampled peak disk or memory measurements. Three warm samples do not support p95 or confidence-interval claims, and one cold observation is sensitive to network and registry behavior.

## Retained evidence

[`raw.tar.gz`](raw.tar.gz) contains original stdout/stderr, JSON output, compiler-command captures, structured Struo session logs, extracted timing and command records, and preservation notes. It also retains historical Bazel diagnostic logs for completeness; this directory publishes no Bazel performance comparison. The large Struo executable itself is omitted; its checksum and dirty source patch are retained.

The inline command record is incomplete where the executor replaced long arguments with `<N chars>`. The original thread transcript recovered the S2 preparation: select action records with output `response` or an output ending in `/source`, hardlink those records and **all** CAS blobs into a separate cache, clear checkout outputs, then build with that cache. No standalone harness was used for these observations. The top-level runner was written afterward and must not be presented as the executed historical harness.

Useful archived session IDs:

- Failed cold attempt: `01a2759e-22f6-77a1-86c9-d1bd295ca145`.
- Prefetched Struo run: `01a275ab-68ea-7127-97c2-97e809dbb5ff`.
