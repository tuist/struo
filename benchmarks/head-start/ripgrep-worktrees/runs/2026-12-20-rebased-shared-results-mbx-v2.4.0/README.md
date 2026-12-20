# ripgrep 14.1.1 multi-worktree run after rebasing onto shared workspace results (2026-12-20)

A repeat of [the morning run](../2026-12-20-in-flight-dedup-mbx-v2.4.0/) with the same harness, tools, and machine type, after the cross-checkout deduplication change was rebased onto `eb4fa6e0`, which shares stateful workspace results across checkouts. It checks that the two changes still rank the same; it is not the run the comparison pages cite.

**The host ran slower than in the morning run.** Plain Cargo's cold build took 4.74s instead of 3.46s, with CPU time up by the same share, and the concurrent scenarios slowed by up to 3 times for every tool. Compare tools within this run, not across the two runs. Every produced `rg` binary returned identical search output SHA-256 on `crates/core`.

## Results (medians of 5 rounds)

| Scenario | Cargo | mbx 2.4.0 | Struo |
| --- | ---: | ---: | ---: |
| `cold` | **4.74s** (`cargo-ci` 4.21s) | 5.01s | 5.40s |
| `worktree-2nd` | 4.64s | **0.194s** | 0.250s |
| `worktree-2nd-leaf` | 4.93s | 1.37s | **1.15s** |
| `worktree-5x-cold` | 20.5s, 133s CPU | 12.8s, 77s CPU | **6.56s, 29s CPU** |
| `worktree-5x-warm-leaf` | 19.3s | 4.17s | **3.16s** |

Every scenario has the same winner as the morning run. Struo's lead with five concurrent builds is larger here, probably because a slower machine makes repeated compiles cost more. The benchmark leaves `[local_execution_state]` off, which is Struo's default, so the shared stateful results do not change the commands it measures.

## Reproduce

See the [harness README](../../README.md); the command is the same as the morning run's.
