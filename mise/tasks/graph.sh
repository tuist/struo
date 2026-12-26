#!/usr/bin/env bash
#MISE description="Run Struo on this checkout's Rust graph (pass the command after --)"
set -euo pipefail

# The driver belongs to the base revision. Edits are inputs to its graph,
# not a reason to compile the driver with Cargo before every test.
driver=target/graph-driver
mkdir -p "$driver"
(
  if command -v flock >/dev/null; then flock 9; fi
  ./mise/tasks/release/prepare-rust-graph-deps.sh
  if [[ -n "${STRUO_BIN:-}" ]]; then exit 0; fi
  revision="$(git rev-parse HEAD)"
  if [[ -x "$driver/struo" && -f "$driver/revision" && "$(cat "$driver/revision")" == "$revision" ]]; then
    exit 0
  fi
  # Keep Cargo's intermediates off the smaller workspace volume.
  build_dir="${XDG_CACHE_HOME:-$HOME/.cache}/struo-bootstrap"
  CARGO_PROFILE_BOOTSTRAP_STRIP=symbols mise exec -- cargo build --locked --profile bootstrap --package struo-cli --bin struo --target-dir "$build_dir"
  install -m 755 "$build_dir/bootstrap/struo" "$driver/struo.tmp.$$"
  mv "$driver/struo.tmp.$$" "$driver/struo"
  printf '%s\n' "$revision" > "$driver/revision"
) 9>"$driver/prepare.lock" >&2
exec "${STRUO_BIN:-$driver/struo}" "$@"
