# ripgrep multi-worktree benchmark (Cargo, Subrosa, mr boxington, Struo)

Measures local multi-worktree workflows on [`BurntSushi/ripgrep`](https://github.com/BurntSushi/ripgrep) (`14.1.1`, commit `4649aa9700619f94cf9c66876e9549d83420e16c`), building the `rg` binary (`dev` profile) with Cargo, Subrosa, [mr boxington](https://mr-boxington.jdx.dev/) (`mbx build`), and Struo. Pick the tools with `--tools`; every scenario skips the tools it does not apply to.

## Scenarios

Every scenario starts from clean fresh checkout copies at distinct filesystem paths and validates every produced `rg` binary by checking `rg --version` and verifying identical SHA-256 search output on `crates/core`.

1. **`cold`**: single fresh checkout, empty local build cache (`cargo`, `cargo-ci`, `subrosa`, `subrosa-ci`, `mbx`, `struo`).
2. **`worktree-2nd`**: second fresh checkout at a different path sharing the local cache after a warm build of worktree 1 (`cargo`, `subrosa`, `mbx`, `struo`).
3. **`worktree-2nd-leaf`**: third fresh checkout at a different path with a fresh uncached edit in `crates/core/main.rs` (`cargo`, `subrosa`, `mbx`, `struo`).
4. **`worktree-5x-cold`**: 5 concurrent fresh checkouts started simultaneously from an empty shared local store (`cargo`, `subrosa`, `mbx`, `struo`). Directly tests concurrent cold deduplication and peak memory footprint across parallel worktrees.
5. **`worktree-5x-warm-leaf`**: 5 concurrent fresh checkouts, each with its own unique uncached edit in `crates/core/main.rs`, after a warm build of `main` has populated the shared local store (`cargo`, `subrosa`, `mbx`, `struo`). Models 5 parallel agents branching off `main`.

Each tool runs with its defaults. `mbx` gets its own cache directory (`MBX_CACHE_DIR`) with plain output and savings reporting off, and keeps its default incremental state for edited crates. Struo uses its local cache provider without managed incremental state, which is off by default.

## Metrics

- **Wall time** (`duration_s`): monotonic elapsed time for the full batch to complete.
- **CPU time** (`cpu_total_s`): combined user + system CPU time across all child processes (`RUSAGE_CHILDREN` delta).
- **Peak RSS** (`peak_rss_mb`): maximum summed `VmRSS` across the spawned process trees sampled every 25 ms from `/proc`.

## Reproduce

Requires `rustc` and `cargo` 1.100.1 and a `struo` binary, plus a pre-fetched `ripgrep 14.1.1` checkout (`cargo fetch --locked`). Subrosa runs need `sr` and a fetched-only Subrosa store containing only `fetches-v1`, `index-v1`, and `src-v1`; mr boxington runs need an `mbx` binary. Each run directory's `meta.json` records the exact versions it used.

```sh
STRUO_SOURCE_REVISION=6ec569352c0eb993935d5636613294aeb5b84f06 \
STRUO_BUILD_ORIGIN="GitHub release 3.1.1 (struo-x86_64-unknown-linux-gnu.tar.gz)" \
python3 benchmarks/head-start/ripgrep-worktrees/run.py \
  benchmarks/head-start/ripgrep-worktrees/runs/<run-id> \
  --struo /absolute/path/to/struo --rounds 5 --concurrency 5

# Cargo, mr boxington, and Struo only:
python3 benchmarks/head-start/ripgrep-worktrees/run.py \
  benchmarks/head-start/ripgrep-worktrees/runs/<run-id> \
  --struo /absolute/path/to/struo --mbx /absolute/path/to/mbx \
  --tools cargo,cargo-ci,mbx,struo --rounds 5 --concurrency 5
```
