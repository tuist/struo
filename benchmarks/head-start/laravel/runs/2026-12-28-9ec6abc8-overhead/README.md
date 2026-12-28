# Repeated edit overhead

Unpublished Linux diagnostic, December 28, 2026. The orb did not reproduce Cargo's earlier 776.5 ms median. In 96 unrestricted pairs, Cargo's median was 1,476 ms (883–2,137) and Struo's 1,844 ms (920–2,995). Cargo won 88 pairs. Struo's paired median excess was 258 ms, ranging from −279 to 1,356 ms. Time outside rustc was higher in 95 pairs. Do not compare these wall times with separately timed trials.

Linux reported substantial CPU steal (guest time withheld by the host). Within the four 24-pair blocks, Cargo wall time and steal percentage had Pearson correlations of 0.90, 0.95, 0.88 and 0.71. Both CPU and wall time changed. Earlier runs used the same project, edit sequence, Cargo command and toolchain but did not record steal, so this does not establish why those runs differed. Fixed-affinity controls on four CPUs and one CPU also varied widely. The sampler competes with both tools on one CPU.

## The lower-contention subset is exploratory

Both builds recorded under 2% steal in 14 pairs (4, 5, 4 and 1 per unrestricted block). The rule was chosen after the first three blocks and before the fourth. No timing outliers were dropped from the full comparison. The low-steal subset is descriptive, not an independent replication or a substitute for a dedicated host.

| Median, ms | Cargo | Struo | Paired Struo minus Cargo | Paired range |
|---|---:|---:|---:|---:|
| Wall | 965 | 1,023 | 56 | 18 to 142 |
| CPU | 1,093 | 1,337 | 244 | 154 to 317 |
| rustc wall | 805 | 814 | 18 | −23 to 82 |
| rustc CPU | 925 | 935 | 20 | −60 to 70 |
| Outside rustc wall | 162 | 207 | 42 | 15 to 61 |
| Outside rustc CPU | 166 | 403 | 236 | 181 to 251 |

Each column uses its own median. Mean paired wall difference was 63.39 ms: 21.09 before rustc, 23.11 in rustc and 19.19 after. Struo's logged shell command took a median 824 ms. From graph build entry to snapshot reuse took 64 ms, including validating 1,344 dependency records. Receipt validation request through graph reuse took 38 ms. Compiler command completion to action completion took 24 ms, including capturing two outputs, rechecking inputs and recording incremental state. These are gross intervals, not potential savings. Only the root compiler action missed on each measured edit. All library versions were verified.

Each tool used one invariant rustc argument vector across the 96 edits. Both used the same rustc 1.100.1 executable, edition 2024, five features, 65 external crate names, dev optimization defaults, line tables, no embedded bitcode, incremental state and link/metadata/dep-info emission. Cargo used `lib`, 13 warning flags, two check-cfg declarations and 284 dependency search paths. Struo used `rlib`, path remapping, 313 dependency search paths and different diagnostic, metadata and output naming options. No flag was isolated as a cause.

## The snapshot rejects stale dependency outputs

Clean builds missed 1,196 actions. The first edit stored a snapshot and the next reused it. Enabling `laravel-rust/search` alone after a snapshot hit bypassed it (1,193 hits, four misses). Deleting the feature crate's metadata and editing the root restored that file with the original SHA-256. Adding a public constant to `crates/core/src/lib.rs` alongside the root edit produced 14 misses. Reverting the core change while editing the root hit 13 actions and missed one.

Changing only rustc from 1.100.1 to 1.99.0 after a verified snapshot hit rebuilt the library with the requested compiler (423 misses). Switching back restored the correct library but each of the next three leaf edits replayed 400 hits. `plainrun/last.log` rejected 345 distinct target records for changed or missing outputs. The independent file check in `inspected.txt` found a regular-file mismatch in all 345. For example the unicode-ident library matched the initial build, but its metadata still matched 1.99.0 by hash and embedded compiler version. Checking every output protects correctness here. This was configuration-dependent: the search-enabled variant did not replay 400 hits. This does not establish a regression relative to the previous driver.

## Reproduce

Use the sibling snapshot README's optimized after binary, same 16 vCPU AMD EPYC Linux orb with 15.64 GiB RAM, Laravel ae98a69b4e90fe634950b6e7e59cb7366fa7c67a and the leaf fixture. The patches applied to Struo 9ec6abc8f21f2535ab9f9c6d560ee55e85a69920 correspond to the four local code commits through eff74648babf6bfc3e4f4632565f8fb1734a5d33. Driver SHA-256: 0fd29e2817824ddf9b61c52bb2c822a4cc64d21b1f21ef5ba3a3124fe81d66bf.

Extract `diagnostic.tar.gz` into an empty `$out`. To regenerate `report` from that directory, run `python3 analyze.py results stable fixed single light confirm`. Columns are median, minimum, maximum, interquartile range, mean and positive count. Times are milliseconds except steal percentages. `stable` names a failed attempt to stabilize the baseline. The first and second blocks use `time.py`; the last two unrestricted blocks use `sample.py`, which avoids rescanning old processes. Both sample `/proc` about every 5 ms, record the first and last sightings of the library rustc, and use its last observed user and system ticks (10 ms resolution). This undercounts process lifetime and can miss final CPU ticks. Whole-build CPU comes from wait4 and includes waited-for children, not detached daemons. The wall timer includes fork and polling until exit. Steal is the change in aggregate `/proc/stat` steal ticks divided by the change in all first eight CPU counters.

For new runs copy the archived scripts only into a fresh `$out` alongside `driver` and `work` (a disposable Laravel checkout with the fixture). From the Struo repository root:

```bash
set -eo pipefail
ln -s "$(mktemp -d "$HOME/.cache/laravel.XXXXXXXX")" "$out/out"
mise exec -- bash "$out/measure.sh"
mise exec -- bash "$out/repeat.sh"
mise exec -- taskset -c 0-3 bash "$out/fixed.sh"
mise exec -- taskset -c 3 bash "$out/single.sh"
mise exec -- bash "$out/light.sh"
mise exec -- bash "$out/confirm.sh"
python3 "$out/analyze.py" "$out"/{results,stable,fixed,single,light,confirm}
```

Each block alternates tool order. The initial seed and priming edit are excluded. Only use the controls on disposable copies. Install Rust 1.99.0 alongside 1.100.1. Run `check.sh` then `retest.sh` with `mise exec -- bash` after the paired runs. The original run moved `cache` to a separate volume and symlinked it back before those checks. For `clean.sh`, `proof.sh` and `audit.sh`, use separate clean Laravel checkouts named `fresh`, `isolated` and `probe`, respectively, with a new empty `fresh-cache` for each. `trace.sh` instead used `again` with the cache from `clean.sh`. All checks are untimed. Remove disposable checkouts, caches and symlink targets afterward.

To reproduce just the compiler switch, put `plainrun.sh`, `inspect_outputs.py`, `driver`, an empty `empty` directory and a fresh Laravel checkout named `plain` with the fixture in a new `$out`. Run `mise exec -- bash "$out/plainrun.sh"` then `python3 "$out/inspect_outputs.py"` with Python blake3 1.0.12. This compares regular files against both framed and legacy digests. It does not check directory digests.
