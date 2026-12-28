#!/bin/bash
set -euo pipefail
here=$(realpath "$(dirname "$0")")
fresh=$here/../2026-12-28-9ec6abc8-fresh
out=$(realpath "$1")
test -f "$out/.laravel-bench"
test ! -e "$out/snapshot"
test ! -e "$out/results"
run() {
  ln -sfn "$1" "$out/struo"
  echo "$1" | tee -a "$out/order"
  env -i PATH="$(dirname "$(command -v rustup)"):$(dirname "$(command -v node)"):/usr/bin:/bin" HOME="$HOME" RUSTUP_HOME="$(rustup show home)" CASES="$2" taskset -c 0-3 bash "$fresh/measure.sh" "$out" | tee -a "$out/order"
}
run before unchanged
for profile in home rtt150; do
  first=1
  if [[ $profile == rtt150 ]]; then first=5; fi
  for ((n=first;n<=12;n++)); do
    case $((n%4)) in 1|0) variant=before;; *) variant=after;; esac
    run "$variant" "$profile-$n"
    cmp "$out/results/home-1.sha256" "$out/results/$profile-$n.sha256"
  done
done
python3 "$fresh/report.py" "$out/results" | tee "$out/timings.csv"
