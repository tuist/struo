# Forge incremental-state regression investigation

Struo's external-backend guard denied Forge incremental compiler state even though Forge supports it. Allowing the named Forge backend to honor the existing opt-in improves shared-library edits, but cold and executable-only builds still lose in this experiment. Keep the integration experimental; these results do not justify a general faster-build announcement.

## Question and scope

This unpublished diagnostic isolates compiler-state policy in the Helix `hx` development build. It compares Struo with LLVM and Forge, with and without product incremental state. It follows the [larger-project comparison](../2026-12-14-942e3c4b-forge-dev-live/RESULTS.md), which found a shared-library edit regression, but uses a restored orb. Absolute timings must not be combined across those populations.

This is not a new Cargo or standalone Forge CLI comparison. It does not measure remote caching or remote execution.

## Pinned inputs and reproduction

- Helix: https://github.com/helix-editor/helix at `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`.
- Forge: https://github.com/0xtlt/forge at v0.2.0, revision `3d67651fed3d7c99d6664f549d66b2c7a3504063`. The published Linux x86-64 archive passed its release SHA-256 checksum check. Struo invokes the installed backend directly, without the Forge CLI's store or fallback policy.
- Struo: unpublished local release builds based on `942e3c4b9debc93a74117384b9f4830422484987` plus the retained integration. Both binaries were built with `mise exec -- cargo build --release --bin struo`. The patched binary changes the production guard shown below; LLVM routes retain the baseline binary. Exact executable and plugin hashes are in [metadata.json](metadata.json).
- Compiler: rustc 1.100.1, LLVM 23.1.5, matching Forge plugin. Linux x86-64 with 16 visible virtual CPUs and about 15.6 GiB visible memory. See [host.txt](host.txt) for the CPU model. Container CPU and memory ceilings are not exposed through the available cgroup filesystem.
- All routes: dev profile with `debug=0`, locked prefetched dependencies, grammar downloads disabled, native cfg/target-feature flags retained, 8 CPU slots and a 4 GiB action-reservation budget. Managed state has a 2 GiB storage cap. These are not stock full-debug development builds.
- Forge actions: `FORGE_LTO=0`, `FORGE_CODEGEN_THREADS=1`, with build scripts, procedural macros and their host dependencies kept on LLVM. The plugin's bytes partition compiler identity.
- Live filesystem tracking remains enabled with a stable log-state directory. No remote cache is configured. Toolchains, fetched dependencies and OS page caches remain warm.

The four variants are:

| Variant | Binary | Workspace opt-in | Product state |
| --- | --- | --- | --- |
| LLVM managed | baseline | enabled | enabled |
| LLVM stateless | baseline | disabled | disabled |
| Forge stateless | baseline | enabled | denied by the original external-backend guard |
| Forge managed | patched | enabled | enabled |

Each of three rotated-order rounds clears workspace outputs and the isolated local Struo CAS before each variant's cold build. It then runs no-op, a semantic executable edit, a second executable edit, a semantic `helix-loader` library edit, and a revert of both files. Edits, resets and artifact checks sit outside the timer. Each variant retains its own state through that sequence; the edit observations are not independent cold starts.

[measure.py](measure.py) preserves the exact commands, environment filtering, order, source edits and summary derivation. To reproduce, prepare the pinned Helix checkout and dependencies at the paths in that harness, apply [setup.patch](setup.patch), copy [struo.toml](struo.toml), install the matching Forge release, and provide the two Struo binaries. Run the harness through `mise exec -- python3` from the Struo repository after selecting a new results directory. The harness refuses an existing destination. The source snapshot includes [struo-source.patch](struo-source.patch), the new [rust_codegen.star](rust_codegen.star), and its [tests](rust_codegen.rs); reverse [incremental-fix.patch](incremental-fix.patch) for the baseline production guard.

## Results

Seconds, median [minimum–maximum], **n=3 per cell**. These are exploratory observations with substantial variation, particularly the Forge managed cold builds. No p95 or parity claim is supported.

| Scenario | LLVM managed | LLVM stateless | Forge stateless | Forge managed |
| --- | ---: | ---: | ---: | ---: |
| Cold outputs and action cache | 31.767 [27.299–32.060] | 27.622 [25.369–29.342] | 32.966 [31.022–42.033] | 44.402 [29.319–56.213] |
| Warm no-op | 0.011 [0.011–0.012] | 0.011 [0.011–0.012] | 0.014 [0.013–0.019] | 0.025 [0.012–0.031] |
| First executable edit | 4.682 [4.030–5.123] | 4.442 [4.398–4.963] | 4.591 [4.470–6.095] | 6.792 [4.242–8.536] |
| Second executable edit | 4.937 [4.057–5.015] | 4.492 [4.428–4.995] | 4.795 [4.613–5.776] | 7.211 [4.288–7.760] |
| Shared-library edit | 6.675 [5.854–7.275] | 13.532 [12.798–14.596] | 14.771 [12.474–20.322] | 9.377 [5.892–11.281] |
| Revert both edits | 7.235 [6.624–8.077] | 5.461 [5.195–5.987] | 10.287 [10.102–15.157] | 8.712 [6.291–12.176] |

The shared-edit controls support the incremental-state diagnosis in both directions. Removing LLVM's state slows the median from 6.675 to 13.532 seconds. Enabling Forge's product state reduces its median from 14.771 to 9.377 seconds. The same 14 action identifiers miss the cache in all 12 shared-edit builds, so an enlarged rebuild set does not explain this difference. The LLVM managed and Forge managed routes report 10 ready state directories, compared with zero for LLVM stateless and one host-side directory for Forge stateless. See [action-scope.json](action-scope.json).

The Forge shared-edit paired managed/stateless ratios are 0.461, 0.764 and 0.472. Their median is 0.472; the ratio of the two population medians is 0.635. These are different estimators, not interchangeable speedup claims. Raw inputs and ratios are retained in [paired-core-ratios.json](paired-core-ratios.json).

## The guard rejected incremental state that Forge supports

Forge's [version-pinned driver](https://github.com/0xtlt/forge/blob/3d67651fed3d7c99d6664f549d66b2c7a3504063/crates/rustc_codegen_forge/src/driver.rs#L44-L49) explicitly keeps codegen units separate for incremental builds and integrates with rustc's SSA codegen scheduler. An untimed direct-plugin probe changed executable output from 17 to 29 while reusing incremental state; its first build lowered seven codegen units and the edited build lowered one. Its source and diagnostics are retained under `tiny-probe`.

The production correction is limited to the eligibility guard:

```{ .diff file="crates/struo-frontend/prelude/rust.star" }
// @annotation Forge supports rustc incremental state; unknown plugin paths remain conservative.
-    if _rust_codegen_backend(ctx) != "llvm" and not _rust_attr(ctx, "_cargo_host_tool", False):
+    if _rust_codegen_backend(ctx) not in ("llvm", "forge") and not _rust_attr(ctx, "_cargo_host_tool", False):
// @endannotation
```

This honors the existing workspace opt-in rather than enabling compiler state by default. Existing compatibility keys separate LLVM and Forge state, including the external plugin's content identity. Existing memory, storage and local-execution restrictions still apply. Stateful target results remain workspace-local; pure prerequisite actions retain their existing sharing policy.

## Correctness

All 72 timed builds succeeded and passed exact executable version and help checks. Both semantic edits reached the resulting binary, and reverting restored the original result. The four first-round reverted binaries also opened a file in a PTY, inserted text, saved, quit, and produced the exact expected bytes. See [editor-validation.json](editor-validation.json) and [editor_check.py](editor_check.py).

A separate mixed fixture shares a dependency between the product, a procedural macro and a build script. Eight checks passed: initial output, dependency edit, dependency revert, changed compiler cfg, removed source/module, switch to LLVM, switch back to Forge, and a fully clean Forge rebuild matching the final incremental result. [correctness.json](correctness.json) records expected and actual outputs. [correctness.py](correctness.py) and [correctness-fixture.tar.gz](correctness-fixture.tar.gz) retain the fixture and changes. These builds ran after timing, not alongside it.

The frontend release prelude suite and external-backend tests passed, including the new regression for Forge's opt-in state and LLVM/Forge compatibility separation. The prelude suite reports 1,288 passing tests and 23 ignored tests; both external-backend tests passed. Rust formatting also passed. The full upstream Helix suite and debugger behavior were not tested.

## Interpretation and limitations

The blanket state exclusion explains a substantial part of the shared-library edit regression. It does not explain every difference or make Forge uniformly faster. Managed Forge still has worse cold and executable-only medians here, and LLVM managed remains the faster overall choice for this workload. The remaining overhead has not been isolated by this experiment.

Three observations per cell on one Linux orb support diagnosis, not a broad marketing claim. There is no release-build, optimized-runtime, full-debug, macOS, Windows, cross-compilation or remote-cache claim. This also does not establish that Struo beats the standalone Forge CLI. Keep LLVM as the default and describe Forge as an experimental backend choice if announcing the integration.

The integration, correction and benchmark evidence are local and uncommitted. Nothing has been pushed, released or announced.

## Evidence

- [metadata.json](metadata.json), [host.txt](host.txt): pinned revisions, hashes, compiler, resource policies and environment.
- [timings.json](timings.json), [summary.json](summary.json): every elapsed-time sample, validation status, medians and ranges. Regenerate each cell by grouping validated successful entries by variant/scenario and applying Python's `statistics.median`, `min` and `max`, as the harness does.
- [measure.py](measure.py), [setup.patch](setup.patch), [struo.toml](struo.toml): exact workload and reproducible setup.
- [struo-source.patch](struo-source.patch), [incremental-fix.patch](incremental-fix.patch), [rust_codegen.star](rust_codegen.star), [rust_codegen.rs](rust_codegen.rs), [rust_local_state.rs](rust_local_state.rs): local integration, correction and test snapshot.
- `raw.tar.gz`: stdout/stderr, per-edit patches, action events, session logs and executable validations. `raw-sha256.json` records each original file hash; the archive was checked against all of them before the loose files were removed.
- [action-scope.json](action-scope.json), [paired-core-ratios.json](paired-core-ratios.json): rebuild scope, state counts and paired-ratio inputs.
- [correctness.json](correctness.json), [editor-validation.json](editor-validation.json), fixture scripts and terminal captures: untimed behavior checks.
- [build-patched.log](build-patched.log), `tests.log`: release build and frontend test output.
