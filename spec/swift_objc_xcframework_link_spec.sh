#shellcheck shell=bash

Describe 'Swift static XCFramework linking with -ObjC'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  apple_toolchain_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  make_static_framework() {
    local name=$1 source=$2 bundle="$WORKSPACE/$1.xcframework"
    local framework="$bundle/macos/$name.framework"
    mkdir -p "$framework" || return
    cat > "$bundle/Info.plist" <<PLIST
<plist version="1.0"><dict><key>AvailableLibraries</key><array><dict><key>LibraryIdentifier</key><string>macos</string><key>LibraryPath</key><string>$name.framework</string><key>SupportedArchitectures</key><array><string>$(uname -m)</string></array><key>SupportedPlatform</key><string>macos</string></dict></array></dict></plist>
PLIST
    xcrun clang -mmacosx-version-min=26.0 -c "$WORKSPACE/$source" -o "$SPEC_ROOT/$name.o" &&
      xcrun libtool -static -o "$framework/$name" "$SPEC_ROOT/$name.o"
  }

  build_and_lookup() {
    struo --format json build Consumer > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || {
      cat "$SPEC_ROOT/build.err" >&2
      return 1
    }
    "$SPEC_ROOT/lookup" "$WORKSPACE/.struo/out/Consumer/Consumer.framework/Consumer"
  }

  lookup_with_and_without_named_framework() {
    local fixture="$REPO_ROOT/fixtures/swift_objc_xcframework_link"
    cp -R "$fixture/." "$WORKSPACE/" &&
      make_static_framework Earlier Earlier.c &&
      make_static_framework Twin Twin.m &&
      xcrun swiftc "$WORKSPACE/Lookup.swift" -o "$SPEC_ROOT/lookup" || return

    sed 's/, "-framework", "Twin"//' "$fixture/struo.toml" > "$WORKSPACE/struo.toml" &&
      build_and_lookup &&
      cp "$fixture/struo.toml" "$WORKSPACE/struo.toml" &&
      build_and_lookup
  }

  It 'finds an unreferenced Objective-C class with and without a named framework flag'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call lookup_with_and_without_named_framework
    The status should be success
    The output should equal "$(printf 'TwinMarker found\nTwinMarker found')"
  End
End
