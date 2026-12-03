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

# Which evidence records never cache in a workspace with a local package, and
# how a bracketed package directory lowers.
xcode_package() {
  scenario 'xcode workspace with a local package'
  cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/xcode-generated-source-e2e/." "$WORKSPACE/"
  local round
  for round in cold warm; do
    struo build Generated --format json > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/err"
    echo "--- $round build: rc=$? cache=$(jq -c .cache "$SPEC_ROOT/build.json" 2>/dev/null)"
    struo query evidence --format json 2>/dev/null | jq -c '[.[] | select(.cache == "bypass") | [.subject.kind, .subject.id, .subject.capability, .kind]]'
  done
}

# A package target that applies a build-tool plugin whose command runs a tool
# built from source, next to an exported command plugin.
plugin_package() {
  scenario 'package with a build-tool plugin and a source-built tool'
  mkdir -p "$WORKSPACE/Sources/Library" "$WORKSPACE/Sources/Generator" "$WORKSPACE/Plugins/Generate" "$WORKSPACE/Plugins/GenerateSource"
  cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "CommandPluginPackage", products: [
    .library(name: "Library", targets: ["Library"]),
    .plugin(name: "Generate", targets: ["Generate"]),
    .plugin(name: "GenerateSource", targets: ["GenerateSource"]),
], targets: [
    .target(name: "Library", plugins: [.plugin(name: "GenerateSource")]),
    .plugin(name: "Generate", capability: .command(intent: .custom(verb: "generate", description: "Generate"))),
    .plugin(name: "GenerateSource", capability: .buildTool(), dependencies: ["Generator"]),
    .executableTarget(name: "Generator"),
])
SWIFT
  printf 'public let value = generatedValue\n' > "$WORKSPACE/Sources/Library/Library.swift"
  printf 'import PackagePlugin\n@main struct Generate: CommandPlugin {\n    func performCommand(context: PluginContext, arguments: [String]) throws {}\n}\n' > "$WORKSPACE/Plugins/Generate/Generate.swift"
  cat > "$WORKSPACE/Plugins/GenerateSource/GenerateSource.swift" <<'SWIFT'
import Foundation
import PackagePlugin
@main struct GenerateSource: BuildToolPlugin {
    func createBuildCommands(context: PluginContext, target: Target) throws -> [Command] {
        let output = context.pluginWorkDirectoryURL.appending(path: "Generated.swift")
        return [.buildCommand(displayName: "Generate source", executable: try context.tool(named: "Generator").url,
                              arguments: [output.path], outputFiles: [output])]
    }
}
SWIFT
  printf 'import Foundation\ntry "let generatedValue = 42\\n".write(toFile: CommandLine.arguments[1], atomically: true, encoding: .utf8)\n' > "$WORKSPACE/Sources/Generator/main.swift"
  echo "--- toolchain: $(xcrun swiftc --version 2>&1 | head -1)"
  ls "$(dirname "$(dirname "$(xcrun --find swiftc)")")/lib/swift/pm/PluginAPI" 2>&1 | head -5
  local round rc
  for round in cold warm; do
    struo build swift_package --format json > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/err"
    rc=$?
    echo "--- $round build: rc=$rc cache=$(jq -c .cache "$SPEC_ROOT/build.json" 2>/dev/null)"
    if [ "$rc" -ne 0 ]; then head -c 6000 "$SPEC_ROOT/err"; echo; fi
  done
  echo "--- outputs:"; (cd "$WORKSPACE/.struo/out" 2>/dev/null && find . -maxdepth 4 \( -name '*.json' -o -name '*.swift' -o -name '*.a' -o -name 'plugin-host' -o -name 'GenerateSource' \) | sort | head -40)
  echo "--- replies:"; find "$WORKSPACE/.struo/out" -path '*replies*' -name '*.json' -exec head -c 1500 {} \; 2>/dev/null; echo
  echo "--- request:"; find "$WORKSPACE/.struo/out" -path '*requests*' -name '*.json' -exec head -c 2500 {} \; 2>/dev/null; echo
  inventory 'plugin targets' swift_package
}

for probe in plugin_package xcode_package; do
  ( "$probe" ) 2>&1
done
exit 0
