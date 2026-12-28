# Laravel Rust atomic saves

Unpublished Linux comparison on the same orb and toolchain as the sibling leaf run (see its meta.json). The only change to Struo was watcher.patch. No remote cache. Each round rotated the original bootstrap driver, patched bootstrap driver and Cargo, each with its own tracker runtime and fresh seed. Within a sequence, sed replaced src/lib.rs three times, retaining build state. Timings include CLI launch through exit. Medians and ranges in milliseconds, three per cell.

| Edit | Original | Patched | Cargo |
|---|---:|---:|---:|
| -leaf | 5285 (4649–6450) | 4197 (4097–4355) | 890 (783–909) |
| -leag | 2356 (1834–2663) | 1318 (1285–1333) | 858 (777–893) |
| -leah | 1960 (1866–2254) | 1359 (1312–1377) | 857 (784–859) |

The nine original logs each lost history and recorded 1196 completed actions. The patched logs retained history and recorded one each. Both ran one compiler command per edit. Compiler times varied, so the wall-time difference includes more than graph checks. Each library contained the expected version. After fixed3, moving src/lib.rs outside the workspace failed the build with a missing source diagnostic (exit 2). Restoring the original file returned the 0.7.0 library. No compiler-state policy changes or remote-cache reruns.

From a clean Linux checkout of 9ec6abc8f21f2535ab9f9c6d560ee55e85a69920 with both run directories available, use an unused disposable path. Keep the original driver in target/graph-driver.

```bash
set -eo pipefail
run=benchmarks/head-start/laravel/runs/2026-12-28-9ec6abc8-watcher
leaf=$run/../2026-12-28-9ec6abc8-leaf
out=/tmp/laravel-watcher
mkdir "$out"
mise run graph -- --version
git apply "$run/watcher.patch"
build=${XDG_CACHE_HOME:-$HOME/.cache}/struo-bootstrap
CARGO_PROFILE_BOOTSTRAP_STRIP=symbols mise exec -- cargo build --locked --profile bootstrap --package struo-cli --bin struo --target-dir "$build"
git init -q "$out/work"
git -C "$out/work" fetch -q --depth=1 https://github.com/laravel/rust-framework ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C "$out/work" checkout -q FETCH_HEAD
cp "$leaf/fixture.star" "$out/work/struo.star"
mise exec -- cargo metadata --locked --manifest-path "$out/work/Cargo.toml" --format-version 1 >/dev/null
mise exec -- bash "$leaf/sequence.sh" "$out" "$build/bootstrap/struo" | tee "$out/order"
```
