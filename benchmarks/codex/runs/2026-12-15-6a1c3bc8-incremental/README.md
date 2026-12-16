# Incremental setup failure on root Codex

The three-way warm-edit comparison stopped before any warm samples ran. Cargo and stateless Struo built and validated the root Codex CLI, but managed-incremental Struo rejected `cargo_codex_mxc_sandbox` because its compiler-compatibility identity exceeded 64 KiB. This run establishes a compatibility failure, not an incremental performance result.

## Inputs and environment

The workload is OpenAI Codex at `6837a0f91427b6e31a8b360befacdab0552bbc36`, package `codex-cli`, binary `codex`. All routes use Rust 1.99.1 on the same Amp a1.xxlarge Linux host, with CPU affinity 0–15, approximately 32 GB RAM and no swap. Their independent checkouts, downloads, outputs, caches and incremental state use the same physical ext4 filesystem.

Struo uses unmodified source revision `6a1c3bc8be65c7d6c7465612281adfdc74c0e3cd`, built in release mode with Rust 1.100.1. The executable SHA-256 is `f518b51a38c814adb475f9f98f044f30d216bb800b816232d46b47ad6e0fec4d`. The empty source patch confirms that no production modifications were included. Managed incremental mode enables a 16 GiB local-state disk budget; Cargo retains its incremental defaults and stateless Struo retains its default compiler mode.

The [executed harness](run.py) seeds each route before its rotating warm-edit sequence. It stopped on the failed incremental seed, so none of that sequence ran. The source-build cache was archived in RAM and the compiler used to build Struo moved to RAM during preparation to free physical disk; the compiler used to build Codex and all benchmark state stayed on physical disk. These interventions overlap preparation, so the seed durations must not be used as cold-build comparisons.

## Outcomes

| Route | Seed exit | Binary validation | Warm samples |
| --- | ---: | --- | ---: |
| Cargo defaults | 0 | Version and SHA-256 recorded | 0 |
| Struo stateless | 0 | Version and SHA-256 recorded | 0 |
| Struo managed incremental | 2 | Not reached | 0 |

The failing analysis reports `local_execution_state identity exceeds 64 KiB`. Rust's target kind passed its full compiler configuration into the bounded generic identity primitive. The configuration for this Codex crate exceeded that limit before compilation could finish.

The new regression test reproduces the same rejection with a large compiler-flag list. A corrected comparison must hash the complete compatibility configuration without truncation, rebuild Struo, and reseed the routes into a separate evidence directory. Reusing the existing independent scratch checkouts avoids repeating dependency downloads; it does not turn these setup observations into warm samples.

## Evidence

- [Host, executable and compiler identity](meta.json)
- [Build provenance](build-provenance.json)
- [Observed invocations](samples.jsonl)
- [Binary validations](validations.jsonl)
- [Unmodified source patch](source.patch)
- [Raw logs and sampled compiler commands](raw.tar.gz), including the failed incremental stderr, Struo session logs, build log and driver failure
