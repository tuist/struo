#shellcheck shell=bash

Describe 'Xcode reproducible links'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  debug_app_links_reproducibly() {
    cp -R "$REPO_ROOT/fixtures/xcode_wrapper_resources/." "$WORKSPACE/"
    perl -pi -e 's/SWIFT_VERSION = 5.0;/SWIFT_VERSION = 5.0; SWIFT_OPTIMIZATION_LEVEL = "-Onone";/' "$WORKSPACE/ThemeApp.xcodeproj/project.pbxproj"
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 "$STRUO_BIN" -C "$WORKSPACE" --format json build ThemeApp --verify-reproducible) > "$WORKSPACE/verify.json" 2> "$WORKSPACE/verify.err" || { cat "$WORKSPACE/verify.err"; return 1; }
    grep -q '"reproducible":true' "$WORKSPACE/verify.json" || { cat "$WORKSPACE/verify.json"; return 1; }
  }

  build_clang_app() {
    cp -R "$REPO_ROOT/fixtures/xcode_wrapper_resources/." "$WORKSPACE/"
    rm "$WORKSPACE/main.swift"
    perl -pi -e 's/path = main\.swift;/path = main.m; explicitFileType = sourcecode.cpp.objcpp;/' "$WORKSPACE/ThemeApp.xcodeproj/project.pbxproj"
    cat > "$WORKSPACE/main.m" <<'EOF'
#import <Foundation/Foundation.h>
#include <iostream>
int main() {
    @autoreleasepool {
        std::cout << [@"Objective-C++ app" UTF8String] << '\n';
    }
}
EOF
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 "$STRUO_BIN" -C "$WORKSPACE" --format json build ThemeApp) > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" || { cat "$WORKSPACE/build.err"; return 1; }
    "$WORKSPACE/.struo/out/ThemeApp/ThemeApp.app/Contents/MacOS/ThemeApp"
  }

  build_clang_app_with_static_dependencies() {
    cat > "$WORKSPACE/struo.star" <<'EOF'
apple_library(name = "SwiftCode", srcs = ["helper.swift"], platform = "macos")

apple_library(name = "CxxCode", srcs = ["helper.cpp"], platform = "macos")

apple_application(
    name = "Host",
    srcs = ["main.c"],
    deps = ["SwiftCode", "CxxCode"],
    platform = "macos",
    bundle_id = "dev.struo.host",
    linkopts = ["-Wl,-rpath,optional.dylib"],
)
EOF
    cat > "$WORKSPACE/helper.swift" <<'EOF'
@_cdecl("swift_size")
public func swiftSize(_ n: Int) -> Int { String(repeating: "z", count: n).count }
EOF
    cat > "$WORKSPACE/helper.cpp" <<'EOF'
#include <string>
extern "C" long cxx_size(long n) { return std::string(n, 'z').size(); }
EOF
    cat > "$WORKSPACE/main.c" <<'EOF'
#include <stdio.h>
long swift_size(long);
long cxx_size(long);
int main(int argc, char **argv) { printf("%ld\n", swift_size(40 + argc) + cxx_size(argc)); }
EOF
    build_native_host || return 1
    otool -l "$WORKSPACE/.struo/out/Host/Host.app/Contents/MacOS/Host" | grep -F 'path optional.dylib (offset ' >/dev/null
  }

  build_native_host() {
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 "$STRUO_BIN" -C "$WORKSPACE" --format json build Host) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || { cat "$SPEC_ROOT/build.err"; return 1; }
    "$WORKSPACE/.struo/out/Host/Host.app/Contents/MacOS/Host"
  }

  retain_forwarded_archive_input() {
    cat > "$WORKSPACE/struo.star" <<'EOF'
apple_application(
    name = "Host",
    srcs = ["main.c"],
    platform = "macos",
    bundle_id = "dev.struo.host",
    linkopts = ["-Wl,-force_load,libHelper.a", "-lc++", "-Xlinker", "-rpath", "-Xlinker", "optional.dylib"],
)
EOF
    cat > "$WORKSPACE/main.c" <<'EOF'
#include <stdio.h>
long imported_size(long);
int main(void) { printf("%ld\n", imported_size(40)); }
EOF
    for n in 1 2; do
      printf '#include <string>\nextern "C" long imported_size(long n) { return std::string(n + %s, '\''z'\'').size(); }\n' "$n" > "$SPEC_ROOT/imported.cpp"
      (close_shellspec_fds; xcrun clang++ -mmacosx-version-min=13.0 -c "$SPEC_ROOT/imported.cpp" -o "$SPEC_ROOT/imported.o" && xcrun libtool -static -o "$WORKSPACE/libHelper.a" "$SPEC_ROOT/imported.o") || return 1
      build_native_host || return 1
    done
    otool -l "$WORKSPACE/.struo/out/Host/Host.app/Contents/MacOS/Host" | grep -F 'path optional.dylib (offset ' >/dev/null || return 1
    (close_shellspec_fds; "$STRUO_BIN" -C "$WORKSPACE" --format json query evidence Host:build) > "$SPEC_ROOT/evidence.json" || return 1
    jq -e 'any(.[]; any(.input_fingerprint.components[]?; .category == "source" and .label == "libHelper.a"))' "$SPEC_ROOT/evidence.json" >/dev/null
  }

  build_system_extension() {
    mkdir "$WORKSPACE/Host.xcodeproj"
    cat > "$WORKSPACE/Host.xcodeproj/project.pbxproj" <<'EOF'
{
 archiveVersion = 1;
 objectVersion = 56;
 objects = {
  ROOT = {isa = PBXProject; mainGroup = GROUP; buildConfigurationList = APP_CONFIGS; targets = (APP, EXT); };
  GROUP = {isa = PBXGroup; sourceTree = "<group>"; children = (APP_MAIN, EXT_MAIN, EXT_PRODUCT); };
  APP_MAIN = {isa = PBXFileReference; path = app.c; sourceTree = "<group>"; };
  EXT_MAIN = {isa = PBXFileReference; path = extension.c; sourceTree = "<group>"; };
  EXT_PRODUCT = {isa = PBXFileReference; path = dev.struo.helper.systemextension; sourceTree = BUILT_PRODUCTS_DIR; };
  APP_FILE = {isa = PBXBuildFile; fileRef = APP_MAIN; };
  EXT_FILE = {isa = PBXBuildFile; fileRef = EXT_MAIN; };
  EMBED_FILE = {isa = PBXBuildFile; fileRef = EXT_PRODUCT; };
  APP_SOURCES = {isa = PBXSourcesBuildPhase; files = (APP_FILE); };
  EXT_SOURCES = {isa = PBXSourcesBuildPhase; files = (EXT_FILE); };
  EMBED = {isa = PBXCopyFilesBuildPhase; dstSubfolderSpec = 16; dstPath = "$(SYSTEM_EXTENSIONS_FOLDER_PATH)"; files = (EMBED_FILE); };
  APP_CONFIGS = {isa = XCConfigurationList; buildConfigurations = (APP_DEBUG); defaultConfigurationName = Debug; };
  EXT_CONFIGS = {isa = XCConfigurationList; buildConfigurations = (EXT_DEBUG); defaultConfigurationName = Debug; };
  APP_DEBUG = {isa = XCBuildConfiguration; name = Debug; buildSettings = {SDKROOT = macosx; MACOSX_DEPLOYMENT_TARGET = 13.0; PRODUCT_NAME = Host; PRODUCT_BUNDLE_IDENTIFIER = dev.struo.host; GENERATE_INFOPLIST_FILE = YES; }; };
  EXT_DEBUG = {isa = XCBuildConfiguration; name = Debug; buildSettings = {PRODUCT_NAME = dev.struo.helper; PRODUCT_BUNDLE_IDENTIFIER = dev.struo.helper; GENERATE_INFOPLIST_FILE = YES; }; };
  APP = {isa = PBXNativeTarget; name = Host; productType = "com.apple.product-type.application"; buildConfigurationList = APP_CONFIGS; buildPhases = (APP_SOURCES, EMBED); dependencies = (); };
  EXT = {isa = PBXNativeTarget; name = Helper; productType = "com.apple.product-type.system-extension"; productReference = EXT_PRODUCT; buildConfigurationList = EXT_CONFIGS; buildPhases = (EXT_SOURCES); dependencies = (); };
 };
 rootObject = ROOT;
}
EOF
    printf '%s\n' 'int main(void) { return 0; }' > "$WORKSPACE/app.c"
    printf '#include <stdio.h>\nint main(void) { puts("extension v1"); }\n' > "$WORKSPACE/extension.c"
    build_native_host || return 1
    host="$WORKSPACE/.struo/out/Host/Host.app"
    extension="$host/Contents/Library/SystemExtensions/dev.struo.helper.systemextension/Contents"
    /usr/libexec/PlistBuddy -c 'Print CFBundlePackageType' "$extension/Info.plist" || return 1
    "$extension/MacOS/dev.struo.helper" || return 1
    rm -rf "$WORKSPACE/.struo/out"
    build_native_host || return 1
    jq -e '.cache == "hit"' "$SPEC_ROOT/build.json" >/dev/null || return 1
    "$extension/MacOS/dev.struo.helper" || return 1
    perl -pi -e 's/extension v1/extension v2/' "$WORKSPACE/extension.c"
    build_native_host || return 1
    "$extension/MacOS/dev.struo.helper" && codesign --verify --deep --strict "$host" || return 1
    perl -pi -e 'if (/^  APP =/) { s/APP_SOURCES, EMBED/APP_SOURCES/; s/dependencies = \(\)/dependencies = (EXT_DEP)/; } s/^  EXT =/  EXT_DEP = {isa = PBXTargetDependency; target = EXT; };\n  EXT =/' "$WORKSPACE/Host.xcodeproj/project.pbxproj"
    perl -pi -e 's/extension v2/extension v3/' "$WORKSPACE/extension.c"
    build_native_host && [ ! -e "$extension" ] || return 1
    "$WORKSPACE/.struo/out/Helper/dev.struo.helper.systemextension/Contents/MacOS/dev.struo.helper"
  }

  It 'links an -Onone app to the same executable in independent cold builds'
    Skip if 'requires Xcode' xcode_unavailable
    When call debug_app_links_reproducibly
    The status should be success
    The output should equal ''
  End

  It 'builds and links a native Xcode application without Swift sources'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_clang_app
    The status should be success
    The output should equal 'Objective-C++ app'
  End

  It 'embeds a macOS system extension selected by the copy phase'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_system_extension
    The status should be success
    The lines of output should equal 5
    The line 1 of output should equal 'SYSX'
    The line 2 of output should equal 'extension v1'
    The line 3 of output should equal 'extension v1'
    The line 4 of output should equal 'extension v2'
    The line 5 of output should equal 'extension v3'
  End

  It 'links the Swift and C++ runtimes needed by static dependencies of a C application'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_clang_app_with_static_dependencies
    The status should be success
    The output should equal '42'
  End

  It 'tracks a C++ archive named in forwarded Clang link flags'
    Skip if 'requires Xcode' xcode_unavailable
    When call retain_forwarded_archive_input
    The status should be success
    The lines of output should equal 2
    The line 1 of output should equal '41'
    The line 2 of output should equal '42'
  End
End
