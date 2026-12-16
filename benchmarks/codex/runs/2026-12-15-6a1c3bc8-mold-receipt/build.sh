#!/usr/bin/env bash
set -euo pipefail
export MISE_AUTO_INSTALL=0
export CARGO_TARGET_DIR="$PWD/.struo/benchmarks/struo-build"
mise="$HOME/.local/bin/mise"
patch="$PWD/.amp/in/orb-backup/receipt-position-build-source.patch"
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$patch" -
"$mise" exec rust@1.100.1 -- cargo test --release -p struo-cli --bin struo source_digest_cache::tests -- --test-threads=4 > /tmp/receipt-position-cache-tests.log 2>&1
"$mise" exec rust@1.100.1 -- cargo test --release -p struo-cli --bin struo build_receipt::tests -- --test-threads=4 > /tmp/receipt-position-receipt-tests.log 2>&1
"$mise" exec rust@1.100.1 -- cargo test --release -p struo-cli --bin struo target_outcomes::tests -- --test-threads=4 > /tmp/receipt-position-outcome-tests.log 2>&1
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$patch" -
"$mise" exec rust@1.100.1 -- cargo build --release -p struo-cli > /tmp/receipt-position-build.log 2>&1
git diff HEAD -- crates Cargo.toml Cargo.lock | cmp "$patch" -
cp "$CARGO_TARGET_DIR/release/struo" .struo/benchmarks/bin/struo-receipt-position
cp "$patch" .struo/benchmarks/bin/struo-receipt-position.source.patch
sha256sum .struo/benchmarks/bin/struo-receipt-position .struo/benchmarks/bin/struo-receipt-position.source.patch
