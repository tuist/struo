# Codex fingerprint-check and compression diagnostics

Neither candidate established a local-edit improvement. The fingerprint-check candidate was removed after six alternating pairs; compression settings remain unchanged. These are unpublished Struo-only diagnostics, not a new Cargo comparison.

## Pinned inputs and reproduction

The workload is the root Codex CLI at `6837a0f91427b6e31a8b360befacdab0552bbc36`. Both Struo executables use source revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd` plus their retained dirty-source patches. The only difference between those patches batches inherited-input fingerprint checks under one registry lock per target, rather than taking a lock per input. It changes neither cache keys nor the rejection predicate.

The host has 16 CPUs, about 31 GiB visible memory, a 31,675,383,808-byte workload cgroup memory cap, physical ext4 storage and no swap. The driver restricts both executables to CPUs 0–15. Struo retains its default two-thirds admission budget. The workload uses Rust 1.99.1, GCC 14.2 and mold 2.37.1, with identical flags:

```sh
RUSTFLAGS='-C linker=/usr/bin/cc -C link-arg=-fuse-ld=mold -C link-arg=-Wl,--threads=16'
```

Both routes enable managed compiler state with a 2 GiB budget and use a nondefault 4 GiB cache budget. They share the checkout, action cache, outputs and compiler state. The script saves executable-specific graph snapshots and primes each executable outside timing before each observation. This is not an independent-state comparison. Explicit collection runs after each edit pair, outside the timers.

The baseline executable SHA-256 is `85f5fc422a2a6d08f54399b307684c1c3a5f9e275cc6b0bd5a79256a28bb03b3`; the candidate is `1a817ce82231937b9fb109e35bc9756e8c638b8309db3a603235f3693d2ff71f`. Both are optimized release builds. The candidate build used:

```sh
MISE_AUTO_INSTALL=0 CARGO_TARGET_DIR="$PWD/.struo/benchmarks/struo-build" \
  "$HOME/.local/bin/mise" exec rust@1.100.1 -- cargo build --release -p struo-cli
```

The archive contains the executed `compare.py`. It expects the preceding retained comparison and its prepared Codex workload, with both executables at the paths in `meta.json`. Reproduce from the repository root into a new scratch destination using `taskset -c 0-15 python3 PATH/TO/compare.py NEW_DESTINATION`. Do not execute it in a retained evidence directory. The workload metadata records the original preparation and toolchain provenance.

## Results

Each row is a separate population of six observations per executable. Ratios above 1 mean the candidate took longer.

| Scenario | Baseline median | Candidate median | Baseline range | Candidate range | Candidate/baseline ratio of medians | Candidate wins |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Graph validation, receipt removed and outputs retained | 3.321834 s | 3.466100 s | 3.239649–3.545569 s | 3.223159–3.606357 s | 1.043430 | 2/6 |
| Semantic CLI entry-point edits | 12.271342 s | 12.485140 s | 11.919241–14.407587 s | 11.945298–13.482373 s | 1.017423 | 2/6 |

The semantic-edit median paired ratio is 1.005611. Six observations with overlapping ranges do not establish a speedup, equivalence or tail latency. The graph control removes receipts to exercise graph validation; it does not measure the ordinary receipt-enabled no-op path.

Preparation exposed cache-state churn: the first candidate seed took 509.927 s and baseline preparation before edit four took 435.080 s. The first candidate invocation had no local graph snapshot and no matching shared graph namespace; local shared graph keys include executable identity. The baseline reused a saved shared graph. The later baseline primer reused its partial graph but missed cached dependency actions after collection. Primers rebuilt dependencies and recovered stalled downloads outside measured populations. The experiment retains those costs and does not represent total edit-loop time including preparation or collection.

## Correctness

The driver applied a distinct, equal-length `black_box` marker to the CLI entry point for each semantic observation. All twelve builds reported a root cache miss, embedded their marker, changed the artifact hash and printed `codex-cli 0.0.0`. A separate session-log audit confirmed that only the root CLI rustc action missed during each timed edit. Dependency recompilation occurred during preparation, not those timed edits.

Every original-source primer reproduced its executable's prepared artifact hash. The final restore reproduced the candidate's original artifact bytes and source hash. The audit matches sessions by recorded file-time windows because discovered-input variants can share a reported base action digest. The candidate passed 25 target-outcome tests and 47 recovery tests, plus formatting checks. Production source was then restored byte-for-byte to the retained baseline patch.

These checks do not run Codex's test suite or cover core-crate edits, removed sources, dependency changes or compiler-option changes. This refactor introduces no state-compatibility or cache-identity changes.

## Separate profiling and rejected compression settings

A separate instrumented semantic edit with the baseline took 16.889500 s. Process-tree CPU sampling attributed 9.35% to zstd compression and 4.43% to inherited-input flattening. These are shares of sampled CPU across the process tree, not wall-time percentages or measurements from the six-pair population.

A streaming C/zstd probe compressed the 1,939,405,088-byte Codex executable with four rotated observations per setting, eight workers, 1 MiB windows and 1 MiB jobs. The first output at each level passed decompression and byte comparison. Negative levels select zstd's faster strategies.

| zstd level | Median, n=4 | Compressed bytes |
| --- | ---: | ---: |
| -1 | 0.811150 s | 353,320,159 |
| -3 | 0.807962 s | 426,735,235 |
| -5 | 0.841155 s | 499,280,281 |
| -10 | 0.904963 s | 589,292,796 |

The faster strategies offered no useful measured gain and increased stored bytes by about 21–67%. This probe uses system zstd 1.5.7 and omits Struo's hashing and blob-header pipeline. It is isolated codec evidence, not an end-to-end capture or edit comparison. No compression change was kept.

## Evidence

- [Metadata](meta.json), [workload preparation](workload-meta.json), [baseline patch](baseline-source.patch) and [rejected candidate patch](patched-source.patch).
- [All graph and preparation observations](samples.jsonl), [semantic observations](edit-samples.jsonl), [marker validations](edit-validations.jsonl), [session audit](audit.json) and [collection costs](maintenance.jsonl).
- [Codec observations](codec-samples.jsonl) and [regenerated summary](summary.json). Run `python3 summarize.py` to regenerate the summary on stdout.
- [Raw evidence](raw.tar.gz): executed drivers, snapshots, stdout/stderr, session logs, receipts, original-source validations, CPU profile and reports, codec source and driver, audit script, build/test logs and source patches. Paths and timestamps retain the executed run's identities.

The previous [twenty-pair Cargo comparison](../2026-12-15-6a1c3bc8-mold-receipt-20/README.md) remains a separate experiment. Its numbers do not measure this rejected candidate.
