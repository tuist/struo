# Incremental edits with `-Znext-solver=no`

Unpublished diagnostic. Struo `269f7eb7` kept no incremental compiler state for a crate whose rustc flags held any `-Z` option, so a nightly workspace that sets `-Znext-solver=no` in its rustflags recompiled each edited crate from scratch. With `source.patch`, which accepts a short list of `-Z` options and keeps their values in the state's compatibility, Helix edits take 0.37× as long as before and land within 8 to 12% of Cargo.

## Question and scope

How much does Struo's blanket `-Z` exclusion from managed incremental state cost a nightly Cargo workspace, and does accepting known options recover it without changing outputs? The idea comes from mr-boxington's [#1247](https://github.com/jdx/mr-boxington/pull/1247), which started caching compiles that pass `-Znext-solver=no` after a user reported a monorepo that never cached. Struo already caches such compiles; what it refused was incremental state.

Scenario: warm edit sequence. Each tool keeps its own outputs, cache and compiler state across rounds.

## Pinned inputs and reproduction

- Helix `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6` plus `setup.patch`, committed locally as `7ec444fc`: the usual `HELIX_DISABLE_AUTO_GRAMMAR_BUILD` and `debug = 0`, and `-Znext-solver=no` appended to Helix's existing `[target."cfg(all())"] rustflags`. `-Znext-solver=no` selects rustc's default trait solver, so it changes no output.
- Toolchain: `rustc 1.103.0-nightly (f80689d74 2026-12-18)`, `cargo 1.103.0-nightly (7eba9fe95 2026-12-11)`, put first on `PATH` for every tool. See `host.txt`.
- `base`: Struo `269f7eb7`, `mise exec -- cargo build --release --bin struo`. `patched`: the same with `source.patch`. SHA-256 in `binaries-SHA256SUMS.txt`; the base hash matches the 2026-12-19 Rattle run's base build.
- Commands, each pinned to CPUs 0 to 7: `cargo build --locked --quiet -p helix-term --bin hx -j 8 --offline` and `struo --cpu-limit 8 --memory-limit 6GiB build cargo_helix_term_bin_hx --quiet`, with `STRUO_CACHE_PROVIDER=local`, `STRUO_CHANGE_TRACKER=1` and the `struo.toml` here (`[local_execution_state]`, 2 GiB) for both Struo binaries.
- `bench.py OUT ROUNDS` clones a checkout per tool, seeds each with an untimed cold build, then runs rounds of a core edit (`std::hint::black_box(N)` at the top of `toggle_line_comments` in `helix-core/src/comment.rs`) and a leaf edit (the same at the top of `move_char_left` in `helix-term/src/commands.rs`), rotating tool order each round. The smoke run (`smoke-samples.json`, 1 round) ran first on the same states.

## Results

`python3 summarize.py samples.json`, rounds 2 to 8 (n = 7 pairs per cell). Round 1 repeated the smoke run's edits, which Struo could restore from its cache, so it is left out; its samples stay in `samples.json`.

| Edit | Cargo median | Struo base median | Struo patched median | base / Cargo | patched / Cargo | patched / base |
| --- | --- | --- | --- | --- | --- | --- |
| Core (`helix-core`) | 2.477 s | 7.234 s | 2.665 s | 2.932 (2.855 to 2.949) | 1.082 (1.044 to 1.354) | 0.370 |
| Leaf (`helix-term`) | 1.576 s | 4.913 s | 1.764 s | 3.141 (3.078 to 3.295) | 1.116 (1.092 to 1.206) | 0.361 |

Ratios are medians of per-round paired ratios with their ranges. Seven pairs support no p95 or parity claim.

Cold builds from an empty cache (`fresh.sh`, n = 2 each, unpaired with Cargo): base 18.3 and 17.9 s, patched 20.7 and 21.4 s. Writing incremental state for the workspace crates costs the patched route about 15% on a cold build, the same cost any Struo workspace without `-Z` flags already pays with `[local_execution_state]` on.

## Correctness

- Every timed build exited 0, and `hx --version` printed `helix 25.07.1 (7ec444fc)` after each one.
- After the sequence, each tool rebuilt the reverted source (`check.sh`). `hx --version` and `hx --health rust` printed byte-identical output for Cargo, base and patched (`*-version.txt`, `*-health.txt`).
- Two cold patched builds (`fresh.sh`) produced 9,403 outputs each. 9,384 were byte-identical, including `hx` and every `.rmeta`. The 15 workspace `.rlib` files compiled with incremental state differed, as the Rattle run found for Struo without `-Z` flags. The other 4 also differed between two cold base builds: the `tree-house-bindings` build-script executable and rustix's `rustix_test_can_compile` probe, for the target and host copies. That nondeterminism comes from this nightly toolchain or those crates, not from the patch; its cause was not established.
- Two cold base builds differed in those 4 files and in 2 host `.rlib` files (`helix-loader` and `helix-stdx` built for the host), which receive no `-Z` flag and so already kept incremental state.
- Prelude tests: `cargo test -p struo-frontend --test prelude`; the new compatibility test fails without the patch.

## Interpretation and limitations

- The win comes only from letting rustc reuse its incremental state. Between a cold base build and a cold patched build, the only differing outputs were the 13 workspace crates' `.rlib` and `.rmeta` files (15 `.rlib` counting host copies), `hx`, and the 4 files that also vary between base builds; `hx` still behaved identically.
- Patched Struo still trails Cargo by 8 to 12% on these edits, in line with the per-step overhead the Rattle run measured on stable.
- One nightly, one project, one `-Z` option. `-Zthreads`, `-Zshare-generics`, `-Zmacro-backtrace`, `-Ztrack-diagnostics` and `-Zunstable-options` are accepted on the same reasoning but were not benchmarked.
- `raw.tar.gz` holds each build's output, the behavior checks and the output hash lists.
