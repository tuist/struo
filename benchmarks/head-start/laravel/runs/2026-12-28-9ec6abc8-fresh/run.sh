#!/bin/bash
set -euo pipefail
here=$(realpath "$(dirname "$0")")
out=$(realpath -m "${1:?pass a new results directory}")
mkdir "$out"
cd "$out"
touch .laravel-bench
git init -q source
git -C source fetch -q --depth=1 https://github.com/laravel/rust-framework.git ae98a69b4e90fe634950b6e7e59cb7366fa7c67a
git -C source checkout -qb bench FETCH_HEAD
curl -fsSL https://github.com/tuist/struo/releases/download/4.7.0/struo-4.7.0-x86_64-unknown-linux-gnu.tar.gz -o struo.tgz
echo '4c17776e8d135653d7d19601e18e8a74bbbff1af9850a74288d385e1edc879ac  struo.tgz' | sha256sum -c -
tar xzf struo.tgz
curl -fsSL https://github.com/rustfs/rustfs/releases/download/1.1.0/rustfs-linux-x86_64-gnu-v1.1.0.zip -o rustfs.zip
echo '09ff3c593fea638645f071605716335203fc10c4fa6ee7b3855dc3be14819068  rustfs.zip' | sha256sum -c -
unzip -q rustfs.zip rustfs
rm struo.tgz rustfs.zip
./struo --version
rustup run 1.100.1 rustc -Vv
rustup run 1.100.1 cargo -V
node -v
cases=${CASES:-'home-1 cargo-1 rtt0-1 rtt150-1 cold-1 rtt400-1 rtt50-1 rtt800-1 rtt10-1 rtt600-1 rtt600-2 rtt10-2 rtt800-2 rtt50-2 rtt400-2 cold-2 rtt150-2 rtt0-2 cargo-2 home-2 cold-3 rtt400-3 rtt10-3 home-3 rtt150-3 cargo-3 rtt800-3 rtt0-3 rtt600-3 rtt50-3'}
env -i PATH="$(dirname "$(command -v rustup)"):$(dirname "$(command -v node)"):/usr/bin:/bin" HOME="$HOME" RUSTUP_HOME="$(rustup show home)" CASES="unchanged $cases" taskset -c "${CPUS:-0-3}" bash "$here/measure.sh" "$out" | tee order
python3 "$here/report.py" results | tee timings.csv
