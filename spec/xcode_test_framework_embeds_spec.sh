#shellcheck shell=bash

Describe 'Xcode unit test framework copies'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --show-sdk-path >/dev/null 2>&1
  }

  prepare_fixture() {
    setup_workspace
    cp -R "$REPO_ROOT/fixtures/xcode_test_framework_embeds/." "$WORKSPACE/" || return 1
    (cd "$WORKSPACE" && sh prepare.sh) || return 1
  }

  build_fixture_target() {
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build "$1" --format json) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err"
  }

  framework_exports() {
    xcrun nm -gjU "$1" > "$SPEC_ROOT/symbols" && grep -qx "$2" "$SPEC_ROOT/symbols"
  }

  check_link_only() {
    prepare_fixture || return 1
    build_fixture_target App || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
    out="$WORKSPACE/.struo/out"
    framework_exports "$out/App/App.app/Frameworks/Shared.framework/Shared" _shared_binary_marker || return 1
    build_fixture_target AppTests || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
    test_bundle="$out/AppTests/AppTests.xctest"
    [ -f "$test_bundle/AppTests" ] && [ ! -e "$test_bundle/Frameworks" ] || return 1
    framework_exports "$out/Shared/Shared.framework/Shared" _shared_source_marker || return 1
    echo 'test embeds neither copy; app embeds the prebuilt framework'
  }

  check_single_copy() {
    prepare_fixture || return 1
    build_fixture_target SingleTests || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
    set -- "$WORKSPACE/.struo/out/SingleTests/SingleTests.xctest/Frameworks/"*.framework
    [ "$#" -eq 1 ] && framework_exports "$1/Shared" _shared_source_marker || return 1
    echo 'test embeds only the authored source framework'
  }

  check_conflicting_copies() {
    prepare_fixture || return 1
    build_fixture_target ConflictingTests && return 1
    grep -q '`ConflictingTests`: framework bundle collision for `Shared.framework`' "$SPEC_ROOT/build.err" || return 1
    echo 'two authored copies conflict'
  }

  It 'keeps link-only dependencies out of the test bundle and embeds the authored app copy'
    Skip if 'requires an iOS Simulator SDK' xcode_unavailable
    When call check_link_only
    The status should be success
    The output should equal 'test embeds neither copy; app embeds the prebuilt framework'
  End

  It 'preserves a single authored copy in the test bundle'
    Skip if 'requires an iOS Simulator SDK' xcode_unavailable
    When call check_single_copy
    The status should be success
    The output should equal 'test embeds only the authored source framework'
  End

  It 'rejects two authored copies to the same test bundle destination'
    Skip if 'requires an iOS Simulator SDK' xcode_unavailable
    When call check_conflicting_copies
    The status should be success
    The output should equal 'two authored copies conflict'
  End
End
