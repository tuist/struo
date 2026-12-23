#shellcheck shell=bash

Describe 'Apple simulator selection'
  macos_runtime_unavailable() {
    [ "$(uname -s)" != "Darwin" ]
  }

  run_simulator_test() (
    trap cleanup_workspace EXIT
    setup_workspace || return 1
    local fixture="$REPO_ROOT/fixtures/apple_simulator_selection"
    local tools="$WORKSPACE/usr/bin" tool
    mkdir -p "$tools" || return 1
    cp "$fixture/struo.star" "$fixture/AppTests.swift" "$WORKSPACE/" || return 1
    for tool in sh xcrun swiftc codesign; do
      { printf '#!%s\n' "$SPEC_PYTHON3"; cat "$fixture/tools.py"; } > "$tools/$tool" || return 1
      chmod +x "$tools/$tool" || return 1
    done

    env -i HOME="$HOME" XDG_CACHE_HOME="$XDG_CACHE_HOME" XDG_STATE_HOME="$XDG_STATE_HOME" \
      XDG_DATA_HOME="$XDG_DATA_HOME" XDG_CONFIG_HOME="$XDG_CONFIG_HOME" \
      XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR" PATH="$tools:/usr/bin:/bin" STRUO_CHANGE_TRACKER=0 NO_COLOR=1 \
      "$@" "$STRUO_BIN" -C "$WORKSPACE" test AppTests >"$WORKSPACE/test.log" 2>&1 || {
      cat "$WORKSPACE/test.log" >&2
      return 1
    }
    cat "$WORKSPACE/simctl.log"
  )

  It 'selects and passes the discovered simulator ID with a shell that has no default PATH'
    Skip if 'Apple test runtimes require macOS' macos_runtime_unavailable

    When call run_simulator_test
    The status should be success
    The line 1 of stdout should eq 'list runtimes available'
    The line 2 of stdout should eq 'list devices available'
    The line 3 of stdout should eq 'spawn AAAAAAAA-AAAA-AAAA-AAAA-AAAAAAAAAAAA'
    The lines of stdout should eq 3
  End

  It 'passes an explicit simulator ID without looking up runtimes or devices'
    Skip if 'Apple test runtimes require macOS' macos_runtime_unavailable

    When call run_simulator_test STRUO_APPLE_SIMULATOR_UDID=BBBBBBBB-BBBB-BBBB-BBBB-BBBBBBBBBBBB
    The status should be success
    The stdout should eq 'spawn BBBBBBBB-BBBB-BBBB-BBBB-BBBBBBBBBBBB'
  End
End
