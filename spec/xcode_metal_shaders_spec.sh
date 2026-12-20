#shellcheck shell=bash

Describe 'Xcode Metal shaders'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  metal_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --sdk iphonesimulator --find metal >/dev/null 2>&1
  }

  shader_functions() {
    (
      close_shellspec_fds
      cd "$WORKSPACE" && STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0 struo build App --format json
    ) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" < /dev/null || { tail -20 "$SPEC_ROOT/build.err"; return 1; }
    xcrun metal-nm "$WORKSPACE/.struo/out/App/App.app/default.metallib" | awk '{ print $NF }'
  }

  compile_shaders() {
    cp -R "$REPO_ROOT/fixtures/xcode_metal_shaders/." "$WORKSPACE/" || return 1
    shader_functions || return 1
    printf '%s\n' '#define TINT_FUNCTION tinted' > "$WORKSPACE/Shaders/ShaderNames.h" || return 1
    shader_functions
  }

  It 'links the target Metal sources into the app default library'
    Skip if 'requires Xcode with the Metal toolchain' metal_unavailable
    When call compile_shaders
    The status should be success
    The line 1 of output should equal 'tint'
    The line 2 of output should equal 'tinted'
  End
End
