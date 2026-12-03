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

sibling() {
  scenario 'sibling path packages'
  mkdir -p "$WORKSPACE/PackageA/Sources/PackageA" "$WORKSPACE/PackageA/Sources/PackageAMacros" "$WORKSPACE/PackageB/Sources/PackageBSupport" "$WORKSPACE/PackageB/Sources/PackageBMacroSupport"
  cat > "$WORKSPACE/PackageA/Package.swift" <<'SWIFT'
// swift-tools-version: 5.9
import CompilerPluginSupport
import PackageDescription
let package = Package(
    name: "PackageA",
    products: [.library(name: "PackageA", targets: ["PackageA"])],
    dependencies: [.package(path: "../PackageB")],
    targets: [
        .target(name: "PackageA", dependencies: [.product(name: "PackageBSupport", package: "PackageB")]),
        .macro(name: "PackageAMacros", dependencies: [.product(name: "PackageBMacroSupport", package: "PackageB")]),
    ]
)
SWIFT
  cat > "$WORKSPACE/PackageB/Package.swift" <<'SWIFT'
// swift-tools-version: 5.9
import PackageDescription
let package = Package(
    name: "PackageB",
    products: [
        .library(name: "PackageBSupport", targets: ["PackageBSupport"]),
        .library(name: "PackageBMacroSupport", targets: ["PackageBMacroSupport"]),
    ],
    targets: [.target(name: "PackageBSupport"), .target(name: "PackageBMacroSupport")]
)
SWIFT
  printf 'import PackageBSupport\n' > "$WORKSPACE/PackageA/Sources/PackageA/PackageA.swift"
  printf 'import PackageBMacroSupport\n' > "$WORKSPACE/PackageA/Sources/PackageAMacros/Macros.swift"
  printf 'public let support = 1\n' > "$WORKSPACE/PackageB/Sources/PackageBSupport/Support.swift"
  printf 'public let macroSupport = 1\n' > "$WORKSPACE/PackageB/Sources/PackageBMacroSupport/MacroSupport.swift"
  run 'build inside PackageA' "$STRUO_BIN" -C "$WORKSPACE/PackageA" --format json build
  echo "--- physical workspace: $(cd "$WORKSPACE" && pwd -P)"
  OUT_BYTES=300 run 'targetless build at the parent' struo build --format json
  inventory 'after the targetless build' "$(catalog PackageA/swift_package)_PackageA_PackageA"
  echo "--- .struo/out/PackageA:"; ls "$WORKSPACE/.struo/out/PackageA" 2>/dev/null | head -30
  echo "--- .struo/out/PackageB:"; ls "$WORKSPACE/.struo/out/PackageB" 2>/dev/null | head -30
}

xcode_package() {
  scenario 'xcode workspace with a local package'
  cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/xcode-generated-source-e2e/." "$WORKSPACE/"
  mv "$WORKSPACE/Packages/Shared/Sources" "$WORKSPACE/Packages/Shared/Source"
  perl -pi -e 's#Packages/Shared/Sources/#Packages/Shared/Source/#' "$WORKSPACE/struo.toml"
  mkdir -p "$SPEC_ROOT/tools"
  local actual_swift; actual_swift="$(xcrun --find swift)"
  cat > "$SPEC_ROOT/tools/swift" <<'SH'
#!/bin/sh
case " $* " in
  *' dump-package '*) printf 'dump\n' >> "$STRUO_MANIFEST_PROBES" ;;
  *' describe '*) printf 'describe\n' >> "$STRUO_MANIFEST_PROBES" ;;
  *) printf 'other: %s\n' "$(printf '%s' "$*" | cut -c1-80)" >> "$STRUO_MANIFEST_PROBES" ;;
esac
exec "$STRUO_ACTUAL_SWIFT" "$@"
SH
  cat > "$SPEC_ROOT/tools/xcrun" <<'SH'
#!/bin/sh
if [ "$#" = 2 ] && [ "$1" = --find ] && [ "$2" = swift ]; then
  printf '%s/swift\n' "${0%/*}"
else
  exec /usr/bin/xcrun "$@"
fi
SH
  chmod +x "$SPEC_ROOT/tools/swift" "$SPEC_ROOT/tools/xcrun"
  export STRUO_ACTUAL_SWIFT="$actual_swift" STRUO_MANIFEST_PROBES="$SPEC_ROOT/manifest-probes"
  local saved_path="$PATH"
  PATH="$SPEC_ROOT/tools:$PATH"
  inventory cold Generated --graph-inventory-attr module_name
  echo "--- manifest probes after the cold build:"; cat "$STRUO_MANIFEST_PROBES" 2>/dev/null
  inventory warm Generated --graph-inventory-attr module_name > /dev/null
  echo "--- manifest probes after the warm build:"; cat "$STRUO_MANIFEST_PROBES" 2>/dev/null
  mkdir -p "$WORKSPACE/Packages/Shared/Source/Added"
  printf 'public let added = 1\n' > "$WORKSPACE/Packages/Shared/Source/Added/Added.swift"
  perl -pi -e 's/targets: \[.target\(name: "Shared"\)\]/targets: [.target(name: "Shared"), .target(name: "Added")]/' "$WORKSPACE/Packages/Shared/Package.swift"
  inventory 'after adding a package target' Generated --graph-inventory-attr module_name
  echo "--- manifest probes after the membership change:"; cat "$STRUO_MANIFEST_PROBES" 2>/dev/null
  PATH="$saved_path"
  unset STRUO_ACTUAL_SWIFT STRUO_MANIFEST_PROBES
}

# Whether affected-test selection works on a package graph, which read-only
# queries cannot inspect.
affected() {
  scenario 'affected tests on a package graph'
  cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/swift-package-workspace-native-project/." "$WORKSPACE/"
  rm "$WORKSPACE/struo.toml"
  cp "$WORKSPACE/Package.swift" "$WORKSPACE/Package@swift-6.swift"
  OUT_BYTES=1500 run 'test --changed-path' struo test --changed-path 'Package@swift-6.swift' --format json
  OUT_BYTES=600 run 'query affected-tests after it' struo query affected-tests --changed-path 'Package@swift-6.swift' --format json
}

for probe in sibling xcode_package affected; do
  ( "$probe" ) 2>&1
done
exit 0
