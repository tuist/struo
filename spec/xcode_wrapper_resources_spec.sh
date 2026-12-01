#shellcheck shell=bash

Describe 'Xcode wrapper resources'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  build_theme_app() {
    cp -R "$REPO_ROOT/fixtures/xcode_wrapper_resources/." "$WORKSPACE/"
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 "$STRUO_BIN" -C "$WORKSPACE" build ThemeApp --format json) > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" || { cat "$WORKSPACE/build.err"; return 1; }
    resources="$(find "$WORKSPACE/.struo/out" -type d -path '*/ThemeApp.app/Contents/Resources' | head -n 1)"
    (cd "$resources" && find . \( -path './*.theme/*' -o -path './*.rtfd/*' \) -type f | sort)
  }

  It 'copies wrapper directories into the bundle like folder references'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_theme_app
    The status should be success
    The output should equal "./Credits.rtfd/TXT.rtf
./Gray.theme/Info.plist
./Gray.theme/stylesheet.css
./Plum.theme/Info.plist
./Plum.theme/stylesheet.css
./Sepia.theme/Info.plist
./Sepia.theme/stylesheet.css"
  End

  prepare_external_bundles() {
    cp -R "$REPO_ROOT/fixtures/xcode_wrapper_resources/." "$WORKSPACE/" || return
    mkdir -p "$SPEC_ROOT/Selected.bundle/Nested" "$SPEC_ROOT/Unused.bundle" "$WORKSPACE/Local.bundle" "$WORKSPACE/OtherLocal.bundle" "$WORKSPACE/Extras/Excluded.bundle" || return
    ln -s Selected.bundle "$SPEC_ROOT/Alias.bundle" || return
    printf 'external\n' > "$SPEC_ROOT/Selected.bundle/Nested/message.txt" || return
    printf 'unused\n' > "$SPEC_ROOT/Unused.bundle/message.txt" || return
    printf 'local\n' > "$WORKSPACE/Local.bundle/message.txt" || return
    printf 'other\n' > "$WORKSPACE/OtherLocal.bundle/message.txt" || return
    printf 'excluded\n' > "$WORKSPACE/Extras/Excluded.bundle/message.txt" || return
    python3 - "$WORKSPACE/ThemeApp.xcodeproj/project.pbxproj" "$SPEC_ROOT" <<'PYTHON'
from pathlib import Path
import sys

project, external = map(Path, sys.argv[1:])
external = external.resolve()
document = project.read_text()
document = document.replace('targets = (APP)', 'targets = (APP, OTHER)')
document = document.replace('children = (MAIN, THEMES, CREDITS)', 'children = (MAIN, SELECTED, ALIAS, UNUSED, LOCAL, OTHER_LOCAL, EXCLUDED)')
document = document.replace('files = (GRAY_RESOURCE, PLUM_RESOURCE, SEPIA_RESOURCE, CREDITS_RESOURCE)', 'files = (SELECTED_RESOURCE, ALIAS_RESOURCE, LOCAL_RESOURCE, EXCLUDED_RESOURCE)')
document = document.replace('PRODUCT_NAME = ThemeApp;', 'PRODUCT_NAME = "$(TARGET_NAME)";')
workspace = project.parent.parent.resolve()
document = document.replace('CODE_SIGNING_ALLOWED = NO;', f'CODE_SIGNING_ALLOWED = NO; EXCLUDED_SOURCE_FILE_NAMES = "Extras/Excluded.bundle Local.bundle"; INCLUDED_SOURCE_FILE_NAMES = "{workspace}/./Local.bundle";')
document = document.replace('  APP =', f'''
  SELECTED = {{isa = PBXFileReference; lastKnownFileType = wrapper.cfbundle; path = "{external}/Selected.bundle"; sourceTree = "<absolute>"; }};
  ALIAS = {{isa = PBXFileReference; lastKnownFileType = wrapper.cfbundle; path = "$(SRCROOT)/../Alias.bundle/"; sourceTree = "<absolute>"; }};
  UNUSED = {{isa = PBXFileReference; lastKnownFileType = wrapper.cfbundle; path = "{external}/Unused.bundle"; sourceTree = "<absolute>"; }};
  LOCAL = {{isa = PBXFileReference; lastKnownFileType = wrapper.cfbundle; path = "{workspace}/./Local.bundle"; sourceTree = "<absolute>"; }};
  OTHER_LOCAL = {{isa = PBXFileReference; lastKnownFileType = wrapper.cfbundle; path = OtherLocal.bundle; sourceTree = "<group>"; }};
  EXCLUDED = {{isa = PBXFileReference; lastKnownFileType = wrapper.cfbundle; path = "$(PROJECT_DIR)/Extras/Excluded.bundle"; sourceTree = "<absolute>"; }};
  SELECTED_RESOURCE = {{isa = PBXBuildFile; fileRef = SELECTED; }};
  ALIAS_RESOURCE = {{isa = PBXBuildFile; fileRef = ALIAS; }};
  LOCAL_RESOURCE = {{isa = PBXBuildFile; fileRef = LOCAL; }};
  EXCLUDED_RESOURCE = {{isa = PBXBuildFile; fileRef = EXCLUDED; }};
  OTHER_LOCAL_RESOURCE = {{isa = PBXBuildFile; fileRef = OTHER_LOCAL; }};
  OTHER_SOURCE = {{isa = PBXBuildFile; fileRef = MAIN; }};
  OTHER_SOURCES = {{isa = PBXSourcesBuildPhase; files = (OTHER_SOURCE); }};
  OTHER_RESOURCES = {{isa = PBXResourcesBuildPhase; files = (OTHER_LOCAL_RESOURCE); }};
  OTHER = {{isa = PBXNativeTarget; name = Other; productType = "com.apple.product-type.application"; buildConfigurationList = CONFIGS; buildPhases = (OTHER_SOURCES, OTHER_RESOURCES); dependencies = (); }};
  APP =''')
project.write_text(document)
PYTHON
  }

  build_external_bundles() {
    prepare_external_bundles || return
    for target in ThemeApp Other; do
      struo query target "$target" --format json > "$WORKSPACE/target.json" || return
      jq -c --arg selected "$(cd "$SPEC_ROOT" && pwd -P)/Selected.bundle" --arg alias "$(cd "$WORKSPACE" && pwd -P)/../Alias.bundle" '
        [.attrs.resources, .attrs.structured_resources]
        | map((. // []) | map(if . == $selected then "<external>/Selected.bundle" elif . == $alias then "<external>/Alias.bundle" else . end))
      ' "$WORKSPACE/target.json" || return
    done
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build --all --format json) > "$WORKSPACE/build.json" 2> "$WORKSPACE/build.err" || { cat "$WORKSPACE/build.err"; return 1; }
    for target in ThemeApp Other; do
      app="$WORKSPACE/.struo/out/$target/$target.app"
      [ -d "$app" ] || return 1
      (cd "$app" && find . \( -name '*.bundle' -o -path '*.bundle/*' -type f \) | sort) || return
    done
    resources="$WORKSPACE/.struo/out/ThemeApp/ThemeApp.app/Contents/Resources"
    cat "$resources/Selected.bundle/Nested/message.txt" "$resources/Alias.bundle/Nested/message.txt"
  }

  It 'copies only phase-selected external bundles and preserves their nested files'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_external_bundles
    The status should be success
    The output should equal '[["<external>/Selected.bundle","<external>/Alias.bundle","Local.bundle"],["<external>/Selected.bundle","<external>/Alias.bundle","Local.bundle"]]
[["OtherLocal.bundle"],["OtherLocal.bundle"]]
./Contents/Resources/Alias.bundle
./Contents/Resources/Alias.bundle/Nested/message.txt
./Contents/Resources/Local.bundle
./Contents/Resources/Local.bundle/message.txt
./Contents/Resources/Selected.bundle
./Contents/Resources/Selected.bundle/Nested/message.txt
./Contents/Resources/OtherLocal.bundle
./Contents/Resources/OtherLocal.bundle/message.txt
external
external'
  End

  synced_resources() {
    cp -R "$REPO_ROOT/fixtures/xcode_wrapper_resources/." "$WORKSPACE/" || return
    mkdir "$WORKSPACE/Media" || return
    touch "$WORKSPACE/Media/Chime.wav" "$WORKSPACE/Media/Alert.caf" "$WORKSPACE/Media/Readable.otf" "$WORKSPACE/Media/Plain.ttf" "$WORKSPACE/Media/Notes.md" || return
    project="$WORKSPACE/ThemeApp.xcodeproj/project.pbxproj"
    sed -e 's/MAIN, THEMES, CREDITS/MAIN, THEMES, CREDITS, MEDIA/' \
      -e '/^  THEMES =/i\
  MEDIA = {isa = PBXFileSystemSynchronizedRootGroup; path = Media; sourceTree = "<group>"; };' \
      -e 's/dependencies = ();/dependencies = (); fileSystemSynchronizedGroups = (MEDIA);/' \
      "$project" > "$project.tmp" && mv "$project.tmp" "$project" || return
    struo query target ThemeApp --format json | jq -cer '.attrs.resources | map(select(startswith("Media/"))) | sort'
  }

  It 'includes implicitly synchronized fonts, audio and documents'
    Skip if 'requires Xcode' xcode_unavailable
    When call synced_resources
    The status should be success
    The output should equal '["Media/Alert.caf","Media/Chime.wav","Media/Notes.md","Media/Plain.ttf","Media/Readable.otf"]'
  End

  build_synced_app() {
    cp -R "$REPO_ROOT/fixtures/xcode_synced_resources/." "$WORKSPACE/" || return
    (close_shellspec_fds; STRUO_CHANGE_TRACKER=0 struo build SyncedApp --format json) > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || { cat "$SPEC_ROOT/build.err" >&2; return 1; }
    app="$(find "$WORKSPACE/.struo/out" -type d -name SyncedApp.app | head -n 1)"
    [ -n "$app" ] || return 1
    (cd "$app" && find . -type f ! -path './Info.plist' ! -path './PkgInfo' ! -path './SyncedApp' ! -path './_CodeSignature/CodeResources' | LC_ALL=C sort)
  }

  It 'matches Xcode bundle membership for opaque synchronized resources'
    Skip if 'requires Xcode' xcode_unavailable
    When call build_synced_app
    The status should be success
    The output should equal "./Explicit.entitlements
./Manual.bundle/Docs.docc/Intro.md
./NOEXT
./arbitrary.xcconfig
./deep.datprobe
./pattern-restored.json
./payload.datprobe
./payload[1].datprobe
./settings.json"
  End
End
