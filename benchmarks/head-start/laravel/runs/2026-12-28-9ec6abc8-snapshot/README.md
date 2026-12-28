# Laravel dependency snapshot

Unpublished local diagnostic, December 28, 2026. Across 48 paired edits the snapshot saved a median 52 ms (−523 to 871 ms, 1.04×), winning 29 pairs. The four blocks saved 50, 71, 71.5 and −40.5 ms at the paired median. Cargo won 36 pairs with a median advantage of 132.5 ms across all pairs (−455 to 753 ms). The machine varied substantially. Compare paired samples within this run only.

| Dev library, SQLite | Median ms | Range ms | Exploratory nearest-rank build p95 (s) | Graph median ms |
|---|---:|---:|---:|---:|
| Struo with replay changes | 1490 | 945–2156 | 2.081 | 120.04 |
| Plus dependency snapshot | 1316 | 870–2257 | 2.031 | 89.01 |
| Cargo | 1200 | 866–1899 | 1.557 | N/A |

The interval from graph build entry to the first changed-input log improved 43 times (paired median 49.45 ms). Wall time minus the local compiler command improved 40 times (paired median 48.5 ms). The first edit after seeding stored the snapshot. All 48 measured edits reused it for 1,344 dependencies, still checking their records in parallel. Both Struo variants logged one miss, the root compiler, and no incremental resets. All 144 library metadata checks found the expected version. These checks do not establish byte equivalence to a clean build.

The unchanged control revalidated host paths and hit the root cache. Corruption forced ordinary scheduling and replacement, then the next edit used the replacement. Adding a public constant in crates/feature/src/lib.rs missed both feature and root compiler actions. Reverting hit both and restored the previous root action digest. The controls, seeds, first edits, trace and serial prototype smoke logs (serial.tgz) are excluded from timing statistics.

## Reproduce

Use the sibling scans README's Linux setup and commands on Struo 9ec6abc8f21f2535ab9f9c6d560ee55e85a69920 and laravel/rust-framework ae98a69b4e90fe634950b6e7e59cb7366fa7c67a. This orb used 16 AMD EPYC vCPUs, 15.64 GiB RAM, Rust 1.100.1 and the optimized bootstrap profile. Choose a new disposable output directory. After applying watcher.patch, **before** the binary loop, run:

```bash
replay=$runs/2026-12-28-9ec6abc8-replay
snapshot=$runs/2026-12-28-9ec6abc8-snapshot
git apply "$run/scans.patch"
git apply "$replay/replay.patch"
```

Inside the loop replace the conditional scans.patch application with `if [[ $tool == after ]]; then git apply "$snapshot/snapshot.patch"; fi`. Follow the remaining scans steps through edits.py, keeping both optimized binaries and the three warm worktrees. The first 12 edits use all six tool orders twice, followed by a separate Struo trace. Repeat those orders with three more blocks of new version strings:

```bash
mise exec -- bash "$replay/continue.sh" "$out"
python3 "$replay/interval.py" "$out"/{pair,leb,lec,led}
mise exec -- bash "$snapshot/controls.sh" "$out"
```

To regenerate summary.txt without running builds, extract observations.tar.gz into an empty `$out` and run the Python command above. See binaries for SHA-256 checksums and controls.txt for the untimed actions. Use the scans README's cleanup steps.
