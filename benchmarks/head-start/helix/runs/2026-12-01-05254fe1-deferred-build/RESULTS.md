# Helix deferred-build investigation on `05254fe1`

## Question and scope

This unpublished run investigates the pre-compilation delay in `struo build cargo_helix_term_bin_hx`. It is separate from the older qualification and Cargo-output isolation populations. A failed seed is a diagnostic, not a benchmark point suitable for comparing successful builds.

## Inputs and reproduction

- Struo baseline: `tuist/struo` `05254fe10260d1e055ab9f12bd56e6378f941a3f`, clean source. Each later binary's patch relative to this commit is retained next to its build log.
- Helix: `helix-editor/helix` `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6`; the archived qualification tracked setup patch, including `debug = 0` and disabled grammar downloads. Cargo and rustc 1.99.0 on Linux x86-64, 16 logical CPUs. The arm's `provenance.txt` records binary and lockfile checksums and host details.
- Build command for each Struo binary: `mise exec -- env CARGO_TARGET_DIR=/var/tmp/helix-05254fe1-build CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 cargo build --release --locked -p struo-cli --bin struo -j 8`.
- The final candidate binary instead came from `mise exec -- env CARGO_TARGET_DIR=/var/tmp/helix-05254fe1-build CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 cargo test --release --locked -j 8 -p struo-frontend -p struo-cli --test prelude --test cargo_graph_resolution cargo_`.
- The [driver](run.sh) is run inside `mise exec`. It sources the Helix adapter and removes the parent's Cargo overrides, retains native incremental compilation, and uses in-checkout `target/` for Cargo, distinct `.struo/` outputs and a local Struo cache. It neither ignores `target/` nor moves it out of the checkout during a trial. The local execution state limit is 2 GiB. Dependency fetch and checks are outside the timer.
- The planned warm comparison uses alternate Cargo-first and Struo-first order, identical edits for both tools, and immediate same-tool repeats. The semantic control changes the `hx --version` output, asserts the changed text, reverts, and checks the original version. It is not a timing substitute.

## Seed diagnostics

| Struo source | Native Cargo seed, s | Struo seed, s | Struo outcome |
| --- | ---: | ---: | --- |
| Clean main | 27.830 | 4.121 | Continuation argument budget, no command |
| Temporary phase probes with reduced argument-entry charge | 18.383 | 147.429 | Continuation argument budget, no command |
| Packed dependency bodies, dictionary headers | 35.940 | 45.957 | Continuation argument budget, no command |
| Packed full candidate records | 19.282 | 109.871 | First command at 87.622 s; later failed generated-directory verification |
| Final candidate, positional dependency records | 25.287 | 76.905 | First command at 61.657 s; failed verifying `.struo/out/libc-0.2.186/build` |
| Final candidate, immediate retry after failed seed | Not run | 44.535 | First command at 41.200 s; failed verifying `.struo/out/rustix-1.1.4-host/build` |

One attempt per row. Seeds start without workspace outputs or a Struo cache; the retry retains the partial state from the failed seed. Do not interpret elapsed time to different failures as a speedup. The probes did not change `PATH` or the workload and were not compiled into the candidate. Clean main cannot reach the older receipt-miss case: the argument budget introduced by `70d3ef2529ddd3377c25fc47ba1d836943e0b09c` interrupts registry discovery. Only the diagnostic binary lowered the per-entry budget charge. The production limits and replay rules were left unchanged.

The diagnostic trace completed 160 `cargo_graph_metadata` callbacks. Summed elapsed times: input gathering 1.515 s, continuation input conversion 19.707 s, Starlark callbacks 77.020 s (including 6.198 s in the solver), output conversion 9.671 s, frontend output graph construction 8.161 s, and scheduler graph application 7.412 s. These are nested or possibly overlapping durations, not an exclusive wall-time stack. This trace reached neither consumer lowering nor a warm receipt miss. It establishes that repeated solving is not the dominant phase in the observed discovery prefix, not that solving or lowering is cheap throughout a complete build.

## Correctness and limits

The exact final source passed 155 Cargo prelude tests and 53 Cargo graph CLI integration tests, including compact/full parity for retained selection and compilation contexts, backtracking, named registries, and lockfile publication. See `test-candidate.log` and `test-candidate.exit`. Formatting and whitespace checks also passed.

The final candidate clears the unmodified continuation budget for this workload. It does not close the Helix performance gap: it still takes over a minute to launch the first command on the cold seed here. The generated-directory failures prevented a successful seed and a completed immediate repeat, semantic edit/revert, or paired warm comparison. The retry is not a warm no-op. No Cargo-output isolation results are pooled here and no changes were made to the read-only replay or host validation paths.

## Evidence

`raw/<arm>/` holds per-arm provenance, setup, timings, stdout/stderr and compressed Struo session logs. Regenerate the [summary](summary.txt) with `python3 summarize.py raw/{before,profile,compact,packed,candidate} raw/{before,profile,compact,packed,candidate}/*-struo.*.log.gz` from this directory. `profile-source.patch` is instrumentation only, including the diagnostic budget relaxation. No archived qualification source change was applied to the working tree. The candidate and run evidence are local and uncommitted.
