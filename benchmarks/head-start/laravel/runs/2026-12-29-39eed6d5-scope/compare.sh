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
mkdir "$out"/{snapshot,one,two,probe}
ln -s "$fresh"/{measure.sh,time_build.py} "$out/one/"
ln -s "$fresh"/{measure.sh,time_build.py} "$out/two/"
sed '/name = "cargo",/a\    build_script_jobs = 1,' "$fresh/fixture.star" > "$out/one/fixture.star"
sed '/build_script_jobs/a\    frontend_threads = 2,' "$out/one/fixture.star" > "$out/two/fixture.star"
ln -s "$out/one"/{fixture.star,time_build.py} "$out/probe/"
sed '/^  reset_work$/a\  sed -i '\''/^axum = .*"ws"/c axum.workspace = true'\'' work/crates/reverb/Cargo.toml\n  git -C work diff -- crates/reverb/Cargo.toml > "results/$case.patch"' "$fresh/measure.sh" > "$out/probe/measure.sh"
run() {
  env -i PATH="$(dirname "$(command -v rustup)"):$(dirname "$(command -v node)"):/usr/bin:/bin" \
    HOME="$HOME" RUSTUP_HOME="$(rustup show home)" CASES="$2" \
    taskset -c 0-3 bash "$out/$1/measure.sh" "$out"
}
run one 'cold-1 cargo-1 cargo-2 cold-2 cold-3 cargo-3 cargo-4 cold-4 cold-5 cargo-5 cargo-6 cold-6 cold-7 cargo-7 cargo-8'
jq '.features' "$out"/work/target/debug/build/axum/*/fingerprint/lib-axum.json > "$out/results/axum-features.txt"
run one cold-8
grep -hoE '[^ ]*/extract/(ws|path/mod)\.rs' "$out"/work/.struo/out/axum-0*/*.d | sort -u > "$out/results/axum-struo.txt"
run probe cold-9
grep -hoE '[^ ]*/extract/(ws|path/mod)\.rs' "$out"/work/.struo/out/axum-0*/*.d | sort -u > "$out/results/axum-probe.txt"
run two 'cold-10 cargo-10 cargo-11 cold-11'
