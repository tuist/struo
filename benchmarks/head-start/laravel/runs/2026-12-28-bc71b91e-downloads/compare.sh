#!/bin/bash
set -euo pipefail
fresh=$(realpath "$(dirname "$0")/../2026-12-28-9ec6abc8-fresh")
# RustFS records the literal path used to seed its pool, including symlinks.
out=$(realpath -s "$1")
test -f "$out/.laravel-bench"
test ! -e "$out/order"
mkdir "$out/control"
ln -s "$fresh"/{fixture.star,proxy.mjs,time_build.py} "$out/control/"
# Use the same shaped link for unchanged and edited restores.
sed '/unchanged|rtt/s/delay=.*/start "$case" 50 200 ;;/' "$fresh/measure.sh" > "$out/control/measure.sh"
grep -Fq 'unchanged|rtt*) cp -a snapshot store; start "$case" 50 200' "$out/control/measure.sh"
measure() {
  env -i PATH="$(dirname "$(command -v rustup)"):$(dirname "$(command -v node)"):/usr/bin:/bin" \
    HOME="$HOME" RUSTUP_HOME="$(rustup show home)" CASES="$1" \
    taskset -c 0-3 bash "${2:-$fresh}/measure.sh" "$out"
}
run() {
  local variant=$1 case=$2 harness=$fresh
  ln -sfn "$variant" "$out/struo"
  if [[ -d $out/$variant-snapshot ]]; then mv "$out/$variant-snapshot" "$out/snapshot"; fi
  if [[ $case == control-* ]]; then harness=$out/control; fi
  echo "$variant $case" | tee -a "$out/order"
  measure "${case/control-*/unchanged}" "$harness"
  mv "$out/snapshot" "$out/$variant-snapshot"
  if [[ $case == control-* ]]; then
    cmp "$out/$variant-results/seed.sha256" "$out/results/unchanged.sha256"
    mv "$out/results" "$out/$case"
  elif [[ $case == unchanged ]]; then
    mv "$out/results" "$out/$variant-results"
  else
    cmp "$out/results/home-1.sha256" "$out/results/$case.sha256"
    mv "$out/results" "$out/edits"
  fi
}
for v in before after; do
  if [[ ! -d $out/$v-snapshot ]]; then run "$v" unchanged; fi
  python3 "$fresh/report.py" "$out/$v-results" > "$out/$v.csv"
done
cmp "$out/before-results/seed.sha256" "$out/after-results/seed.sha256"
for profile in home rtt150 control; do
  count=6
  if [[ $profile == home ]]; then count=10; fi
  for ((n=1;n<=count;n++)); do
    case $((n%4)) in 1|0) v=before;; *) v=after;; esac
    if [[ $profile != control && -d $out/edits ]]; then mv "$out/edits" "$out/results"; fi
    run "$v" "$profile-$n"
    if [[ $profile == control ]]; then
      cp "$out/$v-results/seed.sha256" "$out/control-$n/"
      python3 "$fresh/report.py" "$out/control-$n" > "$out/control-$n.csv"
    fi
  done
done
python3 "$fresh/report.py" "$out/edits" | tee "$out/timings.csv"
ln -sfn after "$out/struo"
mv "$out/after-snapshot" "$out/snapshot"
measure 'cargo-1 home-1 home-2 cargo-2 cargo-3 home-3 cold-1'
cp -r "$out/work/.struo/out/cargo_laravel_rust" "$out/cold-lib"
measure home-4
cp -r "$out/work/.struo/out/cargo_laravel_rust" "$out/restored-lib"
ln -sfn before "$out/struo"
measure cold-2
cmp "$out/results/cold-1.sha256" "$out/results/cold-2.sha256"
for f in "$out"/results/home-*.sha256; do cmp "$out/edits/home-1.sha256" "$f"; done
python3 "$fresh/report.py" "$out/results" | tee "$out/native.csv"

# Link against the same complete dependency tree for both library variants.
args=()
for dir in "$out"/work/.struo/out/*; do
  args+=(-L "dependency=$dir")
  if [[ -d $dir/build ]]; then args+=(-L "native=$dir/build"); fi
done
for kind in cold restored; do
  lib=("$out/$kind-lib/"*.rlib)
  echo 'fn main() { assert_eq!(laravel::VERSION, "0.7.0-leaf"); let _app = laravel::Application::configure().create(); println!("{}", laravel::VERSION); }' |
    rustc --edition 2024 --extern "laravel=${lib[0]}" "${args[@]}" -o "$out/app-$kind" -
  "$out/app-$kind"
done
cmp "$out/app-cold" "$out/app-restored"
