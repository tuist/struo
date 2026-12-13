#shellcheck shell=bash

Describe 'Xcode framework embedding'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --find swiftc >/dev/null 2>&1
  }

  build_fixture_target() {
    (
      close_shellspec_fds
      export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0
      struo build "$1" --format json
    ) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
  }

  check_embedded_frameworks() {
    frameworks="$WORKSPACE/.struo/out/Embed/Embed.app/Frameworks"
    source="$WORKSPACE/.struo/out/RuntimeProducer/RuntimeKit.framework"
    [ -f "$source/Headers/RuntimeKit-Swift.h" ] && [ -d "$source/Modules/RuntimeKit.swiftmodule" ] || return 1
    [ -f "$source/Assets.bundle/Headers/note.txt" ] || return 1
    [ -f "$frameworks/DeveloperKit.framework/Headers/DeveloperKit-Swift.h" ] && [ -d "$frameworks/DeveloperKit.framework/Modules/DeveloperKit.swiftmodule" ] || return 1
    [ -f "$frameworks/RuntimeKit.framework/RuntimeKit" ] && [ -f "$frameworks/RuntimeKit.framework/marker.txt" ] || return 1
    [ -f "$frameworks/RuntimeKit.framework/Assets.bundle/marker.txt" ] || {
      printf '%s\n' 'embedded RuntimeKit lost resource bundle content'
      return 1
    }
    [ ! -e "$frameworks/RuntimeKit.framework/Assets.bundle/Headers" ] || {
      printf '%s\n' 'embedded RuntimeKit kept nested Headers that Xcode removes'
      return 1
    }
    [ ! -e "$frameworks/RuntimeKit.framework/Headers" ] && [ ! -e "$frameworks/RuntimeKit.framework/Modules" ] || {
      printf '%s\n' 'embedded RuntimeKit still contains build interfaces'
      return 1
    }
    codesign --verify --deep --strict "$WORKSPACE/.struo/out/Embed/Embed.app"
  }

  embed_frameworks() {
    setup_workspace
    cp -R "$REPO_ROOT/fixtures/xcode_embed_framework_headers/." "$WORKSPACE/" || return 1
    build_fixture_target Embed && check_embedded_frameworks
  }

  embed_external_framework() {
    setup_workspace
    cp -R "$REPO_ROOT/fixtures/xcode_test_framework_embeds/." "$WORKSPACE/" || return 1
    (cd "$WORKSPACE" && sh prepare.sh) || return 1
    external="$SPEC_ROOT/external"
    mkdir "$external" && cp -R "$WORKSPACE/Vendor/Shared.xcframework" "$external/" || return 1
    slice="Shared.xcframework/ios-$(uname -m)-simulator/Shared.framework"
    exposed="$external/$slice"
    mkdir -p "$exposed/Headers" "$exposed/PrivateHeaders" "$exposed/Assets.bundle/Headers" || return 1
    touch "$exposed/Headers/Public.h" "$exposed/PrivateHeaders/Private.h" "$exposed/Interface.tbd" "$exposed/marker.txt" \
      "$exposed/Assets.bundle/Headers/note.txt" "$exposed/Assets.bundle/marker.txt" || return 1

    project="$WORKSPACE/Demo.xcodeproj/project.pbxproj"
    sed -e 's|path = Vendor/Shared.xcframework; sourceTree = "<group>";|path = "'"$external"'/Shared.xcframework"; sourceTree = "<absolute>";|' \
      -e '/^  BINARY_EMBED /s/CodeSignOnCopy/CodeSignOnCopy, RemoveHeadersOnCopy/' "$project" > "$project.new" &&
      mv "$project.new" "$project" || return 1

    build_fixture_target AppTests || return 1
    out="$WORKSPACE/.struo/out"
    test_bundle="$out/AppTests/AppTests.xctest"
    [ -f "$test_bundle/AppTests" ] && [ ! -e "$test_bundle/Frameworks" ] || return 1

    build_fixture_target App || return 1
    embedded="$out/App/App.app/Frameworks/Shared.framework"
    [ -f "$embedded/Shared" ] && [ -f "$embedded/marker.txt" ] || return 1
    [ -f "$embedded/Assets.bundle/marker.txt" ] || {
      printf '%s\n' 'embedded XCFramework lost resource bundle content'
      return 1
    }
    [ ! -e "$embedded/Assets.bundle/Headers" ] || {
      printf '%s\n' 'embedded XCFramework kept nested Headers that Xcode removes'
      return 1
    }
    [ -f "$exposed/Headers/Public.h" ] && [ -f "$exposed/PrivateHeaders/Private.h" ] && [ -f "$exposed/Interface.tbd" ] || return 1
    [ ! -e "$embedded/Headers" ] && [ ! -e "$embedded/PrivateHeaders" ] && [ ! -e "$embedded/Interface.tbd" ] || {
      printf '%s\n' 'embedded XCFramework still contains build interfaces'
      return 1
    }
    codesign --verify --deep --strict "$out/App/App.app"
  }

  It 'omits only the requested embedded framework interfaces before signing'
    Skip if 'requires Xcode' xcode_unavailable
    When call embed_frameworks
    The status should be success
  End

  It 'filters an external XCFramework copy without changing the unit-test bundle'
    Skip if 'requires Xcode' xcode_unavailable
    When call embed_external_framework
    The status should be success
  End
End
