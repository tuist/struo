# ripgrep 14.1.1 multi-worktree run: Struo vs mr boxington 2.4.0 vs Cargo (2026-12-20)

Measured on an idle 16-CPU Linux orb (`Linux 6.1.155+`, `x86_64`) building `BurntSushi/ripgrep` `14.1.1` (`4649aa9700619f94cf9c66876e9549d83420e16c`, `rg` binary, `dev` profile) with `rustc 1.100.1`.

- **Struo**: built from `a9fc41ef` plus the change committed with this run, which lets builds in different checkouts that share a cache run an identical action once. Built with `--profile release-test` (release without LTO), not a published release.
- **mr boxington**: official release `2.4.0` (`mbx build`), default settings, with its own cache directory.
- **Cargo**: `1.100.1` (`3acc79c0c`). `cargo-ci` sets `CARGO_INCREMENTAL=0`.
- **Correctness**: every produced `rg` binary across all 5 rounds and all worktrees returned identical search output SHA-256 on `crates/core`.

Subrosa was not part of this run. The scenarios and metrics are described in the [harness README](../../README.md).

## Results (medians of 5 rounds)

### Single worktree and sequential second worktree

| Scenario | Tool | Wall | CPU | Peak RSS |
| --- | --- | ---: | ---: | ---: |
| `cold` (1 worktree) | `cargo-ci` | **3.08s** | 12.5s | 1,475 MB |
| `cold` (1 worktree) | `cargo` | 3.46s | 14.1s | 1,474 MB |
| `cold` (1 worktree) | `mbx` | 3.58s | 15.0s | 1,330 MB |
| `cold` (1 worktree) | `struo` | 4.03s | 13.7s | **1,205 MB** |
| `worktree-2nd` (unchanged) | `mbx` | **0.156s** | **0.26s** | **105 MB** |
| `worktree-2nd` (unchanged) | `struo` | 0.186s | 0.30s | 135 MB |
| `worktree-2nd` (unchanged) | `cargo` | 3.43s | 14.2s | 1,487 MB |
| `worktree-2nd-leaf` (edit `main.rs`) | `struo` | **0.99s** | **2.16s** | 529 MB |
| `worktree-2nd-leaf` (edit `main.rs`) | `mbx` | 1.14s | 2.54s | **479 MB** |
| `worktree-2nd-leaf` (edit `main.rs`) | `cargo` | 3.41s | 13.8s | 1,542 MB |

### Five concurrent worktrees

| Scenario | Tool | Wall | CPU | Peak RSS |
| --- | --- | ---: | ---: | ---: |
| `worktree-5x-cold` (empty store) | `struo` | **4.01s** | **20.3s** | **1,797 MB** |
| `worktree-5x-cold` (empty store) | `mbx` | 5.28s | 45.6s | 2,850 MB |
| `worktree-5x-cold` (empty store) | `cargo` | 6.94s | 91.3s | 7,350 MB |
| `worktree-5x-warm-leaf` (5 unique edits, warm store) | `struo` | **1.57s** | **14.0s** | 2,550 MB |
| `worktree-5x-warm-leaf` (5 unique edits, warm store) | `mbx` | 1.94s | 18.3s | **1,931 MB** |
| `worktree-5x-warm-leaf` (5 unique edits, warm store) | `cargo` | 6.96s | 92.0s | 7,279 MB |

Units built and cached are in `summary.json`. The tools count different things (mbx counts compiler calls Cargo makes; Struo counts every action, including restores), so they are not comparable across tools.

## Takeaways

- **Where mr boxington wins**: an unchanged second worktree finishes in 0.156s against Struo's 0.186s, and a single cold build takes 3.58s against Struo's 4.03s (Struo's cold rounds also varied more, from 3.47s to 4.59s). mbx uses less peak memory on the concurrent warm edits (1,931 MB against 2,550 MB) and on a single leaf edit.
- **Where Struo wins**: five checkouts building at once from an empty cache finish in 4.01s against mbx's 5.28s and Cargo's 6.94s, with less than half of mbx's CPU time (20.3s against 45.6s). Each identical action runs once across the five builds, including workspace crates, while mbx deduplicates only crates outside the workspace ([machine-wide scheduling](https://mr-boxington.jdx.dev/how-it-works#machine-wide-scheduling)). With five concurrent leaf edits on a warm cache, Struo finishes in 1.57s against 1.94s. A single leaf edit in a fresh worktree takes 0.99s against 1.14s.
- **Against Cargo**, both caches finish an unchanged second worktree about 20 times faster, and a leaf edit in a fresh worktree 3 to 3.5 times faster. A cold build gains nothing from either: there is nothing to reuse yet.

## Reproduce

```sh
python3 benchmarks/head-start/ripgrep-worktrees/run.py \
  benchmarks/head-start/ripgrep-worktrees/runs/<run-id> \
  --struo /absolute/path/to/struo --mbx /absolute/path/to/mbx \
  --tools cargo,cargo-ci,mbx,struo --rounds 5 --concurrency 5 \
  --rust-bin /absolute/path/to/rust/bin \
  --cargo-home /absolute/path/to/prefetched/cargo-home \
  --ripgrep-base /absolute/path/to/ripgrep-14.1.1
```
