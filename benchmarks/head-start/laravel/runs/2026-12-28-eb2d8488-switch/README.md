# Laravel compiler switch

Unpublished local diagnostic, December 28, 2026. Does a dev build of Laravel Rust with SQLite resume dependency snapshot reuse after rustc 1.100.1 → 1.99.0 → 1.100.1?

## Both fixed sequences resumed reuse

| Execution order | Return (s) | Next 12 edits, median (range), s | Return plus edits (s) | Median CPU steal |
|---|---:|---:|---:|---:|
| Before, old | 10.435 | 2.8735 (2.283–3.336) | 45.524 | 15.6% |
| Fixed, fixed1 | 7.553 | 0.964 (0.857–1.123) | 19.211 | 2.1% |
| Fixed, after2 | 7.431 | 0.8875 (0.847–1.253) | 18.633 | 1.8% |
| Before, before2 | 7.174 | 2.4565 (1.141–3.000) | 33.340 | 17.3% |

On all 24 baseline edits, Struo replayed 400 cached actions. Both fixed blocks stored a snapshot on the first edit and reused it for the other 11, with zero action hits. Only Laravel's compiler missed on each of the 48 edits. All four returns logged 425 hits and one miss. Both fixed returns restored the pre-switch unicode-ident library and metadata hashes. Both baseline returns left the older metadata. Laravel version and compiler checks passed throughout. This checks metadata, not full binary equivalence. The engine regression also checks that an absent, unused output stays absent.

Median wall time fell from 2.792 to 0.9225 s; CPU from 4.0915 to 1.264 s; time outside the compiler from 1.2375 to 0.1685 s. These are pooled observations from consecutive sequences, not interleaved pairs. Both fixed blocks saw less contention. Even the compiler command changed from 1.495 to 0.736 s at the median. Do not attribute the full difference to the fix. The switch back alone was slower with the fix in round two. No remote, Cargo, feature, removed-source or core edit comparison here.

## Reproduce

Use Linux with the repository build prerequisites, rustup, jq, binutils, ripgrep and Python 3. This Ubuntu 24.04.5 x86-64 orb had 16 AMD EPYC vCPUs, 15.64 GiB visible memory and Struo's default 10.43 GiB budget. Both optimized binaries used rustc 1.100.1. See `binaries` for hashes. The baseline is local Struo eb2d8488631cbdf0846e97b58409486d423eba36. To reconstruct its code from 9ec6abc8f21f2535ab9f9c6d560ee55e85a69920 with the downloaded runs, apply the sibling watcher, scans, replay and snapshot patches in that order first. Run from the Struo root in a disposable checkout.

```bash
set -euo pipefail
runs=$PWD/benchmarks/head-start/laravel/runs
run=$runs/2026-12-28-eb2d8488-switch
out=$(mktemp -d)
cp "$run/plainrun.sh" "$out/"
mise exec -- rustup toolchain install 1.99.0 --profile minimal
git init -q "$out/work"
git -C "$out/work" fetch --depth 1 https://github.com/laravel/rust-framework.git ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C "$out/work" checkout --detach FETCH_HEAD
cp "$runs/2026-12-28-9ec6abc8-leaf/fixture.star" "$out/work/struo.star"
build=$HOME/.cache/struo-bootstrap
for variant in before after; do
  if [[ $variant == after ]]; then git apply "$run/switch.patch"; fi
  CARGO_PROFILE_BOOTSTRAP_OPT_LEVEL=3 CARGO_PROFILE_BOOTSTRAP_STRIP=symbols mise exec -- cargo build --locked --profile bootstrap --package struo-cli --bin struo --target-dir "$build"
  cp "$build/bootstrap/struo" "$out/$variant"
done
for block in old fixed1 after2 before2; do
  case $block in old|before2) variant=before;; *) variant=after;; esac
  ln -sfn "$variant" "$out/driver"
  cp -a "$out/work" "$out/plain"
  mise exec -- bash "$out/plainrun.sh" | tee "$out/$block.txt"
  mv "$out/plainrun" "$out/$block"
  rm -rf "$out"/{plain,plainrun-runtime,plainrun-state,fresh-cache}
done
```

To regenerate `summary.txt` alone, extract `observations.tar.gz` into an empty `$out` and run:

```bash
python3 "$run/summary.py" "$out"/{old,before2}
python3 "$run/summary.py" "$out"/{fixed1,after2}
```

Each block starts with a clean copy of the pinned workspace and Cargo.lock, fresh local caches and no remote. The measured machine kept the fresh cache on its home volume. `plainrun.sh` uses only the Helix adapter's environment cleanup. It builds the library, edits `src/lib.rs` twice, switches compilers without editing, edits once, switches back without editing, then appends a different suffix to the original VERSION for each of 12 saves. Bash times CLI launch through exit with debug logging. The script checks the version and compiler in Laravel metadata outside the timer and records both unicode-ident outputs. A failed build or version check stops the sequence. CPU sums user and system time across cores. Steal is the fraction of aggregate CPU ticks withheld by the hypervisor. Outside-command time subtracts Struo's logged local command duration from elapsed time.
