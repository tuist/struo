#!/bin/bash
# Continue the scan runner's warm worktrees with 36 new version strings.
set -euo pipefail
out=$1
scans=benchmarks/head-start/laravel/runs/2026-12-28-9ec6abc8-scans
for prefix in leb lec led; do
  mkdir "$out/$prefix"
  sed -e '/^mkdir pair empty/,/^done$/c scratch=$(cat scratch)' \
      -e 's/in base leaf leag/in leag/' -e 's/lear trace; do/lear; do/' \
      -e "s/lea/$prefix/g" -e "s|dest=\$root/pair/|dest=\$root/$prefix/|" \
      "$scans/pair.sh" > "$out/$prefix.sh"
  bash "$out/$prefix.sh" | tee "$out/$prefix/order"
  sed "s/-lea{/-$prefix{/g" "$scans/edits.py" | python3 - "$out/$prefix" | tee "$out/$prefix/edits.txt"
done
