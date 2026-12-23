#shellcheck shell=bash

Describe 'Swift static XCFramework linking with -ObjC'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  apple_toolchain_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  make_xcframework_slice() {
    local bundle="$WORKSPACE/$1.xcframework"
    mkdir -p "$bundle/macos/XCTest.framework" || return
    cat > "$bundle/Info.plist" <<PLIST
<plist version="1.0"><dict><key>AvailableLibraries</key><array><dict><key>LibraryIdentifier</key><string>macos</string><key>LibraryPath</key><string>XCTest.framework</string><key>SupportedArchitectures</key><array><string>$(uname -m)</string></array><key>SupportedPlatform</key><string>macos</string></dict></array></dict></plist>
PLIST
  }

  build_framework() {
    local count=$1 variant=$2 i=1
    local fixture="$REPO_ROOT/fixtures/swift_objc_xcframework_link"
    cp -R "$fixture/." "$WORKSPACE/" &&
      make_xcframework_slice Twin &&
      xcrun clang -mmacosx-version-min=26.0 -c "$WORKSPACE/Twin.m" -o "$SPEC_ROOT/Twin.o" &&
      xcrun libtool -static -o "$WORKSPACE/Twin.xcframework/macos/XCTest.framework/XCTest" "$SPEC_ROOT/Twin.o" || return
    if [ "$count" -gt 1 ]; then
      mkdir -p "$WORKSPACE/Parts" || return
      while [ "$i" -lt "$count" ]; do
        touch "$WORKSPACE/Parts/Part$i.swift" || return
        i=$((i + 1))
      done
      add_arguments Consumer '_xcode_batch_swift_framework = True, swift_flags = ["-enable-batch-mode"]' || return
    fi
    case "$variant" in
      testing)
        # Xcode's XCTest.framework is the same-named decoy in the Testing path.
        add_arguments Consumer 'xctest_support = True' || return
        ;;
      earlier)
        make_xcframework_slice Earlier &&
          xcrun clang -mmacosx-version-min=26.0 -dynamiclib \
            -install_name @rpath/Earlier.framework/Earlier "$WORKSPACE/Earlier.c" \
            -o "$WORKSPACE/Earlier.xcframework/macos/XCTest.framework/XCTest" &&
          sed -i '' 's/deps = \["Twin"\]/deps = ["Earlier", "Twin"]/' "$WORKSPACE/struo.star" || return
        ;;
      sdk|dependency_sdk|unnamed)
        perl -0pi -e 's/ *"-framework",\n *"XCTest",\n//' "$WORKSPACE/struo.star" || return
        if [ "$variant" = sdk ]; then
          add_arguments Consumer 'sdk_frameworks = ["XCTest"]' || return
        elif [ "$variant" = dependency_sdk ]; then
          sed -i '' 's/deps = \["Twin"\]/deps = ["Twin", "Support"]/' "$WORKSPACE/struo.star" || return
          cat >> "$WORKSPACE/struo.star" <<'STAR'
apple_library(
    name = "Support",
    srcs = ["Earlier.c"],
    platform = "macos",
    minimum_os = "26.0",
    sdk_frameworks = ["XCTest"],
)
STAR
        fi
        ;;
      mixed)
        sed -i '' -e 's/"Consumer.swift", "Parts\/\*.swift"/"Earlier.c"/' \
          -e 's/"-ObjC"/"-all_load"/' "$WORKSPACE/struo.star" || return
        perl -0pi -e 's/("XCTest",\n).*?( *\],)/$1$2/s' "$WORKSPACE/struo.star" || return
        ;;
    esac
    struo --format json build Consumer > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || {
      cat "$SPEC_ROOT/build.err" >&2
      cat "$SPEC_ROOT/build.json" >&2
      return 1
    }
  }

  linked_product() {
    local binary="$WORKSPACE/.struo/out/Consumer/Consumer.framework/Consumer"
    build_framework "$@" && xcrun nm -Uj "$binary" && xcrun otool -L "$binary"
  }

  lookup_unnamed() {
    build_framework 1 unnamed &&
      xcrun swiftc "$WORKSPACE/Lookup.swift" -o "$SPEC_ROOT/lookup" &&
      "$SPEC_ROOT/lookup" "$WORKSPACE/.struo/out/Consumer/Consumer.framework/Consumer"
  }

  It 'loads the archive once in the combined link'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 1 named
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should not include '@rpath/XCTest.framework/'
  End

  It 'keeps the direct archive when Testing shadows it in the combined link'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 1 testing
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should include '@rpath/XCTest.framework/'
  End

  It 'loads the archive once in the small split link'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 8 named
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should not include '@rpath/XCTest.framework/'
  End

  It 'keeps the direct archive when Testing shadows it in the small split link'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 8 testing
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should include '@rpath/XCTest.framework/'
  End

  It 'loads the archive before Testing in the large split link'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 26 testing
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should not include '@rpath/XCTest.framework/'
  End

  It 'keeps the direct archive when an earlier dependency shadows it in the large split link'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 26 earlier
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should include '@rpath/Earlier.framework/Earlier'
  End

  It 'loads the archive once when sdk_frameworks names it in the small split link'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 8 sdk
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should not include '@rpath/XCTest.framework/'
  End

  It 'loads the archive once when a dependency names it in sdk_frameworks in the large split link'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 26 dependency_sdk
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should not include '@rpath/XCTest.framework/'
  End

  It 'still loads an unreferenced Objective-C class with no named framework flag'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call lookup_unnamed
    The status should be success
    The output should equal 'TwinMarker found'
  End

  It 'keeps the existing C framework rewrite with -all_load'
    Skip if 'requires an Apple toolchain' apple_toolchain_unavailable
    When call linked_product 1 mixed
    The status should be success
    The output should include '_OBJC_CLASS_$_TwinMarker'
    The output should include '_earlier'
  End
End
