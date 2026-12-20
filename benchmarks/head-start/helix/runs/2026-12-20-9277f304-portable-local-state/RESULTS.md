# Second checkout with portable local execution state

Unpublished diagnostic. Sharing stateful workspace crate results across checkouts cut Helix's second-checkout build from 13.8 s to 0.90 s, but left its first edit cold at 10.0 s because the new checkout started with empty compiler state. With `source.patch`, Rust targets on `rustc 1.98` and later declare `portable = True` using `-Z remap-cwd-prefix=.`, and Struo seeds missing portable state families from an idle compatible donor checkout on the same machine. On Helix, the second checkout builds in 1.11 s (base: 14.3 s, Cargo: 22.5 s) and its first core edit drops to 4.33 s (base: 3.47 s, Cargo: 3.06 s), cutting the combined second checkout plus first edit from 17.8 s (base) and 25.5 s (Cargo) to 5.45 s.

## Question and scope

Does seeding portable local compiler state from an idle donor checkout eliminate the cold-edit penalty in a second checkout while preserving fast second-checkout cache hits and output equivalence?

Scenario: a second checkout on one machine whose local cache and donor index an earlier checkout filled. The host filesystem is `ext4` (no copy-on-write reflinks), so seeding falls back to byte copies; copy-on-write filesystems such as APFS, Btrfs and XFS clone with `FICLONE`. No remote cache; stateful results stay in the local tier in both binaries.

## Pinned inputs and reproduction

- Helix `1a3fdfda6dfdda4567af6093a6249bb2bb422fc6` plus `setup.patch` (`HELIX_DISABLE_AUTO_GRAMMAR_BUILD`, `debug = 0`), committed locally as `ae6c3be3`.
- Toolchain: stable `rustc 1.100.1`, `cargo 1.100.1`, put first on `PATH` for every tool. See `host.txt`.
- `base`: Struo `9277f304`, `mise exec -- cargo build --release --bin struo`. `patched`: the same with `source.patch`. SHA-256 in `binaries-SHA256SUMS.txt`.
- Commands, each pinned to CPUs 0 to 7: `cargo build --locked --quiet -p helix-term --bin hx -j 8 --offline` and `struo --cpu-limit 8 --memory-limit 6GiB build cargo_helix_term_bin_hx --quiet`, with `STRUO_CACHE_PROVIDER=local`, `STRUO_CHANGE_TRACKER=1` and `struo.toml` here for both Struo binaries.
- `cross.py OUT 7`: each Struo binary seeds its own machine cache (and, for `patched`, its donor index) with one untimed cold build of a clone kept idle at `seed`. Each round then clones a new checkout per tool at a new path, times its first build and a core edit (`std::hint::black_box(N)` at the top of `toggle_line_comments` in `helix-core/src/comment.rs`), and deletes it. Deleting each round's checkout also exercises skipping stale donor records before falling back to `seed`. Cargo builds the same clone into an empty target directory, since it shares nothing across checkouts. Tool order rotates each round. `python3 summarize_cross.py samples.json` prints the table below.

## Results

n = 7 paired rounds per cell. Medians, with the median and range of per-round ratios.

| Scenario | Cargo | Struo base | Struo patched | patched / base | patched / Cargo | base / Cargo |
| --- | --- | --- | --- | --- | --- | --- |
| Second checkout, first build | 22.470 s | 14.296 s | 1.108 s | 0.075 (0.052 to 0.088) | 0.041 (0.024 to 0.062) | 0.666 (0.370 to 0.779) |
| Its first core edit | 3.061 s | 3.474 s | 4.326 s | 1.194 (0.384 to 1.634) | 1.136 (0.674 to 1.815) | 1.111 (0.548 to 2.959) |
| Both together | 25.531 s | 17.773 s | 5.454 s | 0.307 (0.165 to 0.375) | 0.181 (0.125 to 0.266) | 0.701 (0.392 to 1.040) |

Compared with sharing workspace crates without donor seeding (10.000 s first edit, 10.916 s combined in `2026-12-20-9277f304-shared-workspace-crates`), donor seeding cuts the first edit by 57% and the combined flow by 50%. On `ext4`, cloning ~485 MiB of incremental state across the 8 rebuilt crates took ~174 ms of wall time across parallel workers (5 ms to 96 ms per crate). Seven pairs support no p95 or parity claim.

## Correctness

- Every timed build exited 0, and `hx --version` printed `helix 25.07.1 (ae6c3be3)` after each one. After the last round's edit, `hx --version` and `hx --health rust` printed byte-identical output for Cargo, base and patched.
- Session logs confirmed all 8 rebuilt crates on every `patched` first-core-edit round seeded their local state from `seed` and compiled incrementally.
- Each `patched` second checkout materialized 86 outputs. 84 matched the seed checkout byte for byte, including `hx`. The other 2 were the `tree-house-bindings` build-script executables for the target and host, which also differ in every `base` second checkout.
- Neither the `patched` `hx` binary nor `libhelix_core.rlib` contained the checkout directory path (`/home/user/hx`).
- Each `base` second checkout materialized 662 outputs and recompiled the workspace crates; 30 differed from its seed, as rustc's incremental mode predicts.
- The two seeds produced 9,403 outputs each and differed in the 15 workspace `.rlib` and `.rmeta` pairs (compiled incrementally with `-Z remap-cwd-prefix=.` vs `--remap-path-prefix`) and in the 4 nondeterministic build-script files.
- Tests: `struo-core` `local_state` (12/12), `struo-frontend` `local_execution_state` (7/7), `rust_codegen` (2/2), `prelude::rust_local_state` (10/10), and `struo-cli` `local_execution_state` (9/9), including cross-checkout donor seeding and verifying that `-Z allow-features=` still rejects unstable `#![feature(...)]` attributes.

## Interpretation and limitations

With portable state seeding, a second checkout restores workspace crates from the local cache in about a second and then seeds incremental compiler state lazily on the first edit, cloning only the crates that actually miss. The donor stays isolated: Struo takes a non-blocking shared lock on the donor's workspace gate and family lock, never hard-links mutable state files, and falls back to empty state when every donor is busy, deleted or incompatible.

The run measures one machine on `ext4` with the loopback local cache and `rustc 1.100.1`. Older toolchains (`rustc < 1.98`) keep `--remap-path-prefix` and `portable = False`, so they still share workspace crate results across checkouts without seeding compiler state.
