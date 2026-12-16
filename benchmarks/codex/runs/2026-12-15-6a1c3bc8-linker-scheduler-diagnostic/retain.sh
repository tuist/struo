#!/usr/bin/env bash
set -euo pipefail
root="$PWD"
scratch="$root/.amp/in/orb-backup"
run="$root/benchmarks/codex/runs/2026-12-15-6a1c3bc8-linker-scheduler-diagnostic"
test ! -e "$run/raw.tar.gz"
mkdir -p "$run"
cp /tmp/scheduler-lookup-model.jsonl "$scratch/scheduler-model.jsonl"
cp "$scratch/summarize-linker-scheduler.py" "$run/summarize.py"
python3 "$run/summarize.py" "$scratch" > "$run/summary.json"
cp "$scratch/codex-linker-replay-v3/summary.json" "$run/linker-summary.json"
cp "$scratch/codex-scheduler-lookup-isolated/summary.json" "$run/engine-summary.json"
cp "$scratch/codex-scheduler-lookup-isolated/meta.json" "$run/meta.json"
cp "$scratch/codex-linker-replay-v3/validations.jsonl" "$run/linker-validations.jsonl"
cp /tmp/scheduler-lookup-model.jsonl "$run/scheduler-model.jsonl"
cp "$root/.struo/benchmarks/bin/struo-scheduler-lookup.source.patch" "$run/source.patch"
cp "$root/.struo/benchmarks/bin/struo-compact-groups.source.patch" "$run/rejected-source.patch"
cp "$root/benchmarks/codex/runs/2026-12-15-6a1c3bc8-cargo-source-diagnostic/source.patch" "$run/baseline-source.patch"
cp /tmp/scheduler-lookup-tests.log "$run/tests.log"
cp /tmp/scheduler-lookup-build.log "$run/build.log"
cp /tmp/codex-scheduler-lookup-comparison.log "$run/shared-snapshot-driver.log"
cp /tmp/codex-scheduler-lookup-isolated.log "$run/isolated-snapshot-driver.log"
cp /tmp/compact-groups-hotpaths.txt "$run/rejected-hotpaths.txt"
cp "$scratch/input-layer-validation/scheduler.rs" "$run/scheduler-model.rs"
cp "$scratch/input-layer-validation/Cargo.toml" "$run/scheduler-model.Cargo.toml"
cp "$scratch/input-layer-validation/Cargo.lock" "$run/scheduler-model.Cargo.lock"
cp "$scratch/codex-linker-replay-v3/replay.py" "$run/replay.py"
cp "$scratch/codex-scheduler-lookup-isolated/compare.py" "$run/compare.py"
cp "$scratch/retain-linker-scheduler.sh" "$run/retain.sh"
cp "$root/benchmarks/codex/runs/2026-12-15-6a1c3bc8-cargo-source-diagnostic/meta.json" "$run/prior-host-meta.json"
sha256sum "$root/.struo/benchmarks/bin/struo-input-groups" "$root/.struo/benchmarks/bin/struo-compact-groups" "$root/.struo/benchmarks/bin/struo-scheduler-lookup" > "$run/binaries.sha256"
cp /tmp/codex-linker-replay-v3.log "$run/linker-driver.log"
tar -czf "$run/raw.tar.gz" -C "$scratch" \
  --exclude=codex-linker-replay-v3/codex \
  codex-linker-profile codex-linker-capture codex-linker-capture-all \
  codex-linker-replay codex-linker-replay-v2 codex-linker-replay-v3 \
  codex-compact-groups-comparison codex-scheduler-lookup-comparison \
  codex-scheduler-lookup-isolated compact-groups-obsolete-snapshot \
  scheduler-model.jsonl
tar -dzf "$run/raw.tar.gz" -C "$scratch"
sha256sum "$run/raw.tar.gz" > "$run/archives.sha256"
printf '%s\n' "$run"
