#!/bin/bash
set -euo pipefail
here=$(realpath "$(dirname "$0")")
out=$(realpath -m "$1")
mkdir "$out"
project=$PWD/benchmarks/head-start/helix
source "$project/project.sh"
isolate_env
git init -q "$out/work"
git -C "$out/work" fetch -q --depth=1 https://github.com/laravel/rust-framework ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C "$out/work" checkout -q FETCH_HEAD
cp "$here/fixture.star" "$out/work/struo.star"
(cd "$out/work" && cargo metadata --locked --format-version 1 >../metadata.json)
curl -fsSL https://github.com/rustfs/rustfs/releases/download/1.1.0/rustfs-linux-x86_64-gnu-v1.1.0.zip -o "$out/rustfs.zip"
echo "09ff3c593fea638645f071605716335203fc10c4fa6ee7b3855dc3be14819068  $out/rustfs.zip" | sha256sum -c -
unzip -q "$out/rustfs.zip" rustfs -d "$out"
export CASES="unchanged rtt0-smoke ${CASES:-cold-1 rtt150-1 rtt0-1 rtt400-1 rtt10-1 rtt600-1 rtt50-1 rtt800-1 warm-1 cargo-1 rtt800-2 rtt50-2 rtt600-2 cargo-2 cold-2 rtt10-2 rtt400-2 rtt0-2 rtt150-2 warm-2 rtt400-3 rtt10-3 warm-3 rtt150-3 rtt800-3 rtt0-3 cold-3 rtt50-3 cargo-3 rtt600-3}"
bash "$here/measure.sh" "$out" | tee "$out/order"
python3 "$here/phases.py" "$out/results" | tee "$out/phases.csv"
python3 "$here/summary.py" "$out/results" | tee "$out/summary.json"
