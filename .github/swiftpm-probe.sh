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

# The Xcode workspace whose package applies build-tool plugins: where its
# example stops, with the errors the example redirects to files.
xcode_build_tools() {
  scenario 'xcode workspace with package build-tool plugins'
  cp -R "$REPO_ROOT/fixtures/xcode_workspace_compatibility/." "$WORKSPACE/"
  local origin="$SPEC_ROOT/GeneratorSupport" revision
  mv "$WORKSPACE/App/Packages/GeneratorSupport" "$origin"
  git -C "$origin" init -q
  git -C "$origin" add .
  git -C "$origin" -c user.name=Struo -c user.email=struo@example.invalid -c commit.gpgsign=false commit -qm pinned
  revision="$(git -C "$origin" rev-parse HEAD)"
  git -C "$origin" tag 1.0.0
  sed "s|path: \"../GeneratorSupport\"|url: \"file://$origin\", from: \"1.0.0\"|" "$WORKSPACE/App/Packages/Generated/Package.swift" > "$WORKSPACE/manifest.tmp"
  mv "$WORKSPACE/manifest.tmp" "$WORKSPACE/App/Packages/Generated/Package.swift"
  mkdir -p "$WORKSPACE/App/Fetch.xcworkspace/xcshareddata/swiftpm"
  jq -n --arg revision "$revision" --arg url "file://$origin" '{version: 2, pins: [{identity: "generatorsupport", kind: "remoteSourceControl", location: $url, state: {revision: $revision, version: "1.0.0"}}]}' > "$WORKSPACE/App/Fetch.xcworkspace/xcshareddata/swiftpm/Package.resolved"
  struo query 'MATCH (t:Target) RETURN t.id, t.kind, t.attrs.build_role' --format json > "$SPEC_ROOT/query.json" 2> "$SPEC_ROOT/err"
  echo "--- read-only query before any build: rc=$?"
  head -c 2500 "$SPEC_ROOT/err"; echo
  jq -c '[.rows[] | select(.[1] | test("swift_package_(build_tools|plugin)"))]' "$SPEC_ROOT/query.json" 2>/dev/null | cut -c1-1500
  echo "--- .struo before build:"; ls "$WORKSPACE/.struo" "$WORKSPACE/.struo/xcode-packages" 2>&1 | head -12
  OUT_BYTES=600 run 'validate-workspace' struo query validate-workspace --format json
  struo xcodebuild -- -workspace App/Fetch.xcworkspace -scheme Fetch -configuration Development -quiet build > "$SPEC_ROOT/build.out" 2> "$SPEC_ROOT/build.err"
  echo "--- xcodebuild Fetch, as the example invokes it: rc=$?"
  head -c 1500 "$SPEC_ROOT/build.out"; echo; tail -c 3000 "$SPEC_ROOT/build.err"; echo
  struo build App/Fetch --format json > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err"
  echo "--- build App/Fetch: rc=$? cache=$(jq -c .cache "$SPEC_ROOT/build.json" 2>/dev/null)"
  tail -c 5000 "$SPEC_ROOT/build.err"; echo
  echo "--- Fetch prints: $("$WORKSPACE/.struo/out/App/Fetch/Fetch.app/Contents/MacOS/Fetch" 2>&1 | head -c 200)"
  echo "--- lint.txt: $(find "$WORKSPACE/.struo/out" -name lint.txt -exec cat {} \; 2>/dev/null | head -c 200)"
  echo "--- replies:"; find "$WORKSPACE/.struo/out" -path '*replies*' -name '*.json' 2>/dev/null | sort | head -12
  struo test App/FetchTests --format json > "$SPEC_ROOT/test.json" 2> "$SPEC_ROOT/err"
  echo "--- test App/FetchTests: rc=$?"; tail -c 2500 "$SPEC_ROOT/err"; echo
  jq -c '.summary' "$WORKSPACE/.struo/out/App/FetchTests/test/test_results.json" 2>&1 | head -c 300; echo
  echo "--- replies after the test:"; find "$WORKSPACE/.struo/out" -path '*replies*' -name '*.json' 2>/dev/null | sort | head -12
  struo query 'MATCH (t:Target) RETURN t.id, t.kind' --format json > "$SPEC_ROOT/query.json" 2> "$SPEC_ROOT/err"
  echo "--- read-only query after the build: rc=$?"; head -c 600 "$SPEC_ROOT/err"; echo
}

for probe in xcode_build_tools; do
  ( "$probe" ) 2>&1
done
exit 0
