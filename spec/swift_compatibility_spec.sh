#shellcheck shell=bash

Describe 'swift compatibility'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  install_system_swift() {
    mkdir -p "$WORKSPACE/tools"
    cat > "$WORKSPACE/tools/swift" <<'SH'
#!/bin/sh
printf '%s\n' "$*"
exit "${SWIFT_EXIT_CODE:-0}"
SH
    chmod +x "$WORKSPACE/tools/swift"
  }

  swift_package_tools_unavailable() {
    [ "$(uname -s)" != "Darwin" ] || ! command -v swift >/dev/null 2>&1 || ! command -v xcrun >/dev/null 2>&1
  }

  swift_package_warning_settings_unavailable() {
    swift_package_tools_unavailable || ! xcrun swift --version 2>/dev/null | awk '
      /Swift version/ { sub(/^.*Swift version /, ""); split($1, v, "."); if (v[1] + 0 > 6 || (v[1] + 0 == 6 && v[2] + 0 >= 2)) supported = 1 }
      END { exit !supported }
    '
  }

  # Package targets are named after the catalog of the discovered package seed.
  catalog=$(swift_package_catalog)

  copy_native_package() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/swift-package-workspace-native-project/." "$WORKSPACE/"
  }

  swift_package_trait_tools_unavailable() {
    swift_package_tools_unavailable && return 0
    swift --version 2>/dev/null | awk '/Swift version / {sub(/^.*Swift version /, ""); split($1, v, "."); supported = v[1] > 6 || (v[1] == 6 && v[2] >= 1)} END {exit supported ? 1 : 0}'
  }

  build_native_snippet() {
    mkdir -p "$WORKSPACE/Sources/API/Fixtures" "$WORKSPACE/Snippets/nested"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.1
import PackageDescription
let package = Package(name: "Snippets", products: [
    .library(name: "API", targets: ["API"]), .library(name: "shadowed", targets: ["API"]),
], traits: ["Feature", .default(enabledTraits: ["Feature"])], targets: [.target(name: "API", resources: [.copy("Fixtures")])])
SWIFT
    printf '#if Feature\npublic let answer = 42\n#endif\n' > "$WORKSPACE/Sources/API/API.swift"
    printf '// Not a compile source\n' > "$WORKSPACE/Sources/API/Fixtures/main.swift"
    printf 'import API\n#if Feature\nprint(answer)\n#else\n#error("missing default trait")\n#endif\n' > "$WORKSPACE/Snippets/nested/basic-usage.swift"
    printf 'print(44)\n' > "$WORKSPACE/Snippets/demo[1].swift"
    printf 'print(45)\n' > "$WORKSPACE/Snippets/demo1.swift"
    dd if=/dev/zero of="$WORKSPACE/Snippets/shadowed.swift" bs=1048576 count=17 2>/dev/null || return
    ln -s does-not-exist "$WORKSPACE/Snippets/dangling.swift"
    cat > "$WORKSPACE/Snippets/main.swift" <<'SWIFT'
import API
@main struct Example {
    static func main() { print(answer + 1) }
}
SWIFT
    struo build --quiet "${catalog}_Snippet_basic-usage_79679fb0808ce382" > "$SPEC_ROOT/select.log" 2>&1 || { cat "$SPEC_ROOT/select.log"; return 1; }
    local snippet entry_point bracket plain
    snippet=$(find "$WORKSPACE/.struo/out" -type f -name basic-usage)
    [ -x "$snippet" ] && "$snippet" || return 1
    struo build --quiet > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log"; return 1; }
    entry_point=$(find "$WORKSPACE/.struo/out" -type f -name main)
    bracket=$(find "$WORKSPACE/.struo/out" -type f -name 'demo[[]1]')
    plain=$(find "$WORKSPACE/.struo/out" -type f -name demo1)
    "$entry_point" && "$bracket" && "$plain"
  }

  It 'builds SwiftPM snippets from the root package with their public library dependencies'
    Skip if 'Apple Swift 6.1 or newer unavailable on this host' swift_package_trait_tools_unavailable
    When call build_native_snippet
    The status should be success
    The line 1 of output should equal '42'
    The line 2 of output should equal '43'
    The line 3 of output should equal '44'
    The line 4 of output should equal '45'
  End

  check_native_configuration_aliases() {
    copy_native_package
    rm "$WORKSPACE/struo.star"
    local CFFIXED_USER_HOME="$SPEC_ROOT/native-home"
    ln -s "$HOME" "$CFFIXED_USER_HOME"
    export CFFIXED_USER_HOME
    struo build --quiet > "$SPEC_ROOT/alias-build.log" 2>&1 || { cat "$SPEC_ROOT/alias-build.log" >&2; return 1; }
    mkdir -p "$SPEC_ROOT/configuration" "$WORKSPACE/.swiftpm"
    for suffix in .swiftpm .swiftpm/configuration .swiftpm/configuration/registries.json; do
      rm -rf "$WORKSPACE/.swiftpm"
      mkdir -p "$(dirname "$WORKSPACE/$suffix")"
      if [ "$suffix" = .swiftpm/configuration/registries.json ]; then
        printf '{"version":1,"registries":{}}\n' > "$SPEC_ROOT/registry.json"
        ln -s "$SPEC_ROOT/registry.json" "$WORKSPACE/$suffix"
      else
        ln -s "$SPEC_ROOT/configuration" "$WORKSPACE/$suffix"
      fi
      if struo build --quiet > "$SPEC_ROOT/alias-rejection.log" 2>&1; then
        printf 'accepted configuration alias: %s\n' "$suffix" >&2
        return 1
      fi
      grep -F "native configuration aliases are unsupported:" "$SPEC_ROOT/alias-rejection.log" >/dev/null &&
        grep -F "/$suffix" "$SPEC_ROOT/alias-rejection.log" >/dev/null || { cat "$SPEC_ROOT/alias-rejection.log" >&2; return 1; }
    done
  }

  It 'accepts native system anchors but rejects configuration aliases below them'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call check_native_configuration_aliases
    The status should be success
    The output should equal ''
  End

  check_versioned_manifest_inputs() {
    copy_native_package
    rm "$WORKSPACE/struo.star"
    local dependency="$WORKSPACE/Local[fixture]"
    mkdir -p "$dependency/Sources/Support" "$WORKSPACE/Fixtures"
    sed -e 's/^    name: "StruoNativeSwiftPackage",/    name: "Versioned",/' \
      -e '/^    targets: \[/i\
    dependencies: [.package(path: "Local[fixture]")],
' "$WORKSPACE/Package.swift" > "$WORKSPACE/Package@swift-6.swift"
    cat > "$dependency/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "Local", targets: [.target(name: "Support")])
SWIFT
    cp "$dependency/Package.swift" "$dependency/Package@swift-6.swift"
    printf 'public let support = 1\n' > "$dependency/Sources/Support/Support.swift"
    printf 'not a package manifest\n' > "$WORKSPACE/Fixtures/Package@swift-6.swift"
    printf 'not a Swift version\n' > "$WORKSPACE/Package@swift-[.swift"
    local tests="${catalog}_Versioned_StruoNativeSwiftPackageTests" changed
    # Read-only queries cannot inspect a package graph, so the affected run
    # reports the selection.
    for changed in Package@swift-6.swift 'Local[fixture]/Package@swift-6.swift'; do
      struo --memory-limit 5GiB --format json test --changed-path "$changed" > "$SPEC_ROOT/affected.json" 2> "$SPEC_ROOT/affected.err" ||
        { cat "$SPEC_ROOT/affected.err"; return 1; }
      jq -e -s --arg tests "$tests" --arg changed "$changed" 'first.plan.selection |
        .changed_paths == [$changed] and .unmatched_paths == [] and (.tests | map(.id)) == [$tests] and
        all(.tests[].reasons[]; contains("`" + $changed + "`"))' "$SPEC_ROOT/affected.json" >/dev/null ||
        { jq -s 'first.plan.selection' "$SPEC_ROOT/affected.json"; return 1; }
    done
    # The workspace target owns exactly the versioned manifests that sit next
    # to a package manifest. Its sources are literal glob patterns.
    struo --memory-limit 5GiB --format json build swift_package --graph-inventory --graph-inventory-srcs > "$SPEC_ROOT/inventory.json" 2> "$SPEC_ROOT/inventory.err" ||
      { cat "$SPEC_ROOT/inventory.err"; return 1; }
    jq -e '[.graph_inventory.targets[] | select(.id == "swift_package") | .srcs[] | gsub("\\[(?<literal>.)\\]"; "\(.literal)") | select(contains("Package@swift-"))] | sort ==
      ["Local[fixture]/Package@swift-6.swift", "Package@swift-6.swift"]' "$SPEC_ROOT/inventory.json" >/dev/null ||
      { jq -c '[.graph_inventory.targets[] | select(.id == "swift_package") | .srcs]' "$SPEC_ROOT/inventory.json"; return 1; }
  }

  check_conditionally_compiled_tests() {
    mkdir -p "$WORKSPACE/Tests/EmptyTests" "$WORKSPACE/Tests/MixedTests"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "Conditional", targets: [
    .testTarget(name: "EmptyTests"), .testTarget(name: "MixedTests"),
])
SWIFT
    cat > "$WORKSPACE/Tests/EmptyTests/EmptyTests.swift" <<'SWIFT'
import XCTest
#if NOT_ENABLED
final class EmptyTests: XCTestCase {
    func testCompiledOut() { XCTFail("unreachable") }
}
#endif
SWIFT
    cat > "$WORKSPACE/Tests/MixedTests/MixedTests.swift" <<'SWIFT'
import Testing
import XCTest
final class LegacyTests: XCTestCase {
    func testLegacy() { XCTAssertTrue(true) }
}
@Test func modern() { #expect(2 + 3 == 5) }
#if NOT_ENABLED
@Test func compiledOutModern() { Issue.record("unreachable") }
final class CompiledOutLegacyTests: XCTestCase {
    func testCompiledOutLegacy() { XCTFail("unreachable") }
}
#endif
SWIFT
    status=0
    struo --memory-limit 5GiB --cpu-limit 2 test --jobs 1 --quiet > "$SPEC_ROOT/test.out" 2>&1 || status=$?
    if [ "$status" -ne 0 ]; then cat "$SPEC_ROOT/test.out"; return "$status"; fi
    jq -e '.summary.total == 0 and .cases == []' \
      "$WORKSPACE/.struo/out/${catalog}_Conditional_EmptyTests/test/test_results.json" >/dev/null || return
    jq -e '.summary.total == 2 and .summary.passed == 2 and ([.cases[].name] | sort) == ["modern", "testLegacy"]' \
      "$WORKSPACE/.struo/out/${catalog}_Conditional_MixedTests/test/test_results.json" >/dev/null
  }

  # Manifests are evaluated in a closed environment, so the switches are
  # edits to the manifest: write_build_settings_manifest <define> <warning level>
  write_build_settings_manifest() {
    cat > "$WORKSPACE/Package.swift" <<SWIFT
// swift-tools-version: 6.2
import PackageDescription
let package = Package(name: "Probe", products: [.executable(name: "Probe", targets: ["Probe"])], targets: [
    .target(name: "Native", cSettings: [.treatAllWarnings(as: .error)],
            cxxSettings: [.treatAllWarnings(as: .warning)],
            linkerSettings: [.linkedLibrary("sqlite3"), .linkedLibrary("z"), .linkedLibrary("c++"),
                             .linkedFramework("Security"), .linkedFramework("Foundation")]),
    .executableTarget(name: "Probe", dependencies: ["Native"], swiftSettings: [
        .define("$1"),
        .treatAllWarnings(as: .$2),
    ]),
])
SWIFT
  }

  test_manifest_build_settings() {
    mkdir -p "$WORKSPACE/Sources/Native/include" "$WORKSPACE/Sources/Probe"
    write_build_settings_manifest FIRST error
    cat > "$WORKSPACE/Sources/Native/include/Native.h" <<'C'
#ifdef __cplusplus
extern "C" {
#endif
int nativeValue(void);
#ifdef __cplusplus
}
#endif
C
    cat > "$WORKSPACE/Sources/Native/value.cpp" <<'CXX'
#include "Native.h"
#include <sqlite3.h>
#include <zlib.h>
#include <string>
#warning C++ warning must remain nonfatal despite the C warning policy
int nativeValue(void) {
    return sqlite3_libversion_number() > 0 && std::string(zlibVersion()).size() > 0 ? 23 : 0;
}
CXX
    cat > "$WORKSPACE/Sources/Probe/main.swift" <<'SWIFT'
import Native
#warning("Swift warning policy probe")
#if SECOND
print("second:\(nativeValue())")
#else
print("first:\(nativeValue())")
#endif
SWIFT
    if struo --memory-limit 5GiB build --quiet > "$WORKSPACE/fatal.out" 2> "$WORKSPACE/fatal.err"; then
      return 1
    fi
    grep -q 'error: Swift warning policy probe' "$WORKSPACE/fatal.err" || return
    write_build_settings_manifest FIRST warning
    struo --memory-limit 5GiB build --quiet > "$WORKSPACE/first.out" 2> "$WORKSPACE/first.err" || {
      cat "$WORKSPACE/first.err"
      return 1
    }
    binary="$WORKSPACE/.struo/out/${catalog}_Probe_Probe/Probe.app/Contents/MacOS/Probe"
    [ "$("$binary")" = first:23 ] || return 1
    write_build_settings_manifest SECOND warning
    struo --memory-limit 5GiB build --quiet > "$WORKSPACE/second.out" 2> "$WORKSPACE/second.err" || {
      cat "$WORKSPACE/second.err"
      return 1
    }
    [ "$("$binary")" = second:23 ]
  }

  build_default_isolation_package() {
    mkdir -p "$WORKSPACE/Sources/DefaultIsolation"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.2
import PackageDescription
let package = Package(name: "DefaultIsolationRepro", platforms: [.macOS(.v14)], targets: [
    .target(name: "DefaultIsolation", swiftSettings: [.defaultIsolation(MainActor.self)]),
])
SWIFT
    cat > "$WORKSPACE/Sources/DefaultIsolation/DefaultIsolation.swift" <<'SWIFT'
public final class MutableBox {
    public var value: Int
    public init(value: Int = 0) { self.value = value }
}
public enum GlobalState {
    public static let shared = MutableBox()
}
SWIFT
    struo --memory-limit 5GiB build "${catalog}_DefaultIsolationRepro_DefaultIsolation" --quiet > "$WORKSPACE/build.out" 2> "$WORKSPACE/build.err" || {
      cat "$WORKSPACE/build.out" "$WORKSPACE/build.err"
      return 1
    }
  }

  test_dependency_resources() {
    mkdir -p "$WORKSPACE/Sources/Data" "$WORKSPACE/Sources/Probe" "$WORKSPACE/Tests/DataTests" \
      "$WORKSPACE/Sources/CValue/include" "$WORKSPACE/Sources/CValue/Private/nested" \
      "$WORKSPACE/Tests/DataTests/Processed/Nested" "$WORKSPACE/Tests/DataTests/Copied/Nested"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "ResourcePackage", targets: [
    .target(name: "CValue", cSettings: [.headerSearchPath("Private")]),
    .target(name: "Data", dependencies: ["CValue"], resources: [.copy("value.txt")]),
    .executableTarget(name: "Probe", dependencies: ["Data"]),
    .testTarget(name: "DataTests", dependencies: ["Data"], resources: [.process("Processed"), .copy("Copied")]),
])
SWIFT
    printf 'resource payload\n' > "$WORKSPACE/Sources/Data/value.txt"
    printf 'processed payload\n' > "$WORKSPACE/Tests/DataTests/Processed/Nested/processed.txt"
    printf 'copied payload\n' > "$WORKSPACE/Tests/DataTests/Copied/Nested/copied.txt"
    printf 'int resourceNumber(void);\n' > "$WORKSPACE/Sources/CValue/include/CValue.h"
    printf '#define RESOURCE_NUMBER 17\n' > "$WORKSPACE/Sources/CValue/Private/nested/value.h"
    cat > "$WORKSPACE/Sources/CValue/value.c" <<'C'
#include "CValue.h"
#include "nested/value.h"
int resourceNumber(void) { return RESOURCE_NUMBER; }
C
    cat > "$WORKSPACE/Sources/Data/Data.swift" <<'SWIFT'
import Foundation
import CValue
public func resourceValue() throws -> String {
    try String(contentsOf: Bundle.module.url(forResource: "value", withExtension: "txt")!, encoding: .utf8)
}
public func headerValue() -> Int32 { resourceNumber() }
SWIFT
    printf 'import Data\nprint(headerValue())\n' > "$WORKSPACE/Sources/Probe/main.swift"
    cat > "$WORKSPACE/Tests/DataTests/DataTests.swift" <<'SWIFT'
import Foundation
import XCTest
import Data
final class DataTests: XCTestCase {
    func testResource() throws {
        XCTAssertEqual(try resourceValue(), "resource payload\n")
        XCTAssertEqual(headerValue(), 17)
        let processed = try XCTUnwrap(Bundle.module.url(forResource: "processed", withExtension: "txt"))
        XCTAssertEqual(try String(contentsOf: processed, encoding: .utf8), "processed payload\n")
        let copied = try XCTUnwrap(Bundle.module.url(forResource: "copied", withExtension: "txt", subdirectory: "Copied/Nested"))
        XCTAssertEqual(try String(contentsOf: copied, encoding: .utf8), "copied payload\n")
        let process = Process()
        process.executableURL = Bundle(for: type(of: self)).bundleURL.deletingLastPathComponent().appendingPathComponent("Probe")
        let pipe = Pipe()
        process.standardOutput = pipe
        try process.run()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0)
        XCTAssertEqual(String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8), "17\n")
    }
    #if canImport(UIKit)
    func testNotCompiledOnMacOS() { XCTFail("This case must not be discovered on macOS") }
    #endif
}
SWIFT
    mv "$WORKSPACE/Sources" "$WORKSPACE/Source"
    struo --memory-limit 5GiB --cpu-limit 2 test --quiet > "$WORKSPACE/test.out" 2> "$WORKSPACE/test.err" || {
      cat "$WORKSPACE/test.out" "$WORKSPACE/test.err"
      return 1
    }
    jq -e '.summary.total == 1 and .summary.passed == 1 and .cases[0].status == "passed"' \
      "$WORKSPACE/.struo/out/${catalog}_ResourcePackage_DataTests/test/test_results.json" >/dev/null
  }

  clear_swift_build_outputs() {
    find "$WORKSPACE/.struo/out" -type f -delete
    find "$WORKSPACE/.struo/out" -depth -type d -exec rmdir {} \;
  }

  swift_library_evidence() {
    "$STRUO_BIN" -C "$WORKSPACE" --format json query evidence "${catalog}_StruoNativeSwiftPackage_StruoNativeSwiftPackage:build"
  }

  swift_consumer_evidence() {
    "$STRUO_BIN" -C "$WORKSPACE" --format json query evidence "${catalog}_StruoNativeSwiftPackage_StruoNativeConsumer:build"
  }

  swift_dependency_evidence() {
    "$STRUO_BIN" -C "$WORKSPACE" --format json query evidence "${catalog}_StruoNativeSwiftPackage_StruoNativeDependency:build"
  }

  verify_swift_cache_evidence() {
    cmp "$WORKSPACE/first-artifacts" "$WORKSPACE/second-artifacts" || return
    jq -e --slurpfile first "$WORKSPACE/first-evidence.json" '
      ([.[] | select(.cache == "hit") | .action_digest] | sort) ==
      ([$first[0][] | .action_digest] | sort)
    ' "$WORKSPACE/second-evidence.json" >/dev/null || return
    jq -e '
      sort_by(.created_at_unix_ms) | .[-4:] |
      ([.[] | select(.cache == "hit")] | length == 2) and
      ([.[] | select(.cache == "miss")] | length == 2) and
      any(.[]; .cache == "miss" and (.outputs | keys[] | endswith(".a"))) and
      any(.[]; .cache == "miss" and (.outputs | keys[] | endswith(".swiftmodule")))
    ' "$WORKSPACE/third-evidence.json" >/dev/null
  }

  verify_consumer_reuses_unchanged_module() {
    jq -e --arg module ".struo/out/${catalog}_StruoNativeSwiftPackage_StruoNativeDependency/StruoNativeDependency.swiftmodule" \
      --slurpfile before "$WORKSPACE/dependency-before-evidence.json" \
      --slurpfile after "$WORKSPACE/dependency-after-evidence.json" '
      def latest_module(records):
        [records[] | select(.outputs | has($module))]
        | sort_by(.created_at_unix_ms)
        | last
        | .outputs[$module];
      (latest_module($before[0]) == latest_module($after[0])) and
      ($after[0] | sort_by(.created_at_unix_ms) | .[-4:] | ([.[] | select(.cache == "miss")] | length == 2)) and
      (sort_by(.created_at_unix_ms) | .[-2:] | length == 2 and all(.[]; .cache == "hit"))
    ' "$WORKSPACE/consumer-evidence.json" >/dev/null
  }

  restore_swift_artifacts_from_cache() {
    copy_native_package

    struo swift -- build >/dev/null 2>&1
    find "$WORKSPACE/.struo/out" -type f -print | sort > "$WORKSPACE/first-artifacts"
    swift_library_evidence > "$WORKSPACE/first-evidence.json"
    clear_swift_build_outputs

    struo swift -- build >/dev/null 2>&1
    find "$WORKSPACE/.struo/out" -type f -print | sort > "$WORKSPACE/second-artifacts"
    swift_library_evidence > "$WORKSPACE/second-evidence.json"

    printf '\npublic func cacheProbe() {}\n' >> "$WORKSPACE/Sources/StruoNativeSwiftPackage/Greeting.swift"
    clear_swift_build_outputs
    struo swift -- build >/dev/null 2>&1
    swift_library_evidence > "$WORKSPACE/third-evidence.json"

    verify_swift_cache_evidence
  }

  reuse_consumer_when_module_is_unchanged() {
    copy_native_package

    struo swift -- build >/dev/null 2>&1
    swift_dependency_evidence > "$WORKSPACE/dependency-before-evidence.json"
    perl -0pi -e 's/"one"/"two"/' "$WORKSPACE/Sources/StruoNativeDependency/Dependency.swift"
    clear_swift_build_outputs
    struo swift -- build >/dev/null 2>&1
    swift_dependency_evidence > "$WORKSPACE/dependency-after-evidence.json"
    swift_consumer_evidence > "$WORKSPACE/consumer-evidence.json"

    verify_consumer_reuses_unchanged_module
  }

  It 'passes unsupported invocations through without a Struo trailer'
    install_system_swift

    When call env PATH="$WORKSPACE/tools:$PATH" "$STRUO_BIN" -C "$WORKSPACE" swift -- package resolve
    The status should be success
    The stdout should equal 'package resolve'
    The stderr should not include 'cache '
  End

  It 'preserves the system swift exit status for unsupported invocations'
    install_system_swift

    When call env SWIFT_EXIT_CODE=17 PATH="$WORKSPACE/tools:$PATH" "$STRUO_BIN" -C "$WORKSPACE" swift -- build -c release
    The status should be failure
    The status should equal 17
    The stdout should equal 'build -c release'
  End

  It 'routes a compatible debug build through Struo'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    copy_native_package

    When call struo swift -- build
    The status should be success
    The stdout should include 'struo: build swift_package (swift_package_workspace)'
    The stderr should include 'struo  build swift_package'
    The stderr should include 'Done'
  End

  check_graph_owned_compatibility() {
    copy_native_package
    rm "$WORKSPACE/struo.star"
    local dependency="$SPEC_ROOT/RemoteDependency"
    mkdir -p "$dependency/Sources/RemoteDependency" "$dependency/Tests/RemoteDependencyTests"
    cat > "$dependency/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "RemoteDependency", products: [
    .library(name: "RemoteDependency", targets: ["RemoteDependency"]),
], targets: [
    .target(name: "RemoteDependency"),
    .testTarget(name: "RemoteDependencyTests", dependencies: ["RemoteDependency"]),
])
SWIFT
    printf 'public func remoteGreeting() -> String { "Hello from Struo" }\n' > "$dependency/Sources/RemoteDependency/Remote.swift"
    cat > "$dependency/Tests/RemoteDependencyTests/RemoteTests.swift" <<'SWIFT'
import XCTest
final class RemoteTests: XCTestCase {
    func testMustNotRun() { XCTFail("dependency tests must not run") }
}
SWIFT
    git -C "$dependency" init -q &&
      git -C "$dependency" add . &&
      git -C "$dependency" -c user.name=Fixture -c user.email=fixture@example.invalid -c commit.gpgsign=false commit -qm fixture &&
      git -C "$dependency" tag 1.0.0 || return
    sed -e "/^    targets: \[/i\\
    dependencies: [.package(url: \"file://$dependency\", from: \"1.0.0\")],
" -e 's/\.target(name: "StruoNativeSwiftPackage"),/.target(name: "StruoNativeSwiftPackage", dependencies: [.product(name: "RemoteDependency", package: "remotedependency")]),/' \
      "$WORKSPACE/Package.swift" > "$SPEC_ROOT/Package.swift"
    mv "$SPEC_ROOT/Package.swift" "$WORKSPACE/Package.swift"
    printf 'import RemoteDependency\npublic func greeting() -> String { remoteGreeting() }\n' > "$WORKSPACE/Sources/StruoNativeSwiftPackage/Greeting.swift"
    install_system_swift
    local run=0
    for command in build test test; do
      run=$((run + 1))
      if [ "$command" = test ]; then
        find "$WORKSPACE/.struo/out" -name test_results.json -delete
      fi
      env SWIFT_EXIT_CODE=77 STRUO_SWIFT_PATH="$WORKSPACE/tools/swift" \
        "$STRUO_BIN" -C "$WORKSPACE" swift -- "$command" --quiet \
        > "$SPEC_ROOT/compatibility-$run.log" 2>&1 || { cat "$SPEC_ROOT/compatibility-$run.log" >&2; return 1; }
      if [ "$command" = test ]; then
        jq -e '.status == "passed" and .summary.total == 1 and .summary.passed == 1' \
          "$WORKSPACE"/.struo/out/SwiftPackageGraph_*_StruoNativeSwiftPackage_StruoNativeSwiftPackageTests/test/test_results.json >/dev/null || return
      fi
    done
    mkdir -p "$WORKSPACE/Sources/FreshProduct"
    printf 'public func freshProduct() -> Int { 42 }\n' > "$WORKSPACE/Sources/FreshProduct/Fresh.swift"
    sed -e '/\.testTarget(name: "StruoNativeSwiftPackageTests"/d' \
      -e '/^    products: \[/a\
        .library(name: "FreshProduct", targets: ["FreshProduct"]),
' -e '/^    targets: \[/a\
        .target(name: "FreshProduct"),
' "$WORKSPACE/Package.swift" > "$SPEC_ROOT/Package.swift"
    mv "$SPEC_ROOT/Package.swift" "$WORKSPACE/Package.swift"
    env SWIFT_EXIT_CODE=77 STRUO_SWIFT_PATH="$WORKSPACE/tools/swift" \
      "$STRUO_BIN" -C "$WORKSPACE" swift -- test --quiet \
      > "$SPEC_ROOT/no-tests.log" 2>&1 || { cat "$SPEC_ROOT/no-tests.log" >&2; return 1; }
    [ -f "$WORKSPACE"/.struo/out/SwiftPackageGraph_*_StruoNativeSwiftPackage_FreshProduct/FreshProduct.a ] || return
    printf '\nthis is not valid Swift\n' >> "$WORKSPACE/Package.swift"
    local status=0
    env SWIFT_EXIT_CODE=77 STRUO_SWIFT_PATH="$WORKSPACE/tools/swift" \
      "$STRUO_BIN" -C "$WORKSPACE" swift -- test --quiet \
      > "$SPEC_ROOT/invalid-manifest.log" 2>&1 || status=$?
    [ "$status" -ne 0 ] && [ "$status" -ne 77 ]
  }

  It 'resolves unlocked dependencies and schedules only first-party tests without native fallback'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call check_graph_owned_compatibility
    The status should be success
    The output should equal ''
  End

  It 'routes a compatible debug test through Struo'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    copy_native_package

    When call /bin/sh -c '
      "$1" -C "$2" swift -- test &&
        jq -e '\''.status == "passed" and .summary.total == 1 and .summary.passed == 1'\'' \
          "$2"/.struo/out/SwiftPackageGraph_*_StruoNativeSwiftPackage_StruoNativeSwiftPackageTests/test/test_results.json
    ' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'ran 1 test batches'
    The stdout should include '1 passed, 0 failed'
  End

  transitive_testing_frameworks() {
    mkdir -p "$WORKSPACE/Sources/Support" "$WORKSPACE/Sources/Consumer" "$WORKSPACE/Tests/ConsumerTests"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "FrameworkConsumer", products: [.library(name: "Consumer", targets: ["Consumer"])], targets: [
    .target(name: "Support"), .target(name: "Consumer", dependencies: ["Support"]),
    .testTarget(name: "ConsumerTests", dependencies: ["Consumer"]),
])
SWIFT
    cat > "$WORKSPACE/Sources/Support/Support.swift" <<'SWIFT'
import XCTest
import Testing
public func support() -> Int { 42 }
SWIFT
    printf 'import Support\npublic func consumerValue() -> Int { support() }\n' > "$WORKSPACE/Sources/Consumer/Consumer.swift"
    cat > "$WORKSPACE/Tests/ConsumerTests/ConsumerTests.swift" <<'SWIFT'
import Consumer
import XCTest
final class ConsumerTests: XCTestCase {
    func testValue() { XCTAssertEqual(consumerValue(), 42) }
}
SWIFT
    struo --memory-limit 5GiB build "${catalog}_FrameworkConsumer_Consumer_MacroHost" || return
    struo --memory-limit 5GiB test "${catalog}_FrameworkConsumer_ConsumerTests" || return
    jq -e '.runner.type == "xctest" and .summary.passed == 1' \
      "$WORKSPACE/.struo/out/${catalog}_FrameworkConsumer_ConsumerTests/test/test_results.json"
  }

  It 'compiles a SwiftPM library importing another library that uses testing frameworks'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call transitive_testing_frameworks
    The status should be success
    The stdout should include 'true'
    The stderr should include 'Done'
  End

  parameterized_testing_report() {
    mkdir -p "$WORKSPACE/Tests/ReportTests"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "Report", targets: [.testTarget(name: "ReportTests")])
SWIFT
    cat > "$WORKSPACE/Tests/ReportTests/ReportTests.swift" <<'SWIFT'
import Testing
import XCTest
final class ClassicTests: XCTestCase {
    func testClassic() { XCTAssertTrue(true) }
}
@Suite struct ReportTests {
    #if os(Linux)
        @Test("Inactive branch", arguments: [1, 2, 3]) func same(value: Int) { #expect(value < 0) }
    #else
        @Test("Active branch", arguments: [1, 2, 3]) func same(value: Int) { #expect(value > 0) }
    #endif
}
SWIFT
    struo --memory-limit 5GiB --format json test "${catalog}_Report_ReportTests" > "$SPEC_ROOT/run.json" || return
    jq -e --arg target "${catalog}_Report_ReportTests" '.summary.passed == 2 and .summary.total == 2 and
      any(.cases[]; .id == $target + "::ReportTests/same" and
        .runner_metadata.display_name == "Active branch" and .status == "passed")' \
      "$WORKSPACE/.struo/out/${catalog}_Report_ReportTests/test/test_results.json"
  }

  It 'reports one mixed-bundle result for a conditionally declared Swift test'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call parameterized_testing_report
    The status should be success
    The stdout should equal 'true'
  End

  It 'loads dependency resources from a signed macOS test bundle'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable

    When call test_dependency_resources
    The status should be success
    The output should equal ''
    The path "$WORKSPACE/.struo/out/${catalog}_ResourcePackage_DataTests/DataTests.xctest/Contents/Resources/ResourcePackage_Data.bundle/Contents/Resources/value.txt" should be file
  End

  It 'honors package linking and warning policies and rebuilds when manifest switches change'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable

    When call test_manifest_build_settings
    The status should be success
    The output should equal ''
  End

  It 'compiles a package target with its declared default isolation'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable

    When call build_default_isolation_package
    The status should be success
    The output should equal ''
    The path "$WORKSPACE/.struo/out/${catalog}_DefaultIsolationRepro_DefaultIsolation/DefaultIsolation.swiftmodule" should be exist
  End

  build_with_command_plugin() {
    mkdir -p "$WORKSPACE/Sources/Library" "$WORKSPACE/Sources/Generator" \
      "$WORKSPACE/Plugins/Generate" "$WORKSPACE/Plugins/GenerateSource"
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
    cat > "$WORKSPACE/Plugins/Generate/Generate.swift" <<'SWIFT'
import PackagePlugin
@main struct Generate: CommandPlugin {
    func performCommand(context: PluginContext, arguments: [String]) throws {}
}
SWIFT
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
    cat > "$WORKSPACE/Sources/Generator/main.swift" <<'SWIFT'
import Foundation
try "let generatedValue = 42\n".write(toFile: CommandLine.arguments[1], atomically: true, encoding: .utf8)
SWIFT
    struo build swift_package --quiet
  }

  It 'builds a native Swift package with exported command and build-tool plugins'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call build_with_command_plugin
    The status should be success
    The stdout should include 'struo: build swift_package (swift_package_workspace)'
    The path "$WORKSPACE/.struo/out/${catalog}_CommandPluginPackage_Library/Library.a" should be file
  End

  build_implicit_executables() {
    package="$WORKSPACE${1:+/$1}"
    if [ -n "$1" ]; then declare_projects "$1"; fi
    mkdir -p "$package/Sources/Library" "$package/Sources/Implicit" "$package/Sources/Hidden" \
      "$package/Sources/Empty" "$package/Sources/ImplicitExecutablesPackageTests" \
      "$package/Sources/CTool" "$package/Tests/LibraryTests"
    resources=
    case "$2" in
      resource)
        resources=', resources: [.copy("fixture.txt")]'
        printf 'fixture\n' > "$package/Tests/LibraryTests/fixture.txt" ;;
      header)
        printf 'void test_fixture(void);\n' > "$package/Tests/LibraryTests/fixture.h" ;;
      ignored)
        printf 'void ignored(void);\n' > "$package/Tests/LibraryTests/.fixture.h"
        mkdir -p "$package/Tests/LibraryTests/Artwork.xcassets"
        printf '{}\n' > "$package/Tests/LibraryTests/Artwork.xcassets/Contents.json" ;;
      sibling)
        resources=', path: "Checks", resources: [.copy("../fixture.txt")]'
        mkdir -p "$package/Checks"
        printf 'fixture\n' > "$package/fixture.txt" ;;
      source)
        printf 'import XCTest\nfinal class LibraryTests: XCTestCase { func testValue() {} }\n' > "$package/Tests/LibraryTests/LibraryTests.swift" ;;
    esac
    cat > "$package/Package.swift" <<SWIFT
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "ImplicitExecutables", products: [
    .library(name: "Hidden", targets: ["Library"]),
], targets: [
    .target(name: "Library"),
    .executableTarget(name: "Implicit"),
    .executableTarget(name: "Hidden"),
    .executableTarget(name: "Empty"),
    .executableTarget(name: "ImplicitExecutablesPackageTests"),
    .executableTarget(name: "CTool"),
    .testTarget(name: "LibraryTests", dependencies: ["Library"]$resources),
])
SWIFT
    printf 'public let value = 42\n' > "$package/Sources/Library/Library.swift"
    printf 'print("implicit product")\n' > "$package/Sources/Implicit/main.swift"
    printf 'print("shadowed by a named product")\n' > "$package/Sources/Hidden/main.swift"
    printf 'print("test product name")\n' > "$package/Sources/ImplicitExecutablesPackageTests/main.swift"
    printf 'int main(void) { return 0; }\n' > "$package/Sources/CTool/main.c"
    xcrun swift build --build-system native --package-path "$package" --scratch-path "$SPEC_ROOT/swiftpm" > "$SPEC_ROOT/native.log" 2>&1 || { cat "$SPEC_ROOT/native.log" >&2; return 1; }
    for executable in CTool Empty Hidden Implicit ImplicitExecutablesPackageTests; do
      if [ -f "$SPEC_ROOT/swiftpm/debug/$executable" ]; then printf 'native %s\n' "$executable"; fi
    done
    struo --memory-limit 6GiB build "${1:+$1/}swift_package" --quiet > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
    find "$WORKSPACE/.struo/out" -path '*.app/Contents/MacOS/*' -type f -exec basename {} \; | sort | sed 's/^/struo /'
  }

  It 'builds implicit Swift executable products unless a named product shadows them'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call build_implicit_executables '' source
    The status should be success
    The stdout should equal "$(printf '%s\n' 'native CTool' 'native Implicit' 'struo Implicit')"
  End

  It 'builds a test-product-named executable when a nested test module has only ignored inputs'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call build_implicit_executables packages/renamed ignored
    The status should be success
    The stdout should equal "$(printf '%s\n' 'native CTool' 'native Implicit' 'native ImplicitExecutablesPackageTests' 'struo Implicit' 'struo ImplicitExecutablesPackageTests')"
  End

  It 'reserves the test product name for a nested resource-only test module'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call build_implicit_executables packages/renamed resource
    The status should be success
    The stdout should equal "$(printf '%s\n' 'native CTool' 'native Implicit' 'struo Implicit')"
  End

  It 'reserves the test product name for a nested header-only test module'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call build_implicit_executables packages/renamed header
    The status should be success
    The stdout should equal "$(printf '%s\n' 'native CTool' 'native Implicit' 'struo Implicit')"
  End

  It 'reserves the test product name for a custom test path with a sibling resource'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call build_implicit_executables packages/renamed sibling
    The status should be success
    The stdout should equal "$(printf '%s\n' 'native CTool' 'native Implicit' 'struo Implicit')"
  End

  It 'builds and tests a discovered Swift package without a Struo manifest'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    copy_native_package
    rm "$WORKSPACE/struo.star"

    When call /bin/sh -c '
      "$1" -C "$2" build --quiet && "$1" -C "$2" test --quiet &&
        jq -e '\''.status == "passed" and .summary.total == 1 and .summary.passed == 1 and (.cases | length == 1) and .cases[0].status == "passed"'\'' \
          "$2"/.struo/out/SwiftPackageGraph_*_StruoNativeSwiftPackage_StruoNativeSwiftPackageTests/test/test_results.json
    ' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'struo: build swift_package (swift_package_workspace)'
    The stdout should include 'test batches'
    The path "$WORKSPACE/struo.star" should not be exist
  End

  It 'tracks versioned Swift package manifests as workspace sources and in test selection'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable

    When call check_versioned_manifest_inputs
    The status should be success
    The output should equal ''
  End

  It 'omits compiled-out cases from empty and mixed-framework Swift package tests'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable

    When call check_conditionally_compiled_tests
    The status should be success
    The output should equal ''
  End

  check_native_clang_language_standards() {
    mkdir -p "$WORKSPACE/Sources/Native/include"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(
    name: "NativeStandards",
    products: [.library(name: "Native", targets: ["Native"])],
    targets: [.target(name: "Native")],
    cLanguageStandard: .c99,
    cxxLanguageStandard: .cxx20
)
SWIFT
    printf 'void c_entry(void);\n' > "$WORKSPACE/Sources/Native/include/Native.h"
    cat > "$WORKSPACE/Sources/Native/C.c" <<'C'
#if __STDC_VERSION__ != 199901L || !defined(__STRICT_ANSI__)
#error expected strict C99
#endif
void c_entry(void) {}
C
    cat > "$WORKSPACE/Sources/Native/CXX.cpp" <<'CPP'
#if __cplusplus != 202002L || !defined(__STRICT_ANSI__)
#error expected strict C++20
#endif
void cxx_entry() {}
CPP
    cat > "$WORKSPACE/Sources/Native/ObjCXX.mm" <<'CPP'
#if __cplusplus != 202002L || !defined(__STRICT_ANSI__)
#error expected strict Objective-C++20
#endif
void objcxx_entry() {}
CPP
    struo build --quiet
  }

  It 'honors native Swift package C and C++ language standards'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable
    When call check_native_clang_language_standards
    The status should be success
    The stdout should include 'struo: build swift_package'
  End

  check_native_clang_disabled_warnings() {
    mkdir -p "$WORKSPACE/Sources/Native/include"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.2
import PackageDescription
let package = Package(
    name: "NativeWarnings",
    products: [.library(name: "Native", targets: ["Native"])],
    targets: [.target(name: "Native",
        cSettings: [.treatAllWarnings(as: .error), .disableWarning("macro-redefined")],
        cxxSettings: [.disableWarning("deprecated-declarations")])]
)
SWIFT
    printf 'void c_entry(void);\n' > "$WORKSPACE/Sources/Native/include/Native.h"
    cat > "$WORKSPACE/Sources/Native/C.c" <<'C'
#define VALUE 1
#define VALUE 2
void c_entry(void) {}
C
    cat > "$WORKSPACE/Sources/Native/CXX.cpp" <<'CPP'
[[deprecated]] static int legacy() { return 1; }
int cxx_entry() { return legacy(); }
CPP
    struo build --quiet || return
    cp "$WORKSPACE/Sources/Native/C.c" "$SPEC_ROOT/C.c"
    printf '\n#warning independent C warning\n' >> "$WORKSPACE/Sources/Native/C.c"
    if struo build --quiet > "$SPEC_ROOT/warning.out" 2> "$SPEC_ROOT/warning.err"; then return 1; fi
    grep -q 'C\.c:.*error:.*independent C warning' "$SPEC_ROOT/warning.err" || { cat "$SPEC_ROOT/warning.err" >&2; return 1; }
    cp "$SPEC_ROOT/C.c" "$WORKSPACE/Sources/Native/C.c"
    sed 's/\.disableWarning("macro-redefined")/.disableWarning("macro-redefined"), .unsafeFlags(["-Wmacro-redefined"])/' \
      "$WORKSPACE/Package.swift" > "$SPEC_ROOT/Package.swift"
    cp "$SPEC_ROOT/Package.swift" "$WORKSPACE/Package.swift"
    if struo build --quiet > "$SPEC_ROOT/warning.out" 2> "$SPEC_ROOT/warning.err"; then return 1; fi
    grep -q 'C\.c:.*error: .*macro redefined' "$SPEC_ROOT/warning.err" || { cat "$SPEC_ROOT/warning.err" >&2; return 1; }
    sed 's/"-Wmacro-redefined"/"-Wmacro-redefined", "-Wno-error"/' \
      "$SPEC_ROOT/Package.swift" > "$WORKSPACE/Package.swift"
    struo build --quiet
  }

  It 'disables only the named Clang warnings and preserves flag ordering'
    Skip if 'Swift 6.2 or newer unavailable on this host' swift_package_warning_settings_unavailable
    When call check_native_clang_disabled_warnings
    The status should be success
    The stdout should include 'struo: build swift_package'
  End

  It 'restores every declared artifact and invalidates only changed Swift actions'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable

    When call restore_swift_artifacts_from_cache
    The status should be success
    The path "$WORKSPACE/.struo/out/${catalog}_StruoNativeSwiftPackage_StruoNativeSwiftPackage/StruoNativeSwiftPackage.a" should be file
    The path "$WORKSPACE/.struo/out/${catalog}_StruoNativeSwiftPackage_StruoNativeSwiftPackage/StruoNativeSwiftPackage.abi.json" should be file
  End

  It 'reuses a consumer when a dependency implementation preserves its module'
    Skip if 'Apple Swift toolchain unavailable on this host' swift_package_tools_unavailable

    When call reuse_consumer_when_module_is_unchanged
    The status should be success
  End
End
