# Laravel receipt scans

Unpublished diagnostic on the same 16-vCPU AMD EPYC Linux orb as the sibling leaf run. Both Struo binaries used Cargo's bootstrap profile with opt-level 3 and stripped symbols, not the release profile. Both include the watcher fix. Only `after` includes the receipt change. The native build and the Struo target kept the upstream dev profile with SQLite. See `binaries` for SHA-256 values and the sibling leaf run for tool versions, fixture and proxy settings.

The three tools ran sequentially in separate copies of the pinned checkout with independent local state. After a seed and one priming edit, the runner rotated through all six orderings twice. All 36 libraries contained the expected version. Neither Struo binary reset compiler state during the 12 edits. Both ran only the library compiler action. Times are CLI wall milliseconds. These are successive edits, not independent clean builds.

| Tool | Median | Range | Median outside compiler command |
|---|---:|---:|---:|
| Before | 913 | 879–1141 | 239 |
| After | 875.5 | 849–1090 | 203 |
| Cargo | 759 | 738–1112 | Not instrumented |

The patch saved a median 40.5 ms across paired edits (9–130 ms), winning all 12. Cargo beat patched Struo on 11 of 12 edits by a median paired 109.5 ms across all 12. The median time between compiler completion and the end of the session fell from 63.55 to 34.85 ms. A separate untimed `strace` edit recorded 17 directory opens for the root's `.git/objects` before and one after, and the same reduction for `src`. No timings from the trace enter the comparison.

## Optimized latency matrix

The same `after` binary ran the sibling leaf matrix immediately afterward. Each latency reused the three cold controls (31.438, 38.588 and 35.611 seconds). Savings are the median of the three same-round differences. The cache won all rounds through 150 ms and lost all rounds from 400 ms. Machine speed and the driver both changed relative to earlier measurements, so this does not isolate the impact of the scan change. The paired local comparison above does.

| Added RTT | Median seconds | Range | Paired seconds saved |
|---|---:|---:|---:|
| 0 ms | 4.405 | 4.377–5.826 | 31.206 |
| 10 ms | 5.500 | 5.483–8.863 | 30.128 |
| 50 ms | 8.461 | 8.314–8.787 | 27.297 |
| 150 ms | 17.021 | 16.830–17.458 | 18.590 |
| 400 ms | 39.809 | 38.807–40.860 | −3.196 |
| 600 ms | 55.795 | 55.507–57.589 | −21.978 |
| 800 ms | 73.059 | 72.773–74.564 | −37.448 |

First edits after independent seeds took 4.377 s (4.363–4.401) with Struo and 0.915 s (0.858–1.049) with Cargo. All 21 remote edits hit 1195 actions, logged 736 remote-bundle lookups and missed only the edited library. The unchanged restore matched the seed hash. All cold builds missed 1196 actions. Edited remote archives agreed with each other but differed from the cold archives. An untimed rustc const assertion against the final restored library accepted 0.7.0-leaf and rejected 0.7.0. This checks the edit, not binary equivalence. See raw.tar.gz, phases.csv, latency-order and summary.json.

## Reproduce

Use a clean checkout of Struo at 9ec6abc8f21f2535ab9f9c6d560ee55e85a69920 with the retained Laravel runs available. Run from the repository root on Linux with the prerequisites in the leaf README plus strace. Use fresh disposable directories. The two build commands change only the Struo optimization settings, not the Laravel target profile.

```bash
set -eo pipefail
runs=benchmarks/head-start/laravel/runs
run=$runs/2026-12-28-9ec6abc8-scans
leaf=$runs/2026-12-28-9ec6abc8-leaf
out=$PWD/.amp/laravel-receipts
mkdir "$out"
cp "$run/pair.sh" "$out/"
mise run graph -- --version
git apply "$runs/2026-12-28-9ec6abc8-watcher/watcher.patch"
build=$HOME/.cache/struo-bootstrap
for tool in before after; do
  if [[ $tool == after ]]; then git apply "$run/scans.patch"; fi
  CARGO_PROFILE_BOOTSTRAP_OPT_LEVEL=3 CARGO_PROFILE_BOOTSTRAP_STRIP=symbols mise exec -- cargo build --locked --profile bootstrap --package struo-cli --bin struo --target-dir "$build"
  cp "$build/bootstrap/struo" "$out/$tool"
done
git init -q "$out/work"
git -C "$out/work" fetch -q --depth=1 https://github.com/laravel/rust-framework ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C "$out/work" checkout -q FETCH_HEAD
cp "$leaf/fixture.star" "$out/work/struo.star"
mise exec -- bash "$out/pair.sh" | tee "$out/order"
python3 "$run/edits.py" "$out/pair"
```

The runner records the separate cache directory under `$HOME/.cache` in `$out/scratch`. Remove that disposable directory and the three generated checkout copies after inspection. `observations.tar.gz` holds the original pair directory. To repeat the latency matrix, keep the `after` binary and use the sibling replay script. Omit `CASES` for the complete matrix, or select a different delay as shown:

```bash
STRUO_BINARY="$out/after" CASES='cold-1 rtt25-1 rtt25-2 cold-2 cold-3 rtt25-3' mise exec -- bash "$leaf/replay.sh" "$PWD/.amp/laravel-25"
```
