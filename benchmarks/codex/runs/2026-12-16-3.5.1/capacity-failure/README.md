# Incomplete incremental comparison: disk capacity failure

The original incremental CLI population stopped on Cargo edit 6 with exit 101. Mold reported `failed to write to an output file. Disk full?`; the linker exited with SIGBUS. This is a failed experiment, not a completed timing population or a Cargo performance result.

The archive preserves the driver, metadata, every partial sample and edit patch, process observations, stdout/stderr, available session logs and the failed launcher output. The driver restored both source files in its `finally` block. No sample from this attempt enters the completed comparison.

Before rerunning, we compressed unrelated historical diagnostics and old engine binaries, verified their contents against the originals, then removed those uncompressed copies. Both tools kept their active downloads, build outputs and compiler state. The separate `incremental-cli` population reseeded and validated both routes before timing 20 new alternating pairs. The subsequent shared-library population also has its own preparation and Cargo baseline.

Extract `raw.tar.gz` to inspect the original `codex-final-incremental-cli` directory. The completed rerun is separate; its archive prefix is `codex-final-incremental-cli-rerun`.
