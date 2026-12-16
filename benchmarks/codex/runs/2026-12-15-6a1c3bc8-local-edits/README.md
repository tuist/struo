# Incomplete comparison with stale graph state

This unpublished three-route attempt stopped during Cargo's fifth edit with a linker SIGBUS. It also exposed two benchmark problems: some Struo edits reused previously cached test markers, and old partial-graph snapshots prevented the corrected executable from retaining its newly settled graph. Do not treat this run as a completed local-compilation comparison or combine its samples with later attempts.

All routes built the root Codex CLI at the revision, compiler, affinity and host recorded in [meta.json](meta.json). The host had 16 CPUs, about 31 GiB RAM and a 64 GiB physical ext4 disk. Both Struo caches had a 4 GiB cap, with explicit collection outside timers; the managed route's compiler state had a separate 2 GiB cap. Cargo retained its defaults. All workload storage stayed on physical ext4. No source builds or profiling overlapped warm timing.

| Route | No-op observations, seconds | Edit observations, seconds | Root action cache result |
| --- | --- | --- | --- |
| Cargo | 1.052, 0.980, 1.058, 1.181, 1.185 | 17.702, 17.016, 20.294, 27.128; fifth failed after 19.950 | Native compilation |
| Struo stateless | 0.102, 0.107, 0.127, 0.133, 0.139 | 58.228, 57.201, 75.309, 72.132, 66.160 | First two hit; remaining three miss |
| Struo managed incremental | 0.092, 0.091, 0.099, 0.231, 0.113 | 50.919, 52.995, 60.519, 62.298, 71.965 | First three hit; remaining two miss |

Every successful edit passed the binary version, changed-hash and embedded-marker checks. The driver restored all source files after failure, but did not reach final baseline rebuild/validation. Approximately 1.3 GiB remained after the failed linker cleaned up. Disk pressure is a plausible explanation for SIGBUS, not a proven cause.

The tracker was running: unchanged builds reused their receipts. On edits, the graph loader found no settled graph, and the partial snapshot key differed from the current resolution metadata's seed key in both Struo routes. The partial-replay writer deliberately refuses to replace another derivation's snapshot. The initial derived graph also exceeded the 16 MiB resolution-cache limit, leaving no alternative full seed record. The session logs show repeated deferred-resolution replay before the root action. This explains why even root action-cache hits took tens of seconds; these timings do not isolate compiler overhead.

Follow-up preparation preserves the obsolete incremental snapshot alongside this report, then removes it from disposable workload state before reseeding. The stateless snapshot remains in its archived workload state. The revised driver gives every experiment a unique marker namespace and rejects edited Struo root action-cache hits. Separate alternating Cargo/Struo pairs allow the inactive Struo workload to remain compressed on disk, leaving linker headroom without moving the active workload into RAM. These are preparation changes, not a production fix for graph-cache replacement policy.

Evidence: [executed harness](run.py), [source patch](source.patch), [build provenance](build-provenance.json), [all samples](samples.jsonl), [validations](validations.jsonl), [maintenance](maintenance.jsonl), [driver failure](driver.log), and each route's stdout/stderr, sampled compiler commands and Struo session logs. The socket regression and semantic smoke logs are separate correctness checks. Failed observations and mixed cache states remain retained without a pooled edit median.
