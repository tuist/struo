# Paired warm-edit experiment

Unpublished. Descriptive statistics only; no parity claim or confidence interval. Ratios are each tool over the native tool in the same round; below 1 is faster than native. Ranges are not uncertainty bounds.

SMOKE RUN: insufficient for p95 or parity.

Live run: each tool keeps one checkout, its daemons and its caches for the whole run, with no snapshot or restore. Edits accumulate per tool across rounds and files, so later rounds depend on earlier ones.

Missing behavior/output-only hooks are unsupported fixtures, not successful correctness checks:

```
behavioral_fixture=false
output_only_local_fixture=false
shared_restore=false
```

The competitor variant is blaze (blaze 0.20261202.1 (src-c3c8603f, nightly-2026-10-27)).

| Scenario | Tool | n | Median s | Build p95 s | Paired ratio median | Paired ratio min to max | Median peak RSS MiB |
| --- | --- | ---: | ---: | ---: | ---: | --- | ---: |
| live-no-op | native | 10 | 0.076 | insufficient samples | - | - | 40 |
| live-no-op | patched | 10 | 0.265 | insufficient samples | 3.476 | 3.242 to 4.082 | 101 |
| live-no-op | competitor | 10 | 16.699 | insufficient samples | 220.826 | 215.436 to 257.536 | 807 |
| live-edit-0 | native | 10 | 0.373 | insufficient samples | - | - | 222 |
| live-edit-0 | patched | 10 | 0.745 | insufficient samples | 1.994 | 1.941 to 2.030 | 217 |
| live-edit-0 | competitor | 10 | 17.835 | insufficient samples | 47.795 | 47.227 to 48.458 | 843 |
| live-edit-1 | native | 10 | 0.607 | insufficient samples | - | - | 226 |
| live-edit-1 | patched | 10 | 1.092 | insufficient samples | 1.797 | 1.723 to 1.945 | 218 |
| live-edit-1 | competitor | 10 | 16.828 | insufficient samples | 27.784 | 27.253 to 28.396 | 816 |

## Controls and unsupported conditions

- Descriptive statistics only. Twenty observations permit an exploratory build p95, not parity or equivalence.
- OS page caches are not flushed; snapshot I/O can warm them. Snapshot/fetch/assertion time is excluded.
- No network proxy profiles, shared-output restore, remote publication check, failure recovery, compatibility or disk-pressure matrix.
- Compiler warmth is seeded, not asserted from elapsed time. Inspect raw compiler/state telemetry; no compile count or stage timing is fabricated.
- Optional behavior hooks compare changed and reverted behavior only; no automatic clean-build semantic oracle.
- Source file hashing and binary hashing are streaming. Full disk snapshots need space beyond the 2GiB runtime state budget.

See summary.json for samples, per-round paired ratios and provenance; source-hashes.json and setup.patch identify the prepared sources. Raw stdout/stderr, session logs, edit patches and monotonic time.json files are retained without removing failed evidence.
