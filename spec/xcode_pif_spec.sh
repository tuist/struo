#shellcheck shell=bash

Describe 'Xcode project interchange format parity'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  xcode_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcodebuild -version >/dev/null 2>&1
  }

  prepare_project() {
    local project=Parity.xcodeproj/project.pbxproj
    if [ "$1" != rule ] && [ "$1" != arch ]; then
      # Feed the same Swift code through a supported generator instead of a build rule.
      sed -i.bak '
        s/(SOURCES, LINK/(GENERATE, SOURCES, LINK/
        s/buildRules = (RULE)/buildRules = ()/
        s|lastKnownFileType = text; path = Value.custom; sourceTree = "<group>"|lastKnownFileType = sourcecode.swift; path = "$(DERIVED_FILE_DIR)/Value.swift"; sourceTree = SOURCE_ROOT|
      ' "$project" || return
    fi
    case "$1" in
      depfile)
        mv Value.custom Indirect.custom || return
        echo Indirect.custom > Value.custom
        sed -i.bak 's|shellScript = .*|dependencyFile = "$(DERIVED_FILE_DIR)/Value.d"; shellScript = "set -e; input=$SRCROOT/$(cat $SCRIPT_INPUT_FILE_0); cp $input $SCRIPT_OUTPUT_FILE_0; echo $SCRIPT_OUTPUT_FILE_0: $input > $DERIVED_FILE_DIR/Value.d; echo run >> $DERIVED_FILE_DIR/runs.txt"; };|' "$project" ;;
      arch)
        sed -i.bak 's/isEditable = 1;/isEditable = 1; runOncePerArchitecture = 1;/; s|/Value.swift|/Value-$(CURRENT_ARCH).swift|g' "$project" ;;
      sync)
        mkdir Synced && mv Main.swift Synced/ && echo '#error("excluded")' > Synced/Excluded.swift || return
        sed -i.bak '
          s/objectVersion = 56/objectVersion = 77/
          s/(MAIN, VALUE/(SYNC, VALUE/
          s/(MAIN_BUILD, VALUE_BUILD)/(VALUE_BUILD)/
          s/name = Parity; productReference/fileSystemSynchronizedGroups = (SYNC); name = Parity; productReference/
          s/MAIN = .*/SYNC = {isa = PBXFileSystemSynchronizedRootGroup; path = Synced; sourceTree = "<group>"; exceptions = (EXCLUDE); }; EXCLUDE = {isa = PBXFileSystemSynchronizedBuildFileExceptionSet; target = APP; membershipExceptions = (Excluded.swift); };/
          /MAIN_BUILD = /d
        ' "$project" ;;
      package|package_script)
        if [ "$1" = package ]; then
          cp Value.custom Value.swift || return
          sed -i.bak 's/GENERATE, SOURCES/SOURCES/;s|$(DERIVED_FILE_DIR)/Value.swift|Value.swift|g' "$project" || return
        fi
        mkdir -p Local/Sources/Local || return
        cat > Local/Package.swift <<'SWIFT'
// swift-tools-version: 5.9
import PackageDescription
let package = Package(name: "Local", products: [.library(name: "Local", targets: ["Local"])], targets: [.target(name: "Local")])
SWIFT
        echo 'public func local() -> String { "local" }' > Local/Sources/Local/Local.swift
        sed -i.bak 's/import Helper/import Helper; import Local/; s/print(helper()/print(local(), helper()/' Main.swift || return
        sed -i.bak '
          s/targets = (APP, LIB)/packageReferences = (PKG); targets = (APP, LIB)/
          s/name = Parity; productReference/packageProductDependencies = (PRODUCT); name = Parity; productReference/
          s/(LIB_BUILD)/(LIB_BUILD, LOCAL_BUILD)/
          s|LIB_BUILD = {|PKG = {isa = XCLocalSwiftPackageReference; relativePath = Local; }; PRODUCT = {isa = XCSwiftPackageProductDependency; package = PKG; productName = Local; }; LOCAL_BUILD = {isa = PBXBuildFile; productRef = PRODUCT; }; LIB_BUILD = {|
        ' "$project" ;;
    esac
  }

  build_native() {
    xcodebuild -project Parity.xcodeproj -scheme "$1" -configuration Debug -destination platform=macOS \
      -derivedDataPath "$SPEC_ROOT/dd" build > "$SPEC_ROOT/build.log" 2>&1 || {
      cat "$SPEC_ROOT/build.log" >&2; return 1
    }
  }

  build_scheme() {
    STRUO_XCODEBUILD_PATH=/usr/bin/false struo xcodebuild -- -project Parity.xcodeproj -scheme "$1" -configuration Debug -quiet build \
      > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
  }

  compare_graph() {
    xcodebuild -project Parity.xcodeproj -dumpPIF "$SPEC_ROOT/pif.json" \
      -IDECustomDerivedDataLocation="$SPEC_ROOT/dd" > "$SPEC_ROOT/dump.log" 2>&1 || {
      cat "$SPEC_ROOT/dump.log" >&2; return 1
    }
    jq -Se --arg root "$(pwd -P)/" '
      INDEX(.[] | select(.type == "project").contents.groupTree.children[] |
        if .children then .path as $dir | .children[] | .path = (($dir + "/" + .path) | ltrimstr($root)) else . end; .guid) as $files |
      INDEX(.[] | select(.type == "target").contents; .guid) as $targets |
      [$targets[] | select(.guid | startswith("PACKAGE-") | not)] as $project |
      [$project[], ($project[].dependencies[] | $targets[.guid] | select(.type == "packageProduct") |
        .dependencies[] | $targets[.guid]) |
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

    if [ "$1" = package ] || [ "$1" = package_script ]; then
      # Only a build resolves the package graph. Follow the app's selected library, not its macro host twin.
      struo --format json build Parity --graph-inventory --graph-inventory-srcs --graph-inventory-attr module_name \
        --graph-inventory-attr resources --graph-inventory-attr prebuild_actions > "$SPEC_ROOT/build.json" || return
      jq -e 'INDEX(.graph_inventory.targets[]; .id) as $targets |
        def deps: .deps[] | $targets[.] | select(.kind != "swift_package_metadata");
        def name: .attrs.module_name // .id;
        {rows: [$targets.Parity, ($targets.Parity | deps) |
          [name, .kind, [deps | name], .srcs, .attrs.resources, .attrs.prebuild_actions]]}' "$SPEC_ROOT/build.json" > "$SPEC_ROOT/query.json" || return
    else
      struo --format json query 'MATCH (t:Target) RETURN t.id, t.kind, t.deps, t.srcs, t.attrs.resources, t.attrs.prebuild_actions' \
        > "$SPEC_ROOT/query.json" || return
    fi
    jq -Se '[.rows[] | select(.[1] != "xcode_workspace") |
      {name: .[0], deps: .[2] | sort, sources: .[3] | sort, resources: (.[4] // []) | sort,
       generators: [.[5][]? | fromjson | {inputs, outputs}]} |
       .sources += [.generators[].outputs[] | select(endswith(".swift"))] | .sources |= sort] | sort_by(.name)
    ' "$SPEC_ROOT/query.json" > "$SPEC_ROOT/struo.json" || return

    if [ "$1" = rule ] || [ "$1" = arch ]; then
      # Only this rule and its input are missing. Keep every other difference visible.
      local output=Value.swift
      if [ "$1" = arch ]; then
        output='Value-$(CURRENT_ARCH).swift'
        jq -e '[.[] | .contents.buildRules[]?.runOncePerArchitecture] == ["true"]' "$SPEC_ROOT/pif.json" >/dev/null || return
      fi
      jq -Se --arg out ".struo/out/Parity/$output" '(.[] | select(.name == "Parity")) |= (
        if .generators == [{inputs: ["*.custom"], outputs: [$out]}] and (.sources | index("Value.custom"))
        then .generators = [] | .sources -= ["Value.custom"] else error("missing Xcode generator") end
      )' "$SPEC_ROOT/xcode.json" > "$SPEC_ROOT/known-gap.json" || return
      diff -u "$SPEC_ROOT/known-gap.json" "$SPEC_ROOT/struo.json" || return
    else
      diff -u "$SPEC_ROOT/xcode.json" "$SPEC_ROOT/struo.json" || return
    fi
    if [ "$1" = depfile ]; then
      jq -e '[.[] | .contents.buildPhases[]?.dependencyFilePaths[]?] == ["$(DERIVED_FILE_DIR)/Value.d"]' "$SPEC_ROOT/pif.json" >/dev/null || return
    fi
  }

  compare_build() {
    build_native Parity || return
    "$native/MacOS/Parity" || return
    if [ "$1" = schemes ]; then
      build_scheme Parity || return
    elif { [ "$1" = package ] || [ "$1" = package_script ]; } && [ "$2" = initial ]; then
      : # The inventory build already produced the first app.
    elif struo build Parity > "$SPEC_ROOT/struo.log" 2>&1; then
      if [ "$1" = rule ] || [ "$1" = arch ]; then
        echo 'PBXBuildRule now builds. Remove the known gap and assert full parity.' >&2
        return 1
      fi
    elif { [ "$1" = rule ] || [ "$1" = arch ]; } &&
      [ "$(sed -n 's/.*error: //p' "$SPEC_ROOT/struo.log" | sort -u)" = "cannot find 'generated' in scope" ]; then
      echo 'missing custom rule'
      return 0
    else
      cat "$SPEC_ROOT/struo.log" >&2; return 1
    fi
    cmp "$native/Resources/Message.txt" "$built/Resources/Message.txt" || return
    "$built/MacOS/Parity"
  }

  compare_project() (
    close_shellspec_fds
    if [ "$1" != depfile ]; then export STRUO_CHANGE_TRACKER=0; fi
    cp -R "$REPO_ROOT/fixtures/xcode_pif/." "$WORKSPACE/" || return
    cd "$WORKSPACE" || return
    prepare_project "$1" || return
    compare_graph "$1" || return
    native="$SPEC_ROOT/dd/Build/Products/Debug/Parity.app/Contents"
    built=".struo/out/Parity/Parity.app/Contents"
    if [ "$1" = schemes ]; then
      build_native Helper && build_scheme Helper || return
      [ -f "$SPEC_ROOT/dd/Build/Products/Debug/libHelper.a" ] && [ ! -d "$native" ] || return 1
      [ -f .struo/out/Helper/Helper.a ] && [ ! -d "$built" ] || return 1
    fi
    compare_build "$1" initial || return
    case "$1" in
      depfile) sed -i.bak 's/"generated"/"edited"/' Indirect.custom ;;
      arch|package_script) sed -i.bak 's/"generated"/"edited"/' Value.custom ;;
      schemes) sed -i.bak 's/"helper"/"edited"/' Helper.swift ;;
      sync) sed -i.bak 's/print(helper()/print("edited"/' Synced/Main.swift ;;
      package) sed -i.bak 's/"local"/"edited"/' Local/Sources/Local/Local.swift ;;
      *) return 0 ;;
    esac || return
    compare_build "$1" edited || return
    if [ "$1" = depfile ]; then
      cmp Indirect.custom .struo/out/Parity/Value.swift || return
      struo build Parity > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
      [ "$(wc -l < .struo/out/Parity/runs.txt)" -eq 3 ]
    fi
  )

  missing_source() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_pif/." "$WORKSPACE/" || return
    cd "$WORKSPACE" || return
    prepare_project package_script || return
    sed -i.bak '/^  VALUE = /s/Value.swift/Missing.swift/' Parity.xcodeproj/project.pbxproj || return
    if struo --format json build Parity > "$SPEC_ROOT/struo.log" 2> "$SPEC_ROOT/error.json"; then return 1; fi
    jq -e '[.error.diagnostics[] | [.code, .target, .attribute]] == [["missing_source", "Parity", "srcs"]] and
      (.error.message | contains(".struo/out/Parity/Missing.swift"))' "$SPEC_ROOT/error.json" >/dev/null
  )

  compare_client() {
    xcodebuild -project Client.xcodeproj -scheme Client -configuration Debug -destination platform=macOS \
      -derivedDataPath "$SPEC_ROOT/dd" build > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log" >&2; return 1; }
    "$SPEC_ROOT/dd/Build/Products/Debug/Client.app/Contents/MacOS/Client" || return
    struo build Client/Client > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
    ../.struo/out/Client/Client/Client.app/Contents/MacOS/Client
  }

  prepare_bridge() {
    cp -R "$REPO_ROOT/fixtures/xcode_sibling/." "$WORKSPACE/" || return
    cd "$WORKSPACE/Client" || return
    mkdir Sources Vendor Overrides || return
    mv Main.swift Sources/ || return
    sed -i.bak '
      s|path = Main.swift|path = Sources/Main.swift|
      s|PRODUCT_NAME = Client;|PRODUCT_NAME = Client; SWIFT_OBJC_BRIDGING_HEADER = Sources/Bridge.h; HEADER_SEARCH_PATHS = ("$(SRCROOT)/Overrides", "$(SRCROOT)");|
    ' Client.xcodeproj/project.pbxproj || return
    sed -i.bak 's/print(message())/print(BRIDGE_VALUE)/' Sources/Main.swift || return
    echo '#include "Vendor/Value.h"' > Sources/Bridge.h
    echo '#define BRIDGE_VALUE 17' > Vendor/Value.h
  }

  compare_bridge() (
    close_shellspec_fds
    prepare_bridge || return
    mkdir "$SPEC_ROOT/outside" && ln -s ../../outside Unrelated || return
    compare_client || return
    echo '#define BRIDGE_VALUE 23' > Vendor/Value.h
    compare_client || return
    mkdir Overrides/Vendor || return
    echo '#define BRIDGE_VALUE 31' > Overrides/Vendor/Value.h
    # Use a fresh Xcode build as the oracle when a new header shadows the old one.
    mv "$SPEC_ROOT/dd" "$SPEC_ROOT/previous" || return
    compare_client
  )

  It 'searches the project root for bridging headers and notices edits and earlier matches'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_bridge
    The status should be success
    The output should equal "17
17
23
23
31
31"
  End

  build_bridge_checkout() (
    local checkout="$SPEC_ROOT/$1"
    cp -R "$WORKSPACE" "$checkout" || return
    export HOME="$checkout-home" XDG_CACHE_HOME="$checkout-cache" XDG_STATE_HOME="$checkout-state"
    mkdir -p "$HOME" || return
    "$STRUO_BIN" -C "$checkout" build Client/Client > "$checkout.log" 2>&1 || { cat "$checkout.log" >&2; return 1; }
    grep '✓ Client/Client ' "$checkout.log" | tail -1 | grep -q "$2" || { cat "$checkout.log" >&2; return 1; }
    "$checkout/.struo/out/Client/Client/Client.app/Contents/MacOS/Client"
  )

  narrow_bridge_links() (
    close_shellspec_fds
    prepare_bridge || return
    sed -i.bak 's|("$(SRCROOT)/Overrides", "$(SRCROOT)")|"$(SRCROOT)/Vendor"|' Client.xcodeproj/project.pbxproj || return
    echo '#include "Linked/Value.h"' > Sources/Bridge.h
    mkdir ../Real "$SPEC_ROOT/outside" || return
    mv Vendor/Value.h ../Real/ || return
    ln -s ../../Real Vendor/Linked || return
    compare_client || return
    echo '#define BRIDGE_VALUE 23' > ../Real/Value.h
    compare_client || return
    mkdir ../Other && echo '#define BRIDGE_VALUE 27' > ../Other/Value.h || return
    mv Vendor/Linked Vendor/A && ln -s ../../Other Vendor/B && ln -s ../../Current Vendor/Linked || return
    # Both headers are already inputs. Only the intermediate link changes.
    for target in Real Other; do
      ln -sfn "$target" ../Current || return
      struo build Client/Client > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
      ../.struo/out/Client/Client/Client.app/Contents/MacOS/Client || return
    done
    rm Vendor/Linked && ln -s ../../../outside Vendor/Linked || return
    for n in 31 42; do
      echo "#define BRIDGE_VALUE $n" > "$SPEC_ROOT/outside/Value.h"
      struo build Client/Client > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
      ../.struo/out/Client/Client/Client.app/Contents/MacOS/Client || return
    done
  )

  It 'notices edits through directory links under a narrower header search path'
    Skip if 'requires Xcode' xcode_unavailable
    When call narrow_bridge_links
    The status should be success
    The output should equal "17
17
23
23
23
27
31
42"
  End

  plain_root_link() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_sibling/Client/." "$WORKSPACE/" || return
    cp -R "$REPO_ROOT/fixtures/xcode_sibling/BrowserKit" "$WORKSPACE/" || return
    cd "$WORKSPACE" || return
    sed -i.bak 's|path = ../BrowserKit|path = BrowserKit|' Client.xcodeproj/project.pbxproj || return
    mkdir ../outside && ln -s ../outside Unrelated || return
    struo build Client > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
    .struo/out/Client/Client.app/Contents/MacOS/Client
  )

  It 'builds a root Swift source without a bridge beside an unrelated outside link'
    Skip if 'requires Xcode' xcode_unavailable
    When call plain_root_link
    The status should be success
    The output should equal sibling
  End

  shared_bridge_cache() (
    close_shellspec_fds
    prepare_bridge || return
    mv Vendor ../Real && ln -s ../Real Vendor || return
    local server address attempt
    export BUILD_CACHE_TOKEN="$(uuidgen)"
    printf '{"token":"%s"}\n' "$BUILD_CACHE_TOKEN" > "$SPEC_ROOT/token"
    "$STRUO_BIN" --memory-limit 256MiB cache serve --listen 127.0.0.1:0 --data-dir "$SPEC_ROOT/cache" \
      --token-file "$SPEC_ROOT/token" > "$SPEC_ROOT/server.log" 2>&1 &
    server=$!
    trap 'kill "$server" 2>/dev/null || :; wait "$server" 2>/dev/null || :' EXIT
    for attempt in {1..100}; do
      address=$(lsof -nP -a -p "$server" -iTCP -sTCP:LISTEN -Fn | sed -n 's/^n//p')
      [ -n "$address" ] && break
      sleep 0.1
    done
    [ -n "$address" ] || { cat "$SPEC_ROOT/server.log" >&2; return 1; }
    cat >> ../struo.star <<EOF
infrastructure(name = "cache", kind = "http_cache", url = "http://$address", auth = {"kind":"bearer", "token_env":"BUILD_CACHE_TOKEN"})
use_infrastructure(cache = {"provider":"cache"})
EOF
    build_bridge_checkout seed built || return
    build_bridge_checkout restore cached || return
    echo '#define BRIDGE_VALUE 23' > Vendor/Value.h
    build_bridge_checkout edit built || return
    build_bridge_checkout edited cached || return
    mkdir Overrides/Vendor || return
    echo '#define BRIDGE_VALUE 31' > Overrides/Vendor/Value.h
    build_bridge_checkout shadow built || return
    touch Unrelated.txt
    build_bridge_checkout shadowed cached || return
    mv Overrides/Vendor ../../outside && ln -s ../../../outside Overrides/Vendor || return
    build_bridge_checkout external built || return
    echo '#define BRIDGE_VALUE 43' > ../../outside/Value.h
    build_bridge_checkout external_edit built
  )

  It 'restores the right bridging header across checkouts sharing only an HTTP cache'
    Skip if 'requires Xcode' xcode_unavailable
    When call shared_bridge_cache
    The status should be success
    The output should equal "17
17
23
23
31
31
31
43"
  End

  check_wrapper() {
    local app="$1/Client.app/Contents"
    otool -L "$app/MacOS/Client" | grep -q '@rpath/Wrapper.framework/' || return
    nm -gU "$app/Frameworks/Wrapper.framework/Wrapper" | grep -q 'SiteImageView.*message' || return
    nm -gu "$app/MacOS/Client" | grep -q 'SiteImageView.*message'
  }

  prepare_wrapper() {
    cp -R "$REPO_ROOT/fixtures/xcode_sibling/." "$WORKSPACE/" || return
    cd "$WORKSPACE/Client" || return
    sed -i.bak '
      s/targets = (APP)/targets = (APP, WRAPPER)/
      s/(BUNDLE)/(BUNDLE, FRAMEWORK)/
      s/(SOURCES, LINK); packageProductDependencies = (PRODUCT)/(SOURCES, LINK, EMBED)/
      s/(LIB_BUILD)/(WRAPPER_LINK)/
      s|PRODUCT_NAME = Client;|PRODUCT_NAME = Client; LD_RUNPATH_SEARCH_PATHS = "@executable_path/../Frameworks";|
      s/productName = SiteImageView/productName = KitProduct/
      /objects = {/r ../PackageWrapper.pbxfrag
    ' Client.xcodeproj/project.pbxproj || return
    sed -i.bak 's/products: /platforms: [.macOS(.v12)], products: /; s/library(name: "SiteImageView"/library(name: "KitProduct"/' ../BrowserKit/Package.swift || return
  }

  compare_wrapper() (
    close_shellspec_fds
    prepare_wrapper || return
    compare_client || return
    check_wrapper "$SPEC_ROOT/dd/Build/Products/Debug" || return
    check_wrapper ../.struo/out/Client/Client || return
    otool -l "$SPEC_ROOT/dd/Build/Products/Debug/SiteImageView.o" | grep -q 'minos 12.0$' || return
    otool -l ../.struo/out/Client/*/SiteImageView.a | grep -q 'minos 12.0$' || return
    sed -i.bak 's/sibling/edited/' ../BrowserKit/Sources/SiteImageView/View.swift || return
    compare_client
  )

  It 'links a Swift package through a dynamic framework with an empty Sources phase'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_wrapper
    The status should be success
    The output should equal "sibling
sibling
edited
edited"
  End

  root_wrapper() (
    close_shellspec_fds
    prepare_wrapper || return
    mv Client.xcodeproj Main.swift .. && cd .. && rm struo.star || return
    sed -i.bak 's|path = ../BrowserKit|path = BrowserKit|' Client.xcodeproj/project.pbxproj || return
    mkdir -p Other/Sources/Other || return
    echo 'public func other() -> String { "transitive" }' > Other/Sources/Other/Other.swift
    sed 's/BrowserKit/Other/g;s/SiteImageView/Other/g' "$REPO_ROOT/fixtures/xcode_sibling/BrowserKit/Package.swift" > Other/Package.swift || return
    sed -i.bak 's|targets: \[.target(name: "SiteImageView")\]|dependencies: [.package(path: "../Other")], targets: [.target(name: "SiteImageView", dependencies: ["Other"])]|' BrowserKit/Package.swift || return
    printf 'import Other\npublic func message() -> String { other() }\n' > BrowserKit/Sources/SiteImageView/View.swift
    printf 'import SiteImageView\nimport Other\n@main struct Main { static func main() { print(message(), other()) } }\n' > Main.swift
    local target=Client
    if [ "$1" = workspace ]; then
      cp -R Client.xcodeproj Wrapper.xcodeproj || return
      sed -i.bak 's/targets = (APP, WRAPPER)/targets = (APP)/; s/(MAIN, PKG, PRODUCTS)/(MAIN, FRAMEWORK, PRODUCTS)/; s/(BUNDLE, FRAMEWORK)/(BUNDLE)/; /^  WRAPPER = /d' Client.xcodeproj/project.pbxproj || return
      sed -i.bak 's/targets = (APP, WRAPPER)/targets = (WRAPPER)/; s/(MAIN, PKG, PRODUCTS)/(PKG, PRODUCTS)/; s/(BUNDLE, FRAMEWORK)/(FRAMEWORK)/; /^  APP = /d' Wrapper.xcodeproj/project.pbxproj || return
      mkdir Both.xcworkspace || return
      cat > Both.xcworkspace/contents.xcworkspacedata <<'XML'
<Workspace version="1.0">
  <FileRef location="group:Client.xcodeproj"/>
  <FileRef location="group:Wrapper.xcodeproj"/>
</Workspace>
XML
      target=xcode
      set -- -workspace Both.xcworkspace
    else
      set -- -project Client.xcodeproj
    fi
    xcodebuild "$@" -scheme Client -configuration Debug -destination platform=macOS \
      -derivedDataPath "$SPEC_ROOT/dd" build > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log" >&2; return 1; }
    struo build "$target" > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
    for products in "$SPEC_ROOT/dd/Build/Products/Debug" .struo/out/Client; do
      check_wrapper "$products" || return
      nm -gu "$products/Client.app/Contents/MacOS/Client" | grep -q 'Other.*other' || return
      "$products/Client.app/Contents/MacOS/Client" || return
    done
  )

  It 'imports a wrapped module at the project root with a transitive package lacking a deployment target'
    Skip if 'requires Xcode' xcode_unavailable
    When call root_wrapper project
    The status should be success
    The output should equal "transitive transitive
transitive transitive"
  End

  It 'imports both package modules from a wrapper in another Xcode project without linking duplicate symbols'
    Skip if 'requires Xcode' xcode_unavailable
    When call root_wrapper workspace
    The status should be success
    The output should equal "transitive transitive
transitive transitive"
  End

  check_bundles() {
    local client="$1/ClientTests.xctest" storage="$2/StorageTests.xctest"
    otool -L "$client/Contents/MacOS/ClientTests" > "$SPEC_ROOT/linked" || return
    if grep -q StorageTests "$SPEC_ROOT/linked" || [ -n "$(find "$client" -name StorageTests.xctest)" ]; then return 1; fi
    xcrun xctest "$storage" > "$SPEC_ROOT/storage.log" 2>&1 || { cat "$SPEC_ROOT/storage.log" >&2; return 1; }
    grep -q "StorageTests $3.*passed" "$SPEC_ROOT/storage.log"
  }

  compare_test_bundles() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_sibling/." "$WORKSPACE/" || return
    cd "$WORKSPACE/Client" || return
    sed -i.bak '
      s/targets = (APP)/targets = (APP, STORAGE, TESTS)/
      s/(MAIN, PKG/(MAIN, STORAGE_FILE, TEST_FILE, PKG/
      s/(BUNDLE)/(BUNDLE, STORAGE_PRODUCT, TEST_PRODUCT)/
      /objects = {/r ../TestBundles.pbxfrag
    ' Client.xcodeproj/project.pbxproj || return
    cat > StorageTests.swift <<'SWIFT'
import XCTest
final class StorageTests: XCTestCase { func testOriginal() { XCTAssertTrue(true) } }
SWIFT
    cat > ClientTests.swift <<'SWIFT'
import XCTest
import SiteImageView
final class ClientTests: XCTestCase { func testOriginal() { XCTAssertEqual(message(), "sibling") } }
SWIFT
    compare_client || return
    local out=../.struo/out/Client native="$SPEC_ROOT/products/Debug"
    [ ! -d "$out/StorageTests" ] && [ ! -d "$out/ClientTests" ] || return 1
    for method in testOriginal testEdited; do
      if [ "$method" = testEdited ]; then
        sed -i.bak 's/testOriginal/testEdited/' StorageTests.swift || return
      fi
      xcodebuild -project Client.xcodeproj -target ClientTests -configuration Debug ARCHS="$(uname -m)" \
        SYMROOT="$SPEC_ROOT/products" build > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log" >&2; return 1; }
      check_bundles "$native" "$native" "$method" || return
      xcrun xctest "$native/ClientTests.xctest" > "$SPEC_ROOT/client.log" 2>&1 || return
      grep -q 'ClientTests testOriginal.*passed' "$SPEC_ROOT/client.log" || return
      struo build Client/ClientTests > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
      check_bundles "$out/ClientTests" "$out/StorageTests" "$method" || return
      struo test Client/ClientTests > "$SPEC_ROOT/test.log" 2>&1 || { cat "$SPEC_ROOT/test.log" >&2; return 1; }
      jq -e '.summary.total == 1 and .summary.passed == 1' "$out/ClientTests/test/test_results.json" >/dev/null || return
      [ ! -e "$out/StorageTests/test/test_results.json" ] || return 1
    done
    echo '#error("broken prerequisite")' >> StorageTests.swift
    if struo build Client/ClientTests > "$SPEC_ROOT/failed.log" 2>&1; then return 1; fi
    grep -q 'broken prerequisite' "$SPEC_ROOT/failed.log"
  )

  It 'builds a prerequisite test bundle without linking, embedding or running it'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_test_bundles
    The status should be success
    The output should equal "sibling
sibling"
  End

  compare_intent() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_sibling/." "$WORKSPACE/" || return
    cd "$WORKSPACE/Client" || return
    mv ../WidgetIntents.intentdefinition . || return
    sed -i.bak '
      s/(MAIN, PKG/(MAIN, INTENT, PKG/
      s/(MAIN_BUILD)/(MAIN_BUILD, INTENT_BUILD)/
      s/MAIN_BUILD = {/INTENT = {isa = PBXFileReference; lastKnownFileType = file.intentdefinition; path = WidgetIntents.intentdefinition; sourceTree = "<group>"; }; INTENT_BUILD = {isa = PBXBuildFile; fileRef = INTENT; }; MAIN_BUILD = {/
    ' Client.xcodeproj/project.pbxproj || return
    cat > Main.swift <<'SWIFT'
import Intents
@main struct Main {
    static func main() {
        print(class_getProperty(QuickActionIntent.self, "editedName") != nil)
    }
}
SWIFT
    compare_client || return
    sed -i.bak 's/originalName/editedName/' WidgetIntents.intentdefinition || return
    compare_client
  )

  It 'recompiles the app when an intent parameter changes without renaming the generated file'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_intent
    The status should be success
    The output should equal "false
false
true
true"
  End

  compare_sibling() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_sibling/." "$WORKSPACE/" || return
    cd "$WORKSPACE/Client" || return
    for state in initial edited restored; do
      if [ "$state" = edited ]; then
        sed -i.bak 's/"sibling"/"edited"/' ../BrowserKit/Sources/SiteImageView/View.swift || return
      elif [ "$state" = restored ]; then
        mv ../BrowserKit "$SPEC_ROOT/BrowserKit" || return
        if struo build Client/Client > "$SPEC_ROOT/struo.log" 2>&1; then return 1; fi
        grep -q 'SiteImageView' "$SPEC_ROOT/struo.log" || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
        ln -s "$SPEC_ROOT/BrowserKit" ../BrowserKit || return
        if struo build Client/Client > "$SPEC_ROOT/struo.log" 2>&1; then return 1; fi
        grep -q 'outside the workspace root' "$SPEC_ROOT/struo.log" || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
        unlink ../BrowserKit || return
        mv "$SPEC_ROOT/BrowserKit" ../BrowserKit || return
      fi
      compare_client || return
    done
  )

  It 'follows a sibling package referenced by an Xcode group through edits, removal and restoration'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_sibling
    The status should be success
    The output should equal "sibling
sibling
edited
edited
edited
edited"
  End

  It 'regenerates Swift after editing an input listed only in a script dependency file'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_project depfile
    The status should be success
    The output should equal "helper generated
helper generated
helper edited
helper edited"
  End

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

  It 'isolates the missing per-architecture rule before and after editing its input'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_project arch
    The status should be success
    The output should equal "helper generated
missing custom rule
helper edited
missing custom rule"
  End

  It 'relinks the app after editing a local Swift package'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_project package
    The status should be success
    The output should equal "local helper generated
local helper generated
edited helper generated
edited helper generated"
  End

  It 'rejects a missing Swift file beside a declared script output'
    Skip if 'requires Xcode' xcode_unavailable
    When call missing_source
    The status should be success
  End

  It 'builds and edits a generated Swift source alongside a local package'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_project package_script
    The status should be success
    The output should equal "local helper generated
local helper generated
local helper edited
local helper edited"
  End

  compare_generated_library() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_pif/." "$WORKSPACE/" || return
    cd "$WORKSPACE" || return
    prepare_project package || return
    mv Helper.swift Helper.custom || return
    sed -i.bak '
      s/(LIB_SOURCES)/(GENERATE, LIB_SOURCES)/
      /^  GENERATE = /s/Value.custom/Helper.custom/
      /^  GENERATE = /s|outputPaths = ("Value.swift")|outputPaths = ("$(SRCROOT)/Helper.swift")|
    ' Parity.xcodeproj/project.pbxproj || return
    struo build Parity > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
    .struo/out/Parity/Parity.app/Contents/MacOS/Parity || return
    rm -f Helper.swift || return
    build_native Parity || return
    "$SPEC_ROOT/dd/Build/Products/Debug/Parity.app/Contents/MacOS/Parity"
  )

  It 'builds a library from a script output before Xcode has generated it'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_generated_library
    The status should be success
    The output should equal "local helper generated
local helper generated"
  End

  run_generated_test() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_test_archive/Client/." "$WORKSPACE/" || return
    cd "$WORKSPACE" || return
    printf '%s\n' 'import Testing' '@Test func generatedProbe() { #expect(2 + 3 == 5) }' > ClientTests.in
    if [ "$1" = existing ]; then
      cp ClientTests.in ClientTests.swift || return
    else
      rm ClientTests.swift || return
    fi
    sed -i.bak '
      s/(TEST_SOURCES, TEST_LINK); dependencies = (DEP)/(GENERATE, TEST_SOURCES); dependencies = ()/
      /^ objects = {/a\
  GENERATE = {isa = PBXShellScriptBuildPhase; shellPath = /bin/sh; inputPaths = ("$(SRCROOT)/ClientTests.in"); outputPaths = ("$(SRCROOT)/ClientTests.swift"); shellScript = "cp $SCRIPT_INPUT_FILE_0 $SCRIPT_OUTPUT_FILE_0"; };
    ' Parity.xcodeproj/project.pbxproj || return
    struo test ClientTests > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
    jq -e '.runner.type == "swift_testing" and (.cases | length == 1) and
      (.cases[0].name | contains("generatedProbe")) and .cases[0].status == "passed"' \
      .struo/out/ClientTests/test/test_results.json >/dev/null || return
    if [ "$1" = existing ]; then
      printf '%s\n' 'import XCTest' 'final class Probe: XCTestCase { func testGenerated() { XCTAssertTrue(true) } }' >> ClientTests.in
      struo test ClientTests > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
      jq -e '(.cases | length == 2) and all(.cases[]; .status == "passed") and
        any(.cases[]; (.name | contains("testGenerated")) and .runner_metadata.runner == "xctest") and
        any(.cases[]; (.name | contains("generatedProbe")) and .runner_metadata.runner == "swift_testing")' \
        .struo/out/ClientTests/test/test_results.json >/dev/null
    fi
  )

  It 'runs Swift Testing and newly added XCTest cases in an existing generated source'
    Skip if 'requires Xcode' xcode_unavailable
    When call run_generated_test existing
    The status should be success
  End

  It 'runs Swift Testing before the generated test source exists'
    Skip if 'requires Xcode' xcode_unavailable
    When call run_generated_test clean
    The status should be success
  End

  compare_test_archive() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_test_archive/." "$WORKSPACE/" || return
    cd "$WORKSPACE/Client" || return
    build_native Probe || return
    struo build Client/ClientTests > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
    local native="$SPEC_ROOT/dd/Build/Products/Debug" out=../.struo/out/Client
    for bundle in "$native/ClientTests.xctest" "$out/ClientTests/ClientTests.xctest"; do
      local frameworks="$native"
      if [ "$bundle" != "$native/ClientTests.xctest" ]; then frameworks="$out/Parity"; fi
      DYLD_FRAMEWORK_PATH="$frameworks" xcrun xctest "$bundle" > "$SPEC_ROOT/test.log" 2>&1 || { cat "$SPEC_ROOT/test.log" >&2; return 1; }
      grep -q 'Check testFrameworkMarker.*passed' "$SPEC_ROOT/test.log" || return 1
    done
  )

  It 'calls the framework symbol instead of linking its static wrapper’s archive into the test bundle'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_test_archive
    The status should be success
  End

  compare_source_root() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_pif" "$WORKSPACE/Client" || return
    echo 'workspace(projects = ["Client"])' > "$WORKSPACE/struo.star"
    cd "$WORKSPACE/Client" || return
    prepare_project script || return
    local project=Parity.xcodeproj/project.pbxproj
    sed -i.bak '
      s@PRODUCT_NAME = Parity;@PRODUCT_NAME = Parity; CUSTOM_PATH = "$(SOURCE_ROOT)/Value.custom";@
      s@inputPaths = ("$(SRCROOT)/Value.custom")@inputFileListPaths = ("$(SOURCE_ROOT)/inputs.xcfilelist")@
      s@\$SCRIPT_INPUT_FILE_0@$CUSTOM_PATH@
    ' "$project" || return
    echo '${SOURCE_ROOT}/Value.custom' > inputs.xcfilelist
    mkdir Alternate && cp inputs.xcfilelist Alternate/ || return
    sed 's/"generated"/"alternate"/' Value.custom > Alternate/Value.custom || return
    for mode in default override; do
      if [ "$mode" = override ]; then
        sed -i.bak 's@SDKROOT = macosx;@SDKROOT = macosx; SOURCE_ROOT = "$(PROJECT_DIR)/Alternate";@' "$project" || return
      fi
      build_native Parity || return
      "$SPEC_ROOT/dd/Build/Products/Debug/Parity.app/Contents/MacOS/Parity" || return
      struo build Client/Parity > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
      ../.struo/out/Client/Parity/Parity.app/Contents/MacOS/Parity || return
    done
  )

  It 'resolves script file lists and chained settings through the default and overridden SOURCE_ROOT'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_source_root
    The status should be success
    The output should equal "helper generated
helper generated
helper alternate
helper alternate"
  End

  missing_script_list() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_pif" "$WORKSPACE/Client" || return
    echo 'workspace(projects = ["Client"])' > "$WORKSPACE/struo.star"
    cd "$WORKSPACE/Client" || return
    prepare_project script || return
    sed -i.bak 's@inputPaths = @inputFileListPaths = ("$(SOURCE_ROOT)/missing.xcfilelist"); inputPaths = @' Parity.xcodeproj/project.pbxproj || return
    build_native Helper || return
    struo build Client/Helper > "$SPEC_ROOT/helper.log" 2>&1 || { cat "$SPEC_ROOT/helper.log" >&2; return 1; }
    if struo build Client/Parity > "$SPEC_ROOT/app.log" 2>&1; then return 1; fi
    grep -Fq 'Xcode script file list does not exist: Client/missing.xcfilelist' "$SPEC_ROOT/app.log"
  )

  It 'only blocks the target whose script needs a missing SOURCE_ROOT file list'
    Skip if 'requires Xcode' xcode_unavailable
    When call missing_script_list
    The status should be success
  End

  compare_runtime_lists() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_pif" "$WORKSPACE/Client" || return
    echo 'workspace(projects = ["Client"])' > "$WORKSPACE/struo.star"
    cd "$WORKSPACE/Client" || return
    prepare_project script || return
    sed -i.bak '
      s@inputPaths = ("$(SRCROOT)/Value.custom")@inputPaths = ("read.sh"); inputFileListPaths = ("$(SRCROOT)/inputs.xcfilelist", "$(SRCROOT)/empty.xcfilelist")@
      s@outputPaths = ("$(DERIVED_FILE_DIR)/Value.swift")@outputFileListPaths = ("$(SRCROOT)/outputs.xcfilelist")@
      s@shellScript = "cp .*@shellScript = "bash read.sh"; };@
    ' Parity.xcodeproj/project.pbxproj || return
    cat > read.sh <<'SCRIPT'
set -eu
[ "$SCRIPT_INPUT_FILE_COUNT:$SCRIPT_INPUT_FILE_LIST_COUNT:$SCRIPT_OUTPUT_FILE_COUNT:$SCRIPT_OUTPUT_FILE_LIST_COUNT" = 1:2:0:1 ]
[ -f "$SCRIPT_INPUT_FILE_LIST_1" ] && [ ! -s "$SCRIPT_INPUT_FILE_LIST_1" ] || exit 1
paths=()
while IFS= read -r line; do paths+=("$line"); done < "$SCRIPT_INPUT_FILE_LIST_0"
[ "${#paths[@]}" = 3 ]
[ "${paths[0]}" = "$PROJECT_DIR/Value.custom" ]
[ "${paths[1]}" = "${paths[0]}" ]
read -r output < "$SCRIPT_OUTPUT_FILE_LIST_0"
[ "$output" = "$DERIVED_FILE_DIR/Value.swift" ]
cp "${paths[2]}" "$output"
SCRIPT
    printf '%s\n' '# probes' '' 'Value.custom' '${SRCROOT}/Value.custom' '$(PROJECT_DIR)/Other value.custom' > inputs.xcfilelist
    echo '# empty' > empty.xcfilelist
    echo '$(DERIVED_FILE_DIR)/Value.swift' > outputs.xcfilelist
    cp inputs.xcfilelist "$SPEC_ROOT/original" || return
    for value in initial edited; do
      sed "s/generated\"/$value\"/" Value.custom > 'Other value.custom' || return
      build_native Parity || return
      "$SPEC_ROOT/dd/Build/Products/Debug/Parity.app/Contents/MacOS/Parity" || return
      RUBYOPT=-rmissing_project_bundle_setup struo build Client/Parity > "$SPEC_ROOT/app.log" 2>&1 || { cat "$SPEC_ROOT/app.log" >&2; return 1; }
      ../.struo/out/Client/Parity/Parity.app/Contents/MacOS/Parity || return
      cmp inputs.xcfilelist "$SPEC_ROOT/original" || return
    done
  )

  It 'passes expanded input and output lists to scripts without changing the original lists'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_runtime_lists
    The status should be success
    The output should equal "helper initial
helper initial
helper edited
helper edited"
  End

  bound_script_list() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_pif/." "$WORKSPACE/" || return
    cd "$WORKSPACE" || return
    prepare_project script || return
    sed -i.bak '
      s@inputPaths = ("$(SRCROOT)/Value.custom")@inputFileListPaths = ("$(SRCROOT)/inputs.xcfilelist")@
      s@shellPath = /bin/sh@shellPath = /bin/zsh@
      s@shellScript = "cp .*@shellScript = "set -e; test -s $PAYLOAD; read -r src < $SCRIPT_INPUT_FILE_LIST_0; read -r line < $src; echo $line > $SCRIPT_OUTPUT_FILE_0"; };@
    ' Parity.xcodeproj/project.pbxproj || return
    echo '$(SRCROOT)/Value.custom' > inputs.xcfilelist
    cat > tool.star <<'EOF'
def _payload(ctx):
    out = declare_output("payload")
    write_path(out, "bound")
    return {"label_id": ctx["label"]["id"], "artifact_root": out, "default_output": out}
payload = target_kind(providers = ["artifact"], verbs = [verb("build", ["default"])], impl = _payload)
EOF
    cat > struo.star <<'EOF'
load("tool.star", "payload")
payload(name = "tool")
xcode_workspace(name = "Project", srcs = ["Parity.xcodeproj/project.pbxproj"], project = "Parity.xcodeproj", bind = {"Parity": {"Generate": {"PAYLOAD": "tool"}}})
EOF
    struo build Parity > "$SPEC_ROOT/app.log" 2>&1 || { cat "$SPEC_ROOT/app.log" >&2; return 1; }
    .struo/out/Parity/Parity.app/Contents/MacOS/Parity
  )

  It 'runs a bound file-list phase with its declared interpreter inside the sandbox'
    Skip if 'requires Xcode' xcode_unavailable
    When call bound_script_list
    The status should be success
    The output should equal 'helper generated'
  End

  implicit_archive() (
    close_shellspec_fds
    cp -R "$REPO_ROOT/fixtures/xcode_pif" "$WORKSPACE/Client" || return
    echo 'workspace(projects = ["Client"])' > "$WORKSPACE/struo.star"
    cd "$WORKSPACE/Client" || return
    prepare_project script || return
    sed -i.bak 's/dependencies = (DEP)/dependencies = ()/' Parity.xcodeproj/project.pbxproj || return
    build_native Parity || return
    "$SPEC_ROOT/dd/Build/Products/Debug/Parity.app/Contents/MacOS/Parity" || return
    struo build Client/Parity > "$SPEC_ROOT/struo.log" 2>&1 || { cat "$SPEC_ROOT/struo.log" >&2; return 1; }
    ../.struo/out/Client/Parity/Parity.app/Contents/MacOS/Parity
  )

  It 'builds a static library linked only through its product reference'
    Skip if 'requires Xcode' xcode_unavailable
    When call implicit_archive
    The status should be success
    The output should equal "helper generated
helper generated"
  End

  It 'builds the library alone and relinks its consumer through the app scheme'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_project schemes
    The status should be success
    The output should equal "helper generated
helper generated
edited generated
edited generated"
  End

  It 'rebuilds a synchronized source without compiling its excluded sibling'
    Skip if 'requires Xcode' xcode_unavailable
    When call compare_project sync
    The status should be success
    The output should equal "helper generated
helper generated
edited generated
edited generated"
  End
End
