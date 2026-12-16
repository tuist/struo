# One-pass local restoration of the Codex binary

Restoring the missing 1.94 GB Codex binary took a median 7.084796 s with streaming restoration, compared with 9.672904 s before the change: 26.76% less elapsed time across six alternating pairs. This unpublished Struo-only experiment measures a local cache hit after explicit graph priming. It does not remeasure semantic edits or close the previously measured Cargo edit gap.

## Pinned inputs and reproduction

Both routes restore the root `codex` CLI from openai/codex revision `6837a0f91427b6e31a8b360befacdab0552bbc36`. The artifact contains 1,939,405,088 bytes. They share the prepared workspace and local action/blob caches from the [matched-mold experiment](../2026-12-15-6a1c3bc8-mold-incremental/README.md): Rust 1.99.1, mold 2.37.1, 16 linker threads, a 4 GiB cache collection target and opt-in compiler state capped at 2 GiB. No cache collection runs between these restores.

The Linux orb exposes 16 logical CPUs and about 31 GiB RAM with no swap. Both routes use affinity 0–15 and the same physical ext4 workspace. Compilation and profiling remain idle during timing. The source compiler and source-build outputs occupy RAM; workload outputs remain on disk. [workload-meta.json](workload-meta.json) records compiler flags, host and limits.

Both release executables use Struo revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus their retained source patches. The baseline executable SHA-256 is `cd4983a72b8919b452051b3a6a0f936d029044b8f41a49ed858ce4ca6d53cf29`; the patched executable SHA-256 is `36136455b126acf7faf22061ba5de321b74c7fe22ff7b644457d06e211f2ac6c`. The patches differ only in output prefetching, its concurrency test, streaming corruption handling and its regression test. Both source builds use Rust 1.100.1 in release mode; [build.sh](build.sh) records the patched build and source-drift checks.

The [executed driver](compare.py) depends on the preceding experiment's prepared workload and metadata paths. It is a diagnostic replay, not a standalone fresh-checkout runner. Recreate those paths with the preceding experiment's harness, build both executables from their source patches, then run a copy of this driver from the Struo repository root with a new destination:

```sh
PYTHONDONTWRITEBYTECODE=1 taskset -c 0-15 python3 compare.py /path/to/new-results
```

The driver seeds executable-specific graph snapshots and alternates order within six pairs. Before each timed invocation, it switches snapshots, clears build receipts and primes the graph outside the timer. This prevents a same-executable no-op from bypassing graph preparation. The driver renames the root artifact to a safety backup, times the CLI restore, validates the restored artifact outside the timer, then puts the original back. Filesystem caches remain warm. GNU time captures process-tree peak RSS and filesystem counters.

## Restoration removes one full staging copy

| Route | n | Median seconds | Range seconds | Median filesystem-output blocks |
| --- | ---: | ---: | ---: | ---: |
| Baseline | 6 | 9.672904 | 9.095796–12.482451 | 7,677,448 |
| Streaming restoration | 6 | 7.084796 | 6.905779–7.639522 | 3,888,392 |

The patched/baseline ratio of medians is about 0.732437. The median within-pair ratio is 0.728254; all six pairs favor the patch. These are separate statistics. Six observations do not establish tail latency, equivalence or a general speedup across output sizes.

Linux accounted for 49.35% fewer filesystem-output blocks. Those process-tree counters include graph work and use 512-byte units; they do not measure storage-device traffic directly. Median peak RSS was 583,958 KiB before and 587,780 KiB after. Stored-graph validation ranged from 88–95 ms before and 85–92 ms after. The CLI timers include graph and restoration work; they are not decoder-only measurements.

Local encoded files now use the existing verified streaming sink: decode and hash into a private payload file, then publish it. Previously, local restoration staged the complete decoded blob before copying its payload into a second file. The change preserves digest verification, file modes, publication locking and resource ownership. It changes no linker or compiler-state defaults.

## Correctness and failed attempts remain visible

All 26 invocations passed artifact-hash, unchanged-source and `codex-cli 0.0.0` checks. Each of the 12 timed sessions logged exactly one declared action, a cache hit for the root. None reported the unavailable-source-history fallback. The [audit](verification.json) records these checks and graph-validation timings. The driver stops on a mismatched path rather than filtering the observation afterward.

The source passed 389 CAS and 1,105 core library tests, with 9 and 14 ignored. The streaming corruption regression failed on an incomplete compressed frame before the error-classification fix and passed afterward. It checks raw/compressed corruption and verifies that a failed output sink does not quarantine a healthy blob. Existing restoration tests cover publication and mode preservation. These checks do not run the Codex test suite or establish performance for directory, remote or small-output restoration.

The [first attempt](../2026-12-15-6a1c3bc8-local-stream/README.md) exposed order-dependent graph preparation. The [next attempt](../2026-12-15-6a1c3bc8-local-stream-priming-failure/README.md) corrected that preparation but exhausted disk space in the baseline's fifth measured restore. Both remain separate, including their successful samples and failure logs.

Before this complete rerun, preparation removed a 5,416,470,378-byte inactive stateless-workload cache archive, raising free space to about 8.7 GiB. It left both active caches and source files unchanged. The safety backup plus the baseline's two temporary copies require substantial headroom; allow at least 8 GiB free for a replay. [Cleanup identity](headroom-cleanup.txt) and [storage after the run](storage-after-run.txt) remain available. The earlier failure under the harness's storage conditions is not a Cargo or general Struo build-failure claim.

## Evidence and regeneration

- [Metadata](meta.json), [workload and host](workload-meta.json), [baseline source](baseline-source.patch), [patched source](patched-source.patch), [build log](build.log) and [source compiler](source-compiler.txt).
- [Executed driver](compare.py), [all samples](samples.jsonl), [summary](summary.json), [validations](validations.jsonl), [receipt resets](preparation.jsonl) and [driver log](driver.log).
- [Raw archive](raw.tar.gz), containing session logs, stdout/stderr, resource counters and executable-specific snapshots; [checksums](checksums.sha256) and [retention script](retain.sh).
- [Library test results](tests.log), [regression failure before the fix](regression-before.log) and [initial test-compilation error](regression-initial-harness-error.log).

Run `python3 summarize.py .` to regenerate the summary. Extract the raw archive outside this directory and run `python3 audit.py /path/to/extracted/codex-local-stream-comparison-headroom` to regenerate `verification.json`.
