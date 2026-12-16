# Fixed identity, insufficient disk capacity

The compiler-compatibility fix passed the previously failing analysis, and the incremental route compiled Codex's dependency crates. It then stopped before compiling the final CLI because three independent build states exhausted the host's 64 GiB physical disk. No warm measurements ran, so this attempt supplies no incremental performance result.

The workload, host and three routes match the [preceding attempt](../2026-12-15-6a1c3bc8-incremental/README.md). The unpublished executable adds the complete compatibility-hashing fix in [source.patch](source.patch). Its SHA-256 is `7143c13d19376c3bbd74e546060e96aa2b5db81ce7148d7d32d9f5b2e553e2b3`; [build-provenance.json](build-provenance.json) records its release build. The large-configuration regression failed before the patch and passed afterward. A real compile, behavior-changing edit and revert also passed with rustc incremental graphs present.

Cargo and stateless Struo reseeded and validated successfully. Managed-incremental Struo used a 16 GiB compiler-state budget. Both Struo caches used a 6 GiB cap, with explicit collection scheduled between warm rounds. Since the incremental seed failed, those between-round collections never ran. All workload storage stayed on physical ext4. Source-build and test targets were removed before preparation to free space; no source compilation ran alongside this attempt.

The final error reports 186,847,232 bytes free against 238,907,555 bytes needed for outstanding state growth and safety headroom. The incremental workspace retained approximately 8.4 GiB of compiler state and 8.5 GiB of outputs at failure. The 424.905 s incremental seed duration is a failed preparation observation, not a cold-build or warm-edit result.

The next attempt reduces disposable Struo cache and compiler-state budgets to 4 GiB each, without changing compiler flags. It must use a separate evidence directory and disclose those budgets. A successful local-edit comparison must check whether budget eviction causes dependency recompilation.

Evidence: [metadata](meta.json), [executed harness](run.py), [samples](samples.jsonl), [validations](validations.jsonl), [driver failure](driver.log), [build log](build.log), [regression before](regression-before.log), [regression after](regression-after.log), [semantic smoke](semantic-smoke.log), and [raw build/compiler/session logs](raw.tar.gz). Raw scenario directories were removed only after their archive was verified.
