#!/bin/bash
set -euo pipefail
fresh=$(realpath "$(dirname "$0")/../2026-12-28-9ec6abc8-fresh")
out=$(realpath -m "$1")
mkdir -p "$out"
cp "$HOME/.cache/struo-bootstrap/bootstrap/struo" "$out/struo"
test -x "$out/struo"
test ! -e "$out/results"
git init -q "$out/source"
git -C "$out/source" fetch -q --depth=1 https://github.com/laravel/rust-framework.git ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C "$out/source" checkout -qb bench FETCH_HEAD
touch "$out/.laravel-bench"
# The fresh runner seeds only when snapshot is absent. No server for uncached runs.
mkdir "$out/snapshot"
# 8 ABBA-alternating pairs using Struo's default settings (no build_script_jobs override).
for sample in cold-1 cargo-1 cargo-2 cold-2 \
              cold-3 cargo-3 cargo-4 cold-4 \
              cold-5 cargo-5 cargo-6 cold-6 \
              cold-7 cargo-7 cargo-8 cold-8; do
  env -i PATH="$(dirname "$(command -v rustup)"):$(dirname "$(command -v node)"):/usr/bin:/bin" \
    HOME="$HOME" RUSTUP_HOME="$(rustup show home)" CASES="$sample" \
    taskset -c 0-3 bash "$fresh/measure.sh" "$out"
done
for file in "$out"/results/cold-*.sha256; do cmp "$out/results/cold-1.sha256" "$file"; done
echo "All 8 Struo cold libraries matched byte for byte: $(cat "$out/results/cold-1.sha256")"
