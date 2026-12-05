#shellcheck shell=bash

Describe 'native Xcode build receipts with a mise configuration'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! /usr/bin/xcrun --find xcodebuild >/dev/null 2>&1
  }

  build_hello() {
    if ! struo build Hello --quiet > /dev/null 2> "$SPEC_ROOT/build.log"; then
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    fi
    "$WORKSPACE/.struo/out/Hello/Hello"
  }

  check_receipt() {
    if ! grep -q 'reused unchanged build receipt' "$SPEC_ROOT/build.log"; then
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    fi
  }

  exercise_receipt() (
    cp -R "$REPO_ROOT/fixtures/native_graphs/xcode-host-tool/." "$WORKSPACE/" || return
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=1 NO_COLOR=1
    export RUST_LOG=struo::commands::graph::build_receipt=debug,struo::commands::graph::analysis::graph_tools=debug

    developer_dir=$(/usr/bin/xcode-select --print-path) || return
    contents="$SPEC_ROOT/Selected.app/Contents"
    mkdir -p "$contents/Developer" || return
    for path in "$developer_dir"/*; do
      ln -s "$path" "$contents/Developer/" || return
    done
    ln -s "${developer_dir%/*}/Info.plist" "$contents/Info.plist" || return
    cp "${developer_dir%/*}/version.plist" "$contents/version.plist" || return
    export DEVELOPER_DIR="${contents%/*}"
    case "$1" in
      wrappers|shims_and_wrappers)
        wrappers="$SPEC_ROOT/wrappers"
        mkdir -p "$wrappers" || return
        export APPLE_TOOL_WRAPPER_LOG="$SPEC_ROOT/wrappers.log"
        : > "$APPLE_TOOL_WRAPPER_LOG" || return
        for tool in xcrun plutil; do
          printf '#!/bin/sh\nprintf \"%%s\\n\" \"%s\" >> \"$APPLE_TOOL_WRAPPER_LOG\"\nexec /usr/bin/%s \"$@\"\n' \
            "$tool" "$tool" > "$wrappers/$tool" || return
          chmod +x "$wrappers/$tool" || return
        done
        export PATH="$wrappers:$PATH"
        ;;
    esac
    case "$1" in
      shims|shims_and_wrappers)
        shims="$SPEC_ROOT/mise/shims"
        mkdir -p "$shims" || return
        printf '#!/bin/sh\nprintf \"incorrect tool shim: %%s\\n\" \"$0\" >&2\nexit 1\n' > "$SPEC_ROOT/mise/mise" || return
        chmod +x "$SPEC_ROOT/mise/mise" || return
        for tool in xcrun plutil; do
          ln -s ../mise "$shims/$tool" || return
        done
        export PATH="$shims:$PATH"
        ;;
    esac

    build_hello || return
    if [ -n "${wrappers:-}" ]; then
      for tool in xcrun plutil; do
        if ! grep -Fxq "$tool" "$APPLE_TOOL_WRAPPER_LOG"; then
          printf 'custom %s wrapper was not invoked\n' "$tool" >&2
          return 1
        fi
      done
    fi
    receipts=("$WORKSPACE"/.struo/build-receipts/*.json)
    if [ ! -s "${receipts[0]}" ]; then
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    fi
    build_hello && check_receipt || return
    printf 'unchanged: reused\n'

    /usr/bin/plutil -replace ProductBuildVersion -string TEST "$contents/version.plist" || return
    build_hello || return
    if grep -q 'reused unchanged build receipt' "$SPEC_ROOT/build.log" ||
      ! grep -q 'reason="host path".*version.plist' "$SPEC_ROOT/build.log"; then
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    fi
    printf 'changed Xcode version: invalidated\n'
    build_hello && check_receipt || return
    printf 'unchanged again: reused\n'
  )

  Parameters
    unmodified
    shims
    wrappers
    shims_and_wrappers
  End

  It 'reuses and invalidates receipts with the selected Xcode and PATH mode $1'
    Skip if 'Xcode is unavailable' xcode_unavailable
    When call exercise_receipt "$1"
    The status should be success
    The output should equal 'Hello from Xcode
Hello from Xcode
unchanged: reused
Hello from Xcode
changed Xcode version: invalidated
Hello from Xcode
unchanged again: reused'
  End
End
