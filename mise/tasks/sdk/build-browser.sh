#!/usr/bin/env bash
#MISE description="Build the JavaScript SDK's browser Wasm modules"
set -euo pipefail

rustup target add wasm32-unknown-unknown
if ! command -v wasm-bindgen >/dev/null || [[ "$(wasm-bindgen --version)" != "wasm-bindgen 0.2.130" ]]; then
  cargo install wasm-bindgen-cli --version 0.2.130 --locked
fi
cargo rustc --locked --release -p struo-cache-core --features browser --target wasm32-unknown-unknown --crate-type cdylib
wasm-bindgen --target web --out-dir packages/js/lib/wasm \
  "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/struo_cache_core.wasm"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
cargo build --manifest-path packages/js/graph/Cargo.toml --locked --release --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --remove-name-section --out-name browser_build --out-dir packages/js/lib/wasm \
  "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/struo_browser_graph.wasm"
printf '{"type":"module"}\n' > packages/js/lib/wasm/package.json
