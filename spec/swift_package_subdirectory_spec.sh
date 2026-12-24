#shellcheck shell=bash

Describe 'Swift package in a workspace subdirectory'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  linux_host_unavailable() { [ "$(uname -s)" != Linux ]; }
  macos_toolchain_unavailable() { [ "$(uname -s)" != Darwin ] || ! xcrun --find swift >/dev/null 2>&1; }

  write_hello_package() {
    package="$WORKSPACE/packages/hello"
    mkdir -p "$package/Sources/Hello" "$package/Sources/HelloKit" "$package/Tests/HelloTests"
    cat > "$package/Package.swift" <<'SWIFT'
// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "Hello",
    platforms: [.macOS(.v14)],
    products: [.executable(name: "Hello", targets: ["Hello"])],
    targets: [
        .executableTarget(name: "Hello", dependencies: ["HelloKit"], path: "Sources/Hello"),
        .target(name: "HelloKit", path: "Sources/HelloKit"),
        .testTarget(name: "HelloTests", dependencies: ["HelloKit"], path: "Tests/HelloTests"),
    ]
)
SWIFT
    printf 'import HelloKit\nprint(greeting)\n' > "$package/Sources/Hello/main.swift"
    printf 'public let greeting = "hello"\n' > "$package/Sources/HelloKit/HelloKit.swift"
    cat > "$package/Tests/HelloTests/HelloTests.swift" <<'SWIFT'
import XCTest
@testable import HelloKit

final class HelloTests: XCTestCase {
    func testGreeting() { XCTAssertEqual(greeting, "hello") }
}
SWIFT
    cat > "$SPEC_ROOT/dump-package.json" <<'JSON'
{"name":"Hello","toolsVersion":{"_version":"5.10.0"},"platforms":[{"platformName":"macos","version":"14.0","options":[]}],"dependencies":[],
"products":[{"name":"Hello","targets":["Hello"],"type":{"executable":null},"settings":[]}],
"targets":[
{"name":"Hello","type":"executable","path":"Sources/Hello","dependencies":[{"byName":["HelloKit",null]}],"exclude":[],"resources":[],"settings":[]},
{"name":"HelloKit","type":"regular","path":"Sources/HelloKit","dependencies":[],"exclude":[],"resources":[],"settings":[]},
{"name":"HelloTests","type":"test","path":"Tests/HelloTests","dependencies":[{"byName":["HelloKit",null]}],"exclude":[],"resources":[],"settings":[]}]}
JSON
  }

  write_sqlite_package() {
    package="$WORKSPACE/sqlite"
    mkdir -p "$package/Sources/SQLiteKitSQLite3" "$package/Sources/SQLiteKit"
    cat > "$package/Package.swift" <<'SWIFT'
// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "SQLiteKit",
    products: [.library(name: "SQLiteKit", targets: ["SQLiteKit"])],
    targets: [
        .systemLibrary(name: "SQLiteKitSQLite3", providers: [.apt(["libsqlite3-dev"])]),
        .target(name: "SQLiteKit", dependencies: ["SQLiteKitSQLite3"]),
    ]
)
SWIFT
    printf 'module SQLiteKitSQLite3 [system] {\n  header "shim.h"\n  link "sqlite3"\n  export *\n}\n' > "$package/Sources/SQLiteKitSQLite3/module.modulemap"
    printf '#include <sqlite3.h>\n' > "$package/Sources/SQLiteKitSQLite3/shim.h"
    printf 'import SQLiteKitSQLite3\n' > "$package/Sources/SQLiteKit/SQLiteKit.swift"
    cat > "$SPEC_ROOT/dump-package.json" <<'JSON'
{"name":"SQLiteKit","toolsVersion":{"_version":"5.10.0"},"platforms":[],"dependencies":[],
"products":[{"name":"SQLiteKit","targets":["SQLiteKit"],"type":{"library":["automatic"]},"settings":[]}],
"targets":[
{"name":"SQLiteKitSQLite3","type":"system","dependencies":[],"exclude":[],"resources":[],"settings":[],"providers":[{"apt":[["libsqlite3-dev"]]}]},
{"name":"SQLiteKit","type":"regular","dependencies":[{"byName":["SQLiteKitSQLite3",null]}],"exclude":[],"resources":[],"settings":[]}]}
JSON
  }

  # Inventory builds the selected products after evaluating their manifests.
  # Stub the tool outputs so the assertions exercise graph lowering, not compilation.
  install_stub_darwin_toolchain() {
    toolchain="$SPEC_ROOT/toolchain"
    sdk="$toolchain/sdk/Developer/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk"
    resources="$toolchain/sdk/Developer/Toolchains/XcodeDefault.xctoolchain/usr/lib/swift"
    jq_bin="$(command -v jq)" || return
    mkdir -p "$toolchain/bin" "$toolchain/lib/swift" "$sdk" "$resources" "$toolchain/sdk/toolset/bin"
    ln -s "$jq_bin" "$toolchain/bin/jq" || return
    cat > "$toolchain/bin/swift" <<SH
#!/bin/sh
case "\$1 \$2" in
  '-print-target-info '*) printf '{"paths":{"runtimeResourcePath":"%s"}}\n' '$toolchain/lib/swift' ;;
  '--version '*) echo 'Stub Swift version 6.3.0' ;;
  'sdk list') echo darwin ;;
  'sdk configure') printf 'sdkRootPath: %s\nswiftResourcesPath: %s\n' '$sdk' '$resources' ;;
  '-module-cache-path '*)
    [ "\$3" = -e ] || exit 1
    printf '%s\n' "\$STRUO_SWIFT_NATIVE_OBSERVATION_REQUEST" | '$jq_bin' -ce --arg home '$SPEC_ROOT' --arg xdg "\$XDG_CONFIG_HOME" '
      def missing: map({key: (sub("^\u0000home"; \$home) | sub("^\u0000xdg"; \$xdg)), value: null}) | from_entries;
      select(.operation == "registry")
      | {locations: {schema: 1, home: \$home, library: null, cache: null},
         files: ((.fallback.files + .common_files) | missing),
         directories: (.fallback.directories | missing)}'
    ;;
  'package '*) cat '$SPEC_ROOT/dump-package.json' || exit 42 ;;
  *) echo "unexpected swift invocation: \$*" >&2; exit 1 ;;
esac
SH
    chmod +x "$toolchain/bin/swift"
    cp "$toolchain/bin/swift" "$toolchain/bin/swift-frontend"
    cat > "$toolchain/bin/stub-build-tool" <<'SH'
#!/bin/sh
set -eu
while [ "$#" -gt 0 ]; do
  case "$1" in
    --version) echo 'Stub Swift version 6.3.0'; exit 0 ;;
    -o|-emit-objc-header-path|--output-partial-info-plist) mkdir -p "$(dirname "$2")"; : > "$2"; shift ;;
    -emit-module-path)
      mkdir -p "$(dirname "$2")"
      : > "$2"
      : > "${2%.swiftmodule}.swiftdoc"
      : > "${2%.swiftmodule}.swiftsourceinfo"
      : > "${2%.swiftmodule}.abi.json"
      shift ;;
    -output-file-map)
      objects=$(jq -r '.[] | .object | strings' "$2")
      while IFS= read -r object; do
        [ -n "$object" ] || continue
        mkdir -p "$(dirname "$object")"
        : > "$object"
      done <<OBJECTS
$objects
OBJECTS
      shift ;;
    --compile) mkdir -p "$2"; : > "$2/Assets.car"; shift ;;
    *.app)
      mkdir -p "$1/Contents/_CodeSignature"
      : > "$1/Contents/_CodeSignature/CodeResources" ;;
  esac
  shift
done
SH
    chmod +x "$toolchain/bin/stub-build-tool"
    cp "$toolchain/bin/stub-build-tool" "$toolchain/bin/swiftc"
    cp "$toolchain/bin/stub-build-tool" "$toolchain/bin/clang"
    cp "$toolchain/bin/stub-build-tool" "$toolchain/sdk/toolset/bin/libtool"
    cp "$toolchain/bin/stub-build-tool" "$toolchain/bin/actool"
    cp "$toolchain/bin/stub-build-tool" "$toolchain/bin/rcodesign"
    PATH="$toolchain/bin:$PATH"
  }

  build_inventory() {
    resolver="$1"
    shift
    STRUO_CHANGE_TRACKER=0 struo --memory-limit 5GiB --format json build "$resolver" --graph-inventory "$@" > "$SPEC_ROOT/inventory.json" || return
    jq -e '.graph_inventory.complete == true' "$SPEC_ROOT/inventory.json" >/dev/null
  }

  manifest_action_trace() {
    jq -se --arg target "$(swift_package_catalog packages/hello/swift_package)_Manifest" \
      '(length > 0) and (any(.[]; .fields.message == "running declared graph actions" and .fields.target == $target) == $expected)' \
      --argjson expected "$1" "$(struo_log_dir)"/*.log >/dev/null
  }

  parent_graph() {
    write_hello_package
    declare_projects packages/hello
    install_stub_darwin_toolchain
    STRUO_LOG=trace build_inventory packages/hello/swift_package --graph-inventory-srcs || return
    manifest_action_trace true || return
    jq -c --arg prefix "${catalog}_hello_" '[.graph_inventory.targets[] | select(.id | startswith($prefix) and (endswith("_MacroHost") | not)) | [.id, .kind, .srcs]] | sort' "$SPEC_ROOT/inventory.json"
  }

  It 'lowers the package targets under the subdirectory when loaded from the parent'
    Skip if 'stubs the Linux Darwin SDK toolchain' linux_host_unavailable
    catalog=$(swift_package_catalog packages/hello/swift_package)
    When call parent_graph
    The status should be success
    The output should equal "[[\"${catalog}_hello_Hello\",\"apple_application\",[\"Sources/Hello/main.swift\"]],[\"${catalog}_hello_HelloKit\",\"apple_library\",[\"Sources/HelloKit/HelloKit.swift\"]],[\"${catalog}_hello_HelloTests\",\"apple_test_bundle\",[\"Tests/HelloTests/HelloTests.swift\"]]]"
  End

  named_target_build() {
    write_hello_package
    declare_projects packages/hello
    install_stub_darwin_toolchain
    build_inventory "${catalog}_hello_HelloKit" || return
    jq -c --arg id "${catalog}_hello_HelloKit" '[.graph_inventory.targets[] | select(.id == $id) | .kind]' "$SPEC_ROOT/inventory.json"
  }

  It 'selects one package target by name before the graph has settled'
    Skip if 'stubs the Linux Darwin SDK toolchain' linux_host_unavailable
    catalog=$(swift_package_catalog packages/hello/swift_package)
    When call named_target_build
    The status should be success
    The output should equal '["apple_library"]'
  End

  cold_parent_query() {
    write_hello_package
    declare_projects packages/hello
    install_stub_darwin_toolchain
    rm "$SPEC_ROOT/dump-package.json"
    STRUO_LOG=trace STRUO_CHANGE_TRACKER=0 struo --format json query 'MATCH (t:Target) RETURN t.id, t.kind, t.srcs' || status=$?
    manifest_action_trace false || return 1
    return "${status:-0}"
  }

  It 'reports an incomplete cold graph without dispatching the declared manifest action'
    Skip if 'stubs the Linux Darwin SDK toolchain' linux_host_unavailable
    When call cold_parent_query
    The status should equal 2
    The stdout should equal ''
    The stderr should include '"code":"deferred_graph_incomplete"'
    The stderr should not include 'dump-package.json'
  End

  sqlite_graph() {
    write_sqlite_package
    declare_projects sqlite
    install_stub_darwin_toolchain
    build_inventory sqlite/swift_package --graph-inventory-srcs || return
    jq -c --arg catalog "$catalog" '
      [.graph_inventory.targets[]
       | select(.id | startswith($catalog + "_sqlite_") and (endswith("_MacroHost") | not))
       | [.id, .kind, .srcs, [.deps[] | select(. != $catalog + "_Manifest" and . != $catalog + "_Selection")]]] | sort
    ' "$SPEC_ROOT/inventory.json"
  }

  It 'resolves a system library module map under the subdirectory when loaded from the parent'
    Skip if 'stubs the Linux Darwin SDK toolchain' linux_host_unavailable
    catalog=$(swift_package_catalog sqlite/swift_package)
    When call sqlite_graph
    The status should be success
    The output should equal "[[\"${catalog}_sqlite_SQLiteKit\",\"apple_library\",[\"Sources/SQLiteKit/SQLiteKit.swift\"],[\"${catalog}_sqlite_SQLiteKitSQLite3\"]],[\"${catalog}_sqlite_SQLiteKitSQLite3\",\"apple_system_module\",[\"Sources/SQLiteKitSQLite3/module.modulemap\",\"Sources/SQLiteKitSQLite3/shim.h\"],[]]]"
  End

  root_resources_graph() {
    mkdir -p "$WORKSPACE/Sources/Assets/Resources/Declared.xcassets" "$WORKSPACE/Sources/Assets/Copied"
    printf '{}\n' > "$WORKSPACE/Sources/Assets/Resources/Declared.xcassets/Contents.json"
    printf 'hello\n' > "$WORKSPACE/Sources/Assets/Resources/message.txt"
    printf 'raw\n' > "$WORKSPACE/Sources/Assets/Copied/raw.txt"
    printf 'public let assets = 1\n' > "$WORKSPACE/Sources/Assets/Assets.swift"
    printf '// swift-tools-version: 5.9\n' > "$WORKSPACE/Package.swift"
    cat > "$SPEC_ROOT/dump-package.json" <<'JSON'
{"name":"Root","toolsVersion":{"_version":"5.9.0"},"platforms":[{"platformName":"macos","version":"13.0","options":[]}],"dependencies":[],
"products":[{"name":"Assets","targets":["Assets"],"type":{"library":["automatic"]},"settings":[]}],
"targets":[{"name":"Assets","type":"regular","dependencies":[],"exclude":[],"resources":[{"path":"Resources","rule":{"process":{}}},{"path":"Copied/raw.txt","rule":{"copy":{}}}],"settings":[]}]}
JSON
    install_stub_darwin_toolchain
    build_inventory swift_package --graph-inventory-attr resources || return
    jq -ec --arg id "$(swift_package_catalog swift_package)_Root_Assets" '.graph_inventory.targets[] | select(.id == $id) | .attrs.resources' "$SPEC_ROOT/inventory.json"
  }

  It 'keeps resource paths workspace-relative for a package at the workspace root'
    Skip if 'stubs the Linux Darwin SDK toolchain' linux_host_unavailable
    When call root_resources_graph
    The status should be success
    The output should equal '["Sources/Assets/Resources/Declared.xcassets","Sources/Assets/Resources/message.txt","Sources/Assets/Copied/raw.txt"]'
  End

  acquire_package_submodule() {
    child="$SPEC_ROOT/upstream-child"
    parent="$SPEC_ROOT/upstream-parent"
    git init -q "$child" && git init -q "$parent" || return
    printf 'pinned\n' > "$child/source.txt"
    git -C "$child" add source.txt && git -C "$child" -c user.name=Test -c user.email=test@example.test commit -qm initial || return
    git -C "$parent" -c protocol.file.allow=always submodule add -q "file://$child" Sources/Vendored || return
    printf '\tshallow\n' >> "$parent/.gitmodules"
    git -C "$parent" -c user.name=Test -c user.email=test@example.test commit -qam pinned || return
    revision=$(git -C "$parent" rev-parse HEAD) || return
    printf 'newer\n' > "$child/source.txt"
    git -C "$child" -c user.name=Test -c user.email=test@example.test commit -qam newer || return
    cat > "$WORKSPACE/struo.star" <<STAR
swift_package_metadata(
    name = "Metadata",
    operation = "source",
    location = "$parent",
    revision = "$revision",
)
STAR
    STRUO_CHANGE_TRACKER=0 struo build Metadata > "$SPEC_ROOT/build.out" 2>&1 || { cat "$SPEC_ROOT/build.out"; return 1; }
    [ "$(cat "$WORKSPACE/.struo/out/Metadata/source/Sources/Vendored/source.txt")" = pinned ] || return 1
    mv "$child" "$child-away" && mv "$parent" "$parent-away" || return
    rm -rf "$WORKSPACE/.struo/out/Metadata/source"
    add_arguments Metadata 'cache_only = True'
    STRUO_CHANGE_TRACKER=0 struo build Metadata > "$SPEC_ROOT/build.out" 2>&1 || { cat "$SPEC_ROOT/build.out"; return 1; }
    cat "$WORKSPACE/.struo/out/Metadata/source/Sources/Vendored/source.txt"
  }

  It 'acquires a Swift package Git submodule at the recorded revision'
    When call acquire_package_submodule
    The status should be success
    The output should equal 'pinned'
  End

  It 'builds and tests the package from the parent directory'
    Skip if 'requires Xcode' macos_toolchain_unavailable
    write_hello_package
    declare_projects packages/hello
    catalog=$(swift_package_catalog packages/hello/swift_package)
    build_and_test() {
      STRUO_CHANGE_TRACKER=0 struo --memory-limit 6GiB build > "$SPEC_ROOT/build.out" 2>&1 || { cat "$SPEC_ROOT/build.out"; return 1; }
      module="$WORKSPACE/.struo/out/${catalog}_hello_HelloKit/HelloKit.swiftmodule"
      [ -f "$module" ] && [ -s "$module" ] || { cat "$SPEC_ROOT/build.out"; return 1; }
      STRUO_CHANGE_TRACKER=0 struo --memory-limit 6GiB test -j 1 2>&1
    }
    When call build_and_test
    The status should be success
    The output should include "${catalog}_hello_HelloTests: 1 passed, 0 failed"
  End
End
