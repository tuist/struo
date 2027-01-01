set -euo pipefail
: "${OUT_DIR:?set OUT_DIR to the static output directory}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../../../target/browser-build}"
cargo build --locked --release --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --out-dir "$OUT_DIR" \
  "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/browser_build.wasm"
cp index.html app.mjs commands.mjs worker.mjs planner.mjs ../../../packages/js/lib/{compute,protobuf,reapi,reapi-executor,error}.mjs "$OUT_DIR/"
