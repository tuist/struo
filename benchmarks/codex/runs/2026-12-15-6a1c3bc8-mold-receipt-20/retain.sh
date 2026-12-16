#!/usr/bin/env bash
set -euo pipefail
root="$PWD"
scratch="$root/.amp/in/orb-backup"
test -f "$scratch/codex-mold-receipt-20/completed.json"
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$root/.struo/benchmarks/bin/struo-receipt-position.source.patch" -
for suffix in '' '-20'; do
  name="codex-mold-receipt$suffix"
  run="$root/benchmarks/codex/runs/2026-12-15-6a1c3bc8-mold-receipt$suffix"
  test ! -e "$run"
  mkdir "$run"
  for file in meta.json summary.json samples.jsonl validations.jsonl maintenance.jsonl source.patch run.py completed.json; do
    cp "$scratch/$name/$file" "$run/$file"
  done
  cp "$scratch/audit-mold-rerun.py" "$run/audit.py"
  python3 "$run/audit.py" "$scratch/$name" > "$run/compiler-audit.json"
  cp "$scratch/summarize-mold-rerun.py" "$run/summarize.py"
  python3 "$run/summarize.py" "$run" > "$run/regenerated-summary.json"
  cmp "$run/summary.json" "$run/regenerated-summary.json"
  rm "$run/regenerated-summary.json"
  cp "$scratch/build-receipt-position.sh" "$run/build.sh"
  cp "$scratch/receipt-position-source-compiler.txt" "$run/source-compiler.txt"
  cp "$scratch/$name-preparation/launch.sh" "$run/launch.sh"
  cp "/tmp/$name.log" "$run/driver.log"
  cp "$scratch/retain-mold-rerun.sh" "$run/retain.sh"
  tar -czf "$run/raw.tar.gz" -C "$scratch" "$name" "$name-preparation"
  tar -dzf "$run/raw.tar.gz" -C "$scratch"
  (
    cd "$run"
    sha256sum raw.tar.gz source.patch run.py build.sh launch.sh audit.py summarize.py > checksums.sha256
    sha256sum --check checksums.sha256
  )
done
