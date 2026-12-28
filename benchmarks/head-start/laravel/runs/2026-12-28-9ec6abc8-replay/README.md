# Laravel dependency replay

Unpublished local edit diagnostic, December 28, 2026. The graph interval improved in 41 of 48 pairs, but only 26 builds finished sooner. The median paired wall saving was 6 ms (−293 to 352 ms, 1.007×). Cargo won 44 pairs by a median 85 ms across all pairs (−188 to 672 ms, Cargo/after 0.895). The orb varied sharply in speed. The four consecutive blocks of 12 had paired wall savings of −5.5, 6, 2 and 74 ms. Do not assume a consistent end-to-end win.

| 48 edits per tool | Wall median (ms) | Range (ms) | Exploratory nearest-rank build p95 (s) | Graph interval median (ms) |
|---|---:|---:|---:|---:|
| Watcher and scan fixes | 858.5 | 780–1718 | 1.626 | 82.62 |
| Plus replay changes | 840.5 | 773–1684 | 1.463 | 73.99 |
| Cargo | 776.5 | 702–1425 | 1.168 | N/A |

The graph interval spans the Starlark build entry log to the first changed-input log. It includes scheduling, replay and root analysis. The paired median saving was 6.84 ms (−39.45 to 196.68 ms). Each Struo log showed settled graph reuse, no incremental reset and just the Laravel compiler action missing. All 144 library metadata checks found the intended version. This tests successive leaf changes only, not a clean comparison, revert, dependency edit or remote restore.

Both binaries include the sibling watcher and scan patches. The new one batches fingerprint checks, avoids repeated label allocation and releases readers using the group's already filtered list. The separate `batch` directory records a fingerprint-only experiment (12 pairs, 8 wins, 19.5 ms median saving, −223 to 285 ms). It is excluded from the 48 pairs.

## Reproduce

Follow the sibling `2026-12-28-9ec6abc8-scans` README on the same Linux setup (16 AMD EPYC vCPUs, 15.64 GiB RAM, Rust 1.100.1). Use the same Struo and Laravel pins, optimized bootstrap driver, SQLite dev library and independent checkouts. Apply `scans.patch` alongside `watcher.patch` **before** the binary loop. Inside the loop apply `2026-12-28-9ec6abc8-replay/replay.patch` instead of `scans.patch` for `after` only. Run the same pair script. After the separate trace, retain all worktrees and continue with new version strings:

```bash
replay=$runs/2026-12-28-9ec6abc8-replay
mise exec -- bash "$replay/continue.sh" "$out"
python3 "$replay/interval.py" "$out"/{pair,leb,lec,led}
```

The first 12 measured edits followed a seed and prime for each tool. The trace changed only the Struo worktrees between blocks one and two. Each block ran all six orders twice. To regenerate `summary.txt` without building, extract `observations.tar.gz` and `continued.tar.gz` into an empty `$out` and run the Python command above. The archives retain timings, logs, version checks and order. `binaries` gives SHA-256 values.
