#shellcheck shell=bash

Describe 'Xcode XCFramework aliases'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  apple_toolchain_unavailable() {
    case "$(uname -s)" in
      Darwin) ;;
      *) return 0 ;;
    esac
    command -v xcrun >/dev/null 2>&1 || return 0
    return 1
  }

  copy_xcode_xcframework_import_fixture() {
    cp -R "$REPO_ROOT/fixtures/xcode_xcframework_import/." "$WORKSPACE/" || return
    mkdir -p "$WORKSPACE/Vendor" || return
    cp -R "$REPO_ROOT/fixtures/xcode_firefox_app/RustComponents.xcframework" "$WORKSPACE/Vendor/"
  }

  It 'links an external XCFramework symlink to the bundle it currently points at'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    build_retargeted_external_xcframework() (
      copy_xcode_xcframework_import_fixture || return
      local bundle="$WORKSPACE/Vendor/RustComponents.xcframework"
      local alias="$SPEC_ROOT/Aliases/RustComponents.xcframework"
      mkdir "$SPEC_ROOT/Aliases" "$SPEC_ROOT/External" || return
      ln -s "$bundle" "$alias" || return
      sed -i '' -e "s|fileRef = RUST_COMPONENTS;|fileRef = EXTERNAL_COMPONENTS;|" \
        -e '/RUST_COMPONENTS = {isa/i\
		EXTERNAL_COMPONENTS = {isa = PBXFileReference; lastKnownFileType = wrapper.xcframework; name = RustComponents.xcframework; path = "'"$alias"'"; sourceTree = "<absolute>"; };\
' "$WORKSPACE/Feature.xcodeproj/project.pbxproj" || return
      local query='MATCH (t:Target)-[:DEPENDS_ON]->(d:Target) RETURN t.id, d.id'
      local phase
      for phase in workspace external; do
        if [ "$phase" = external ]; then
          mv "$bundle" "$SPEC_ROOT/External/" || return
          rm "$alias" || return
          ln -s "$SPEC_ROOT/External/RustComponents.xcframework" "$alias" || return
        fi
        rm -rf "$WORKSPACE/.struo/out/Feature" || return
        struo build Feature --quiet > /dev/null || return
        [ -f "$WORKSPACE/.struo/out/Feature/Feature.framework/Feature" ] || return
        struo --format json query "$query" | jq -r --arg phase "$phase" '
          [.rows[]
           | select((.[0] | endswith("Feature")) and (.[1] | contains("RustComponents")))
           | .[1]
           | if contains("xcframework-refs") then "external alias"
             elif contains("Vendor") then "workspace bundle"
             else . end]
          | "\($phase): \(join(", "))"
        ' || return
      done
    )

    When call build_retargeted_external_xcframework
    The status should be success
    The stdout should equal 'workspace: workspace bundle
external: external alias'
  End

  It 'builds an external XCFramework symlink without a realpath program on PATH'
    Skip if 'apple toolchain unavailable on this host' apple_toolchain_unavailable

    build_external_xcframework_without_realpath() (
      copy_xcode_xcframework_import_fixture || return
      local external="$SPEC_ROOT/RustComponents.xcframework"
      local alias="$SPEC_ROOT/Aliases/RustComponents.xcframework"
      mv "$WORKSPACE/Vendor/RustComponents.xcframework" "$external" || return
      mkdir "$SPEC_ROOT/Aliases" || return
      ln -s "$external" "$alias" || return
      sed -i '' "s|path = RustComponents.xcframework; sourceTree = \"<group>\";|path = \"$alias\"; sourceTree = \"<absolute>\";|" \
        "$WORKSPACE/Feature.xcodeproj/project.pbxproj" || return
      mkdir "$SPEC_ROOT/bin" || return
      ln -s /usr/bin/false "$SPEC_ROOT/bin/realpath" || return
      PATH="$SPEC_ROOT/bin:$PATH" struo build Feature --quiet > /dev/null
    )

    When call build_external_xcframework_without_realpath
    The status should be success
    The path "$WORKSPACE/.struo/out/Feature/Feature.framework/Feature" should be file
  End
End
