#shellcheck shell=bash

Describe 'native Xcode projects in a workspace with a mise configuration'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! /usr/bin/xcrun --find xcodebuild >/dev/null 2>&1
  }

  # Struo prepares declared tools with its own mise, not the one on PATH. The
  # stand-in records each request and installs nothing.
  install_recording_mise() {
    mise_version="$(struo --format json toolchain inspect | sed -n 's/.*"mise_version":"\([^"]*\)".*/\1/p')"
    [ -n "$mise_version" ] || return 1
    managed_mise_dir="$XDG_DATA_HOME/struo/tools/mise/$mise_version"
    mkdir -p "$managed_mise_dir" || return 1
    cat > "$managed_mise_dir/mise" <<SH
#!/bin/sh
printf '%s\n' "\$*" >> '$SPEC_ROOT/mise.log'
if [ "\$1" = which ] && [ "\$4" = xcrun ] && [ -x '$SPEC_ROOT/declared/xcrun' ]; then
  printf '%s\n' '$SPEC_ROOT/declared/xcrun'
  exit 0
fi
exit 1
SH
    chmod +x "$managed_mise_dir/mise"
  }

  install_fixture() {
    fixture="$REPO_ROOT/fixtures/native_graphs/xcode-host-tool"
    cp -R "$fixture/Hello.xcodeproj" "$fixture/main.c" "$WORKSPACE/" || return
    cat > "$WORKSPACE/mise.toml" <<'TOML'
[tools]
jq = "1.8.1"
TOML
  }

  # The wrapper answers the Swift compiler lookup with a second wrapper so a
  # compile shows which compiler and SDK it received.
  install_xcrun_wrapper() {
    mkdir "$1" || return 1
    cat > "$1/xcrun" <<SH
#!/bin/sh
printf '%s\n' "\$*" >> '$SPEC_ROOT/wrapper.log'
if [ "\$*" = '--sdk macosx --find swiftc' ]; then
  printf '%s\n' '$1/swiftc'
  exit 0
fi
exec /usr/bin/xcrun "\$@"
SH
    cat > "$1/swiftc" <<SH
#!/bin/sh
printf '%s\n' "\$*" >> '$SPEC_ROOT/swiftc.log'
exec /usr/bin/xcrun --sdk macosx swiftc "\$@"
SH
    chmod +x "$1/xcrun" "$1/swiftc"
  }

  build_quietly() {
    if ! struo build "$1" --quiet > /dev/null 2> "$SPEC_ROOT/build.log"; then
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    fi
  }

  build_project() (
    install_fixture || return
    install_recording_mise || return
    export PATH=/usr/bin:/bin:/usr/sbin:/sbin STRUO_CACHE_PROVIDER=local NO_COLOR=1
    if [ "$1" = wrapper ]; then
      install_xcrun_wrapper "$SPEC_ROOT/wrapper" || return
      export PATH="$SPEC_ROOT/wrapper:$PATH"
    fi

    build_quietly Hello || return
    if [ "$1" = wrapper ]; then
      grep -Fxq 'xcodebuild -version' "$SPEC_ROOT/wrapper.log" &&
        grep -Fxq -- '--sdk macosx --show-sdk-path' "$SPEC_ROOT/wrapper.log" || return 1
    fi
    "$WORKSPACE/.struo/out/Hello/Hello"
  )

  # A user's own mise shim for `xcrun` on PATH is not covered: Struo runs the
  # `xcrun` the host resolves, as it does for every other Apple target.
  Describe 'host-selected Xcode'
    Parameters
      unmodified
      wrapper
    End

    It 'builds without asking mise for Xcode with PATH mode $1'
      Skip if 'Xcode is unavailable' xcode_unavailable
      When call build_project "$1"
      The status should be success
      The output should equal 'Hello from Xcode'
      The path "$SPEC_ROOT/mise.log" should not be exist
    End
  End

  build_authored_target() (
    install_fixture || return
    install_recording_mise || return
    cp -R "$fixture/Authored" "$WORKSPACE/" || return
    cat > "$WORKSPACE/struo.star" <<'STAR'
load("Authored/xcrun.star", "xcrun_provider")

def authored():
    apple_executable(name = "Authored", srcs = ["main.swift"], platform = "macos")
    xcrun_provider(name = "Xcrun")

directory("Authored", authored)
STAR
    install_xcrun_wrapper "$SPEC_ROOT/declared" || return
    export PATH=/usr/bin:/bin:/usr/sbin:/sbin STRUO_CACHE_PROVIDER=local NO_COLOR=1

    build_quietly Authored/Authored || return
    sdk="$(/usr/bin/xcrun --sdk macosx --show-sdk-path)" || return
    grep -F -- "-sdk $sdk -module-name Authored " "$SPEC_ROOT/swiftc.log" > /dev/null || return 1
    "$WORKSPACE/.struo/out/Authored/Authored/Authored"
  )

  It 'compiles an authored Apple target with the compiler and SDK from the declared xcrun wrapper'
    Skip if 'Xcode is unavailable' xcode_unavailable
    When call build_authored_target
    The status should be success
    The output should equal 'Hello from Swift'
  End

  build_through_xcodebuild() (
    install_fixture || return
    install_recording_mise || return
    printf '#!/bin/sh\nexit 42\n' > "$SPEC_ROOT/xcodebuild"
    chmod +x "$SPEC_ROOT/xcodebuild" || return
    export PATH=/usr/bin:/bin:/usr/sbin:/sbin STRUO_CACHE_PROVIDER=local NO_COLOR=1
    export STRUO_XCODEBUILD_PATH="$SPEC_ROOT/xcodebuild"

    if ! struo xcodebuild -- -project Hello.xcodeproj -scheme Hello -configuration Debug -quiet build \
      > /dev/null 2> "$SPEC_ROOT/build.log"; then
      cat "$SPEC_ROOT/build.log" >&2
      return 1
    fi
    "$WORKSPACE/.struo/out/Hello/Hello"
  )

  It 'routes a supported xcodebuild invocation to the Struo build'
    Skip if 'Xcode is unavailable' xcode_unavailable
    When call build_through_xcodebuild
    The status should be success
    The output should equal 'Hello from Xcode'
  End

  load_recorded_graph() (
    install_fixture || return
    install_recording_mise || return
    cp "$fixture/recorded/struo.star" "$fixture/recorded/xcode.facts.json" "$WORKSPACE/" || return
    mkdir "$SPEC_ROOT/decoy" || return
    cat > "$SPEC_ROOT/decoy/xcrun" <<SH
#!/bin/sh
printf '%s\n' "\$*" >> '$SPEC_ROOT/decoy.log'
exit 1
SH
    chmod +x "$SPEC_ROOT/decoy/xcrun" || return
    export PATH="$SPEC_ROOT/decoy:/usr/bin:/bin:/usr/sbin:/sbin"
    export DEVELOPER_DIR="$SPEC_ROOT/missing" STRUO_CACHE_PROVIDER=local NO_COLOR=1
    struo --format json query targets
  )

  It 'loads a graph from committed toolchain facts without running host xcrun'
    When call load_recorded_graph
    The status should be success
    The output should include '"name":"Hello","kind":"apple_executable"'
    The path "$SPEC_ROOT/decoy.log" should not be exist
  End
End
