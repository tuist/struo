#!/usr/bin/env bash
set -euo pipefail
export MISE_AUTO_INSTALL=0
export CARGO_TARGET_DIR="$PWD/.struo/benchmarks/struo-build"
mise="$HOME/.local/bin/mise"
patch="$PWD/.amp/in/orb-backup/local-stream-build-source.patch"
"$mise" exec rust@1.100.1 -- cargo fmt --all -- --check
git diff HEAD -- crates Cargo.toml Cargo.lock > "$patch"
"$mise" exec rust@1.100.1 -- cargo test --release -p struo-cas -p struo-core --lib -- --test-threads=4 > /tmp/local-stream-all-tests.log 2>&1
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$patch" -
"$mise" exec rust@1.100.1 -- cargo build --release -p struo-cli > /tmp/local-stream-build.log 2>&1
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$patch" -
cp "$CARGO_TARGET_DIR/release/struo" .struo/benchmarks/bin/struo-local-stream
cp "$patch" .struo/benchmarks/bin/struo-local-stream.source.patch
sha256sum .struo/benchmarks/bin/struo-local-stream .struo/benchmarks/bin/struo-local-stream.source.patch
