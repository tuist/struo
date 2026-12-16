# Graph-primed restoration: disk-space failure

This unpublished attempt stopped on the fifth measured restore because the baseline ran out of disk space. Keep its successful samples and its failure together; do not compare their partial medians with the completed experiments.

The driver corrected the [first experiment's preparation mismatch](../2026-12-15-6a1c3bc8-local-stream/README.md) by clearing build receipts before each untimed primer. The first four measured restores passed artifact, version and graph-path checks. Each visited exactly one declared action, a cache hit for the root, without an unavailable-source-history fallback.

The third baseline restore then failed with `No space left on device` while materializing the cached root output. Its session also visited one cached root action. The driver restored its safety backup in `finally`; the following experiment verified that original artifact again. There were 12 invocations, including preparation, and 11 completed validation records.

The harness keeps a 1.94 GB safety backup while restoring. The baseline additionally needs space for two temporary copies. Available space after failure cleanup was 3,927,941,120 bytes, which left insufficient headroom during that restore. This failure under the harness's storage conditions does not establish that a normal Cargo or Struo build would fail.

Before the [completed rerun](../2026-12-15-6a1c3bc8-local-stream-fixed/README.md), preparation removed an inactive stateless-workload cache archive and raised free disk space to about 8.7 GiB. It did not collect either active cache or change source files. Both executables then used the same preparation policy and storage conditions.

## Evidence

- [Metadata](meta.json), [source patches](baseline-source.patch), [patched source](patched-source.patch) and [executed driver](compare.py). Both executable identities and the workload match the first experiment.
- [All samples, including failure](samples.jsonl), [completed validations](validations.jsonl), [receipt resets](preparation.jsonl) and [driver failure](driver.log).
- [Raw archive](raw.tar.gz), including stderr, session logs, usage counters and snapshots; [archive checksum](archives.sha256).

The raw archive retains the exact failure message and its session context. It contains no completed summary because the driver stopped on failure.
