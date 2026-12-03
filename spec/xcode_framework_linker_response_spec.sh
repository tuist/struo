#shellcheck shell=bash

Describe 'Xcode Swift framework linker response files'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  prepare_framework() {
    cp -R "$REPO_ROOT/fixtures/xcode_framework_linker_response/." "$WORKSPACE/"
    framework="$WORKSPACE/.struo/out/HeaderKit/HeaderKit.framework"
  }

  build_framework() {
    struo --format json build HeaderKit >/dev/null || return
    grep -q '@interface Marker' "$framework/Headers/HeaderKit-Swift.h" || return
    xcrun otool -l "$framework/HeaderKit" | grep -F "path @loader_path/$1 Frameworks (offset"
  }

  rebuild_framework() {
    mv "$WORKSPACE/Linker Flags.resp" "$WORKSPACE/Content.rsp" || return
    printf '%s\n' '@Content.rsp' > "$WORKSPACE/Linker Flags.resp"
    build_framework Response || return
    printf '%s\n' '-Wl,-rpath,"@loader_path/Edited Frameworks"' > "$WORKSPACE/Content.rsp"
    build_framework Edited || return
    ! xcrun otool -l "$framework/HeaderKit" | grep -qF 'path @loader_path/Response Frameworks (offset'
  }

  rebuild_nested_project() {
    mkdir -p "$WORKSPACE/Project/Flags" || return
    cp -R "$REPO_ROOT/fixtures/xcode_framework_linker_response/." "$WORKSPACE/Project/" || return
    printf '%s\n' '[[target]]' 'name = "Project"' 'kind = "xcode_workspace"' '[target.attrs]' 'project = "Project/HeaderKit.xcodeproj"' > "$WORKSPACE/struo.toml"
    rm "$WORKSPACE/Project/struo.toml" || return
    mkdir -p "$WORKSPACE/Project/Vendor" "$WORKSPACE/Vendor" || return
    printf '%s\n' 'int project_payload(void) { return 37; }' > "$SPEC_ROOT/project_payload.c"
    printf '%s\n' 'int workspace_decoy(void) { return 91; }' > "$SPEC_ROOT/workspace_decoy.c"
    xcrun --sdk iphonesimulator clang -target "$(uname -m)-apple-ios17.0-simulator" -c "$SPEC_ROOT/project_payload.c" -o "$SPEC_ROOT/project_payload.o" || return
    xcrun --sdk iphonesimulator clang -target "$(uname -m)-apple-ios17.0-simulator" -c "$SPEC_ROOT/workspace_decoy.c" -o "$SPEC_ROOT/workspace_decoy.o" || return
    xcrun libtool -static -o "$WORKSPACE/Project/Vendor/libPayload.a" "$SPEC_ROOT/project_payload.o" || return
    xcrun libtool -static -o "$WORKSPACE/Vendor/libPayload.a" "$SPEC_ROOT/workspace_decoy.o" || return
    printf '%s\n' 'OTHER_LDFLAGS = $(inherited) @Flags/outer.resp' > "$WORKSPACE/Project/LinkSettings.xcconfig"
    printf '%s\n' '@inner.resp' > "$WORKSPACE/Project/Flags/outer.resp"
    printf '%s\n' '-Wl,-rpath,"@loader_path/Response Frameworks"' '-Xlinker -force_load -Xlinker Vendor/libPayload.a' > "$WORKSPACE/Project/inner.resp"
    printf '%s\n' '-Wl,-rpath,"@loader_path/Wrong Workspace Frameworks"' > "$WORKSPACE/inner.resp"
    printf '%s\n' '-Wl,-rpath,"@loader_path/Wrong Containing Frameworks"' > "$WORKSPACE/Project/Flags/inner.resp"
    framework="$WORKSPACE/.struo/out/HeaderKit/HeaderKit.framework"
    build_framework Response || return
    xcrun nm -gjU "$framework/HeaderKit" > "$SPEC_ROOT/response-symbols" || return
    grep -qx '_project_payload' "$SPEC_ROOT/response-symbols" || return
    ! grep -qx '_workspace_decoy' "$SPEC_ROOT/response-symbols" || return
    printf '%s\n' '-Wl,-rpath,"@loader_path/Edited Frameworks"' '-Xlinker -force_load -Xlinker Vendor/libPayload.a' > "$WORKSPACE/Project/inner.resp"
    build_framework Edited || return
    ! xcrun otool -l "$framework/HeaderKit" | grep -qF '@loader_path/Wrong ' || return
    xcrun nm -gjU "$framework/HeaderKit" > "$SPEC_ROOT/response-symbols" || return
    grep -qx '_project_payload' "$SPEC_ROOT/response-symbols" || return
    ! grep -qx '_workspace_decoy' "$SPEC_ROOT/response-symbols"
  }

  It 'resolves nested includes and archive operands from the native project directory, preserving runtime rpaths'
    Skip if 'requires Xcode' xcode_unavailable
    When call rebuild_nested_project
    The status should be success
    The stdout should include 'path @loader_path/Response Frameworks (offset'
    The stdout should include 'path @loader_path/Edited Frameworks (offset'
  End

  It 'links with nested response flags and relinks when the inner file changes'
    Skip if 'requires Xcode' xcode_unavailable
    prepare_framework

    When call rebuild_framework
    The status should be success
    The stdout should include 'path @loader_path/Response Frameworks (offset'
    The stdout should include 'path @loader_path/Edited Frameworks (offset'
  End

  It 'links with the equivalent inline linker flags'
    Skip if 'requires Xcode' xcode_unavailable
    prepare_framework
    printf '%s\n' 'OTHER_LDFLAGS = $(inherited) "-Wl,-rpath,@loader_path/Response Frameworks"' > "$WORKSPACE/LinkSettings.xcconfig"

    When call build_framework Response
    The status should be success
    The stdout should include 'path @loader_path/Response Frameworks (offset'
  End

  It 'rejects a response file that names a different Swift header output'
    Skip if 'requires Xcode' xcode_unavailable
    prepare_framework
    printf '%s\n' '-emit-objc-header-path="Alternate Header.h"' > "$WORKSPACE/Linker Flags.resp"

    When call struo --format json build HeaderKit
    The status should equal 2
    The stderr should include '"attribute":"linkopts"'
    The stderr should include "can override the framework's managed header"
  End
End
