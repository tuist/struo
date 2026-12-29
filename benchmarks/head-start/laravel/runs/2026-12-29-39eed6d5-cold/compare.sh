#!/bin/bash
set -euo pipefail
fresh=$(realpath "$(dirname "$0")/../2026-12-28-9ec6abc8-fresh")
out=$(realpath "$1")
test -x "$out/struo"
test ! -e "$out/results"
git init -q "$out/source"
git -C "$out/source" fetch -q --depth=1 https://github.com/laravel/rust-framework.git ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C "$out/source" checkout -qb bench FETCH_HEAD
touch "$out/.laravel-bench"
# The fresh runner seeds only when snapshot is absent. No server for these cases.
mkdir "$out/snapshot" "$out/one"
ln -s "$fresh"/{measure.sh,time_build.py} "$out/one/"
sed '/name = "cargo",/a\    build_script_jobs = 1,' "$fresh/fixture.star" > "$out/one/fixture.star"
for sample in cold-1 cargo-1 cargo-2 cold-2 cold-3 cargo-3 \
              cold-4 cargo-4 cargo-5 cold-5 cold-6 cargo-6 \
              cold-7 cargo-7 cold-10 cargo-8 cold-11 cold-8 cold-12 cold-9 cargo-9; do
  harness=$fresh
  case $sample in cold-[456]|cold-1[012]) harness=$out/one ;; esac
  env -i PATH="$(dirname "$(command -v rustup)"):$(dirname "$(command -v node)"):/usr/bin:/bin" \
    HOME="$HOME" RUSTUP_HOME="$(rustup show home)" CASES="$sample" \
    taskset -c 0-3 bash "$harness/measure.sh" "$out"
done
for file in "$out"/results/cold-*.sha256; do cmp "$out/results/cold-1.sha256" "$file"; done
python3 "$fresh/report.py" "$out/results" | tee "$out/timings.csv"
