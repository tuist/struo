# Paired warm-edit experiment

Unpublished. Descriptive statistics only; no parity claim or confidence interval. Ratios are each tool over the native tool in the same round; below 1 is faster than native. Ranges are not uncertainty bounds.

SMOKE RUN: insufficient for p95 or parity.

First edits restore the independent seeded snapshot. Sequence edits accumulate per tool and file across rounds; round one is the first edit. No-op retains outputs and seeded compiler state. Output-only-local scenarios, if present, are not compiler-warm or shared-cache restores.

Missing behavior/output-only hooks are unsupported fixtures, not successful correctness checks:

```
behavioral_fixture=false
output_only_local_fixture=false
shared_restore=false
```

The competitor variant is blaze (blaze 0.20261202.1 (src-c3c8603f, nightly-2026-10-27)).

| Scenario | Tool | n | Median s | Build p95 s | Paired ratio median | Paired ratio min to max | Median peak RSS MiB |
| --- | --- | ---: | ---: | ---: | ---: | --- | ---: |
| cold | native | 10 | 3.233 | insufficient samples | - | - | 357 |
| cold | patched | 10 | 6.032 | insufficient samples | 1.856 | 1.767 to 2.310 | 338 |
| cold | competitor | 10 | 78.564 | insufficient samples | 24.094 | 23.522 to 25.146 | 1917 |
| no-op | native | 10 | 0.072 | insufficient samples | - | - | 40 |
| no-op | patched | 10 | 0.269 | insufficient samples | 3.714 | 3.340 to 4.432 | 102 |
| no-op | competitor | 10 | 18.062 | insufficient samples | 251.092 | 231.460 to 275.069 | 895 |
| first-edit-0 | native | 10 | 0.372 | insufficient samples | - | - | 224 |
| first-edit-0 | patched | 10 | 0.829 | insufficient samples | 2.220 | 2.139 to 2.297 | 220 |
| first-edit-0 | competitor | 10 | 18.910 | insufficient samples | 50.736 | 49.410 to 51.557 | 912 |
| sequence-edit-0 | native | 10 | 0.373 | insufficient samples | - | - | 221 |
| sequence-edit-0 | patched | 10 | 0.839 | insufficient samples | 2.252 | 2.137 to 2.293 | 216 |
| sequence-edit-0 | competitor | 10 | 18.048 | insufficient samples | 48.279 | 46.427 to 51.440 | 848 |
| first-edit-1 | native | 10 | 0.609 | insufficient samples | - | - | 227 |
| first-edit-1 | patched | 10 | 1.292 | insufficient samples | 2.113 | 2.071 to 2.176 | 217 |
| first-edit-1 | competitor | 10 | 18.167 | insufficient samples | 29.850 | 29.617 to 30.230 | 900 |
| sequence-edit-1 | native | 10 | 0.608 | insufficient samples | - | - | 225 |
| sequence-edit-1 | patched | 10 | 1.292 | insufficient samples | 2.149 | 1.915 to 2.359 | 216 |
| sequence-edit-1 | competitor | 10 | 16.828 | insufficient samples | 27.677 | 25.225 to 30.228 | 806 |

## Controls and unsupported conditions

- Descriptive statistics only. Twenty observations permit an exploratory build p95, not parity or equivalence.
- OS page caches are not flushed; snapshot I/O can warm them. Snapshot/fetch/assertion time is excluded.
- No network proxy profiles, shared-output restore, remote publication check, failure recovery, compatibility or disk-pressure matrix.
- Compiler warmth is seeded, not asserted from elapsed time. Inspect raw compiler/state telemetry; no compile count or stage timing is fabricated.
- Optional behavior hooks compare changed and reverted behavior only; no automatic clean-build semantic oracle.
- Source file hashing and binary hashing are streaming. Full disk snapshots need space beyond the 2GiB runtime state budget.

See summary.json for samples, per-round paired ratios and provenance; source-hashes.json and setup.patch identify the prepared sources. Raw stdout/stderr, session logs, edit patches and monotonic time.json files are retained without removing failed evidence.
