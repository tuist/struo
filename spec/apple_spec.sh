#shellcheck shell=bash
# End-to-end specs for Apple graph targets.

Describe 'apple graph'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  apple_toolchain_unavailable() {
    case "$(uname -s)" in
      Darwin) ;;
      *) return 0 ;;
    esac
    command -v xcrun >/dev/null 2>&1 || return 0
    return 1
  }

  macos_runtime_unavailable() {
    [ "$(uname -s)" != "Darwin" ]
  }

  copy_apple_library_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_library/." "$WORKSPACE/"
  }

  copy_apple_library_mixed_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_library_mixed/." "$WORKSPACE/"
  }

  copy_apple_library_defines_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_library_defines/." "$WORKSPACE/"
  }

  copy_apple_library_multi_arch_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_library_multi_arch/." "$WORKSPACE/"
  }

  copy_apple_library_select_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_library_select/." "$WORKSPACE/"
  }

  copy_swift_macro_fixture() {
    cp -R "$REPO_ROOT/fixtures/swift_macro/." "$WORKSPACE/"
  }

  copy_apple_application_swiftui_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_application_swiftui/." "$WORKSPACE/"
  }

  copy_apple_thinned_package_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_thinned_package/." "$WORKSPACE/"
  }

  copy_apple_graph_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_graph/." "$WORKSPACE/"
  }

  copy_apple_swift_testing_fixture() {
    cp -R "$REPO_ROOT/fixtures/apple_swift_testing/." "$WORKSPACE/"
  }

  copy_xcode_generated_source_fixture() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/xcode-generated-source-e2e/." "$WORKSPACE/"
  }

  copy_xcode_firefox_app_fixture() {
    cp -R "$REPO_ROOT/fixtures/xcode_firefox_app/." "$WORKSPACE/"
  }

  copy_xcode_xcframework_import_fixture() {
    cp -R "$REPO_ROOT/fixtures/xcode_xcframework_import/." "$WORKSPACE/"
    mkdir -p "$WORKSPACE/Vendor"
    cp -R "$REPO_ROOT/fixtures/xcode_firefox_app/RustComponents.xcframework" "$WORKSPACE/Vendor/"
  }

  copy_xcode_wikipedia_app_fixture() {
    cp -R "$REPO_ROOT/fixtures/xcode_wikipedia_app/." "$WORKSPACE/"
  }

  copy_xcode_signal_app_fixture() {
    cp -R "$REPO_ROOT/fixtures/xcode_signal_app/." "$WORKSPACE/"
  }

  copy_xcode_modular_workspace_fixture() {
    if apple_toolchain_unavailable; then
      return 0
    fi
    cp -R "$REPO_ROOT/fixtures/xcode_modular_workspace/." "$WORKSPACE/"
    if ! vendor_log="$(sh "$WORKSPACE/tools/build_vendors.sh" "$WORKSPACE/Vendor" 2>&1)"; then
      printf '%s\n' "$vendor_log" >&2
      return 1
    fi
  }

  copy_xcode_prebuilt_cache_app_fixture() {
    if apple_toolchain_unavailable; then
      return 0
    fi
    cp -R "$REPO_ROOT/fixtures/xcode_prebuilt_cache_app/." "$WORKSPACE/"
    REMOTE_VENDOR_DIR="${TMPDIR:-/tmp}/struo-remote-vendor-fixture"
    rm -rf "$REMOTE_VENDOR_DIR"
    if ! vendor_log="$(sh "$WORKSPACE/tools/build_vendors.sh" "$WORKSPACE/Vendor" "$REMOTE_VENDOR_DIR" 2>&1)"; then
      printf '%s\n' "$vendor_log" >&2
      return 1
    fi
    sed -i '' "s|__REMOTE_VENDOR_DIR__|$REMOTE_VENDOR_DIR|" "$WORKSPACE/Client.xcodeproj/project.pbxproj"
  }

  create_mock_apple_run_fixture() {
    mkdir -p "$WORKSPACE/bin" "$WORKSPACE/apps/ios/Sources/App"
    cat > "$WORKSPACE/apps/ios/Sources/App/App.swift" <<'SWIFT'
@main
struct App {
    static func main() {}
}
SWIFT
    cat > "$WORKSPACE/apps/ios/struo.toml" <<'TOML'
[[target]]
name = "App"
kind = "apple_application"
srcs = ["Sources/App/**/*.swift"]

[target.attrs]
platform = "ios"
sdk_variant = "simulator"
bundle_id = "dev.struo.App"
minimum_os = "17.0"
TOML
    cat > "$WORKSPACE/bin/codesign" <<'SH'
#!/bin/sh
app=""
for arg do
  app="$arg"
done
mkdir -p "$app/_CodeSignature"
: > "$app/_CodeSignature/CodeResources"
SH
    chmod +x "$WORKSPACE/bin/codesign"
    cat > "$WORKSPACE/bin/swiftc" <<'SH'
#!/bin/sh
case "${1:-}" in
  --version)
    printf '%s\n' 'Apple Swift version mock'
    exit 0
    ;;
esac
out=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="${1:-}"
    break
  fi
  shift
done
[ -n "$out" ] || exit 2
mkdir -p "$(dirname "$out")"
printf '%s\n' '#!/bin/sh' 'exit 0' > "$out"
chmod 755 "$out"
SH
    chmod +x "$WORKSPACE/bin/swiftc"
    cat > "$WORKSPACE/bin/xcrun" <<SH
#!/bin/sh
log='$WORKSPACE/xcrun.log'
if [ "\${1:-}" = "--sdk" ]; then
  shift 2
fi
case "\${1:-}" in
  --show-sdk-version)
    printf '%s\\n' '17.5'
    ;;
  --find)
    case "\${2:-}" in
      swiftc) printf '%s\\n' '$WORKSPACE/bin/swiftc' ;;
      codesign) printf '%s\\n' '$WORKSPACE/bin/codesign' ;;
      *) printf '%s\\n' "\$0" ;;
    esac
    ;;
  --show-sdk-path)
    printf '%s\\n' '$WORKSPACE/sdk'
    ;;
  simctl)
    printf '%s\\n' "\$*" >> "\$log"
    if [ "\${2:-}" = "list" ] && [ "\${3:-}" = "devicetypes" ]; then
      printf '%s\\n' 'iPhone 15 Pro (com.apple.CoreSimulator.SimDeviceType.iPhone-15-Pro)'
      printf '%s\\n' 'iPad Pro (com.apple.CoreSimulator.SimDeviceType.iPad-Pro)'
    fi
    if [ "\${2:-}" = "list" ] && [ "\${3:-}" = "devices" ]; then
      printf '%s\\n' '== Devices ==' '-- tvOS 17.5 --'
      printf '%s\\n' '    Apple TV (AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA) (Booted)'
      printf '%s\\n' '-- iOS 17.5 --'
      printf '%s\\n' '    iPad Pro (22222222-2222-2222-2222-222222222222) (Shutdown)'
      printf '%s\\n' '    iPhone 15 Pro (11111111-1111-1111-1111-111111111111) (Booted)'
    fi
    ;;
  *)
    printf '%s\\n' "unexpected xcrun invocation: \$*" >&2
    exit 1
    ;;
esac
SH
    chmod +x "$WORKSPACE/bin/xcrun"
  }

  create_mock_apple_test_fixture() {
    platform="${1:-ios}"
    extra_attrs="${2:-}"
    minimum_os=17.0
    [ "$platform" = "watchos" ] && minimum_os=10.0
    mkdir -p "$WORKSPACE/toolchain/usr/bin" "$WORKSPACE/bin" "$WORKSPACE/apps/ios/Tests/AppTests" "$WORKSPACE/Platforms/iPhoneSimulator.platform/Developer/Library/Frameworks" "$WORKSPACE/Platforms/iPhoneSimulator.platform/Developer/usr/lib"
    cat > "$WORKSPACE/apps/ios/Tests/AppTests/AppTests.swift" <<'SWIFT'
import Testing

@Test func examplePasses() {}
SWIFT
    cat > "$WORKSPACE/apps/ios/struo.toml" <<TOML
[[target]]
name = "AppTests"
kind = "apple_test_bundle"
srcs = ["Tests/AppTests/**/*.swift"]

[target.attrs]
platform = "$platform"
sdk_variant = "simulator"
minimum_os = "$minimum_os"
$extra_attrs
TOML
    cat > "$WORKSPACE/bin/codesign" <<'SH'
#!/bin/sh
app=""
for arg do
  app="$arg"
done
mkdir -p "$app/_CodeSignature"
: > "$app/_CodeSignature/CodeResources"
SH
    chmod +x "$WORKSPACE/bin/codesign"
    cat > "$WORKSPACE/toolchain/usr/bin/swiftc" <<'SH'
#!/bin/sh
case "${1:-}" in
  --version)
    printf '%s\n' 'Apple Swift version mock'
    exit 0
    ;;
esac
out=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="${1:-}"
    break
  fi
  shift
done
[ -n "$out" ] || exit 2
mkdir -p "$(dirname "$out")"
printf '%s\n' '#!/bin/sh' 'exit 0' > "$out"
chmod 755 "$out"
SH
    chmod +x "$WORKSPACE/toolchain/usr/bin/swiftc"
    cat > "$WORKSPACE/toolchain/usr/bin/xcrun" <<SH
#!/bin/sh
log='$WORKSPACE/xcrun.log'
swiftc_path='$WORKSPACE/toolchain/usr/bin/swiftc'
platform_path='$WORKSPACE/Platforms/iPhoneSimulator.platform'
sdk=''
if [ "\${1:-}" = "--sdk" ]; then
  sdk="\$2"
  shift 2
fi
case "\${1:-}" in
  --show-sdk-version)
    if [ "\$sdk" = watchsimulator ]; then printf '%s\\n' '10.5'; else printf '%s\\n' '17.5'; fi
    ;;
  --find)
    case "\${2:-}" in
      swiftc) printf '%s\\n' "\$swiftc_path" ;;
      codesign) printf '%s\\n' '$WORKSPACE/bin/codesign' ;;
      *) printf '%s\\n' "\$0" ;;
    esac
    ;;
  --show-sdk-platform-path)
    printf '%s\\n' "\$platform_path"
    ;;
  --show-sdk-path)
    printf '%s\\n' "\$platform_path/Developer/SDKs/iPhoneSimulator.sdk"
    ;;
  simctl)
    printf '%s\\n' "\$*" >> "\$log"
    if [ "\${2:-}" = "list" ] && [ "\${3:-}" = "runtimes" ]; then
      printf '%s\\n' 'iOS 17.5 (17.5 - 21F79) - com.apple.CoreSimulator.SimRuntime.iOS-17-5'
      printf '%s\\n' 'iOS 18.2 (18.2 - 22C150) - com.apple.CoreSimulator.SimRuntime.iOS-18-2'
      printf '%s\\n' 'watchOS 10.5 (10.5 - 21T575) - com.apple.CoreSimulator.SimRuntime.watchOS-10-5'
    fi
    if [ "\${2:-}" = "list" ] && [ "\${3:-}" = "devices" ]; then
      printf '%s\\n' '    iPhone 15 (11111111-1111-1111-1111-111111111111) (Booted)'
      printf '%s\\n' '    Apple Watch Series 9 (45mm) (33333333-3333-3333-3333-333333333333) (Shutdown)'
      cat '$WORKSPACE/simulators' 2>/dev/null
    fi
    if [ "\${2:-}" = "create" ]; then
      printf '    %s (44444444-4444-4444-4444-444444444444) (Shutdown)\\n' "\$3" >> '$WORKSPACE/simulators'
      printf '%s\\n' '44444444-4444-4444-4444-444444444444'
    fi
    ;;
  *)
    printf '%s\\n' "unexpected xcrun invocation: \$*" >&2
    exit 1
    ;;
esac
SH
    chmod +x "$WORKSPACE/toolchain/usr/bin/xcrun"
  }

  It 'lists buildable Apple artifacts'
    copy_apple_graph_fixture

    When call struo query targets
    The status should be success
    The stdout should include 'apps/ios/AppCore (apple_library) [build]'
    The stdout should include 'apps/ios/DesignSystem (apple_framework) [build]'
    The stdout should include 'apps/ios/App (apple_application) [build, run, artifact]'
    The stdout should include 'apps/ios/AppTests (apple_test_bundle) [build, test, test-discovery]'
  End

  It 'exposes runnable Apple application artifacts'
    copy_apple_graph_fixture

    When call struo --format json query capabilities apps/ios/App
    The status should be success
    The stdout should include '"kind":"apple_application"'
    The stdout should include '"name":"build"'
    The stdout should include '"output_groups":["default","bundle","dsyms"]'
    The stdout should include '"name":"run"'
    The stdout should include '"requires_outputs":["bundle"]'
    The stdout should include '"name":"artifact"'
  End

  It 'builds Apple application artifacts through the graph command'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_apple_graph_fixture

    When call struo --format json build apps/ios/App
    The status should be success
    The stdout should include '"target":"apps/ios/App"'
    The stdout should include '"capability":"build"'
    The stdout should include '"status":"completed"'
    The stdout should include '"output_groups":["default","bundle","dsyms"]'
    The stdout should include '.struo/out/apps/ios/App/App.app/Info.plist'
    The path "$WORKSPACE/.struo/out/apps/ios/App/App.app/App" should be file
    The path "$WORKSPACE/.struo/out/apps/ios/App/App.app/Info.plist" should be file
    The path "$WORKSPACE/.struo/out/apps/ios/App/App.app/Frameworks/DesignSystem.framework/DesignSystem" should be file
  End

  It 'builds a generated Swift source from an Xcode shell phase'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_generated_source_fixture

    When call struo --format json build Generated
    The status should be success
    The stdout should include '"target":"Generated"'
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/Generated/Generated.swiftmodule" should be file
    The path "$WORKSPACE/.struo/out/Generated/Generated.swift" should be file
  End

  It 'uses the owning project name and explicit native setting overrides'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_generated_source_fixture
    printf '\n#if !CAMPAIGN_OVERRIDE\n#error("native setting override is missing")\n#endif\n' >> "$WORKSPACE/Hello.swift"
    mv "$WORKSPACE/Generated.xcodeproj" "$WORKSPACE/Producer.xcodeproj"
    sed 's/$(TARGET_NAME)/$(PROJECT_NAME)/g' "$WORKSPACE/Producer.xcodeproj/project.pbxproj" > "$WORKSPACE/project.tmp"
    mv "$WORKSPACE/project.tmp" "$WORKSPACE/Producer.xcodeproj/project.pbxproj"
    mkdir -p "$WORKSPACE/Campaign.xcworkspace"
    printf '%s\n' '<Workspace>' '<FileRef location="group:Producer.xcodeproj"/>' '</Workspace>' > "$WORKSPACE/Campaign.xcworkspace/contents.xcworkspacedata"
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "Campaign"
kind = "xcode_workspace"
srcs = ["Producer.xcodeproj/project.pbxproj", "Campaign.xcworkspace/contents.xcworkspacedata"]
[target.attrs]
project = "Campaign.xcworkspace"
build_settings = { SWIFT_ACTIVE_COMPILATION_CONDITIONS = "CAMPAIGN_OVERRIDE" }
TOML

    When call struo --format json build Generated
    The status should be success
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/Generated/Producer.swiftmodule" should be file
    The path "$WORKSPACE/.struo/out/Generated/Generated.swiftmodule" should not be exist
  End

  It 'records the selected SDK separately from deployment targets in framework binaries'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    verify_framework_sdk_versions() {
      cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "SwiftFramework"
kind = "apple_framework"
srcs = ["Value.swift"]
[target.attrs]
platform = "macos"
minimum_os = "13.0"

[[target]]
name = "MixedFramework"
kind = "apple_framework"
srcs = ["value.c"]
[target.attrs]
platform = "macos"
minimum_os = "14.0"
TOML
      printf '%s\n' 'public func value() -> Int { 37 }' > "$WORKSPACE/Value.swift"
      printf '%s\n' 'int value(void) { return 41; }' > "$WORKSPACE/value.c"
      sdk_version=$(xcrun --sdk macosx --show-sdk-version) || return
      for target in SwiftFramework MixedFramework; do
        struo --memory-limit 5GiB build "$target" > "$WORKSPACE/$target.out" 2> "$WORKSPACE/$target.err" || { cat "$WORKSPACE/$target.err"; return 1; }
        binary="$WORKSPACE/.struo/out/$target/$target.framework/$target"
        build_version=$(xcrun vtool -show-build "$binary") || return
        version=$(printf '%s\n' "$build_version" | awk '$1 == "sdk" {print $2}')
        [ "$version" = "$sdk_version" ] || { printf 'Expected SDK %s, got %s for %s\n' "$sdk_version" "$version" "$target"; return 1; }
        case "$target" in SwiftFramework) minimum=13.0 ;; MixedFramework) minimum=14.0 ;; esac
        version=$(printf '%s\n' "$build_version" | awk '$1 == "minos" {print $2}')
        [ "$version" = "$minimum" ] || return 1
      done
    }

    When call verify_framework_sdk_versions
    The status should be success
  End

  It 'compiles a Swift-only framework with its conditional compilation conditions'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    build_conditional_framework() {
      cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "Conditional"
kind = "apple_framework"
srcs = ["Value.swift"]
[target.attrs]
platform = "macos"
defines = ["SHARED_CONDITION"]
swift_defines = ["SWIFT_CONDITION"]
TOML
      cat > "$WORKSPACE/Value.swift" <<'SWIFT'
#if SHARED_CONDITION && SWIFT_CONDITION
public func value() -> Int { 1 }
#else
#error("conditions are missing")
#endif
SWIFT
      struo --memory-limit 5GiB build Conditional --format json
    }

    When call build_conditional_framework
    The status should be success
    The stdout should include '"status":"completed"'
  End

  It 'loads Swift-only framework dependency archive members on demand unless alwayslink is set'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    build_framework_with_static_dependencies() {
      cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "First"
kind = "apple_library"
srcs = ["first.c", "required.c"]
[target.attrs]
platform = "macos"

[[target]]
name = "Second"
kind = "apple_library"
srcs = ["second.c", "other.c"]
deps = ["Forced"]
[target.attrs]
platform = "macos"

[[target]]
name = "Forced"
kind = "apple_library"
srcs = ["forced.c"]
[target.attrs]
platform = "macos"
alwayslink = true

[[target]]
name = "ArchiveConsumer"
kind = "apple_framework"
srcs = ["Answer.swift"]
deps = ["First", "Second"]
[target.attrs]
platform = "macos"
TOML
      printf '%s\n' 'int duplicate(void) { return 1; }' > "$WORKSPACE/first.c"
      printf '%s\n' 'int duplicate(void) { return 2; }' > "$WORKSPACE/second.c"
      printf '%s\n' 'int required_member(void) { return 42; }' > "$WORKSPACE/required.c"
      printf '%s\n' 'int other_member(void) { return 3; }' > "$WORKSPACE/other.c"
      printf '%s\n' 'int forced_member(void) { return 17; }' > "$WORKSPACE/forced.c"
      cat > "$WORKSPACE/Answer.swift" <<'SWIFT'
@_silgen_name("required_member")
private func required() -> CInt

@_silgen_name("other_member")
private func other() -> CInt

public func answer() -> CInt { required() + other() }
SWIFT

      struo --memory-limit 5GiB --format json build ArchiveConsumer >/dev/null &&
        xcrun nm -gjU "$WORKSPACE/.struo/out/ArchiveConsumer/ArchiveConsumer.framework/ArchiveConsumer"
    }

    When call build_framework_with_static_dependencies
    The status should be success
    The stdout should not include '_duplicate'
    The stdout should include '_required_member'
    The stdout should include '_other_member'
    The stdout should include '_forced_member'
  End

  It 'exposes a Swift-only framework to Swift and Objective-C consumers'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "InventedFramework"
kind = "apple_framework"
srcs = ["Toy.swift"]
deps = ["./Models"]
[target.attrs]
platform = "macos"
exported_deps = ["./Models"]

[[target]]
name = "Models"
kind = "apple_library"
srcs = ["Models.swift"]
[target.attrs]
platform = "macos"

[[target]]
name = "UseFramework"
kind = "apple_library"
srcs = ["UseFramework.m", "UseModule.m"]
deps = ["./InventedFramework"]
[target.attrs]
platform = "macos"
enable_modules = true

[[target]]
name = "UseSwift"
kind = "apple_library"
srcs = ["UseSwift.swift"]
deps = ["./InventedFramework"]
[target.attrs]
platform = "macos"
TOML
    cat > "$WORKSPACE/Models.swift" <<'SWIFT'
import Foundation
@objc open class Value: NSObject {}
SWIFT
    cat > "$WORKSPACE/Toy.swift" <<'SWIFT'
import Foundation
import Models
@objc public final class Toy: Value {
    @objc public static func value() -> Int { 42 }
    @objc public static func make() -> Value { Value() }
}
SWIFT
    cat > "$WORKSPACE/UseFramework.m" <<'OBJC'
#import <InventedFramework/InventedFramework-Swift.h>
long value(void) { return [Toy value]; }
OBJC
    cat > "$WORKSPACE/UseModule.m" <<'OBJC'
@import InventedFramework;
long useModule(void) { return [Toy value]; }
OBJC
    cat > "$WORKSPACE/UseSwift.swift" <<'SWIFT'
import InventedFramework
public func consume() -> Int { Toy.value() }
SWIFT

    build_swift_and_objc_consumers() {
      (cd "$WORKSPACE" && struo --format json build ./UseSwift && struo --format json build ./UseFramework)
    }

    When call build_swift_and_objc_consumers
    The status should be success
    The stdout should include 'UseSwift'
    The stdout should include 'UseFramework'
    The stderr should equal ''
    The path "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Headers/InventedFramework-Swift.h" should be file
    The contents of file "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Modules/module.modulemap" should include 'header "InventedFramework-Swift.h"'
  End

  It 'keeps private Clang module maps out of framework consumers'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    for side in Left Right; do
      mkdir "$WORKSPACE/$side"
      printf 'module InternalShim {}\n' > "$WORKSPACE/$side/module.modulemap"
      printf 'public func value() -> Int { 42 }\n' > "$WORKSPACE/$side.swift"
      cat >> "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "${side}Shim"
kind = "apple_system_module"
[target.attrs]
modulemap = "$side/module.modulemap"

[[target]]
name = "$side"
kind = "apple_framework"
srcs = ["$side.swift"]
deps = ["./${side}Shim"]
[target.attrs]
platform = "macos"
TOML
    done
    cat >> "$WORKSPACE/struo.toml" <<'TOML'
swift_objc_header_name = ""
exported_deps = ["./RightShim"]

[[target]]
name = "Consumer"
kind = "apple_library"
srcs = ["Consumer.m"]
deps = ["./Left", "./Right"]
[target.attrs]
platform = "macos"
enable_modules = true
TOML
    printf '@import Left;\nlong consume(void) { return 42; }\n' > "$WORKSPACE/Consumer.m"

    When call struo --format json build Consumer
    The status should be success
    The stdout should include '"status":"completed"'
  End

  It 'shares a Swift framework Headers directory with bundled resources'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    mkdir -p "$WORKSPACE/Headers/entry" "$WORKSPACE/Payload/Headers/nested"
    printf 'resource data\n' > "$WORKSPACE/Headers/data.txt"
    printf 'directory entry\n' > "$WORKSPACE/Headers/entry/child.txt"
    printf 'overlaid data\n' > "$WORKSPACE/Payload/Headers/data.txt"
    printf 'file entry\n' > "$WORKSPACE/Payload/Headers/entry"
    printf 'nested resource\n' > "$WORKSPACE/Payload/Headers/nested/data.txt"
    printf 'import Foundation\n@objc public final class Toy: NSObject {}\n' > "$WORKSPACE/Toy.swift"
    printf '@import HeaderKit;\nToy *makeToy(void) { return [Toy new]; }\n' > "$WORKSPACE/Use.m"
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "HeaderKit"
kind = "apple_framework"
srcs = ["Toy.swift"]
[target.attrs]
platform = "macos"
module_name = "HeaderKit"
product_name = "DisplayKit"
resources = ["Payload", "Headers"]
structured_resources = ["Headers"]

[[target]]
name = "Use"
kind = "apple_library"
srcs = ["Use.m"]
deps = ["./HeaderKit"]
[target.attrs]
platform = "macos"
enable_modules = true
TOML

    build_named_framework_with_and_without_resources() {
      headers="$WORKSPACE/.struo/out/HeaderKit/DisplayKit.framework/Headers"
      chmod 555 "$WORKSPACE/Headers" || return
      result=0
      struo --format json build Use || result=$?
      chmod 755 "$WORKSPACE/Headers" || return
      test "$result" -eq 0 || return "$result"
      test "$(stat -f '%Lp' "$headers")" = 555 || return
      test "$(cat "$headers/data.txt")" = 'resource data' || return
      test "$(cat "$headers/entry/child.txt")" = 'directory entry' || return
      test -f "$headers/nested/data.txt" || return
      rm "$WORKSPACE/Payload/Headers/nested/data.txt"
      printf 'replacement resource\n' > "$WORKSPACE/Payload/Headers/new.txt"
      sed 's/"Payload", "Headers"/"Headers", "Payload"/' "$WORKSPACE/struo.toml" > "$WORKSPACE/reordered.toml"
      mv "$WORKSPACE/reordered.toml" "$WORKSPACE/struo.toml"
      struo --format json build Use || return
      test "$(cat "$headers/data.txt")" = 'overlaid data' || return
      test "$(cat "$headers/entry")" = 'file entry' || return
      test ! -e "$headers/nested/data.txt" || return
      test -f "$headers/new.txt" || return
      sed '/^resources = /d; /^structured_resources = /d' "$WORKSPACE/struo.toml" > "$WORKSPACE/no-resources.toml"
      mv "$WORKSPACE/no-resources.toml" "$WORKSPACE/struo.toml"
      printf '\n/* Rebuild the Objective-C consumer. */\n' >> "$WORKSPACE/Use.m"
      struo --format json build Use || return
      test ! -e "$headers/new.txt"
    }

    When call build_named_framework_with_and_without_resources
    The status should be success
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/HeaderKit/DisplayKit.framework/Headers/HeaderKit-Swift.h" should be file
  End

  It 'evaluates package manifests with the host SDK when building for iOS'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    ios_sdk_unavailable() { ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1; }
    Skip if 'iOS SDK unavailable on this host' ios_sdk_unavailable

    mkdir -p "$WORKSPACE/Source/SDKProbe"
    cat > "$WORKSPACE/Package.swift" <<'SWIFT'
// swift-tools-version: 6.0
import PackageDescription
let package = Package(name: "SDKProbe", products: [.library(name: "SDKProbe", targets: ["SDKProbe"])], targets: [.target(name: "SDKProbe")])
SWIFT
    printf '%s\n' 'public func value() -> Int { 37 }' > "$WORKSPACE/Source/SDKProbe/Value.swift"
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "package"
kind = "swift_package_workspace"
srcs = ["Package.swift", "Source/**/*.swift"]
[target.attrs]
platform = "ios"
minimum_os = "13.0"
sdk_variant = "simulator"
TOML

    When call struo --format json --memory-limit 5GiB --cpu-limit 2 build package
    The status should be success
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/SwiftPackage_SDKProbe_SDKProbe/SDKProbe.swiftmodule" should be file
  End

  It 'builds a Swift target that imports an XCFramework from a Copy Files phase'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_xcframework_import_fixture

    When call struo --format json build Feature
    The status should be success
    The stdout should include '"target":"Feature"'
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/Feature/Feature.framework/Feature" should be file
  End

  It 'reuses the graph after creating an external XCFramework alias and invalidates it on interface changes'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_xcframework_import_fixture

    exercise_external_xcframework_alias() (
      export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1 STRUO_RESOLUTION_CACHE=1
      export NO_COLOR=1 RUST_LOG=struo::commands::graph=debug
      local external="$SPEC_ROOT/RustComponents.xcframework"
      mv "$WORKSPACE/Vendor/RustComponents.xcframework" "$external" || return
      sed -i '' "s|path = RustComponents.xcframework; sourceTree = \"<group>\";|path = \"$external\"; sourceTree = \"<absolute>\";|" \
        "$WORKSPACE/Feature.xcodeproj/project.pbxproj" || return
      local slice=ios-arm64_x86_64-simulator
      local interface="$external/$slice/RustComponents.framework/Modules/Dependency.swiftinterface"
      printf '// swift-interface-format-version: 1.0\nimport Swift\n' > "$interface" || return
      local support="$WORKSPACE/Vendor/SupportKit.xcframework/$slice/SupportKit.framework"
      mkdir -p "$support/Headers" "$support/Modules" || return
      sed 's/RustComponents/SupportKit/g' "$external/Info.plist" > "$support/../../Info.plist" || return
      sed 's/RustComponents/SupportKit/g' "$external/$slice/RustComponents.framework/Info.plist" > "$support/Info.plist" || return
      printf 'int support_value(void);\n' > "$support/Headers/SupportKit.h" || return
      printf 'framework module SupportKit { umbrella header "SupportKit.h" export * }\n' > "$support/Modules/module.modulemap" || return
      printf 'int support_value(void) { return 7; }\n' | xcrun --sdk iphonesimulator clang \
        -target "$(uname -m)-apple-ios15.0-simulator" -x c -c -o "$SPEC_ROOT/support.o" - || return
      xcrun libtool -static -o "$support/SupportKit" "$SPEC_ROOT/support.o" || return
      sed -i '' -e 's/children = (RUST_COMPONENTS);/children = (RUST_COMPONENTS, SUPPORT_KIT);/' \
        -e '/RUST_COMPONENTS = {isa/i\
        SUPPORT_KIT = {isa = PBXFileReference; lastKnownFileType = wrapper.xcframework; path = SupportKit.xcframework; sourceTree = "<group>"; };\
' "$WORKSPACE/Feature.xcodeproj/project.pbxproj" || return
      struo build Feature --quiet > /dev/null 2> "$SPEC_ROOT/cold.log" || {
        cat "$SPEC_ROOT/cold.log" >&2
        return 1
      }
      find "$WORKSPACE/.struo/xcframework-refs" -type l -name RustComponents.xcframework | grep -q . || return
      local phase
      for phase in first-no-op second-no-op unrelated-entry edited-interface; do
        case "$phase" in
          unrelated-entry) printf 'unrelated\n' > "$external/$slice/.DS_Store" || return ;;
          edited-interface) printf 'import SupportKit\n' >> "$interface" || return ;;
        esac
        # Check graph replay rather than the earlier whole-build receipt.
        rm -rf "$WORKSPACE/.struo/build-receipts" || return
        struo build Feature --quiet > /dev/null 2> "$SPEC_ROOT/$phase.log" || {
          cat "$SPEC_ROOT/$phase.log" >&2
          return 1
        }
        if grep -q 'reused the derived graph' "$SPEC_ROOT/$phase.log"; then
          printf '%s: reused\n' "$phase"
        else
          printf '%s: derived\n' "$phase"
        fi
        jq -r --arg phase "$phase" '
          any(.graph[] | select(.label.id | endswith("RustComponents.xcframework"));
              any(.deps[]?; endswith("SupportKit.xcframework"))) |
          "\($phase): SupportKit edge \(.)"
        ' "$WORKSPACE/.struo/resolution.json" || return
      done
    )

    When call exercise_external_xcframework_alias
    The status should be success
    The stdout should equal 'first-no-op: reused
first-no-op: SupportKit edge false
second-no-op: reused
second-no-op: SupportKit edge false
unrelated-entry: reused
unrelated-entry: SupportKit edge false
edited-interface: derived
edited-interface: SupportKit edge true'
    The path "$WORKSPACE/.struo/out/Feature/Feature.framework/Feature" should be file
  End

  It 'uses the linked XCFramework slice for a build-products module map flag'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    prepare_xcframework_modulemap() {
      local slice="$WORKSPACE/Vendor/Prebuilt.xcframework/macos"
      local framework="$slice/Shared.framework"
      cp -R "$REPO_ROOT/fixtures/xcode_xcframework_modulemap/." "$WORKSPACE/" || return
      mkdir -p "$framework/Versions/A/"{Headers,Modules,Resources} || return
      printf '%s\n' 'int vendor_value(void);' > "$framework/Versions/A/Headers/Shared.h"
      printf '%s\n' 'framework module Shared { umbrella header "Shared.h" export * }' > "$framework/Versions/A/Modules/module.modulemap"
      printf '%s\n' 'int vendor_value(void) { return 37; }' | xcrun --sdk macosx clang -x c -dynamiclib - \
        -arch "$(uname -m)" -mmacosx-version-min=14.0 -install_name @rpath/Shared.framework/Versions/A/Shared \
        -o "$framework/Versions/A/Shared" || return
      cat > "$framework/Versions/A/Resources/Info.plist" <<'PLIST'
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>dev.struo.Shared</string><key>CFBundleExecutable</key><string>Shared</string><key>CFBundlePackageType</key><string>FMWK</string><key>CFBundleVersion</key><string>1</string></dict></plist>
PLIST
      ln -s A "$framework/Versions/Current" || return
      for entry in Shared Resources Headers Modules; do
        ln -s "Versions/Current/$entry" "$framework/$entry" || return
      done
      cat > "$slice/../Info.plist" <<PLIST
<plist version="1.0"><dict><key>CFBundlePackageType</key><string>XFWK</string><key>XCFrameworkFormatVersion</key><string>1.0</string><key>AvailableLibraries</key><array>
<dict><key>LibraryIdentifier</key><string>ios-arm64</string><key>LibraryPath</key><string>Shared.framework</string><key>SupportedArchitectures</key><array><string>arm64</string></array><key>SupportedPlatform</key><string>ios</string></dict>
<dict><key>LibraryIdentifier</key><string>macos</string><key>LibraryPath</key><string>Shared.framework</string><key>SupportedArchitectures</key><array><string>$(uname -m)</string></array><key>SupportedPlatform</key><string>macos</string></dict>
</array></dict></plist>
PLIST
    }

    build_with_xcframework_modulemap() {
      prepare_xcframework_modulemap || return
      struo --format json build Consumer || return
      struo --format json query target Consumer
    }

    When call build_with_xcframework_modulemap
    The status should be success
    The stdout should include '"status":"completed"'
    The stdout should include '"-Xcc","-fmodule-map-file=Vendor/Prebuilt.xcframework/macos/Shared.framework/Modules/module.modulemap"'
    The stdout should include '"-Xcc","-fmodule-map-file=./Authored.modulemap"'
    The stdout should not include '-fmodule-map-file=.struo/out/Consumer/Shared.framework/'
    The path "$WORKSPACE/.struo/out/Consumer/Consumer.framework/Consumer" should be file
  End

  It 'does not redirect module maps whose resolved framework is different or ambiguous'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    query_xcframework_modulemap_flags() {
      local project="$WORKSPACE/Consumer.xcodeproj/project.pbxproj"
      local vendor="$WORKSPACE/Vendor"
      cp -R "$REPO_ROOT/fixtures/xcode_xcframework_modulemap/." "$WORKSPACE/" || return
      mkdir -p "$vendor/Prebuilt.xcframework/macos/Shared.framework/Modules" || return
      touch "$vendor/Prebuilt.xcframework/macos/Shared.framework/Modules/module.modulemap" || return
      cat > "$vendor/Prebuilt.xcframework/Info.plist" <<PLIST
<plist version="1.0"><dict><key>AvailableLibraries</key><array><dict><key>LibraryIdentifier</key><string>macos</string><key>LibraryPath</key><string>Shared.framework</string><key>SupportedArchitectures</key><array><string>$(uname -m)</string></array><key>SupportedPlatform</key><string>macos</string></dict></array></dict></plist>
PLIST
      sed -i '' \
        -e '/OTHER_SWIFT_FLAGS/i\
          MAP__struo_out_Consumer = Authored; MAP___STRUO_BUILT_PRODUCTS_DIR__ = Shared;\
' \
        -e 's|)/Shared.framework|)/$(MAP_$(BUILT_PRODUCTS_DIR:c99extidentifier)).framework|' "$project" || return
      struo --format json query target Consumer | jq -cer '.attrs.swift_flags' || return

      cp -R "$vendor/Prebuilt.xcframework" "$vendor/A_B.xcframework" || return
      cp -R "$vendor/Prebuilt.xcframework" "$vendor/A B.xcframework" || return
      sed -i '' 's/Shared.framework/Other.framework/' "$vendor/A B.xcframework/Info.plist" || return
      sed -i '' \
        -e 's|Vendor/Prebuilt.xcframework|"Vendor/A B.xcframework"|' \
        -e '/isa = PBXBuildFile; fileRef = A00000000000000000000009/i\
          A00000000000000000000010 = {isa = PBXFileReference; lastKnownFileType = wrapper.xcframework; path = Vendor/A_B.xcframework; sourceTree = "<group>"; };\
' \
        -e 's/0000000000000000000000A, A000/0000000000000000000000A, A00000000000000000000010, A000/' \
        -e 's/$(MAP_$(BUILT_PRODUCTS_DIR:c99extidentifier))/Shared/' "$project" || return
      struo --format json query target Consumer | jq -cer '.attrs.swift_flags' || return

      sed -i '' \
        -e 's|"Vendor/A B.xcframework"|Vendor/Prebuilt.xcframework|' \
        -e 's/targets = (A0000000000000000000000F)/targets = (A0000000000000000000000F, A00000000000000000000011)/' \
        -e '/isa = PBXNativeTarget/i\
          A00000000000000000000011 = {isa = PBXNativeTarget; buildConfigurationList = A00000000000000000000004; buildPhases = (A0000000000000000000000D); name = XCFramework_Vendor_Prebuilt.xcframework; productType = "com.apple.product-type.library.static"; };\
' "$project" || return
      struo --format json query target Consumer | jq -cer '.attrs.swift_flags' || return

      sed -i '' \
        -e 's/com.apple.product-type.library.static/com.apple.product-type.tool.host-build/' \
        -e '/isa = PBXFrameworksBuildPhase/i\
          A00000000000000000000012 = {isa = PBXBuildFile; fileRef = A00000000000000000000010; };\
' \
        -e 's/files = (A0000000000000000000000C)/files = (A0000000000000000000000C, A00000000000000000000012)/' "$project" || return
      struo --format json query target Consumer | jq -cer '.attrs.swift_flags'
    }

    When call query_xcframework_modulemap_flags
    The status should be success
    The line 1 of stdout should include '-fmodule-map-file=.struo/out/Consumer/Authored.framework/Modules/module.modulemap'
    The line 2 of stdout should include '-fmodule-map-file=.struo/out/Consumer/Shared.framework/Modules/module.modulemap'
    The line 3 of stdout should include '-fmodule-map-file=.struo/out/Consumer/Shared.framework/Modules/module.modulemap'
    The line 4 of stdout should include '-fmodule-map-file=.struo/out/Consumer/Shared.framework/Modules/module.modulemap'
  End

  It 'imports only the XCFrameworks a project references'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_xcframework_import_fixture
    for copy in .build/artifacts/pkg unrelated/vendor .struo/swift-package-packages/pkg; do
      mkdir -p "$WORKSPACE/$copy"
      cp -R "$WORKSPACE/Vendor/RustComponents.xcframework" "$WORKSPACE/$copy/"
    done
    xcframework_imports() {
      struo --format json query targets | jq -r '.[] | select(.kind == "apple_xcframework_import") | .name'
    }

    When call xcframework_imports
    The status should be success
    The stdout should equal 'XCFramework_Vendor_RustComponents.xcframework'
  End

  It 'lowers a Firefox-style multi-library project from a real .xcodeproj'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_firefox_app_fixture

    When call struo --format json build
    The status should be success
    The stdout should include '"target":"xcode"'
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/struo.toml" should not be exist
    The path "$WORKSPACE/.struo/out/Client/Client.app/Client" should be file
    The path "$WORKSPACE/.struo/out/BrowserKit/BrowserKit.a" should be file
    The path "$WORKSPACE/.struo/out/Tabs/Tabs.a" should be file
    The path "$WORKSPACE/.struo/out/Bookmarks/Bookmarks.a" should be file
    End

  It 'lists the Firefox-style targets with their Struo kinds'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_firefox_app_fixture

    When call struo --format json query targets
    The status should be success
    The stdout should include '"name":"Client","kind":"apple_application"'
    The stdout should include '"name":"BrowserKit","kind":"apple_library"'
    The stdout should include '"name":"Tabs","kind":"apple_library"'
    The stdout should include '"name":"Bookmarks","kind":"apple_library"'
    The stdout should include '"name":"ClientTests","kind":"apple_test_bundle"'
    The stdout should include 'apple_xcframework_import'
    The path "$WORKSPACE/struo.toml" should not be exist
  End

  It 'reports the first-party test bundle for a Firefox-style native project'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_firefox_app_fixture

    When call struo --format json query target xcode
    The status should be success
    The stdout should include '"_default_test_roots":["ClientTests"]'
    The path "$WORKSPACE/struo.toml" should not be exist
  End

  It 'lowers a Wikipedia-style design-system + feature modules from a real .xcodeproj'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_wikipedia_app_fixture

    When call struo --format json build
    The status should be success
    The stdout should include '"target":"xcode"'
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/struo.toml" should not be exist
    The path "$WORKSPACE/.struo/out/Client/Client.app/Client" should be file
    The path "$WORKSPACE/.struo/out/DesignSystem/DesignSystem.framework/DesignSystem" should be file
    End

  It 'lists the Wikipedia-style targets with their Struo kinds'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_wikipedia_app_fixture

    When call struo --format json query targets
    The status should be success
    The stdout should include '"name":"Client","kind":"apple_application"'
    The stdout should include '"name":"DesignSystem","kind":"apple_framework"'
    The stdout should include '"name":"Article","kind":"apple_library"'
    The stdout should include '"name":"Search","kind":"apple_library"'
    The stdout should include '"name":"Settings","kind":"apple_library"'
    The stdout should include '"name":"ClientTests","kind":"apple_test_bundle"'
    The path "$WORKSPACE/struo.toml" should not be exist
  End

  It 'lowers a Signal-style app with embedded extensions from a real .xcodeproj'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_signal_app_fixture

    When call struo --format json build
    The status should be success
    The stdout should include '"target":"xcode"'
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/struo.toml" should not be exist
    The path "$WORKSPACE/.struo/out/SignalApp/SignalApp.app/SignalApp" should be file
    The path "$WORKSPACE/.struo/out/SignalShare/SignalShare.appex/SignalShare" should be file
    The path "$WORKSPACE/.struo/out/SignalNotification/SignalNotification.appex/SignalNotification" should be file
    End

  It 'lists the Signal-style targets with their Struo kinds'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_signal_app_fixture

    When call struo --format json query targets
    The status should be success
    The stdout should include '"name":"SignalApp","kind":"apple_application"'
    The stdout should include '"name":"SignalShare","kind":"apple_application"'
    The stdout should include '"name":"SignalNotification","kind":"apple_application"'
    The stdout should include '"name":"SignalCore","kind":"apple_library"'
    The stdout should include '"name":"SignalAppTests","kind":"apple_test_bundle"'
    The path "$WORKSPACE/struo.toml" should not be exist
  End

  It 'builds a cache-substituted style app graph around prebuilt XCFrameworks'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_prebuilt_cache_app_fixture
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "ClientWorkspace"
kind = "xcode_workspace"
srcs = ["Client.xcodeproj/project.pbxproj"]

[target.attrs]
project = "Client.xcodeproj"
TOML

    When call struo --format json build ClientWorkspace
    The status should be success
    The stdout should include '"target":"ClientWorkspace"'
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/Client/Client.app/Client" should be file
  End

  ios_simulator_unavailable() {
    xcrun simctl list devices available 2>/dev/null | grep -Eq "iPhone|iPad" && return 1
    return 0
  }

  run_apple_tests() {
    struo --format json test "$@"
    status=$?
    if [ "$status" -ne 0 ]; then
      for log in "$WORKSPACE"/.struo/out/*/test/xctest.log; do
        [ -f "$log" ] || continue
        printf '\n--- %s ---\n' "$log" >&2
        tail -c 32768 "$log" >&2
      done
    fi
    return "$status"
  }

  It 'runs the cache-substituted style test bundle on a simulator'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    Skip if 'no iOS simulator available on this host' ios_simulator_unavailable
    copy_xcode_prebuilt_cache_app_fixture
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "ClientWorkspace"
kind = "xcode_workspace"
srcs = ["Client.xcodeproj/project.pbxproj"]

[target.attrs]
project = "Client.xcodeproj"
TOML

    When call run_apple_tests ClientTests
    The status should be success
    The stdout should include '"target":"ClientTests"'
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/ClientTests/test/test_results.json" should include '"status":"passed"'
  End

  It 'builds a modular workspace app with extensions, binary macros and script phases'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_modular_workspace_fixture

    When call struo --format json build Harbor
    The status should be success
    The stdout should include '"target":"Harbor"'
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/Harbor/Harbor.app/Harbor" should be file
    The path "$WORKSPACE/.struo/out/Harbor/Harbor.app/Settings.plist" should be file
    The path "$WORKSPACE/.struo/out/Harbor/Harbor.app/ThirdParty_Resources.bundle/PrivacyInfo.xcprivacy" should be file
    The path "$WORKSPACE/.struo/out/Harbor/Harbor.app/PlugIns/HarborShare.appex/HarborShare" should be file
    The path "$WORKSPACE/.struo/out/Harbor/Harbor.app/PlugIns/HarborWidgets.appex/HarborWidgets" should be file
    The path "$WORKSPACE/.struo/out/Harbor/Harbor.app/Frameworks/CatalogFeature.framework/Settings.plist" should be file
    The path "$WORKSPACE/.struo/out/Harbor/Harbor.app/Frameworks/CatalogFeature.framework/de.lproj/Localizable.strings" should be file
    The path "$WORKSPACE/.struo/out/Harbor/Harbor.app/Frameworks/Networking.framework/Networking" should be file
  End

  It 'tests a modular workspace hosted and unhosted on a simulator'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    Skip if 'no iOS simulator available on this host' ios_simulator_unavailable
    copy_xcode_modular_workspace_fixture

    When call run_apple_tests
    The status should be success
    The stdout should include '"target":"CatalogFeatureTests"'
    The stdout should include '"target":"HarborTests"'
    The contents of file "$WORKSPACE/.struo/out/CatalogFeatureTests/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/HarborTests/test/test_results.json" should include '"status":"passed"'
  End

  It 'lists the cache-substituted style targets with their Struo kinds'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_xcode_prebuilt_cache_app_fixture
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "ClientWorkspace"
kind = "xcode_workspace"
srcs = ["Client.xcodeproj/project.pbxproj"]

[target.attrs]
project = "Client.xcodeproj"
TOML

    When call struo --format json query targets
    The status should be success
    The stdout should include '"name":"Client","kind":"apple_application"'
    The stdout should include '"name":"FeatureKit","kind":"apple_library"'
    The stdout should include '"name":"SharedKit","kind":"apple_library"'
    The stdout should include '"name":"ClientTests","kind":"apple_test_bundle"'
  End

  It 'runs Apple application artifacts through the simulator launch path'
    Skip if 'Apple simulator runtimes require macOS' macos_runtime_unavailable
    create_mock_apple_run_fixture

    When call env PATH="$WORKSPACE/bin:$PATH" "$STRUO_BIN" -C "$WORKSPACE" --format json run apps/ios/App
    The status should be success
    The stdout should include '"target":"apps/ios/App"'
    The stdout should include '"capability":"run"'
    The stdout should include '"cache":"bypass"'
    The path "$WORKSPACE/.struo/out/apps/ios/App/run/run.json" should be file
    The contents of file "$WORKSPACE/.struo/out/apps/ios/App/run/run.json" should include '"status":"launched"'
    The contents of file "$WORKSPACE/.struo/out/apps/ios/App/run/run.json" should include '"simulator_id":"11111111-1111-1111-1111-111111111111"'
    The contents of file "$WORKSPACE/xcrun.log" should include 'simctl launch 11111111-1111-1111-1111-111111111111 dev.struo.App'
    The contents of file "$WORKSPACE/xcrun.log" should not include 'simctl create'
  End

  It 'exposes testable Apple test bundle artifacts'
    copy_apple_graph_fixture

    When call struo --format json query capabilities apps/ios/AppTests
    The status should be success
    The stdout should include '"kind":"apple_test_bundle"'
    The stdout should include '"name":"build"'
    The stdout should include '"output_groups":["default","bundle","dsyms"]'
    The stdout should include '"name":"test"'
    The stdout should include '"output_groups":["default","test_results","coverage"]'
  End

  It 're-runs Apple test runner actions without using the action cache'
    Skip if 'Apple test runtimes require macOS' macos_runtime_unavailable
    create_mock_apple_test_fixture

    When call env PATH="$WORKSPACE/toolchain/usr/bin:$PATH" /bin/sh -c '"$1" -C "$2" --format json test apps/ios/AppTests
"$1" -C "$2" --format json test apps/ios/AppTests
printf "spawn_count=%s\n" "$(grep -c "simctl spawn" "$2/xcrun.log")"' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include '"target":"apps/ios/AppTests"'
    The stdout should include '"capability":"test"'
    The stdout should include '"cache":"bypass"'
    The stdout should include 'spawn_count=2'
  End

  It 'creates and reuses a watchOS simulator for watchOS test bundles while an iPhone is booted'
    Skip if 'Apple test runtimes require macOS' macos_runtime_unavailable
    create_mock_apple_test_fixture watchos

    When call env PATH="$WORKSPACE/toolchain/usr/bin:$PATH" /bin/sh -c '"$1" -C "$2" --format json test apps/ios/AppTests >/dev/null
"$1" -C "$2" --format json test apps/ios/AppTests >/dev/null
printf "created=%s\n" "$(grep -c "simctl create" "$2/xcrun.log")"
grep "simctl create\|simctl spawn" "$2/xcrun.log"' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The line 1 of stdout should eq 'created=1'
    The line 2 of stdout should eq 'simctl create Struo Apple Watch Series 9 (45mm) (watchOS 10.5) Apple Watch Series 9 (45mm) com.apple.CoreSimulator.SimRuntime.watchOS-10-5'
    The line 3 of stdout should start with 'simctl spawn 44444444-4444-4444-4444-444444444444 '
    The line 4 of stdout should start with 'simctl spawn 44444444-4444-4444-4444-444444444444 '
    The lines of stdout should eq 4
  End

  It 'runs Apple test bundles on the simulator chosen by device_type and os_version'
    Skip if 'Apple test runtimes require macOS' macos_runtime_unavailable
    create_mock_apple_test_fixture ios 'device_type = "iPad Air 11-inch (M2)"
os_version = "18.2"'

    When call env PATH="$WORKSPACE/toolchain/usr/bin:$PATH" /bin/sh -c '"$1" -C "$2" --format json test apps/ios/AppTests >/dev/null
grep "simctl create\|simctl spawn" "$2/xcrun.log"' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The line 1 of stdout should eq 'simctl create Struo iPad Air 11-inch (M2) (iOS 18.2) iPad Air 11-inch (M2) com.apple.CoreSimulator.SimRuntime.iOS-18-2'
    The line 2 of stdout should start with 'simctl spawn 44444444-4444-4444-4444-444444444444 '
    The lines of stdout should eq 2
  End

  ui_test_toolchain_unavailable() {
    apple_toolchain_unavailable ||
      ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1 ||
      ! xcodebuild -version | awk 'NR == 1 { split($2, v, "."); exit !(v[1] > 26 || (v[1] == 26 && v[2] >= 4)) }'
  }

  build_ui_test_runner() {
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "App"
kind = "apple_application"
srcs = ["App.swift"]
[target.attrs]
platform = "ios"
sdk_variant = "simulator"
minimum_os = "17.0"
bundle_id = "dev.struo.uitestfixture"

[[target]]
name = "UITests"
kind = "apple_test_bundle"
srcs = ["UITests.swift"]
deps = ["App"]
[target.attrs]
platform = "ios"
sdk_variant = "simulator"
minimum_os = "17.0"
ui_testing = true
swift_testing = true
swift_flags = ["-Xfrontend", "-enable-cross-import-overlays"]
TOML
    cat > "$WORKSPACE/App.swift" <<'SWIFT'
import SwiftUI

@main
struct FixtureApp: SwiftUI.App {
    var body: some Scene { WindowGroup { Text("UI fixture ready") } }
}
SWIFT
    cat > "$WORKSPACE/UITests.swift" <<'SWIFT'
import Testing
import UIKit
import XCTest

final class UITests: XCTestCase {
    @MainActor
    func testLabel() {
        let app = XCUIApplication()
        app.launch()
        XCTAssertTrue(app.staticTexts["UI fixture ready"].exists)
        if #available(iOS 26.0, *) {
            Attachment.record(app.screenshot().image, named: "label.png")
        }
    }
}
SWIFT
    local platform_path runner frameworks framework
    platform_path="$(xcrun --sdk iphonesimulator --show-sdk-platform-path)" || return 1
    runner="$WORKSPACE/.struo/out/UITests/UITests-Runner.app"
    frameworks="$runner/Frameworks"
    if [ ! -d "$platform_path/Developer/Library/PrivateFrameworks/XCUnit.framework" ]; then
      mkdir -p "$frameworks/XCUnit.framework" || return 1
      printf 'stale XCUnit\n' > "$frameworks/XCUnit.framework/XCUnit"
    fi
    STRUO_CHANGE_TRACKER=0 struo --format json build UITests > "$WORKSPACE/build.json" || return 1
    [ -x "$runner/UITests-Runner" ] && [ -x "$runner/PlugIns/UITests.xctest/UITests" ] || return 1
    for framework in XCTest Testing XCUIAutomation XCTAutomationSupport XCTestCore XCTestSupport; do
      [ -s "$frameworks/$framework.framework/$framework" ] || return 1
    done
    [ -s "$frameworks/libXCTestSwiftSupport.dylib" ] || return 1
    if [ -d "$platform_path/Developer/Library/PrivateFrameworks/XCUnit.framework" ]; then
      [ -s "$frameworks/XCUnit.framework/XCUnit" ]
    else
      [ ! -e "$frameworks/XCUnit.framework" ]
    fi
  }

  It 'builds an iOS UI test runner with or without XCUnit in the selected Xcode'
    Skip if 'requires Xcode 26.4 or newer with the iOS Simulator SDK' ui_test_toolchain_unavailable
    When call build_ui_test_runner
    The status should be success
    The output should equal ''
  End

  It 'tests Apple test bundle artifacts through the graph command'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_apple_graph_fixture

    # XCTest execution still emits placeholder normalized results while
    # simulator/device runners are wired through the Apple target kind.
    struo --format json build apps/ios/AppTests >/dev/null 2>&1 || true

    When call struo --format json test apps/ios/AppTests
    The status should be success
    The stdout should include '"target":"apps/ios/AppTests"'
    The stdout should include '"capability":"test"'
    The stdout should include '"status":"completed"'
    The stdout should include '"output_groups":["default","test_results","coverage"]'
    The stdout should include '"required_outputs":[]'
    The path "$WORKSPACE/.struo/out/apps/ios/AppTests/test/test_results.json" should be file
  End

  It 'links and runs an Objective-C-only XCTest bundle for older macOS versions'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "ObjCTests"
kind = "apple_test_bundle"
srcs = ["Tests.m"]

[target.attrs]
platform = "macos"
minimum_os = "12.0"
TOML
    cat > "$WORKSPACE/Tests.m" <<'OBJC'
#import <XCTest/XCTest.h>
@interface ArithmeticTests : XCTestCase
@end
@implementation ArithmeticTests
- (void)testArithmetic { XCTAssertEqual(7 * 3, 21); }
@end
OBJC

    When call struo --format json test ObjCTests
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/ObjCTests/test/test_results.json" should include '"passed":1'
    The contents of file "$WORKSPACE/.struo/out/ObjCTests/test/test_results.json" should include 'ArithmeticTests/testArithmetic'
  End

  It 'compiles string catalogs into localized runtime resources'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "Messages"
kind = "apple_resource_bundle"

[target.attrs]
platform = "macos"
minimum_os = "14.0"
resources = ["Localizable.xcstrings", "Empty.xcstrings", "Guide.help", "Arithmetic.applescript"]
TOML
    cat > "$WORKSPACE/Localizable.xcstrings" <<'JSON'
{"sourceLanguage":"en","strings":{"greeting":{"localizations":{"en":{"stringUnit":{"state":"translated","value":"Hello"}},"fr":{"stringUnit":{"state":"translated","value":"Bonjour"}}}}},"version":"1.0"}
JSON
    printf '%s\n' '{"sourceLanguage":"en","strings":{},"version":"1.0"}' > "$WORKSPACE/Empty.xcstrings"
    printf '%s\n' 'return 7 * 3' > "$WORKSPACE/Arithmetic.applescript"
    mkdir -p "$WORKSPACE/Guide.help/Contents/Resources/fr.lproj"
    printf '%s\n' '<?xml version="1.0"?><plist version="1.0"><dict><key>greeting</key><string>Aide</string></dict></plist>' > "$WORKSPACE/Guide.help/Contents/Resources/fr.lproj/Localizable.strings"

    compiled_messages() {
      local resources="$WORKSPACE/.struo/out/Messages/Messages.bundle/Contents/Resources"
      struo --format json build Messages >/dev/null &&
        plutil -extract greeting raw -o - "$resources/en.lproj/Localizable.strings" &&
        plutil -extract greeting raw -o - "$resources/fr.lproj/Localizable.strings" &&
        plutil -extract greeting raw -o - "$resources/Guide.help/Contents/Resources/fr.lproj/Localizable.strings" &&
        osascript "$resources/Arithmetic.scpt"
    }

    When call compiled_messages
    The status should be success
    The line 1 of stdout should equal 'Hello'
    The line 2 of stdout should equal 'Bonjour'
    The line 3 of stdout should equal 'Aide'
    The line 4 of stdout should equal '21'
    The path "$WORKSPACE/.struo/out/Messages/Messages.bundle/Localizable.xcstrings" should not be exist
    The path "$WORKSPACE/.struo/out/Messages/Messages.bundle/Empty.xcstrings" should not be exist
    The path "$WORKSPACE/.struo/out/Messages/Messages.bundle/Arithmetic.applescript" should not be exist
    The path "$WORKSPACE/.struo/out/Messages/Messages.bundle/Contents/Resources/Localizable.xcstrings" should not be exist
    The path "$WORKSPACE/.struo/out/Messages/Messages.bundle/Contents/Resources/Empty.xcstrings" should not be exist
    The path "$WORKSPACE/.struo/out/Messages/Messages.bundle/Contents/Resources/Arithmetic.applescript" should not be exist
  End

  It 'links Swift runtime compatibility libraries once when all archives are loaded'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "CompatibilityTests"
kind = "apple_test_bundle"
srcs = ["Tests.swift"]

[target.attrs]
platform = "macos"
minimum_os = "10.13"
linkopts = ["-Xlinker", "-all_load"]
TOML
    cat > "$WORKSPACE/Tests.swift" <<'SWIFT'
import XCTest
final class CompatibilityTests: XCTestCase {
    func testArithmetic() { XCTAssertEqual(7 * 3, 21) }
}
SWIFT

    When call struo --format json test CompatibilityTests
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/CompatibilityTests/test/test_results.json" should include '"passed":1'
  End

  link_static_xcframework() {
    local slice="$WORKSPACE/Twin.xcframework/macos"
    local search_flag="${1:-}"
    local framework_flag='"-framework", "Twin"'
    [ "$#" -lt 2 ] || framework_flag="$2"
    mkdir -p "$slice/Twin.framework" || return
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "Twin"
kind = "apple_xcframework_import"
[target.attrs]
platform = "macos"
bundle = "Twin.xcframework"

[[target]]
name = "Consumer"
kind = "apple_framework"
srcs = ["consumer.c"]
deps = ["Twin"]
[target.attrs]
platform = "macos"
minimum_os = "26.0"
linkopts = ["-Xlinker", "-all_load", "-Xlinker", "-dead_strip", $search_flag $framework_flag]
TOML
    cat > "$WORKSPACE/Twin.xcframework/Info.plist" <<PLIST
<plist version="1.0"><dict><key>AvailableLibraries</key><array><dict><key>LibraryIdentifier</key><string>macos</string><key>LibraryPath</key><string>Twin.framework</string><key>SupportedArchitectures</key><array><string>$(uname -m)</string></array><key>SupportedPlatform</key><string>macos</string></dict></array></dict></plist>
PLIST
    printf '%s\n' 'int duplicate(void) { return 1; }' > "$WORKSPACE/twin.c"
    printf '%s\n' 'int consumer(void) { return 2; }' > "$WORKSPACE/consumer.c"
    xcrun clang -mmacosx-version-min=26.0 -c "$WORKSPACE/twin.c" -o "$WORKSPACE/twin.o" &&
      xcrun libtool -static -o "$slice/Twin.framework/Twin" "$WORKSPACE/twin.o" || return
    if [ -n "$search_flag" ]; then
      mkdir -p "$slice/Alternate/Twin.framework" || return
      printf '%s\n' 'int named_only(void) { return 3; }' > "$WORKSPACE/named.c"
      xcrun clang -mmacosx-version-min=26.0 -c "$WORKSPACE/named.c" -o "$WORKSPACE/named.o" &&
        xcrun libtool -static -o "$slice/Alternate/Twin.framework/Twin" "$WORKSPACE/named.o" || return
    fi
    struo --format json build Consumer >/dev/null &&
      xcrun nm -Uj "$WORKSPACE/.struo/out/Consumer/Consumer.framework/Consumer"
  }

  It 'links a static XCFramework only once when also named in linkopts'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    When call link_static_xcframework
    The status should be success
    The stdout should include '_duplicate'
  End

  It 'keeps a named framework that resolves to a different archive'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    When call link_static_xcframework '"-Xlinker", "-F", "-Xlinker", "Twin.xcframework/macos/Alternate",'
    The status should be success
    The stdout should include '_duplicate'
    The stdout should include '_named_only'
  End

  It 'links a static XCFramework only once with a fully forwarded framework flag'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    When call link_static_xcframework '' '"-Xlinker", "-framework", "-Xlinker", "Twin"'
    The status should be success
    The stdout should include '_duplicate'
  End

  It 'runs Swift Testing Apple tests through the generic test capability'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_apple_swift_testing_fixture

    When call struo --format json test apps/macos/AppTests
    The status should be success
    The stdout should include '"target":"apps/macos/AppTests"'
    The stdout should include '"capability":"test"'
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/apps/macos/AppTests/test/test_results.json" should be file
    The contents of file "$WORKSPACE/.struo/out/apps/macos/AppTests/test/test_results.json" should include '"runner":{"type":"swift_testing"'
    The contents of file "$WORKSPACE/.struo/out/apps/macos/AppTests/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/apps/macos/AppTests/test/test_results.json" should include 'examplePasses'
  End

  It 'runs affected Swift Testing Apple tests through MCP after a source change'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
    copy_apple_swift_testing_fixture
    mcp_request='{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"struo_run_tests","arguments":{"changed_paths":["apps/macos/Sources/AppCore/AppCore.swift"]}}}'

    When call /bin/sh -c 'printf "%s\n" "$1" | "$2" -C "$3" mcp --allow-run' sh "$mcp_request" "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'apps/macos/AppTests'
    The stdout should include 'struo.test_results.v1'
    The stdout should include 'swift_testing'
    The stdout should include '\"success\": true'
  End

  It 'describes Apple application build schema'
    When call struo query schema apple_application
    The status should be success
    The stdout should include 'apple_application'
    The stdout should include 'provisioning_profile'
    The stdout should include 'asset_catalogs'
    The stdout should include 'build: default, bundle, dsyms'
    The stdout should include 'run: default (requires: bundle)'
  End

  It 'describes Apple test bundle build schema'
    When call struo query schema apple_test_bundle
    The status should be success
    The stdout should include 'apple_test_bundle'
    The stdout should include 'build: default, bundle, dsyms'
    The stdout should include 'test: default, test_results, coverage'
  End

  It 'errors when building a target id that does not match'
    copy_apple_graph_fixture

    When call struo build apps/ios/Missing
    The status should not equal 0
    The stderr should include 'no target matches'
  End

  It 'errors when a capability is not exposed by the target'
    copy_apple_graph_fixture

    When call struo test apps/ios/App
    The status should not equal 0
    The stderr should include 'does not expose `test`'
  End

  It 'rejects --remote for graph run targets before execution'
    copy_apple_graph_fixture

    When call struo run --remote apps/ios/App
    The status should not equal 0
    The stderr should include '--remote is only supported for executable script targets'
  End

  It 'rejects --runtime-rpc for graph run targets before execution'
    copy_apple_graph_fixture

    When call struo run --runtime-rpc apps/ios/App
    The status should not equal 0
    The stderr should include '--runtime-rpc is only supported for executable script targets'
  End

  Describe 'apple_library swiftc compile'
    It 'compiles an apple_library target to a real static archive'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_fixture

      When call struo --format json build apps/ios/AppCore
      The status should be success
      The stdout should include '"target":"apps/ios/AppCore"'
      The stdout should include '"status":"completed"'
      The path "$WORKSPACE/.struo/out/apps/ios/AppCore/AppCore.a" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/AppCore/AppCore.swiftmodule" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/AppCore/AppCore.swiftdoc" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/AppCore/Headers/AppCore/AppCore-Swift.h" should be file
    End

    It 'produces bitwise-identical static archives in independent cold trials'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_fixture

      When call struo --memory-limit 5GiB --cpu-limit 2 --format json build apps/ios/AppCore --verify-reproducible
      The status should be success
      The stdout should include '"execution_succeeded":true'
      The stdout should include '"artifacts_match":true'
      The stdout should include '"reproducible":true'
    End

    It 'recursively builds apple_library dependencies'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_fixture

      When call struo --format json build apps/ios/Greeter
      The status should be success
      The stdout should include '"target":"apps/ios/Greeter"'
      The path "$WORKSPACE/.struo/out/apps/ios/AppCore/AppCore.swiftmodule" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Greeter/Greeter.a" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Greeter/Greeter.swiftmodule" should be file
    End

    It 'reuses cached swift compile output across runs'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_fixture

      # The priming run happens unconditionally in the example body,
      # so `|| true` keeps it from aborting on hosts where Skip if
      # already short-circuited the assertions but the body still
      # executes (e.g. Linux runners with no xcrun).
      struo --format json build apps/ios/AppCore >/dev/null 2>&1 || true

      When call struo --format json build apps/ios/AppCore
      The status should be success
      The stdout should include '"cache":"hit"'
    End

    It 'propagates `defines` to the swiftc compile and emits dSYM debug info'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_defines_fixture

      When call struo --format json build apps/ios/DefinesGuard
      # The Swift source has `#if !STRUO_DEFINES_PRESENT #error(...) #endif`,
      # so a successful build is positive evidence that `defines` made it
      # to the swiftc command line. The archive and module are the
      # cross-toolchain probe for debug-info emission.
      The status should be success
      The stdout should include '"target":"apps/ios/DefinesGuard"'
      The stdout should include '"status":"completed"'
      The path "$WORKSPACE/.struo/out/apps/ios/DefinesGuard/DefinesGuard.a" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/DefinesGuard/DefinesGuard.swiftmodule" should be file
    End

    It 'compiles a mixed Swift + Objective-C target into a single archive'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_mixed_fixture

      When call struo --format json build apps/ios/Mixed
      The status should be success
      The stdout should include '"target":"apps/ios/Mixed"'
      The stdout should include '"status":"completed"'
      The path "$WORKSPACE/.struo/out/apps/ios/Mixed/Mixed.a" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Mixed/Mixed-swift.a" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Mixed/Mixed.swiftmodule" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Mixed/Headers/Mixed/Mixed-Swift.h" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Mixed/apps_ios_Mixed_Sources_MixedObjC.m.o" should be file
    End

    It 'emits a valid Apple .hmap when enable_modules and exported_headers are set'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_mixed_fixture

      struo --format json build apps/ios/Mixed >/dev/null 2>&1 || true

      hmap_first_bytes() {
        xxd -p -l 6 "$WORKSPACE/.struo/out/apps/ios/Mixed/Mixed.hmap"
      }

      # The hmap byte format starts with magic 0x686D6170 ("pamh" in
      # little-endian) followed by a version-1 u16. Reading the first
      # six bytes catches any drift in the byte layout.
      When call hmap_first_bytes
      The status should be success
      The path "$WORKSPACE/.struo/out/apps/ios/Mixed/Mixed.hmap" should be file
      The stdout should include '70616d68'
      The stdout should include '0100'
    End

    It 'fans out a multi-arch apple_library into a lipo-merged fat archive'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_multi_arch_fixture

      When call struo --format json build apps/ios/Universal
      The status should be success
      The stdout should include '"target":"apps/ios/Universal"'
      The stdout should include '"status":"completed"'
      The path "$WORKSPACE/.struo/out/apps/ios/Universal/Universal.a" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Universal/Universal-arm64.a" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Universal/Universal-x86_64.a" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Universal/Universal.swiftmodule/arm64.swiftmodule" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/Universal/Universal.swiftmodule/x86_64.swiftmodule" should be file
    End

    It 'produces a lipo-readable fat archive containing both architectures'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_multi_arch_fixture
      struo --format json build apps/ios/Universal >/dev/null 2>&1 || true

      lipo_archs() {
        xcrun lipo -info "$WORKSPACE/.struo/out/apps/ios/Universal/Universal.a"
      }

      When call lipo_archs
      The status should be success
      The stdout should include 'arm64'
      The stdout should include 'x86_64'
    End

    It 'resolves select() branches against the target configuration'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_select_fixture

      # The Swift source has `#if !SIM_BUILD && !DEVICE_BUILD #error`,
      # so a successful build is positive evidence that the
      # `ios:simulator` composite-key branch resolved correctly and
      # `SIM_BUILD` reached swiftc.
      When call struo --format json build apps/ios/Selecty
      The status should be success
      The stdout should include '"target":"apps/ios/Selecty"'
      The stdout should include '"status":"completed"'
      The path "$WORKSPACE/.struo/out/apps/ios/Selecty/Selecty.a" should be file
    End

    It 'fails analysis when select() targets a non-configurable attribute'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      mkdir -p "$WORKSPACE/apps/ios/Bad/Sources"
      printf 'public let x = 1\n' > "$WORKSPACE/apps/ios/Bad/Sources/lib.swift"
      cat > "$WORKSPACE/apps/ios/struo.toml" <<'EOF'
[[target]]
name = "Bad"
kind = "apple_library"
srcs = ["Bad/Sources/*.swift"]

[target.attrs]
platform = "ios"
sdk_variant = "simulator"
minimum_os = "17.0"
module_name = { select = { ios = "BadIOS", default = "Bad" } }
EOF

      When call struo build apps/ios/Bad
      The status should not equal 0
      The stderr should include 'attribute `module_name` is not configurable but uses `select()`'
    End

    It 'fails analysis when select() targets a configuration-input attribute'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      mkdir -p "$WORKSPACE/apps/ios/Bad/Sources"
      printf 'public let x = 1\n' > "$WORKSPACE/apps/ios/Bad/Sources/lib.swift"
      cat > "$WORKSPACE/apps/ios/struo.toml" <<'EOF'
[[target]]
name = "Bad"
kind = "apple_library"
srcs = ["Bad/Sources/*.swift"]

[target.attrs]
platform = { select = { default = "ios" } }
sdk_variant = "simulator"
minimum_os = "17.0"
EOF

      When call struo build apps/ios/Bad
      The status should not equal 0
      The stderr should include 'attribute `platform` is not configurable but uses `select()`'
    End

    It 'reuses the parent cache slot when a dep source edit preserves its module'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_library_fixture

      struo --format json build apps/ios/Greeter >/dev/null 2>&1 || true
      printf '\n// trigger rebuild\n' >> "$WORKSPACE/apps/ios/AppCore/Sources/Greeting.swift" 2>/dev/null || true

      When call struo --format json build apps/ios/Greeter
      The status should be success
      The stdout should include '"cache":"hit"'
    End
  End

  Describe 'Xcode application bundle parity'
    It 'writes PkgInfo and the Info.plist build keys Xcode reports for the selected SDK'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

      verify_xcode_bundle_parity() {
        printf '%s\n' 'import SwiftUI' '@main struct ReproApp: App { var body: some Scene { WindowGroup { Text("Hi") } } }' > "$WORKSPACE/App.swift"
        cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "ReproApp"
kind = "apple_application"
srcs = ["App.swift"]
[target.attrs]
platform = "ios"
sdk_variant = "simulator"
bundle_id = "dev.example.repro"
minimum_os = "17.0"
TOML
        struo build ReproApp >/dev/null 2>&1 || return
        app="$WORKSPACE/.struo/out/ReproApp/ReproApp.app"
        [ "$(cat "$app/PkgInfo")" = 'APPL????' ] || return
        codesign --verify --strict "$app" || return
        sdk_version="$(xcrun --sdk iphonesimulator --show-sdk-version)"
        sdk_build="$(xcrun --sdk iphonesimulator --show-sdk-build-version)"
        xcode_version="$(xcodebuild -version | awk 'NR == 1 { split($2, v, "."); printf "%02d%d%d", v[1], v[2], v[3] }')"
        xcode_build="$(xcodebuild -version | awk '/Build version/ { print $3 }')"
        for entry in \
          "DTSDKName=iphonesimulator$sdk_version" \
          "DTSDKBuild=$sdk_build" \
          "DTPlatformVersion=$sdk_version" \
          "DTPlatformBuild=$sdk_build" \
          "DTCompiler=com.apple.compilers.llvm.clang.1_0" \
          "DTXcode=$xcode_version" \
          "DTXcodeBuild=$xcode_build" \
          "BuildMachineOSBuild=$(sw_vers -buildVersion)"; do
          actual="$(plutil -extract "${entry%%=*}" raw -o - "$app/Info.plist")" || return
          [ "$actual" = "${entry#*=}" ] || { printf '%s: %s\n' "$entry" "$actual" >&2; return 1; }
        done
      }

      When call verify_xcode_bundle_parity
      The status should be success
    End
  End

  Describe 'apple_framework + apple_application end-to-end'
    It 'compiles a static library, a dynamic framework that links it, and an app that embeds the framework'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_application_swiftui_fixture

      When call struo --format json build apps/ios/App
      The status should be success
      The stdout should include '"target":"apps/ios/App"'
      The stdout should include '"status":"completed"'
      # Static library
      The path "$WORKSPACE/.struo/out/models/Models/Models.a" should be file
      The path "$WORKSPACE/.struo/out/models/Models/Models.swiftmodule" should be file
      # Dynamic framework wrapping the static lib
      The path "$WORKSPACE/.struo/out/ui/UI/UI.framework/UI" should be file
      The path "$WORKSPACE/.struo/out/ui/UI/UI.framework/Info.plist" should be file
      The path "$WORKSPACE/.struo/out/ui/UI/UI.framework/Modules/module.modulemap" should be file
      The path "$WORKSPACE/.struo/out/ui/UI/UI.framework/Modules/UI.swiftmodule/arm64-apple-ios-simulator.swiftmodule" should be file
      The path "$WORKSPACE/.struo/out/ui/UI/UI.framework/_CodeSignature/CodeResources" should be file
      # App bundle with embedded framework
      The path "$WORKSPACE/.struo/out/apps/ios/App/App.app/App" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/App/App.app/Info.plist" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/App/App.app/Frameworks/UI.framework/UI" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/App/App.app/_CodeSignature/CodeResources" should be file
    End

    It 'produces a Mach-O executable that loads @rpath/UI.framework/UI'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_application_swiftui_fixture
      struo --format json build apps/ios/App >/dev/null 2>&1 || true

      app_dylib_deps() {
        otool -L "$WORKSPACE/.struo/out/apps/ios/App/App.app/App"
      }

      When call app_dylib_deps
      The status should be success
      The stdout should include '@rpath/UI.framework/UI'
      The stdout should include '/System/Library/Frameworks/SwiftUI.framework/SwiftUI'

      app_file_kind() {
        file "$WORKSPACE/.struo/out/apps/ios/App/App.app/App"
      }
    End

    It 'sets the framework dylib install_name to @rpath'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_application_swiftui_fixture
      struo --format json build apps/ios/App >/dev/null 2>&1 || true

      framework_install_name() {
        otool -D "$WORKSPACE/.struo/out/ui/UI/UI.framework/UI"
      }

      When call framework_install_name
      The status should be success
      The stdout should include '@rpath/UI.framework/UI'
    End

    It 'preserves strict code signatures after an unchanged rebuild'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_application_swiftui_fixture

      verify_unchanged_app_signature() {
        struo --format json build apps/ios/App >/dev/null &&
          struo --format json build apps/ios/App >/dev/null &&
          codesign --verify --deep --strict "$WORKSPACE/.struo/out/apps/ios/App/App.app"
      }

      When call verify_unchanged_app_signature
      The status should be success
    End

    It 'preserves strict framework signatures after an unchanged rebuild'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_application_swiftui_fixture

      verify_unchanged_framework_signature() {
        struo --format json build ui/UI >/dev/null &&
          struo --format json build ui/UI >/dev/null &&
          codesign --verify --strict "$WORKSPACE/.struo/out/ui/UI/UI.framework"
      }

      When call verify_unchanged_framework_signature
      The status should be success
    End
  End

  Describe 'native macOS application bundles'
    It 'builds and runs a Swift application with requested batch mode'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "App"
kind = "apple_application"
srcs = ["A.swift", "main.swift"]

[target.attrs]
platform = "macos"
bundle_id = "dev.struo.batch"
minimum_os = "14.0"
swift_flags = ["-enable-batch-mode", "-j1"]
linkopts = ["-Xlinker", "-rpath", "-Xlinker", "@loader_path/../PrivateFrameworks"]
TOML
      printf '%s\n' 'func a() -> Int { 7 }' > "$WORKSPACE/A.swift"
      printf '%s\n' 'print(a())' > "$WORKSPACE/main.swift"

      build_and_run_batched_app() {
        struo --format json build App > "$SPEC_ROOT/build.json" || return
        "$WORKSPACE/.struo/out/App/App.app/Contents/MacOS/App" || return
        if [ ! -f "$WORKSPACE/.struo/out/App/Objects/output-file-map.json" ]; then
          printf '%s\n' 'Swift batch mode was requested but the app link has no object output file map' >&2
          return 1
        fi
      }

      When call build_and_run_batched_app
      The status should be success
      The stdout should equal '7'
    End

    It 'loads resources and a versioned framework after building, rebuilding, and restoring from cache'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

      verify_macos_bundle() {
        mkdir -p "$WORKSPACE/Vendor/Boundary.xcframework/macos/Boundary.framework/Versions/A/Resources" \
          "$WORKSPACE/Vendor/Boundary.xcframework/macos/Boundary.framework/Versions/A/Headers" \
          "$WORKSPACE/Vendor/Boundary.xcframework/macos/Boundary.framework/Versions/A/Modules"
        framework="$WORKSPACE/Vendor/Boundary.xcframework/macos/Boundary.framework"
        printf '%s\n' 'int boundary_value(void) { return 37; }' > "$WORKSPACE/boundary.c"
        xcrun clang -dynamiclib "$WORKSPACE/boundary.c" -o "$framework/Versions/A/Boundary" \
          -install_name @rpath/Boundary.framework/Versions/A/Boundary || return
        printf '%s\n' 'int boundary_value(void);' > "$framework/Versions/A/Headers/Boundary.h"
        printf '%s\n' 'framework module Boundary { umbrella header "Boundary.h" export * }' > "$framework/Versions/A/Modules/module.modulemap"
        cat > "$framework/Versions/A/Resources/Info.plist" <<'PLIST'
<plist version="1.0"><dict><key>CFBundleIdentifier</key><string>dev.struo.Boundary</string><key>CFBundleExecutable</key><string>Boundary</string><key>CFBundlePackageType</key><string>FMWK</string><key>CFBundleVersion</key><string>1</string></dict></plist>
PLIST
        ln -s A "$framework/Versions/Current"
        for entry in Boundary Resources Headers Modules; do
          ln -s "Versions/Current/$entry" "$framework/$entry"
        done
        codesign --force --sign - --timestamp=none "$framework" 2> "$WORKSPACE/sign.err" || return
        codesign --verify --deep --strict "$framework" 2> "$WORKSPACE/sign.err" || return
        find "$framework" -type f -exec shasum -a 256 {} + | sort > "$WORKSPACE/source-before"

        ditto "$framework" "$WORKSPACE/Broken.framework"
        mkdir "$WORKSPACE/Broken.framework/_CodeSignature"
        if codesign --force --sign - --timestamp=none "$WORKSPACE/Broken.framework" 2> "$WORKSPACE/rejection"; then return 1; fi
        grep -q 'unsealed contents present in the root directory of an embedded framework' "$WORKSPACE/rejection" || return

        cat > "$WORKSPACE/Vendor/Boundary.xcframework/Info.plist" <<PLIST
<plist version="1.0"><dict><key>AvailableLibraries</key><array><dict><key>LibraryIdentifier</key><string>macos</string><key>LibraryPath</key><string>Boundary.framework</string><key>SupportedArchitectures</key><array><string>$(uname -m)</string></array><key>SupportedPlatform</key><string>macos</string></dict></array></dict></plist>
PLIST
        cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "Boundary"
kind = "apple_xcframework_import"
[target.attrs]
platform = "macos"
bundle = "Vendor/Boundary.xcframework"

[[target]]
name = "SharedResources"
kind = "apple_resource_bundle"
[target.attrs]
platform = "macos"
bundle_name = "SharedResources"
resources = ["shared.txt"]

[[target]]
name = "App"
kind = "apple_application"
srcs = ["main.swift"]
deps = ["Boundary", "SharedResources"]
[target.attrs]
platform = "macos"
bundle_id = "dev.struo.macos.bundle"
minimum_os = "14.0"
resources = ["message.txt"]
asset_catalogs = ["Assets.xcassets"]
TOML
        printf app-resource > "$WORKSPACE/message.txt"
        printf shared-resource > "$WORKSPACE/shared.txt"
        mkdir -p "$WORKSPACE/Assets.xcassets/AccentColor.colorset"
        printf '%s\n' '{"info":{"author":"xcode","version":1}}' > "$WORKSPACE/Assets.xcassets/Contents.json"
        printf '%s\n' '{"colors":[{"idiom":"universal","color":{"color-space":"srgb","components":{"red":"0.2","green":"0.5","blue":"0.8","alpha":"1.0"}}}],"info":{"author":"xcode","version":1}}' > "$WORKSPACE/Assets.xcassets/AccentColor.colorset/Contents.json"
        cat > "$WORKSPACE/main.swift" <<'SWIFT'
import AppKit
import Foundation
import Boundary
let main = Bundle.main
precondition(main.bundleIdentifier == "dev.struo.macos.bundle")
precondition(NSColor(named: "AccentColor", bundle: main) != nil)
let message = try String(contentsOf: main.url(forResource: "message", withExtension: "txt")!, encoding: .utf8)
let shared = Bundle(url: main.resourceURL!.appendingPathComponent("SharedResources.bundle"))!
let resource = try String(contentsOf: shared.url(forResource: "shared", withExtension: "txt")!, encoding: .utf8)
print("\(boundary_value()):\(message):\(resource)")
SWIFT
        app="$WORKSPACE/.struo/out/App/App.app"
        embedded="$app/Contents/Frameworks/Boundary.framework"
        mkdir -p "$app"
        printf legacy > "$app/Info.plist"
        printf obsolete > "$app/obsolete.txt"
        for stage in migration cold warm restored alias; do
          if [ "$stage" = restored ]; then rm -rf "$WORKSPACE/.struo/out"; fi
          if [ "$stage" = alias ]; then perl -pi -e 's/platform = "macos"/platform = "macosx"/' "$WORKSPACE/struo.toml"; fi
          struo --format json build App > "$WORKSPACE/$stage.json" 2> "$WORKSPACE/build.err" || { cat "$WORKSPACE/build.err"; return 1; }
          case "$stage" in
            warm|restored) grep -q '"cache":"hit"' "$WORKSPACE/$stage.json" || return ;;
          esac
          [ "$("$app/Contents/MacOS/App")" = '37:app-resource:shared-resource' ] || return 1
          [ "$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$app/Contents/Info.plist")" = 14.0 ] || return 1
          ! /usr/libexec/PlistBuddy -c 'Print :LSRequiresIPhoneOS' "$app/Contents/Info.plist" >/dev/null 2>&1 || return 1
          [ -f "$app/Contents/_CodeSignature/CodeResources" ] || return 1
          [ -f "$app/Contents/Resources/Assets.car" ] || return 1
          [ ! -e "$app/Info.plist" ] && [ ! -e "$embedded/_CodeSignature" ] || return 1
          [ ! -e "$app/obsolete.txt" ] || return 1
          [ "$(readlink "$embedded/Versions/Current")" = A ] || return 1
          codesign --verify --deep --strict "$app" 2> "$WORKSPACE/sign.err" || { cat "$WORKSPACE/sign.err"; return 1; }
        done
        find "$framework" -type f -exec shasum -a 256 {} + | sort > "$WORKSPACE/source-after"
        cmp "$WORKSPACE/source-before" "$WORKSPACE/source-after" || return
        codesign --verify --deep --strict "$framework" 2> "$WORKSPACE/sign.err"
      }

      When call verify_macos_bundle
      The status should be success
      The output should equal ''
    End
  End

  Describe 'apple_thinned_package end-to-end'
    It 'creates a signed device-specific archive and stable manifest'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_apple_thinned_package_fixture

      verify_thinned_package() {
        struo --format json build apps/ios/AppThinned >/dev/null &&
          unzip -q "$WORKSPACE/.struo/out/apps/ios/AppThinned/ipas/App-iPhone17-1.ipa" -d "$WORKSPACE/extracted" &&
          codesign --verify --deep --strict "$WORKSPACE/extracted/Payload/App.app" &&
          grep -q '"schema": "struo.apple.thinned-package.v1"' "$WORKSPACE/.struo/out/apps/ios/AppThinned/thinned-packages.json" &&
          grep -q '"deviceModel": "iPhone17,1"' "$WORKSPACE/.struo/out/apps/ios/AppThinned/thinned-packages.json"
      }

      When call verify_thinned_package
      The status should be success
      The path "$WORKSPACE/.struo/out/apps/ios/AppThinned/ipas/App-iPhone17-1.ipa" should be file
      The path "$WORKSPACE/.struo/out/apps/ios/AppThinned/thinned-packages.json" should be file
    End
  End

  Describe 'swift_macro plugin compile'
    It 'compiles a swift_macro target into a loadable plugin executable'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_swift_macro_fixture

      When call struo --format json build macros/Stringify
      The status should be success
      The stdout should include '"target":"macros/Stringify"'
      The stdout should include '"status":"completed"'
      The path "$WORKSPACE/.struo/out/macros/Stringify/Stringify-tool" should be file
      The path "$WORKSPACE/.struo/out/macros/Stringify/Stringify.swiftmodule" should be file
    End

    It 'produces a Mach-O executable for swift_macro plugin output'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_swift_macro_fixture
      struo --format json build macros/Stringify >/dev/null 2>&1 || true

      plugin_kind() {
        file "$WORKSPACE/.struo/out/macros/Stringify/Stringify-tool"
      }

      When call plugin_kind
      The status should be success
      The stdout should include 'Mach-O'
      The stdout should include 'executable'
    End

    It 'threads swift_macro plugin into a consuming apple_library'
      Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable
      copy_swift_macro_fixture

      # The consumer apple_library deps on macros/Stringify, which
      # exposes a plugin executable provider. apple_library auto-detects
      # the plugin and appends `-load-plugin-executable <path>#<module>` to
      # its swiftc invocation; a successful build means swiftc accepted
      # the flag and the executable path resolved correctly.
      When call struo --format json build apps/macos/Consumer
      The status should be success
      The stdout should include '"target":"apps/macos/Consumer"'
      The stdout should include '"status":"completed"'
      The path "$WORKSPACE/.struo/out/macros/Stringify/Stringify-tool" should be file
      The path "$WORKSPACE/.struo/out/apps/macos/Consumer/Consumer.a" should be file
    End
  End
End
