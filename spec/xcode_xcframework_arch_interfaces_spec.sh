#shellcheck shell=bash

Describe 'Xcode XCFramework interfaces of other architectures'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || [ "$(uname -m)" != arm64 ] || ! xcrun --sdk iphonesimulator --find swiftc >/dev/null 2>&1
  }

  widget_symbols() {
    (
      close_shellspec_fds
      cd "$WORKSPACE" && STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0 struo build Widget --format json
    ) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" < /dev/null || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
    xcrun nm -gjU "$WORKSPACE/.struo/out/Widget/Widget.framework/Widget" | grep '^_support_'
  }

  build_widget() {
    cp -R "$REPO_ROOT/fixtures/xcode_xcframework_arch_interfaces/." "$WORKSPACE/" || return 1
    (cd "$WORKSPACE" && sh prepare.sh) > "$SPEC_ROOT/prepare.log" 2>&1 || { cat "$SPEC_ROOT/prepare.log"; return 1; }
    widget_symbols
  }

  It 'keeps a module only another architecture imports out of the arm64 build'
    Skip if 'requires Xcode on Apple silicon' xcode_unavailable
    When call build_widget
    The status should be success
    The output should equal '_support_absent'
  End
End
