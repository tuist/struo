# Local streaming restoration: preparation diagnostic

This unpublished experiment exposed an order-dependent preparation problem. Keep its observations, but do not use its elapsed-time medians as evidence of a restoration speedup. The [corrected comparison](../2026-12-15-6a1c3bc8-local-stream-fixed/README.md) primes the graph before each measured invocation.

## Inputs and scope

Both executables restore the same missing 1,939,405,088-byte root Codex binary from a shared local cache. The workload, compiler, mold flags, host and resource limits match the [preceding mold experiment](../2026-12-15-6a1c3bc8-mold-incremental/README.md). This is a Struo-only restore experiment, not a semantic edit, cold build, remote restore or Cargo comparison.

Both release executables use source revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus their retained source patches. The baseline SHA-256 is `cd4983a72b8919b452051b3a6a0f936d029044b8f41a49ed858ce4ca6d53cf29`; the patched SHA-256 is `36136455b126acf7faf22061ba5de321b74c7fe22ff7b644457d06e211f2ac6c`. Their source patches differ only in output prefetching, its concurrency test, streaming corruption handling and its regression test.

The driver alternates six pairs, switches executable-specific graph snapshots, runs an untimed preparation, removes the root artifact by renaming it, then times restoration. It checks the restored hash, unchanged source and executable version outside the timer and puts the original artifact back. It leaves filesystem caches warm and captures process-tree memory and filesystem counters through GNU time.

## Graph preparation differed within pairs

| Route | n | Median seconds | Range seconds |
| --- | ---: | ---: | ---: |
| Baseline | 6 | 11.085347 | 9.492563–16.481486 |
| Streaming restoration | 6 | 10.187051 | 7.131570–13.466405 |

The ratio of medians is about 0.919; the median paired ratio is 0.937565. These statistics describe the observations, not an isolated optimization gain. The patched/baseline ratios alternate between below and above 1 with execution order.

The second patched preparation reused an unchanged-build receipt instead of priming the graph. Its following measured restore reported unavailable source history, traversed 3,555 cached declared actions and validated its stored graph in 1,404 ms. The first patched restore traversed one declared action and validated its graph in 88 ms. Switching executable-specific graph snapshots alone did not ensure matching graph preparation. This evidence does not identify why source history became unavailable.

The follow-up clears build receipts before each untimed preparation and requires each measured session to report exactly one declared action, a cache hit for the root, with no unavailable-source-history fallback. It keeps this experiment separate rather than replacing these observations.

## Output checks passed despite the timing confound

All 26 invocations completed and passed artifact-hash, source-hash and `codex-cli 0.0.0` checks. All 12 measured root restores reported cache hits. The median Linux filesystem-output count fell from 7,677,476 to 3,982,508 blocks. These process-tree counters include graph work; they are not a direct measurement of storage-device traffic.

The final source passed the CAS and core library suites: 389 and 1,105 tests respectively, with 9 and 14 ignored. The corruption regression failed on an incomplete compressed frame before the classification fix and passed afterward. Its initial test-compilation mistake also remains in the evidence.

## Evidence

- [Metadata](meta.json), [workload identity and host](workload-meta.json), [baseline source](baseline-source.patch) and [patched source](patched-source.patch).
- [Executed driver](compare.py), [samples](samples.jsonl), [summary](summary.json), [validations](validations.jsonl) and [driver log](driver.log).
- [Raw archive](raw.tar.gz), including session logs, stdout/stderr, usage counters and executable-specific snapshots; [checksums](checksums.sha256).
- [Build command](build.sh), [build log](build.log), [source compiler](source-compiler.txt), [library test log](tests.log), [failing regression](regression-before.log) and [initial harness error](regression-initial-harness-error.log).

Run `python3 summarize.py .` to regenerate the summary. The retained driver requires the preceding mold experiment's prepared workload and metadata paths; it is a diagnostic replay, not a standalone fresh-checkout runner.
