#shellcheck shell=bash

Describe 'Xcode project interchange format parity'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcodebuild -version >/dev/null 2>&1
  }

  compare_project() (
    close_shellspec_fds
    export STRUO_CHANGE_TRACKER=0
    cp -R "$REPO_ROOT/fixtures/xcode_pif/." "$WORKSPACE/" || return
    cd "$WORKSPACE" || return
    if [ "$1" = script ]; then
      # Feed the same Swift code through a supported generator instead of a build rule.
      sed -i.bak '
        s/(SOURCES, LINK/(GENERATE, SOURCES, LINK/
        s/buildRules = (RULE)/buildRules = ()/
        s|lastKnownFileType = text; path = Value.custom; sourceTree = "<group>"|lastKnownFileType = sourcecode.swift; path = "$(DERIVED_FILE_DIR)/Value.swift"; sourceTree = SOURCE_ROOT|
      ' Parity.xcodeproj/project.pbxproj || return
    fi

    xcodebuild -project Parity.xcodeproj -dumpPIF "$SPEC_ROOT/pif.json" \
      -IDECustomDerivedDataLocation="$SPEC_ROOT/dd" > "$SPEC_ROOT/dump.log" 2>&1 || {
      cat "$SPEC_ROOT/dump.log" >&2; return 1
    }
    jq -Se '
      INDEX(.[] | select(.type == "project").contents.groupTree.children[]; .guid) as $files |
      [.[] | select(.type == "target").contents |
        .name as $name |
        def path: sub("^\\$\\(DERIVED_FILE_DIR\\)/"; ".struo/out/" + $name + "/") | ltrimstr("$(SRCROOT)/");
        def members($phase): [.buildPhases[] | select(.type == "com.apple.buildphase." + $phase)
          | .buildFiles[] | $files[.fileReference].path | path] | sort;
        {name: $name, deps: [.dependencies[].name] | sort, sources: members("sources"), resources: members("resources"),
         generators: [(.buildPhases[] | select(.type == "com.apple.buildphase.shell-script")), .buildRules[] |
           {inputs: (if .filePatterns then [.filePatterns] else .inputFilePaths | map(path) end),
            outputs: .outputFilePaths | map(path)}]}
      ] | sort_by(.name)
    ' "$SPEC_ROOT/pif.json" > "$SPEC_ROOT/xcode.json" || return

    struo --format json query 'MATCH (t:Target) RETURN t.id, t.kind, t.deps, t.srcs, t.attrs.resources, t.attrs.prebuild_actions' \
      > "$SPEC_ROOT/query.json" || return
    jq -Se '[.rows[] | select(.[1] != "xcode_workspace") |
      {name: .[0], deps: .[2] | sort, sources: .[3] | sort, resources: (.[4] // []) | sort,
       generators: [.[5][]? | fromjson | {inputs, outputs}]}] | sort_by(.name)
    ' "$SPEC_ROOT/query.json" > "$SPEC_ROOT/struo.json" || return

    if [ "$1" = rule ]; then
      # Only this rule and its input are missing. Keep every other difference visible.
      jq -Se '(.[] | select(.name == "Parity")) |= (
        if .generators == [{inputs: ["*.custom"], outputs: [".struo/out/Parity/Value.swift"]}] and (.sources | index("Value.custom"))
        then .generators = [] | .sources -= ["Value.custom"] else error("missing Xcode generator") end
      )' "$SPEC_ROOT/xcode.json" > "$SPEC_ROOT/known-gap.json" || return
      diff -u "$SPEC_ROOT/known-gap.json" "$SPEC_ROOT/struo.json" || return
    else
      diff -u "$SPEC_ROOT/xcode.json" "$SPEC_ROOT/struo.json" || return
    fi

    xcodebuild -project Parity.xcodeproj -scheme Parity -configuration Debug -destination platform=macOS \
      -derivedDataPath "$SPEC_ROOT/dd" build > "$SPEC_ROOT/build.log" 2>&1 || {
      cat "$SPEC_ROOT/build.log" >&2; return 1
    }
    native="$SPEC_ROOT/dd/Build/Products/Debug/Parity.app/Contents"
    "$native/MacOS/Parity" || return
    if struo build Parity > "$SPEC_ROOT/struo.log" 2>&1; then
      if [ "$1" = rule ]; then
        echo 'PBXBuildRule now builds. Remove the known gap and assert full parity.' >&2
        return 1
      fi
    elif [ "$1" = rule ] &&
      [ "$(sed -n 's/.*error: //p' "$SPEC_ROOT/struo.log" | sort -u)" = "cannot find 'generated' in scope" ]; then
      echo 'missing custom rule'
      return 0
    else
      cat "$SPEC_ROOT/struo.log" >&2; return 1
    fi
    built=".struo/out/Parity/Parity.app/Contents"
    cmp "$native/Resources/Message.txt" "$built/Resources/Message.txt" || return
    "$built/MacOS/Parity"
  )

  It 'matches Xcode dependencies, sources, resources, script I/O and executable output'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_project script
    The status should be success
    The output should equal "helper generated
helper generated"
  End

  It 'isolates the missing PBXBuildRule that generates Value.swift'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_project rule
    The status should be success
    The output should equal "helper generated
missing custom rule"
  End
End
