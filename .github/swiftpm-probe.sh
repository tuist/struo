#!/bin/bash
# Temporary: prints what the native Swift and Xcode graphs look like on a Mac,
# so the graph-shape specs can be rewritten against observed output. Not for main.
set -u
REPO_ROOT="$PWD"
STRUO_BIN="$REPO_ROOT/target/release/struo"

catalog() {
  local seed="$1"
  printf '%sSwiftPackageGraph_%.16s' "${seed%"${seed##*/}"}" "$(printf '%s' "$seed" | shasum -a 256)"
}

scenario() {
  echo
  echo "################ $1"
  SPEC_ROOT="$(mktemp -d -t struo-probe.XXXXXX)"
  WORKSPACE="$SPEC_ROOT/workspace"
  export XDG_CACHE_HOME="$SPEC_ROOT/xdg/cache" XDG_STATE_HOME="$SPEC_ROOT/xdg/state" XDG_DATA_HOME="$SPEC_ROOT/xdg/data"
  export XDG_CONFIG_HOME="$SPEC_ROOT/xdg/config" XDG_RUNTIME_DIR="$SPEC_ROOT/xdg/runtime" HOME="$SPEC_ROOT/home"
  mkdir -p "$WORKSPACE" "$XDG_CACHE_HOME" "$XDG_STATE_HOME" "$XDG_DATA_HOME" "$XDG_CONFIG_HOME" "$XDG_RUNTIME_DIR" "$HOME"
  export STRUO_CHANGE_TRACKER=0 RUST_LOG=off
}

struo() { "$STRUO_BIN" -C "$WORKSPACE" --memory-limit 5GiB "$@"; }

# run <label> <command...>: exit code, then the head of stdout and stderr.
run() {
  local label="$1" rc
  shift
  "$@" > "$SPEC_ROOT/out" 2> "$SPEC_ROOT/err"
  rc=$?
  echo "--- $label: rc=$rc"
  head -c "${OUT_BYTES:-600}" "$SPEC_ROOT/out"; echo
  if [ "$rc" -ne 0 ]; then head -c 900 "$SPEC_ROOT/err"; echo; fi
  return 0
}

inventory() {
  local label="$1" target="$2" rc
  shift 2
  struo build "$target" --graph-inventory --graph-inventory-srcs "$@" --format json > "$SPEC_ROOT/inventory.json" 2> "$SPEC_ROOT/err"
  rc=$?
  echo "--- $label: build $target with inventory rc=$rc"
  if [ "$rc" -ne 0 ]; then head -c 1500 "$SPEC_ROOT/err"; echo; return 0; fi
  jq -c '{cache, outputs: (.outputs | length), targets: (.graph_inventory.targets | length)}' "$SPEC_ROOT/inventory.json"
  jq -c '.graph_inventory.targets[] | [.id, .kind, .deps, .srcs, .attrs]' "$SPEC_ROOT/inventory.json" | cut -c1-900
}

after_build_queries() {
  OUT_BYTES=300 run 'query targets' struo query targets --format json
  OUT_BYTES=300 run 'cypher query' struo query 'MATCH (t:Target) RETURN t.id, t.kind' --format json
  OUT_BYTES=400 run 'validate-workspace' struo query validate-workspace --format json
  struo query evidence --format json > "$SPEC_ROOT/evidence.json" 2> "$SPEC_ROOT/err"
  echo "--- query evidence: rc=$? $(jq -c '[length, (map(.cache) | group_by(.) | map({(.[0]): length}) | add)]' "$SPEC_ROOT/evidence.json" 2>/dev/null)"
  echo "--- .struo/out:"; ls "$WORKSPACE/.struo/out" 2>/dev/null | head -60
}

# Whether a warm build evaluates package manifests again, and whether a
# wrapper named by the `swift` attribute can record that from inside the action.
xcode_package() {
  scenario 'xcode workspace with a local package'
  cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/xcode-generated-source-e2e/." "$WORKSPACE/"
  mkdir -p "$SPEC_ROOT/tools"
  local actual_swift probes="$SPEC_ROOT/manifest-probes"
  actual_swift="$(xcrun --find swift)"
  cat > "$SPEC_ROOT/tools/swift" <<SH
#!/bin/sh
printf '%s\n' "\$(printf '%s' "\$*" | tr ' ' '\n' | grep -E '^(dump-package|describe|tools-version)\$' | head -1)" >> '$probes' || printf 'write denied\n' >&2
exec '$actual_swift' "\$@"
SH
  chmod +x "$SPEC_ROOT/tools/swift"
  printf 'swift = "%s"\n' "$SPEC_ROOT/tools/swift" >> "$WORKSPACE/struo.toml"
  local round
  for round in cold warm; do
    struo build Generated --format json > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/err"
    echo "--- $round build: rc=$? cache=$(jq -c .cache "$SPEC_ROOT/build.json" 2>/dev/null)"
    head -c 600 "$SPEC_ROOT/err"; echo
    echo "--- manifest probes after the $round build: $(tr '\n' ' ' < "$probes" 2>/dev/null)"
    struo query evidence --format json 2>/dev/null | jq -c 'map({target: (.target // .id | tostring | .[0:60]), cache}) | group_by(.cache) | map({(.[0].cache): length}) | add'
  done
  struo query evidence --format json 2>/dev/null | jq -c '.[-12:][] | [(.target // .id), .cache, (.action // .identifier // "")]' | cut -c1-220
}

for probe in xcode_package; do
  ( "$probe" ) 2>&1
done
exit 0
