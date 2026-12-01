#shellcheck shell=bash

Describe 'Xcode host-build tools'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find clang >/dev/null 2>&1
  }

  build_host_tool() {
    cp -R "$REPO_ROOT/fixtures/xcode_host_build_tool/." "$WORKSPACE/" || return 1
    struo query target Ordinary --format json > "$SPEC_ROOT/ordinary.json" || return 1
    jq -e '.kind == "apple_executable"' "$SPEC_ROOT/ordinary.json" >/dev/null || return 1
    struo query target HostTool --format json > "$SPEC_ROOT/host.json" || return 1
    jq -e '.kind == "apple_executable"' "$SPEC_ROOT/host.json" >/dev/null || return 1
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build HostTool --format json) > "$SPEC_ROOT/build.json" || return 1
    "$WORKSPACE/.struo/out/HostTool/HostTool"
  }

  build_macro_client() {
    cp -R "$REPO_ROOT/fixtures/xcode_host_build_tool/." "$WORKSPACE/" || return 1
    struo query target Client --format json > "$SPEC_ROOT/client.json" || return 1
    jq -e '(.dependency_edges.build_tools | sort) == ["HostPlugin", "HostTool"] and ((.deps // []) | length == 0)' "$SPEC_ROOT/client.json" >/dev/null || return 1
    struo query target HostPlugin --format json > "$SPEC_ROOT/plugin.json" || return 1
    jq -e '.attrs._xcode_macro_modules == ["DemoMacros", "AnotherModule"]' "$SPEC_ROOT/plugin.json" >/dev/null || return 1
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build Client --format json) > "$SPEC_ROOT/build.json" || return 1
    [ "$(cat "$WORKSPACE/.struo/out/Client/host-ran.txt")" = ran ] || return 1
    "$WORKSPACE/.struo/out/Client/Client"
  }

  It 'imports and builds a standalone C-only host tool'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_host_tool
    The status should be success
  End

  It 'loads only the declared host compiler plug-in and runs the separate client'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_macro_client
    The status should be success
    The output should equal '42'
  End
End
