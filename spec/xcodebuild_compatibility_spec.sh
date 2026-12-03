#shellcheck shell=bash

Describe 'xcodebuild compatibility'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  install_system_xcodebuild() {
    mkdir -p "$WORKSPACE/tools"
    cat > "$WORKSPACE/tools/xcodebuild" <<'SH'
#!/bin/sh
printf '%s\n' "$*"
exit "${XCODEBUILD_EXIT_CODE:-0}"
SH
    chmod +x "$WORKSPACE/tools/xcodebuild"
  }

  It 'passes unsupported invocations through without a Struo trailer'
    install_system_xcodebuild

    When call env PATH="$WORKSPACE/tools:$PATH" "$STRUO_BIN" -C "$WORKSPACE" xcodebuild -- -showBuildSettings
    The status should be success
    The stdout should equal '-showBuildSettings'
    The stderr should not include 'cache '
  End

  Describe 'relative native tool paths'
    Parameters
      'STRUO_XCODEBUILD_PATH=./xcodebuild'
      "PATH=.:$PATH"
    End

    It 'runs the selected executable in the selected workspace'
      install_system_xcodebuild
      printf '#!/bin/sh\ncat build-settings.txt\n' > "$WORKSPACE/tools/xcodebuild"
      printf 'selected workspace settings\n' > "$WORKSPACE/build-settings.txt"
      printf '#!/bin/sh\nexit 42\n' > "$WORKSPACE/xcodebuild"
      chmod +x "$WORKSPACE/xcodebuild"
      cd "$WORKSPACE/tools" || return

      When call env -u STRUO_XCODEBUILD_PATH "$1" "$STRUO_BIN" -C "$WORKSPACE" xcodebuild -- -showBuildSettings
      The status should be success
      The stdout should equal 'selected workspace settings'
      The stderr should equal ''
    End
  End

  It 'preserves the system xcodebuild exit status for unsupported invocations'
    install_system_xcodebuild

    When call env XCODEBUILD_EXIT_CODE=17 PATH="$WORKSPACE/tools:$PATH" "$STRUO_BIN" -C "$WORKSPACE" xcodebuild -- -showBuildSettings
    The status should be failure
    The status should equal 17
    The stdout should equal '-showBuildSettings'
  End
End
