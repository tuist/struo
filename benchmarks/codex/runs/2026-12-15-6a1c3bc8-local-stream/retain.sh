#!/usr/bin/env bash
set -euo pipefail
root="$PWD"
scratch="$root/.amp/in/orb-backup"
run="$root/benchmarks/codex/runs/2026-12-15-6a1c3bc8-local-stream"
test ! -e "$run"
test ! -e "$scratch/codex-local-stream-comparison/artifact-backup"
mkdir -p "$run"
for file in meta.json summary.json samples.jsonl validations.jsonl baseline-source.patch patched-source.patch compare.py; do
  cp "$scratch/codex-local-stream-comparison/$file" "$run/$file"
done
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
cp /tmp/codex-local-stream-comparison.log "$run/driver.log"
cp "$scratch/retain-local-stream.sh" "$run/retain.sh"
MISE_AUTO_INSTALL=0 "$HOME/.local/bin/mise" exec rust@1.100.1 -- rustc --version --verbose > "$run/source-compiler.txt"
tar -czf "$run/raw.tar.gz" -C "$scratch" codex-local-stream-comparison
tar -dzf "$run/raw.tar.gz" -C "$scratch"
(
  cd "$run"
  sha256sum raw.tar.gz baseline-source.patch patched-source.patch compare.py build.sh > checksums.sha256
)
printf '%s\n' "$run"
