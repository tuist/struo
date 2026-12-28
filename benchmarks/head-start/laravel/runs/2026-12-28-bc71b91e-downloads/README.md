# Laravel Rust: smaller restores after a leaf edit

Unpublished Linux diagnostic, 2026-12-28. The edited library downloaded 118,809,185 instead of 144,114,614 bytes (17.6% less) and made 757 instead of 775 requests in every pair. All edited restores reused the remote graph and 1,195 of 1,196 actions with 736 remote bundle hits. Only `cargo_laravel_rust:rustc` missed.

| Fresh checkout | Pairs | Before median (range), s | After median (range), s | Median paired saving | Wins |
|---|---:|---:|---:|---:|---:|
| Edited, 50 ms / 200 Mbit/s | 5 | 13.451 (11.623–16.769) | 11.415 (10.871–13.448) | 1.220 s (10.1%) | 5 |
| Edited, 150 ms uncapped | 3 | 16.042 (16.000–16.308) | 15.534 (15.151–16.337) | 0.466 s (2.9%) | 2 |
| Unchanged, 50 ms / 200 Mbit/s | 3 | 1.524 (1.437–1.741) | 1.797 (1.770–2.064) | −0.323 s (−18.6%) | 0 |

Pair adjacent rows per profile in `timings.csv` and `unchanged.csv` according to `order`. Take the median of before minus after or that difference divided by before. One baseline had 18.37% CPU steal. Requiring both sides below 2% leaves two 50 ms edited pairs saving 208 and 1,220 ms. The smallest all-sample win was 4 ms. Waiting for discovered inputs before fetching the old outputs delays unchanged hits. They still reused all actions and transferred about 8.95 MB.

In a separate comparison (`native.csv`, pairs 1–3), Cargo took 48.207 s (41.227–49.110) and optimized Struo took 10.923 s (10.776–11.734) at 50 ms / 200 Mbit/s. Median paired speedup was 4.47× and saving 37.431 s. All six samples had under 0.5% steal. Cargo used crates.io directly. A single optimized build without a remote took 58.902 s. `home-4` and `cold-2` (baseline) are extra correctness controls, excluded from timings above.

Before and after produced identical SHA-256 hashes within each scenario. Comparing the cold edited build to the restored edit showed a pre-existing difference of 52 metadata bytes, with matching object code. The reason for that difference is unknown. Linking each optimized library against the same complete dependency tree and constructing a Laravel application produced identical executables that printed `0.7.0-leaf`. This does not test every native linking mode or platform.

## Reproduce

Use the [fresh experiment](../2026-12-28-9ec6abc8-fresh/README.md) prerequisites, fixture, edit and machine settings: Laravel `ae98a69b4e90fe634950b6e7e59cb7366fa7c67a`, dev library with SQLite, Rust 1.100.1, Node 26.10.0, RustFS 1.1.0, Ubuntu 24.04.5 AMD EPYC x86_64, CPUs 0–3 of 16, 15.64 GiB. Each variant needs its own pre-edit seed because the prelude changes action inputs. Seeds and initial zero-delay checks overlapped other builds and are excluded. Each timed restore resets the server to the corresponding snapshot and starts with a new checkout and empty client state.

Run from a checkout containing these results. `after` was built with the changes in the second revision before committing them. `binaries` records exact hashes. Use the source checkout paths below only for building the two tools. Keep the benchmark directory outside both worktrees.

```bash
set -euo pipefail
run=$PWD/benchmarks/head-start/laravel/runs/2026-12-28-bc71b91e-downloads
out=$(mktemp -d)
for variant in before after; do
  rev=bc71b91ea2d4f4db6bbecbfb68916c35f9cfb4f2
  if [[ $variant == after ]]; then rev=7fd359ae1db0413814df2ae5ace02ff583845495; fi
  git worktree add --detach "$out/src-$variant" "$rev"
  (cd "$out/src-$variant" && CARGO_PROFILE_BOOTSTRAP_OPT_LEVEL=3 CARGO_PROFILE_BOOTSTRAP_STRIP=symbols mise exec -- cargo build --locked --profile bootstrap -p struo-cli --bin struo --target-dir "$out/build")
  cp "$out/build/bootstrap/struo" "$out/$variant"
  git worktree remove "$out/src-$variant"
done
git init -q "$out/source"
git -C "$out/source" fetch -q --depth=1 https://github.com/laravel/rust-framework.git ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C "$out/source" checkout -qb bench FETCH_HEAD
curl -fsSL https://github.com/rustfs/rustfs/releases/download/1.1.0/rustfs-linux-x86_64-gnu-v1.1.0.zip -o "$out/rustfs.zip"
echo "09ff3c593fea638645f071605716335203fc10c4fa6ee7b3855dc3be14819068  $out/rustfs.zip" | sha256sum -c -
unzip -q "$out/rustfs.zip" rustfs -d "$out"
touch "$out/.laravel-bench"
mise exec -- bash "$run/compare.sh" "$out"
```

Replace `rtt150` in `compare.sh` with e.g. `rtt25` for another uncapped latency. The runner combines the seed, paired runs and subsequent controls originally invoked in stages. Extract `observations.tar.gz` and run the fresh experiment's `report.py` against `edits`, `results` and each `control-N` directory to regenerate the rows. The archive also includes an excluded intermediate smoke run (126.41 MB before moving prefetch past validation) and a failed server startup caused by resolving the seed directory symlink differently. The runner preserves that path now.
