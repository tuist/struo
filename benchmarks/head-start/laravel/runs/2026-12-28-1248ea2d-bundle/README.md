# Verified bundle reuse

Unpublished local diagnostic, December 28, 2026. Checking verified inline blob membership before probing object storage eliminated 354 of 1,129 HTTP requests per edited restore. Range responses fell from 356 to two. Each saved just 26 bytes, so the improvement depends on latency. The full library SHA-256 matched across all 20 edited builds. All reused the remote graph and 1,195 actions with 736 remote bundle hits. Only Laravel's compiler missed.

| Cache link | Pairs | Before median (range), s | After median (range), s | Paired median saving | Wins |
|---|---:|---:|---:|---:|---:|
| 50 ms, 200 Mbit/s | 6 | 12.694 (12.459–13.537) | 11.965 (11.365–12.741) | 1.110 s, 8.6% | 5 |
| 150 ms, uncapped | 4 | 19.531 (19.445–19.567) | 16.345 (15.837–16.888) | 3.189 s, 16.3% | 4 |

Pair adjacent rows within each profile in `timings.csv`, alternating before/after and after/before. For each pair compute before minus after and divide by before for the percentage, then take each median. The slowest relative outcome was a 236 ms loss. Requiring both samples below 2% CPU steal leaves five and two pairs respectively (929 and 3,621.5 ms saved). The seed overlapped a CLI build and is excluded. Neither Cargo nor the public release was timed in this comparison.

## Reproduce

Use the [fresh clone experiment](../2026-12-28-9ec6abc8-fresh/README.md) for prerequisites, machine, workload, Laravel revision and cache settings. Same four CPUs, Rust 1.100.1, Node 26.10.0, RustFS 1.1.0 and SQLite dev library. Use a disposable Struo checkout at 1248ea2d5c83f835c171efccd89abd02a8cf6fde with this directory available. The baseline has the preceding local changes. The patch changes only the cache crate. `binaries` contains SHA-256 hashes. Run at the Struo root:

```bash
set -euo pipefail
run=$PWD/benchmarks/head-start/laravel/runs/2026-12-28-1248ea2d-bundle
out=$(mktemp -d)
build=$HOME/.cache/struo-bootstrap
for variant in before after; do
  if [[ $variant == after ]]; then git apply "$run/bundle.patch"; fi
  CARGO_PROFILE_BOOTSTRAP_OPT_LEVEL=3 CARGO_PROFILE_BOOTSTRAP_STRIP=symbols mise exec -- cargo build --locked --profile bootstrap --package struo-cli --bin struo --target-dir "$build"
  cp "$build/bootstrap/struo" "$out/$variant"
done
fresh=$run/../2026-12-28-9ec6abc8-fresh
git init -q "$out/source"
git -C "$out/source" fetch -q --depth=1 https://github.com/laravel/rust-framework.git ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C "$out/source" checkout -qb bench FETCH_HEAD
curl -fsSL https://github.com/rustfs/rustfs/releases/download/1.1.0/rustfs-linux-x86_64-gnu-v1.1.0.zip -o "$out/rustfs.zip"
echo "09ff3c593fea638645f071605716335203fc10c4fa6ee7b3855dc3be14819068  $out/rustfs.zip" | sha256sum -c -
unzip -q "$out/rustfs.zip" rustfs -d "$out"
touch "$out/.laravel-bench"
mise exec -- bash "$run/compare.sh" "$out"
```

To verify `timings.csv` without building, extract `observations.tar.gz` into an empty directory and run `python3 "$fresh/report.py" results` there. `order` records execution order. The harness uses the same unedited baseline seed for both binaries, resets all client state, and checks library hashes and versions outside the timer.
