#!/usr/bin/env bash
set -euo pipefail
scratch="$PWD/.amp/in/orb-backup"
run="$PWD/benchmarks/codex/runs/2026-12-15-6a1c3bc8-receipt-position"
comparison="codex-receipt-position-comparison"
test ! -e "$run"
test ! -e "$scratch/$comparison/artifact-backup"
mkdir -p "$run"
for file in meta.json samples.jsonl summary.json baseline-source.patch patched-source.patch compare.py reproduce.py; do
  cp "$scratch/$comparison/$file" "$run/$file"
done
cp "$scratch/summarize-receipt-position.py" "$run/summarize.py"
python3 "$run/summarize.py" "$run" > "$run/regenerated-summary.json"
cmp "$run/summary.json" "$run/regenerated-summary.json"
rm "$run/regenerated-summary.json"
cp "$scratch/audit-receipt-position.py" "$run/audit.py"
python3 "$run/audit.py" "$scratch/$comparison" > "$run/verification.json"
cp "$scratch/build-receipt-position.sh" "$run/build.sh"
cp "$scratch/retain-receipt-position.sh" "$run/retain.sh"
cp "$scratch/receipt-position-source-difference.txt" "$run/source-difference.txt"
cp "$scratch/receipt-position-source-compiler.txt" "$run/source-compiler.txt"
cp "$PWD/benchmarks/codex/runs/2026-12-15-6a1c3bc8-mold-incremental/meta.json" "$run/workload-meta.json"
for log in cache-tests receipt-tests outcome-tests build verification; do
  cp "/tmp/receipt-position-$log.log" "$run/$log.log"
done
cp /tmp/receipt-position-comparison.log "$run/driver.log"
tar -czf "$run/raw.tar.gz" -C "$scratch" "$comparison" receipt-position-before codex-graph-fallback-trace codex-graph-switch-trace receipt-position-retention-incomplete
tar -dzf "$run/raw.tar.gz" -C "$scratch"
(
  cd "$run"
  sha256sum raw.tar.gz baseline-source.patch patched-source.patch compare.py reproduce.py build.sh > checksums.sha256
)
printf '%s\n' "$run"
