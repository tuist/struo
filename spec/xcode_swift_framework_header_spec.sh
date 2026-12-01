#shellcheck shell=bash

Describe 'Xcode Swift framework header settings'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  prepare_framework() {
    cp -R "$REPO_ROOT/fixtures/xcode_swift_framework_header/." "$WORKSPACE/"
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "Headers"
kind = "xcode_workspace"
[target.attrs]
project = "HeaderSettings.xcodeproj"
TOML
    printf '%s\n' "$@" > "$WORKSPACE/HeaderSettings.xcconfig"
  }

  It 'installs only the specified Objective-C header name'
    Skip if 'requires Xcode' xcode_unavailable
    prepare_framework 'PRODUCT_MODULE_NAME = HeaderKit'

    rename_header() {
      struo --format json build InventedFramework || return
      test -f "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Headers/HeaderKit-Swift.h" || return
      touch "$WORKSPACE/.struo/out/InventedFramework/SwiftInterfaceHeader/Unrelated.h" || return
      printf '%s\n' 'HEADER_SUFFIX = PublicAPI' 'SWIFT_OBJC_INTERFACE_HEADER_NAME = $(SWIFT_MODULE_NAME)-$(HEADER_SUFFIX).h' > "$WORKSPACE/HeaderSettings.xcconfig"
      struo --format json build InventedFramework
    }

    When call rename_header
    The status should be success
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Headers/InventedFramework-PublicAPI.h" should be file
    The path "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Headers/HeaderKit-Swift.h" should not be exist
    The path "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Headers/Unrelated.h" should not be exist
    The contents of file "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Modules/module.modulemap" should include 'header "InventedFramework-PublicAPI.h"'
  End

  It 'does not install a header when Xcode explicitly disables installation'
    Skip if 'requires Xcode' xcode_unavailable
    prepare_framework 'INSTALL_HEADER = NO' 'SWIFT_INSTALL_OBJC_HEADER = $(INSTALL_HEADER)' 'SWIFT_OBJC_INTERFACE_HEADER_NAME = PublicAPI.h'

    restore_disabled_header_installation() {
      struo --format json build InventedFramework >/dev/null || return
      printf '%s\n' 'SWIFT_OBJC_INTERFACE_HEADER_NAME = PublicAPI.h' > "$WORKSPACE/HeaderSettings.xcconfig"
      struo --format json build InventedFramework >/dev/null || return
      printf '%s\n' 'INSTALL_HEADER = NO' 'SWIFT_INSTALL_OBJC_HEADER = $(INSTALL_HEADER)' 'SWIFT_OBJC_INTERFACE_HEADER_NAME = PublicAPI.h' > "$WORKSPACE/HeaderSettings.xcconfig"
      struo --format json build InventedFramework
    }

    When call restore_disabled_header_installation
    The status should be success
    The stdout should include '"status":"completed"'
    The stdout should include '"cache":"hit"'
    The path "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Headers/PublicAPI.h" should not be exist
    The path "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Headers/InventedFramework-Swift.h" should not be exist
    The contents of file "$WORKSPACE/.struo/out/InventedFramework/InventedFramework.framework/Modules/module.modulemap" should not include 'header '
  End

  It 'makes Swift interface dependencies available to Objective-C clients'
    Skip if 'requires Xcode' xcode_unavailable
    prepare_framework ''
    sed 's/(SOURCES, RESOURCES)/(SOURCES)/' "$WORKSPACE/HeaderSettings.xcodeproj/project.pbxproj" > "$WORKSPACE/no-resources.pbxproj"
    mv "$WORKSPACE/no-resources.pbxproj" "$WORKSPACE/HeaderSettings.xcodeproj/project.pbxproj"

    When call struo --format json build Consumer
    The status should be success
    The stdout should include '"status":"completed"'
    The stderr should equal ''
    The path "$WORKSPACE/.struo/out/Models/Unrelated.a" should not be exist
  End
End
