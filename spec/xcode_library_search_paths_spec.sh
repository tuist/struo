#shellcheck shell=bash

Describe 'Xcode library search paths'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find clang >/dev/null 2>&1
  }

  make_archive() {
    printf 'int answer(void) { return %s; }\n' "$2" > "$SPEC_ROOT/helper.c"
    xcrun clang -mmacosx-version-min=13.0 -c "$SPEC_ROOT/helper.c" -o "$SPEC_ROOT/helper.o" &&
      xcrun libtool -static -o "$WORKSPACE/$1" "$SPEC_ROOT/helper.o"
  }

  build_tool() {
    STRUO_CHANGE_TRACKER=0 struo --format json build Search > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || { cat "$SPEC_ROOT/build.err"; return 1; }
    "$WORKSPACE/.struo/out/Search/Search"
  }

  link_record() {
    STRUO_CHANGE_TRACKER=0 struo --format json query evidence Search:build > "$SPEC_ROOT/evidence.json" || return
    jq -er '
      last(.[] | select(.kind == "action_result" and (.outputs | has(".struo/out/Search/Search"))) |
        select(any(.input_fingerprint.components[]?; .category == "source" and .label == "main.swift")))
    ' "$SPEC_ROOT/evidence.json"
  }

  link_digest() {
    link_record > "$SPEC_ROOT/link.json" || return
    jq -er '
      select(([.input_fingerprint.components[] | select(.category == "source" and (.label | endswith(".a"))) |
        .label] | sort) == ["Demo Libraries/libHelper.a", "libCurrent.a", "libSelected.a"]) |
      .action_digest
    ' "$SPEC_ROOT/link.json"
  }

  tracks_only_archive() {
    link_record > "$SPEC_ROOT/link.json" || return
    jq -e --arg archive "$1" '
      [.input_fingerprint.components[] | select(.category == "source" and (.label | endswith(".a"))) | .label] == [$archive]
    ' "$SPEC_ROOT/link.json" >/dev/null
  }

  search_in_order() {
    cp -R "$REPO_ROOT/fixtures/xcode_library_search_paths/." "$WORKSPACE/"
    mkdir -p "$WORKSPACE/Demo Libraries" "$WORKSPACE/Fallback"
    make_archive 'Fallback/libHelper.a' 8 || return
    make_archive 'Demo Libraries/libOther.a' 9 || return
    build_tool || return

    make_archive 'libSelected.a' 42 || return
    ln -s libSelected.a "$WORKSPACE/libCurrent.a" || return
    ln -s ../libCurrent.a "$WORKSPACE/Demo Libraries/libHelper.a" || return
    build_tool || return
    original=$(link_digest) || return

    make_archive 'Fallback/libHelper.a' 18 || return
    make_archive 'Demo Libraries/libOther.a' 19 || return
    build_tool || return
    [ "$(link_digest)" = "$original" ] || { echo 'unselected archives changed the link key'; return 1; }

    make_archive 'libSelected.a' 43 || return
    build_tool || return
    updated=$(link_digest) || return
    [ "$updated" != "$original" ] || { echo 'selected archive did not change the link key'; return 1; }

    rm "$WORKSPACE/Demo Libraries/libHelper.a" || return
    build_tool || return

    mkdir "$WORKSPACE/Packages" || return
    mv "$WORKSPACE/Demo Libraries" "$WORKSPACE/Packages/Libraries" || return
    ln -s Packages/Libraries "$WORKSPACE/Demo Libraries" || return
    mkdir -p "$WORKSPACE/Packages/Releases/v1" || return
    ln -s ../Releases/v1 "$WORKSPACE/Packages/Libraries/Current" || return
    ln -s Current/../libCurrent.a "$WORKSPACE/Packages/Libraries/libHelper.a" || return
    ln -s ../../libSelected.a "$WORKSPACE/Packages/Releases/libCurrent.a" || return
    sed 's/ Fallback$//' "$REPO_ROOT/fixtures/xcode_library_search_paths/Search.xcconfig" > "$WORKSPACE/Search.xcconfig" || return
    build_tool
  }

  It 'links the first matching archive and tracks only the selected library'
    Skip if 'requires Xcode' xcode_unavailable
    When call search_in_order
    The status should be success
    The output should equal "$(printf '8\n42\n42\n43\n18\n43')"
  End

  search_through_symlink_parent() {
    cp -R "$REPO_ROOT/fixtures/xcode_library_search_paths/." "$WORKSPACE/"
    mkdir -p "$WORKSPACE/Releases/v1" "$WORKSPACE/Releases/Libs" "$WORKSPACE/Libs" || return
    ln -s Releases/v1 "$WORKSPACE/Current" || return
    make_archive 'Releases/Libs/libHelper.a' 42 || return
    make_archive 'Libs/libHelper.a' 8 || return
    printf '%s\n' 'LIBRARY_SEARCH_PATHS = "$(PROJECT_DIR)/Current/../Libs"' 'OTHER_LDFLAGS = -lHelper' > "$WORKSPACE/Search.xcconfig" || return
    build_tool || return

    rm "$WORKSPACE/Libs/libHelper.a" || return
    printf '%s\n' 'OTHER_LDFLAGS = -Xlinker "-L$(PROJECT_DIR)/Current/../Libs" -lHelper' > "$WORKSPACE/Search.xcconfig" || return
    build_tool || return
    tracks_only_archive 'Releases/Libs/libHelper.a' || return

    make_archive 'Libs/libHelper.a' 19 || return
    printf '%s\n' 'OTHER_LDFLAGS = -Xlinker "-L$(PROJECT_DIR)/Current/../../Libs" -lHelper' > "$WORKSPACE/Search.xcconfig" || return
    build_tool || return
    tracks_only_archive 'Libs/libHelper.a'
  }

  It 'normalizes Xcode search paths but preserves forwarded linker paths'
    Skip if 'requires Xcode' xcode_unavailable
    When call search_through_symlink_parent
    The status should be success
    The output should equal "$(printf '8\n42\n19')"
  End

  search_driver_before_forwarded() {
    cp -R "$REPO_ROOT/fixtures/xcode_library_search_paths/." "$WORKSPACE/" || return
    mkdir "$WORKSPACE/First" "$WORKSPACE/Second" || return
    make_archive 'First/libHelper.a' 7 || return
    make_archive 'Second/libHelper.a' 42 || return
    printf '%s\n' 'OTHER_LDFLAGS = -Xlinker -LFirst -LSecond -lHelper' > "$WORKSPACE/Search.xcconfig" || return
    build_tool || return
    tracks_only_archive 'Second/libHelper.a' || return
    make_archive 'Second/libHelper.a' 43 || return
    build_tool || return

    printf '%s\n' 'OTHER_LDFLAGS = -Xlinker -LSecond -lHelper' 'OTHER_SWIFT_FLAGS = -LFirst' > "$WORKSPACE/Search.xcconfig" || return
    build_tool || return
    tracks_only_archive 'First/libHelper.a' || return
    make_archive 'First/libHelper.a' 17 || return
    build_tool || return

    rm "$WORKSPACE/First/libHelper.a" || return
    printf '%s\n' 'OTHER_LDFLAGS = -Xlinker -L -Xlinker First -Xlinker -L -Xlinker Second -lHelper' > "$WORKSPACE/Search.xcconfig" || return
    build_tool || return
    tracks_only_archive 'Second/libHelper.a'
  }

  It 'tracks the driver search path before a forwarded search path'
    Skip if 'requires Xcode' xcode_unavailable
    When call search_driver_before_forwarded
    The status should be success
    The output should equal "$(printf '42\n43\n7\n17\n43')"
  End

  compare_link_keys() {
    local other="$SPEC_ROOT/another-path/checkout" checkout run
    export STRUO_CACHE_PROVIDER=local
    cp -R "$REPO_ROOT/fixtures/xcode_library_search_paths/." "$WORKSPACE/" || return
    mkdir "$WORKSPACE/First" "$WORKSPACE/Second" "$SPEC_ROOT/another-path" || return
    make_archive 'First/libHelper.a' 42 || return
    make_archive 'Second/libHelper.a' 8 || return
    printf '%s\n' 'OTHER_LDFLAGS = -Xlinker "-L$(PROJECT_DIR)/First" -Xlinker "-L$(PROJECT_DIR)/Second" -lHelper' > "$WORKSPACE/Search.xcconfig" || return
    cp -R "$WORKSPACE" "$other" || return

    for checkout in "$WORKSPACE" "$other"; do
      (
        WORKSPACE="$checkout"
        export XDG_CACHE_HOME="$checkout-cache"
        for run in 1 2; do
          build_tool || exit 1
          tracks_only_archive 'First/libHelper.a' || exit 1
          jq -c '{action_digest, components: .input_fingerprint.components}' "$SPEC_ROOT/link.json" > "$checkout-key-$run.json" || exit 1
        done
      ) || return
    done
    cmp "$WORKSPACE-key-1.json" "$WORKSPACE-key-2.json" || return
    cmp "$WORKSPACE-key-1.json" "$other-key-1.json" || return
    cmp "$WORKSPACE-key-1.json" "$other-key-2.json" || return

    make_archive 'First/libHelper.a' 43 || return
    cp "$WORKSPACE/First/libHelper.a" "$other/First/libHelper.a" || return
    for checkout in "$WORKSPACE" "$other"; do
      (
        WORKSPACE="$checkout"
        export XDG_CACHE_HOME="$checkout-cache"
        build_tool || exit 1
        tracks_only_archive 'First/libHelper.a' || exit 1
        jq -c '{action_digest, components: .input_fingerprint.components}' "$SPEC_ROOT/link.json" > "$checkout-edited.json"
      ) || return
    done
    cmp "$WORKSPACE-edited.json" "$other-edited.json" || return
    jq -e --slurpfile original "$WORKSPACE-key-1.json" '.action_digest != $original[0].action_digest' "$WORKSPACE-edited.json" >/dev/null || return

    printf '%s\n' 'OTHER_LDFLAGS = -Xlinker "-L$(PROJECT_DIR)/Second" -Xlinker "-L$(PROJECT_DIR)/First" -lHelper' > "$WORKSPACE/Search.xcconfig" || return
    build_tool || return
    tracks_only_archive 'Second/libHelper.a' || return
    jq -e --slurpfile original "$WORKSPACE-key-1.json" '.action_digest != $original[0].action_digest' "$SPEC_ROOT/link.json" >/dev/null
  }

  It 'keeps the same link key across clean checkout paths and repeated analyses without ignoring search order'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_link_keys
    The status should be success
    The output should equal "$(printf '42\n42\n42\n42\n43\n43\n8')"
  End

  inherit_search_paths() {
    cp -R "$REPO_ROOT/fixtures/xcode_library_search_paths/." "$WORKSPACE/" || return
    mkdir "$WORKSPACE/Base" "$WORKSPACE/Extra" || return
    make_archive 'Base/libHelper.a' 31 || return
    sed 's/SDKROOT = macosx;/LIBRARY_SEARCH_PATHS = Base; SDKROOT = macosx;/' \
      "$REPO_ROOT/fixtures/xcode_library_search_paths/Search.xcodeproj/project.pbxproj" > "$WORKSPACE/Search.xcodeproj/project.pbxproj" || return
    printf '%s\n' 'LIBRARY_SEARCH_PATHS[sdk=macosx*] = $(inherited) Extra' 'OTHER_LDFLAGS = -lHelper' > "$WORKSPACE/Search.xcconfig" || return
    build_tool || return
    tracks_only_archive 'Base/libHelper.a'
  }

  It 'inherits project search paths inside a matching SDK setting'
    Skip if 'requires Xcode' xcode_unavailable
    When call inherit_search_paths
    The status should be success
    The output should equal '31'
  End

  link_framework_consumer() {
    cp -R "$REPO_ROOT/fixtures/xcode_library_search_paths/." "$WORKSPACE/"
    mkdir "$WORKSPACE/Demo Libraries"
    make_archive 'Demo Libraries/libHelper.a' 42 || return
    STRUO_CHANGE_TRACKER=0 struo --format json build Consumer > "$SPEC_ROOT/build.json" 2> "$SPEC_ROOT/build.err" || { cat "$SPEC_ROOT/build.err"; return 1; }
    STRUO_CHANGE_TRACKER=0 struo --format json query evidence > "$SPEC_ROOT/evidence.json" || return
    jq -e '
      def sees_archive: any(.input_fingerprint.components[]?; .category == "source" and (.label | sub("^action:[0-9]+:"; "")) == "Demo Libraries/libHelper.a");
      any(.[] | select(.kind == "action_result" and .subject.id == "Kit"); sees_archive) and
      all(.[] | select(.kind == "action_result" and .subject.id == "Consumer"); sees_archive | not)
    ' "$SPEC_ROOT/evidence.json" >/dev/null || return
    "$WORKSPACE/.struo/out/Consumer/Consumer"
  }

  It 'does not forward an Xcode framework’s library flags to its consumer'
    Skip if 'requires Xcode' xcode_unavailable
    When call link_framework_consumer
    The status should be success
    The output should equal '42'
  End
End
