# Second checkout with shared workspace crates

Unpublished diagnostic. With `[local_execution_state]` on, Struo `9277f304` keyed every workspace crate built with compiler state, and every target above it, with the checkout's identity, so a second checkout of the same commit on the same machine recompiled them. With `source.patch`, those keys name no checkout: the second checkout builds Helix in 0.90 s instead of 13.8 s (Cargo: 19.2 s), and its first edit costs 10.0 s instead of 2.9 s because the new checkout has no compiler state yet.

## Question and scope

Does keying stateful results without the checkout let a second checkout reuse the first one's workspace crates, and what does that checkout lose by starting without compiler state? The idea comes from mr-boxington, which [publishes the first compile of each workspace crate](https://mr-boxington.jdx.dev/incremental#state-from-the-first-build) under a shared key without its state.

Scenario: a second checkout on one machine whose local cache an earlier checkout filled. No remote cache; stateful results stay in the local tier in both binaries.

## Pinned inputs and reproduction

- Helix `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6` plus `setup.patch` (`HELIX_DISABLE_AUTO_GRAMMAR_BUILD`, `debug = 0`), committed locally as `80683e5a`.
- Toolchain: stable `rustc 1.100.1`, `cargo 1.100.1`, put first on `PATH` for every tool. See `host.txt`.
- `base`: Struo `9277f304`, `mise exec -- cargo build --release --bin struo`. `patched`: the same with `source.patch`. SHA-256 in `binaries-SHA256SUMS.txt`.
- Commands, each pinned to CPUs 0 to 7: `cargo build --locked --quiet -p helix-term --bin hx -j 8 --offline` and `struo --cpu-limit 8 --memory-limit 6GiB build cargo_helix_term_bin_hx --quiet`, with `STRUO_CACHE_PROVIDER=local`, `STRUO_CHANGE_TRACKER=1` and `struo.toml` here for both Struo binaries.
- `cross.py OUT 7`: each Struo binary seeds its own machine cache with one untimed cold build of a clone. Each round then clones a new checkout per tool at a new path, times its first build and a core edit (`std::hint::black_box(N)` at the top of `toggle_line_comments` in `helix-core/src/comment.rs`), and deletes it. Cargo builds the same clone into an empty target directory, since it shares nothing across checkouts. Tool order rotates each round. `python3 summarize_cross.py samples.json` prints the table below.

## Results

n = 7 paired rounds per cell. Medians, with the median and range of per-round ratios.

| Scenario | Cargo | Struo base | Struo patched | patched / base | patched / Cargo | base / Cargo |
| --- | --- | --- | --- | --- | --- | --- |
| Second checkout, first build | 19.220 s | 13.805 s | 0.901 s | 0.070 (0.061 to 0.072) | 0.046 (0.042 to 0.055) | 0.670 (0.666 to 0.763) |
| Its first core edit | 2.654 s | 2.937 s | 10.000 s | 3.405 (2.871 to 3.677) | 3.772 (3.435 to 3.825) | 1.108 (0.934 to 1.319) |
| Both together | 21.977 s | 16.805 s | 10.916 s | 0.684 (0.612 to 0.710) | 0.499 (0.461 to 0.517) | 0.721 (0.703 to 0.829) |

Seven pairs support no p95 or parity claim.

## Correctness

- Every timed build exited 0, and `hx --version` printed `helix 25.07.1 (80683e5a)` after each one. After the last round's edit, `hx --version` and `hx --health rust` printed byte-identical output for Cargo, base and patched.
- Each patched second checkout materialized 86 outputs. 84 matched the seed checkout byte for byte, including `hx`. The other 2 were the `tree-house-bindings` build-script executables for the target and host, which also differ in every base second checkout.
- Each base second checkout materialized 662 outputs and recompiled the workspace crates; 30 differed from its seed, as rustc's incremental mode predicts.
- The two seeds, independent cold builds, produced 9,403 outputs each and differed in the 15 workspace `.rlib` files compiled with state and in the 4 build-script files the 2026-12-19 run found nondeterministic.
- Tests: `cargo test -p struo-cli --test local_execution_state`. The new `checkouts_share_stateful_results_but_not_their_state` fails without the patch.

## Interpretation and limitations

The patched second checkout restores the workspace crates the first checkout stored, and because their dependents key on those exact bytes, every target hits. The state stays behind: the first edit recompiles `helix-core` and its dependents from empty state, which costs 7 s more than base, whose second checkout had just built its own state. Across one build and one edit the patched route still wins, and later edits run with the state that first edit wrote. A checkout that builds and never edits gains the most.

The run measures one machine and the loopback local cache. It does not measure a remote cache, which these results never reach, nor two checkouts building at the same time.
