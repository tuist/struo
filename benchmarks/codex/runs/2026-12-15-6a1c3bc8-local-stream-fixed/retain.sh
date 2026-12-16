#!/usr/bin/env bash
set -euo pipefail
root="$PWD"
scratch="$root/.amp/in/orb-backup"
comparison="${1:-codex-local-stream-comparison}"
experiment="${2:-local-stream}"
run="$root/benchmarks/codex/runs/2026-12-15-6a1c3bc8-$experiment"
test ! -e "$run"
test ! -e "$scratch/$comparison/artifact-backup"
mkdir -p "$run"
for file in meta.json summary.json samples.jsonl validations.jsonl baseline-source.patch patched-source.patch compare.py; do
  cp "$scratch/$comparison/$file" "$run/$file"
done
if test -e "$scratch/$comparison/preparation.jsonl"; then
  cp "$scratch/$comparison/preparation.jsonl" "$run/preparation.jsonl"
fi
cp "$scratch/audit-local-stream.py" "$run/audit.py"
python3 "$run/audit.py" "$scratch/$comparison" > "$run/verification.json"
cp "$scratch/local-stream-headroom-cleanup.txt" "$run/headroom-cleanup.txt"
{
  date -u -Iseconds
  df -B1 .
} > "$run/storage-after-run.txt"
cp "$scratch/summarize-local-stream.py" "$run/summarize.py"
python3 "$run/summarize.py" "$run" > "$run/regenerated-summary.json"
cmp "$run/summary.json" "$run/regenerated-summary.json"
rm "$run/regenerated-summary.json"
cp "$root/benchmarks/codex/runs/2026-12-15-6a1c3bc8-mold-incremental/meta.json" "$run/workload-meta.json"
cp "$scratch/build-local-stream.sh" "$run/build.sh"
cp /tmp/local-stream-all-tests.log "$run/tests.log"
cp /tmp/local-stream-build.log "$run/build.log"
cp /tmp/local-stream-corruption-before.log "$run/regression-initial-harness-error.log"
cp /tmp/local-stream-corruption-before-fixed-harness.log "$run/regression-before.log"
cp "/tmp/$comparison.log" "$run/driver.log"
cp "$scratch/retain-local-stream.sh" "$run/retain.sh"
MISE_AUTO_INSTALL=0 "$HOME/.local/bin/mise" exec rust@1.100.1 -- rustc --version --verbose > "$run/source-compiler.txt"
tar -czf "$run/raw.tar.gz" -C "$scratch" "$comparison"
tar -dzf "$run/raw.tar.gz" -C "$scratch"
(
  cd "$run"
  sha256sum raw.tar.gz baseline-source.patch patched-source.patch compare.py build.sh > checksums.sha256
)
printf '%s\n' "$run"
