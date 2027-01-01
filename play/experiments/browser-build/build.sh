set -euo pipefail
: "${OUT_DIR:?set OUT_DIR to the static output directory}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/../../../target/browser-build}"
if [[ ${GITHUB_ACTIONS:-} == true ]]; then
  RUSTUP_TOOLCHAIN=$(sed -n 's/^rust = "\([^"]*\)"$/\1/p' ../../../mise.toml)
  export RUSTUP_TOOLCHAIN
  rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --target wasm32-unknown-unknown
fi
if [[ $(wasm-bindgen --version 2>/dev/null || true) != 'wasm-bindgen 0.2.130' ]]; then
  if [[ $(uname -sm) != 'Linux x86_64' ]]; then
    echo 'Install wasm-bindgen-cli 0.2.130 before building this experiment.' >&2
    exit 1
  fi
  tools=$(mktemp -d)
  trap 'rm -rf "$tools"' EXIT
  archive=wasm-bindgen-0.2.130-x86_64-unknown-linux-musl
  curl -fsSL --retry 3 "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.130/$archive.tar.gz" -o "$tools/cli.tar.gz"
  echo "9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f  $tools/cli.tar.gz" | sha256sum -c -
  tar -xzf "$tools/cli.tar.gz" -C "$tools" "$archive/wasm-bindgen"
  export PATH="$tools/$archive:$PATH"
fi
cargo build --locked --release --target wasm32-unknown-unknown
wasm-bindgen --target web --no-typescript --remove-name-section --out-dir "$OUT_DIR" \
  "$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/browser_build.wasm"
cp index.html app.mjs commands.mjs worker.mjs planner.mjs ../../../packages/js/lib/{compute,protobuf,reapi,reapi-executor,error}.mjs "$OUT_DIR/"
