# Helix Forge native-cache correction

Standalone Forge's fully cold dev build took a median 32.686 seconds here, rather than the 16.960 seconds measured with four native objects already cached. These are different cache states. Use this population for standalone Forge's cold result, and the [main live report](../2026-12-14-942e3c4b-forge-dev-live/RESULTS.md) for Struo and Cargo observations.

## Inputs and reproduction

This unpublished follow-up uses the same Helix revision, dev `debug=0` profile, grammar-download override, Linux host, rustc 1.100.1 and published Forge v0.2.0 binary/plugin as the main report. [metadata.json](metadata.json) retains the complete revisions, hashes, exact commands and resource settings. [setup.patch](setup.patch) and [struo.toml](struo.toml) preserve the project setup; [host.txt](host.txt) records the CPU model.

Forge runs `build --locked --offline -j 8 -p helix-term --bin hx` with `FORGE_MAX_MEMORY=4G`. Before each cold timer the harness removes Cargo outputs, the Rust store, and `FORGE_HOME/native-cache`. The latter is distinct from `FORGE_STORE`, as the upstream [native-cache implementation](https://github.com/0xtlt/forge/blob/v0.2.0/crates/forge-tool/src/native_cache.rs) and retained logs show. Tools, prefetched dependencies and OS page caches remain warm. No shared network cache is configured.

Prepare the same pinned project and release artifacts as the main run, then execute [measure.py](measure.py) from the Struo repository with `FORGE_BENCH_LIVE=1 FORGE_BENCH_NATIVE_RESET=1 mise exec -- python3 ...`, choosing a new output directory. This mode runs three Forge-only cold-to-edit sequences. It does not interleave other tools and must not be presented as a new paired comparison against their earlier samples.

## Results

Seconds, three samples per cell. Ranges are minimum to maximum. No p95 is supported.

| Scenario | Median | Range |
| --- | ---: | ---: |
| Cold, both Forge caches empty | 32.686 | 31.596–32.800 |
| No-op | 0.082 | 0.079–0.095 |
| First executable edit | 6.753 | 6.736–6.953 |
| Second executable edit | 1.839 | 1.801–1.859 |
| Shared-library edit | 9.240 | 9.231–9.573 |
| Revert both edits | 3.355 | 3.234–3.406 |

Every cold log reports `0 units from the store, 289 compiled` and `C/C++: 0 objects reused, 42 compiled`. The earlier Forge population reported four native objects reused and 38 compiled. Keep both populations; do not silently replace or pool their samples.

## Correctness and interpretation

All 18 builds exited successfully and passed exact version/help checks. Both executable edits and the shared-library edit changed the reported version as expected; reverting restored the original version. The first reverted binary also passed the insert/save/quit terminal check recorded in the [main editor validation](../2026-12-14-942e3c4b-forge-dev-live/editor-validation.json).

For context, the main live run measured cold medians of 18.545 seconds for Cargo + LLVM, 21.003 for Struo + LLVM and 19.265 for Struo + Forge. That does not establish a universal ordering: this corrected population ran separately, and the wrappers have different frontend, resource, native-compilation and incremental-state policies. It measures delivered end-to-end behavior in this setup, not the backend's isolated code-generation speed.

The full Helix test suite was not run. This small single-host diagnostic says nothing about release optimization, runtime speed, debugger support, other platforms or remote-cache performance. It does not justify announcing generally faster development cycles.

## Evidence

[timings.json](timings.json) retains all samples and validation outcomes; [summary.json](summary.json) retains medians and ranges. `raw.tar.gz` preserves stdout/stderr, exact edits and per-build validation. [measure.py](measure.py) contains the summary derivation: group successful validated rows by tool/scenario and use `statistics.median`, `min` and `max`.

The local Struo provenance files are included for consistency with the main run, though this corrected population executes only standalone Forge. Nothing was committed, pushed or announced.
