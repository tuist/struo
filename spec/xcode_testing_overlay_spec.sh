#shellcheck shell=bash

Describe 'Xcode testing overlay runpaths'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  simulator_sdk_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1
  }

  build_overlay_fixture() {
    (
      close_shellspec_fds
      STRUO_CHANGE_TRACKER=0 "$STRUO_BIN" -C "$WORKSPACE" build "$1" --format json > "$SPEC_ROOT/build.json"
    ) 2> "$SPEC_ROOT/build.err" || { cat "$SPEC_ROOT/build.err"; return 1; }
  }

  developer_runpaths() {
    xcrun otool -l "$1" > "$SPEC_ROOT/load-commands" || return
    awk '
      /cmd LC_RPATH$/ { rpath = 1; next }
      rpath && $1 == "path" {
        sub(/^[[:space:]]*path /, ""); sub(/ \(offset [0-9]+\)$/, "")
        if ($0 ~ /\.platform\/Developer\/(Library\/Frameworks|usr\/lib)$/) print
        rpath = 0
      }' "$SPEC_ROOT/load-commands"
  }

  overlay_runpaths() {
    local module="$1" framework="$2" bundle binary paths
    cp -R "$REPO_ROOT/fixtures/xcode_testing_overlay/." "$WORKSPACE/" || return
    if [ "$module" = SupportOverlay ]; then
      sed -i '' 's/XCTestDynamicOverlay/SupportOverlay/g' "$WORKSPACE/Feature.swift" "$WORKSPACE/Demo.xcodeproj/project.pbxproj" || return
    fi
    case "$framework" in
      Feature)
        build_overlay_fixture Demo || return
        bundle="$WORKSPACE/.struo/out/Demo/Demo.app/Frameworks"
        test -f "$bundle/$module.framework/$module" || return
        ;;
      Mixed)
        build_overlay_fixture Mixed || return
        bundle="$WORKSPACE/.struo/out/Mixed"
        ;;
    esac
    binary="$bundle/$framework.framework/$framework"
    xcrun otool -L "$binary" > "$SPEC_ROOT/dependencies" || return
    grep -F "@rpath/$module.framework/$module " "$SPEC_ROOT/dependencies" >/dev/null || return
    paths=$(developer_runpaths "$binary") || return
    if [ -n "$paths" ]; then
      printf '%s\n' "$paths"
    fi
  }

  xctest_runpaths() {
    local binary platform paths
    cp -R "$REPO_ROOT/fixtures/xcode_testing_overlay/." "$WORKSPACE/" || return
    if [ -n "${1:-}" ]; then
      cp "$WORKSPACE/Assertions.swift" "$WORKSPACE/Assertions.in" || return
      if [ "$1" != generated ]; then
        rm "$WORKSPACE/Assertions.swift" || return
        if [ "$1" = clean ]; then
          printf '%s\n' 'import Testing' '@Test func probe() { #expect(1 == 1) }' >> "$WORKSPACE/Assertions.in"
        else
          echo 'public let value = 42' > "$WORKSPACE/Assertions.in"
        fi
      fi
      sed -i '' '
        s/buildPhases = (ASSERTIONS_SOURCES)/buildPhases = (GENERATE, ASSERTIONS_SOURCES)/
        /^ objects = {/a\
  GENERATE = {isa = PBXShellScriptBuildPhase; shellPath = /bin/sh; inputPaths = ("$(SRCROOT)/Assertions.in"); outputPaths = ("$(SRCROOT)/Assertions.swift"); shellScript = "cp $SCRIPT_INPUT_FILE_0 $SCRIPT_OUTPUT_FILE_0"; };
      ' "$WORKSPACE/Demo.xcodeproj/project.pbxproj" || return
    fi
    build_overlay_fixture Assertions || return
    binary="$WORKSPACE/.struo/out/Assertions/Assertions.framework/Assertions"
    xcrun otool -L "$binary" > "$SPEC_ROOT/dependencies" || return
    paths=$(developer_runpaths "$binary") || return
    if [ "${1:-}" = plain ]; then
      [ -z "$paths" ] && ! grep -E '(XCTest|Testing.framework)' "$SPEC_ROOT/dependencies"
      return
    fi
    grep -F '@rpath/libXCTestSwiftSupport.dylib ' "$SPEC_ROOT/dependencies" >/dev/null || return
    if [ "${1:-}" = clean ]; then
      grep -F '@rpath/Testing.framework/Testing ' "$SPEC_ROOT/dependencies" >/dev/null
      return
    fi
    platform=$(xcrun --sdk iphonesimulator --show-sdk-platform-path) || return
    printf '%s\n' "$paths" | grep -Fx "$platform/Developer/Library/Frameworks" >/dev/null || return
    printf '%s\n' "$paths" | grep -Fx "$platform/Developer/usr/lib" >/dev/null
  }

  It 'loads the embedded overlay without Developer runpaths'
    Skip if 'requires an iOS Simulator SDK' simulator_sdk_unavailable
    When call overlay_runpaths XCTestDynamicOverlay Feature
    The status should be success
    The output should equal ''
  End

  It 'links a mixed Swift/C overlay consumer without Developer runpaths'
    Skip if 'requires an iOS Simulator SDK' simulator_sdk_unavailable
    When call overlay_runpaths XCTestDynamicOverlay Mixed
    The status should be success
    The output should equal ''
  End

  It 'keeps a neutral overlay dependency free of Developer runpaths'
    Skip if 'requires an iOS Simulator SDK' simulator_sdk_unavailable
    When call overlay_runpaths SupportOverlay Feature
    The status should be success
    The output should equal ''
  End

  It 'still finds and links the platform XCTest framework for a real import'
    Skip if 'requires an iOS Simulator SDK' simulator_sdk_unavailable
    When call xctest_runpaths
    The status should be success
    The output should equal ''
  End

  It 'recognizes XCTest in an existing generated framework source'
    Skip if 'requires an iOS Simulator SDK' simulator_sdk_unavailable
    When call xctest_runpaths generated
    The status should be success
    The output should equal ''
  End

  It 'honors testing search paths before a generated framework source exists'
    Skip if 'requires an iOS Simulator SDK' simulator_sdk_unavailable
    When call xctest_runpaths clean
    The status should be success
    The output should equal ''
  End

  It 'keeps generated code without test imports free of test dependencies and Developer runpaths'
    Skip if 'requires an iOS Simulator SDK' simulator_sdk_unavailable
    When call xctest_runpaths plain
    The status should be success
    The output should equal ''
  End
End
