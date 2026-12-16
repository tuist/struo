# Helix Forge conservative diagnostic

This unpublished population disables filesystem tracking and uses a different log-state directory for each invocation. It is retained as a conservative diagnostic, not as the default development workflow. Use the [live-tracking population](../2026-12-14-942e3c4b-forge-dev-live/RESULTS.md) for the main interpretation and correctness audit.

## Inputs and workload

The pinned Helix revision, local Struo binary, Forge v0.2.0 plugin, compiler versions and source patches match the live run. [metadata.json](metadata.json) contains full hashes, resource settings and commands; [setup.patch](setup.patch) and [struo.toml](struo.toml) retain the setup. All builds use dev `debug=0`, disabled grammar fetching and prefetched dependencies.

[measure.py](measure.py) retains the executed harness: three rotated tool-order rounds, each with a cold seed, no-op, two semantic executable edits, a semantic shared-library edit and a revert. Every build checks exact executable version and help output. Workspace outputs and Rust/action stores are reset outside cold timers. Dependencies, compilers and OS page caches remain warm. This is a local-state experiment without a shared network cache.

## Results

Seconds, median of three observations per cell. Ranges appear in [summary.json](summary.json); [timings.json](timings.json) retains every sample. No p95 is supported at this sample count.

| Scenario | Cargo + LLVM | Standalone Forge* | Struo + LLVM | Struo + Forge |
| --- | ---: | ---: | ---: | ---: |
| Cold Rust/output state | 18.515 | 17.103* | 20.397 | 19.894 |
| No-op, tracker disabled | 0.071 | 0.076 | 4.160 | 4.282 |
| First executable edit | 1.413 | 5.971 | 3.342 | 3.797 |
| Second executable edit | 1.429 | 1.448 | 3.508 | 3.623 |
| Shared-library edit | 2.578 | 7.855 | 4.844 | 10.271 |
| Revert both edits | 2.581 | 2.652 | 5.447 | 8.306 |

*Standalone Forge reused four native C/C++ objects outside the cleared Rust store. Its cold cell must not be used as a fully cold comparison. The [corrected Forge-only run](../2026-12-14-942e3c4b-forge-dev-native-cold/RESULTS.md) clears the separate native object cache too.

## Correctness and limitations

All 72 builds and exact version/help checks succeeded, including semantic changes and reverts. The live report links additional editor and compiler-argument checks. This is not the upstream test suite, an optimized-runtime comparison, a release-build comparison or a remote-cache experiment.

The disabled tracker and changing log-state directory cause graph loading and repeated host probes, so the roughly four-second Struo no-op here is not representative of normal live tracking. Both protocols show the shared-library edit regression with the external backend. The LLVM route retains incremental compiler state; the current Forge integration does not. This population does not isolate a sole cause.

## Evidence and reproduction

`raw.tar.gz` preserves stdout/stderr, session logs, edit patches and exact validation results. [struo-source.patch](struo-source.patch), [rust_codegen.star](rust_codegen.star) and [rust_codegen.rs](rust_codegen.rs) identify the unpublished integration. The binary was built with `mise exec -- cargo build --release --bin struo`.

Prepare the pinned checkout and compiler/plugin paths described by the harness, apply the setup patch, and run `mise exec -- python3 ...` from the Struo repository with neither live nor native-reset mode enabled. Select a new output directory. The harness's final block derives medians and ranges from successful validated rows in `timings.json`. Nothing was committed, pushed or announced.
