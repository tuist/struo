# Partial warm comparison with an unavailable watcher

All three routes seeded and validated the root Codex CLI. The warm sequence stopped at Cargo's third edit with a linker SIGBUS while the physical disk was nearly full. Struo's watcher also failed throughout this attempt because the configured temporary-directory prefix made its Unix socket pathname too long. These partial observations are retained for diagnosis, not a completed performance comparison.

The workload, compiler, host and unpublished executable match the [identity-fixed attempt](../2026-12-15-6a1c3bc8-incremental-fixed/README.md). Both Struo caches use a 4 GiB cap, with collection between rounds outside build timers. Managed incremental state has a separate 4 GiB cap; Cargo retains its defaults. Workload storage is physical ext4 for all three routes. No source builds or profiling overlapped the timed sequence.

| Route | No-op observations, seconds | Successful edit observations, seconds | Failure |
| --- | --- | --- | --- |
| Cargo | 1.221, 1.597, 3.623 | 39.186, 31.233 | Third edit exited 101 after 18.556 s; linker SIGBUS |
| Struo stateless | 57.541, 52.589, 55.697 | 73.652, 76.285 | Third edit not reached |
| Struo managed incremental | 10.876, 10.635, 10.636 | 31.280, 27.196, 26.782 | None before the Cargo failure stopped the driver |

Every successful edit passed the version, changed-hash and embedded-marker checks. The driver restored all three source files after the failure; it did not reach the baseline rebuild/validation phase. Approximately 632 MiB remained after the failed linker cleaned up. Disk pressure is a plausible cause of its SIGBUS, but no causal trace was collected. The observations are successive edits, not independent seed restores. Do not substitute a successful sample from another attempt for the failed third Cargo edit or pool these samples with a corrected run.

The watcher helper logs report `binding change tracker socket` for a pathname under the route's long `TMPDIR`. The client reports that its launcher exited with status 2, and the build falls back to graph validation. A transport regression reproduces the operating-system pathname limit; the follow-up fixes both socket binding and connecting while keeping the socket in its original directory.

After this attempt ended, preparation for a separate rerun reduced the managed-state cap to 2 GiB to leave linker headroom. The corrected executable must be rebuilt and reseeded; no timing from that preparation belongs in this population.

Evidence: [executed harness](run.py), [metadata and executable identity](meta.json), [source patch](source.patch), [all samples](samples.jsonl), [validations](validations.jsonl), [cache maintenance](maintenance.jsonl), [driver failure](driver.log), and [raw stdout/stderr, sampled compiler commands and session logs](raw.tar.gz). Raw directories were removed only after their archive was verified.
