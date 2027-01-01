#shellcheck shell=bash
# End-to-end specs for Go graph targets and locked vendored modules.

Describe 'Go graph'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  go_toolchain_unavailable() {
    ! command -v go >/dev/null 2>&1
  }

  It 'appends CLI arguments after declared Go arguments'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    printf 'module example.test/app\n\ngo 1.24.0\n' > "$WORKSPACE/go.mod"
    cat > "$WORKSPACE/struo.star" <<'EOF'
go_binary(name = "App", srcs = ["main.go"], package = ".", args = ["declared"])
EOF
    cat > "$WORKSPACE/main.go" <<'EOF'
package main
import ("fmt"; "os")
func main() { fmt.Printf("%q\n", os.Args[1:]) }
EOF

    When call struo --format json run App -- --flag 'two words'
    The status should be success
    The stdout should be present
    The contents of file "$WORKSPACE/.struo/out/App/run/stdout.log" should equal '["declared" "--flag" "two words"]'
  End

  go_read_only_replay_unavailable() {
    case "$(uname -s)" in Linux|Darwin) return 1 ;; esac
    return 0
  }

  change_tracker_unavailable() {
    case "$(uname -s)" in Linux|Darwin) return 1 ;; esac
    return 0
  }

  query_native_go_with_large_release_binary() {
    mkdir -p "$WORKSPACE/dist/linux/amd64"
    printf 'module example.test/release\n\ngo 1.24.0\n' > "$WORKSPACE/go.mod"
    printf 'package main\nfunc main() {}\n' > "$WORKSPACE/main.go"
    printf 'FROM scratch\nCOPY dist/linux/amd64/app /app\n' > "$WORKSPACE/Dockerfile"
    (
      cd "$WORKSPACE" || exit
      GOTOOLCHAIN=local go build -o dist/linux/amd64/app . || exit
      "$SPEC_PYTHON3" -c 'with open("dist/linux/amd64/app", "ab") as f: f.truncate(17 * 1024 * 1024)'
    ) || return
    if struo --format json query targets > "$SPEC_ROOT/cold.json" 2> "$SPEC_ROOT/cold.err"; then return 1; fi
    jq -Rse 'split("\n") | map(fromjson?) | any(.error.code == "deferred_graph_incomplete")' "$SPEC_ROOT/cold.err" >/dev/null || return
    test ! -d "$WORKSPACE/.struo/out" || return
    struo --quiet build --sandbox inputs go_release > /dev/null || return
    struo --format json query targets |
      jq -e 'any(.[]; .kind == "go_binary") and any(.[]; .kind == "dockerfile_image")'
  }

  It 'discovers Go and a Docker image beside a large native release binary'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    When call query_native_go_with_large_release_binary
    The status should be success
    The stdout should equal 'true'
  End

  compare_native_go_target_hashes() {
    export STRUO_CACHE_PROVIDER=local
    printf 'module example.test/portable\n\ngo 1.24.0\n\nrequire example.test/value v1.0.0\n' > "$WORKSPACE/go.mod"
    printf 'package portable\nimport "example.test/value"\nconst Value = value.Number\n' > "$WORKSPACE/portable.go"
    mkdir -p "$WORKSPACE/vendor/example.test/value"
    printf '# example.test/value v1.0.0\n## explicit\nexample.test/value\n' > "$WORKSPACE/vendor/modules.txt"
    printf 'package value\nconst Number = 42\n' > "$WORKSPACE/vendor/example.test/value/value.go"
    mkdir -p "$SPEC_ROOT/other/deeper"
    cp -R "$WORKSPACE" "$SPEC_ROOT/other/deeper/checkout"
    (
      struo --quiet build --all > /dev/null || exit
      struo --format json query graph-fingerprint --no-sources > "$SPEC_ROOT/first.json"
    ) || return
    (
      WORKSPACE="$SPEC_ROOT/other/deeper/checkout"
      XDG_CACHE_HOME="$SPEC_ROOT/other/cache"
      struo --quiet build --all > /dev/null || exit
      struo --format json query graph-fingerprint --no-sources > "$SPEC_ROOT/second.json"
    ) || return
    jq -e '[.components[] | select(.category == "target" and (.label | startswith("go-package-"))) | .label]
      | any(endswith("-imports-1")) and any(endswith("-dependencies"))' "$SPEC_ROOT/first.json" >/dev/null || return
    diff -u "$SPEC_ROOT/first.json" "$SPEC_ROOT/second.json"
  }

  It 'keeps native Go target hashes equal across checkout paths'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    Skip if 'Native Go read-only graph replay requires recorded bootstrap probes' go_read_only_replay_unavailable
    When call compare_native_go_target_hashes
    The status should be success
  End

  rebuild_with_new_native_embed_file() {
    mkdir -p "$WORKSPACE/assets"
    printf 'module example.test/release\n\ngo 1.24.0\n' > "$WORKSPACE/go.mod"
    cat > "$WORKSPACE/main.go" <<'EOF_GO'
package main

import (
    "embed"
    "fmt"
)

//go:embed assets/*.txt
var assets embed.FS

func main() {
    files, _ := assets.ReadDir("assets")
    fmt.Println(len(files))
}
EOF_GO
    printf 'first\n' > "$WORKSPACE/assets/a.txt"
    export STRUO_CHANGE_TRACKER=1 STRUO_RESOLUTION_CACHE=1
    struo --quiet build go_release > /dev/null || return
    "$WORKSPACE/.struo/out/go_release/go_release" || return
    if [ "$(uname -s)" = Darwin ]; then
      test ! -e "$WORKSPACE/.struo/resolution.json" || return
    else
      test -s "$WORKSPACE/.struo/resolution.json" || return
    fi
    printf 'second\n' > "$WORKSPACE/assets/b.txt"
    rm -rf "$WORKSPACE/.struo/build-receipts"
    struo --quiet build go_release > /dev/null || return
    "$WORKSPACE/.struo/out/go_release/go_release"
  }

  It 're-resolves a native Go graph when an embedded file appears'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    Skip if 'filesystem change tracker requires Unix' change_tracker_unavailable
    When call rebuild_with_new_native_embed_file
    The status should be success
    The line 1 of stdout should equal '1'
    The line 2 of stdout should equal '2'
  End

  rebuild_with_changed_assembly_constraint() {
    printf 'module example.test/release\n\ngo 1.24.0\n' > "$WORKSPACE/go.mod"
    printf 'package main\nfunc main() {}\n' > "$WORKSPACE/main.go"
    printf '//go:build windows\n\nNOT_AN_ASSEMBLY_INSTRUCTION\n' > "$WORKSPACE/extra.s"
    export STRUO_CHANGE_TRACKER=1 STRUO_RESOLUTION_CACHE=1
    struo --quiet build --sandbox inputs go_release > /dev/null || return
    if [ "$(uname -s)" = Darwin ]; then
      test ! -e "$WORKSPACE/.struo/resolution.json" || return
    else
      test -s "$WORKSPACE/.struo/resolution.json" || return
    fi
    printf '//go:build !windows\n\nNOT_AN_ASSEMBLY_INSTRUCTION\n' > "$WORKSPACE/extra.s"
    rm -rf "$WORKSPACE/.struo/build-receipts"
    struo --quiet build --sandbox inputs go_release > /dev/null 2> "$SPEC_ROOT/build.err" && return 1
    grep -q 'extra.s:3' "$SPEC_ROOT/build.err"
  }

  It 're-resolves a native Go graph when an assembly build constraint changes'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    Skip if 'filesystem change tracker requires Unix' change_tracker_unavailable
    When call rebuild_with_changed_assembly_constraint
    The status should be success
  End

  query_native_go_with_ignored_symlink() {
    printf 'module example.test/release\n\ngo 1.24.0\n' > "$WORKSPACE/go.mod"
    printf 'package main\nfunc main() {}\n' > "$WORKSPACE/main.go"
    ln -s missing.s "$WORKSPACE/extra_windows.s" || return
    struo --quiet build --sandbox inputs go_release > /dev/null || return
    struo --format json query targets | jq -e 'any(.[]; .kind == "go_binary")'
  }

  It 'discovers native Go despite an ignored dangling assembly symlink'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    Skip if 'filesystem change tracker requires Unix' change_tracker_unavailable
    When call query_native_go_with_ignored_symlink
    The status should be success
    The stdout should equal 'true'
  End

  not_unix() {
    case $(uname -s) in Linux|Darwin) return 1;; esac
    return 0
  }

  build_native_go_with_linked_vendor() {
    export GOTOOLCHAIN=local GOWORK=off GOPROXY=off GOSUMDB=off CGO_ENABLED=0
    printf 'module example.test/linked\n\ngo 1.24.0\n\nrequire example.test/message v1.0.0\n' > "$WORKSPACE/go.mod"
    printf 'package main\nimport ("fmt"; "example.test/message")\nfunc main() { fmt.Println(message.Text) }\n' > "$WORKSPACE/main.go"
    mkdir -p "$WORKSPACE/.vendor-store/example.test/message" || return
    printf '# example.test/message v1.0.0\n## explicit\nexample.test/message\n' > "$WORKSPACE/.vendor-store/modules.txt"
    printf 'package message\nvar Text = "vendored"\n' > "$WORKSPACE/.vendor-store/example.test/message/message.go"
    ln -s .vendor-store "$WORKSPACE/vendor" || return
    (cd "$WORKSPACE" && go build -mod=vendor -o "$SPEC_ROOT/native" .) || return
    local binary="$WORKSPACE/.struo/out/go_linked/go_linked"
    local source="$WORKSPACE/vendor/example.test/message"
    struo --format json build --sandbox inputs go_linked > "$SPEC_ROOT/build.json" || return
    jq -e '.cache == "miss"' "$SPEC_ROOT/build.json" >/dev/null || return
    "$SPEC_ROOT/native" > "$SPEC_ROOT/native.out" || return
    "$binary" > "$SPEC_ROOT/struo.out" || return
    cmp "$SPEC_ROOT/native.out" "$SPEC_ROOT/struo.out" || return
    cat "$SPEC_ROOT/struo.out"

    struo --format json build --sandbox inputs go_linked > "$SPEC_ROOT/build.json" || return
    jq -e '.cache == "hit"' "$SPEC_ROOT/build.json" >/dev/null || return
    rm "$binary" || return
    struo --format json build --sandbox inputs go_linked > "$SPEC_ROOT/build.json" || return
    jq -e '.cache == "hit"' "$SPEC_ROOT/build.json" >/dev/null || return
    "$binary" || return

    printf 'package message\nvar Text = "edited"\n' > "$source/message.go"
    struo --quiet build --sandbox inputs go_linked > /dev/null || return
    "$binary" || return
    printf 'package message\nfunc init() { Text = "added" }\n' > "$source/addition.go"
    struo --quiet build --sandbox inputs go_linked > /dev/null || return
    "$binary" || return
    rm "$source/addition.go" || return
    struo --quiet build --sandbox inputs go_linked > /dev/null || return
    "$binary" || return

    cp -R "$WORKSPACE/.vendor-store" "$WORKSPACE/.second-vendor" || return
    printf 'package message\nvar Text = "retargeted"\n' > "$WORKSPACE/.second-vendor/example.test/message/message.go"
    rm "$WORKSPACE/vendor" && ln -s .second-vendor "$WORKSPACE/vendor" || return
    struo --quiet build --sandbox inputs go_linked > /dev/null || return
    "$binary"
  }

  It 'builds native Go with a symlinked vendor directory'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    Skip if 'symbolic links require Unix' not_unix
    When call build_native_go_with_linked_vendor
    The status should be success
    The line 1 of stdout should equal 'vendored'
    The line 2 of stdout should equal 'vendored'
    The line 3 of stdout should equal 'edited'
    The line 4 of stdout should equal 'added'
    The line 5 of stdout should equal 'edited'
    The line 6 of stdout should equal 'retargeted'
  End

  copy_go_example() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/go-comprehensive/." "$WORKSPACE/"
  }

  exercise_go_starter() {
    struo --format json query targets > "$WORKSPACE/targets.json" || return
    struo --format json build --sandbox inputs Hello > "$WORKSPACE/build.json" || return

    hello_binary="$WORKSPACE/.struo/out/Hello/Hello"
    if [ -f "$hello_binary.exe" ]; then
      hello_binary="$hello_binary.exe"
    fi
    "$hello_binary" > "$WORKSPACE/hello.txt" || return

    struo --format json run Hello > "$WORKSPACE/run.json" || return
    struo --format json test --sandbox inputs GreetingTests > "$WORKSPACE/full-test.json" || return
    cp "$WORKSPACE/.struo/out/GreetingTests/test/test_results.json" \
      "$WORKSPACE/full-test-results.json" || return
    struo --format json query test-manifest GreetingTests > "$WORKSPACE/test-manifest.json" || return
    struo --format json test GreetingTests \
      --test-unit 'GreetingTests::TestMessage' > "$WORKSPACE/exact-test.json" || return
    manifest="$WORKSPACE/.struo/test-manifests/GreetingTests/manifest.json"
    jq '.units += [{"id":"GreetingTests::DoesNotExist","name":"DoesNotExist","suite":"./internal/greeting"}]' \
      "$manifest" > "$WORKSPACE/manifest-with-missing-unit.json" || return
    cp "$WORKSPACE/manifest-with-missing-unit.json" "$manifest" || return
    missing_batch='0000000000000000000000000000000000000000000000000000000000000000'
    struo --format json test GreetingTests \
      --batch-test-unit 'GreetingTests::DoesNotExist' \
      --test-batch-id "$missing_batch" > "$WORKSPACE/missing-test.json" || return
    struo --format json build HelloLinux > "$WORKSPACE/cross-build.json"
  }

  It 'builds, runs, tests, and cross-compiles the starter with a vendored external module'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    copy_go_example

    When call exercise_go_starter
    The status should be success
    The contents of file "$WORKSPACE/targets.json" should include '"kind":"go_module"'
    The contents of file "$WORKSPACE/targets.json" should include 'go-module-github.com_x47_pkg_x47_errors_x64_v0.9.1'
    The contents of file "$WORKSPACE/build.json" should include '"target":"Hello"'
    The contents of file "$WORKSPACE/hello.txt" should equal 'Hello, Struo!'
    The contents of file "$WORKSPACE/run.json" should include '"target":"Hello"'
    The contents of file "$WORKSPACE/.struo/out/Hello/run/stdout.log" should include 'Hello, Struo!'
    The contents of file "$WORKSPACE/full-test-results.json" should include '"type":"go_test"'
    The contents of file "$WORKSPACE/full-test-results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/full-test-results.json" should include 'GreetingTests::TestEmptyName'
    The contents of file "$WORKSPACE/full-test-results.json" should include 'GreetingTests::TestMessage'
    The contents of file "$WORKSPACE/test-manifest.json" should include 'GreetingTests::BenchmarkMessage'
    The contents of file "$WORKSPACE/.struo/out/GreetingTests/test/test_results.json" should include '"total":1'
    The contents of file "$WORKSPACE/.struo/out/GreetingTests/test/test_results.json" should include 'GreetingTests::TestMessage'
    The contents of file "$WORKSPACE/.struo/out/GreetingTests/test/test_results.json" should not include 'GreetingTests::TestEmptyName'
    The contents of file "$WORKSPACE/.struo/out/GreetingTests/test/batches/0000000000000000000000000000000000000000000000000000000000000000/test_results.json" should not include 'GreetingTests::DoesNotExist'
    The path "$WORKSPACE/.struo/out/GreetingTests/test/coverage.out" should be file
    The path "$WORKSPACE/.struo/out/GreetingTests/test/native_results.jsonl" should be file
    The path "$WORKSPACE/.struo/out/HelloLinux/HelloLinux" should be file
  End

  discover_cold_module() {
    mkdir -p "$SPEC_ROOT/proxy/example.com/unused/@v"
    printf 'module example.com/unused\n\ngo 1.26.0\n' > "$SPEC_ROOT/proxy/example.com/unused/@v/v1.0.0.mod"
    printf '{"Version":"v1.0.0","Time":"2026-01-01T00:00:00Z"}\n' > "$SPEC_ROOT/proxy/example.com/unused/@v/v1.0.0.info"
    printf 'module example.com/app\n\ngo 1.26.0\n\nrequire example.com/unused v1.0.0\n' > "$WORKSPACE/go.mod"
    printf 'package app\n' > "$WORKSPACE/app.go"
    printf 'GOPRIVATE=example.com\n' > "$SPEC_ROOT/goenv"
    cp "$WORKSPACE/go.mod" "$SPEC_ROOT/original.mod"
    export GOENV="$SPEC_ROOT/goenv" GOPROXY="file://$SPEC_ROOT/proxy" GOMODCACHE="$SPEC_ROOT/modcache"
    export GONOPROXY=none GOSUMDB=off GOWORK=off GOTOOLCHAIN=local GOFLAGS=-mod=readonly

    # A native package load does not fetch the unused requirement's manifest.
    (cd "$WORKSPACE" && go list -deps -test ./...) >/dev/null || return
    test ! -e "$GOMODCACHE/cache/download/example.com/unused/@v/v1.0.0.mod" || return

    # Ordinary builds require a declared trust pin, even for metadata-only dependencies.
    if struo --format json build go > "$SPEC_ROOT/unpinned.json" 2> "$SPEC_ROOT/unpinned.err"; then return 1; fi
    grep -q 'Missing supported Go checksum for example.com/unused v1.0.0/go.mod' "$SPEC_ROOT/unpinned.err" || return
    test ! -e "$WORKSPACE/go.sum" || return
    "$SPEC_PYTHON3" - "$SPEC_ROOT/proxy/example.com/unused/@v/v1.0.0.mod" > "$WORKSPACE/go.sum" <<'EOF_PY' || return
import base64
import hashlib
import pathlib
import sys

content = pathlib.Path(sys.argv[1]).read_bytes()
record = hashlib.sha256(content).hexdigest() + "  go.mod\n"
checksum = base64.b64encode(hashlib.sha256(record.encode()).digest()).decode()
print("example.com/unused v1.0.0/go.mod h1:" + checksum)
EOF_PY
    cp "$WORKSPACE/go.sum" "$SPEC_ROOT/original.sum" || return
    struo --quiet build --sandbox inputs go > /dev/null || return
    struo --format json query targets > "$SPEC_ROOT/targets.json" || return
    cmp "$WORKSPACE/go.mod" "$SPEC_ROOT/original.mod" || return
    cmp "$WORKSPACE/go.sum" "$SPEC_ROOT/original.sum" || return
    metadata=$(find "$WORKSPACE/.struo/out" -name module.mod -type f) || return
    test -n "$metadata" || return
    cmp "$metadata" "$SPEC_ROOT/proxy/example.com/unused/@v/v1.0.0.mod" || return
    test ! -e "$GOMODCACHE/cache/download/example.com/unused/@v/v1.0.0.mod" || return

    # Restore graph-owned metadata from Struo's cache with the proxy unavailable.
    mv "$SPEC_ROOT/proxy" "$SPEC_ROOT/offline-proxy" || return
    rm -rf "$WORKSPACE/.struo/out"
    struo --quiet build --sandbox inputs go > /dev/null || return
    struo --format json query targets > "$SPEC_ROOT/offline-targets.json" || return
    cmp "$SPEC_ROOT/targets.json" "$SPEC_ROOT/offline-targets.json" || return
    cmp "$metadata" "$SPEC_ROOT/offline-proxy/example.com/unused/@v/v1.0.0.mod" || return
    cmp "$WORKSPACE/go.sum" "$SPEC_ROOT/original.sum" || return
    test ! -e "$GOMODCACHE/cache/download/example.com/unused/@v/v1.0.0.mod" || return

    mv "$SPEC_ROOT/offline-proxy" "$SPEC_ROOT/proxy" || return
    printf 'example.com/unused v1.0.0/go.mod h1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=\n' > "$WORKSPACE/go.sum"
    if struo --format json build --sandbox inputs go > "$SPEC_ROOT/mismatch.json" 2> "$SPEC_ROOT/mismatch.err"; then return 1; fi
    grep -q 'checksum mismatch' "$SPEC_ROOT/mismatch.err" || return
    cmp "$WORKSPACE/go.mod" "$SPEC_ROOT/original.mod" || return
    jq -er '.[] | select(.kind == "go_library") | .id' "$SPEC_ROOT/targets.json"
  }

  It 'discovers a cold module whose requirement graph needs unused manifests'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable

    When call discover_cold_module
    The status should be success
    The output should equal 'go_app'
    The path "$SPEC_ROOT/modcache/cache/download/example.com/unused/@v/v1.0.0.mod" should not be exist
  End

  test_with_unneeded_parent_module() {
    export GOTOOLCHAIN=local GOWORK=off GOSUMDB=off GONOPROXY=none CGO_ENABLED=0
    export STRUO_CACHE_PROVIDER=local
    export GOPROXY="file://$SPEC_ROOT/proxy" GOMODCACHE="$SPEC_ROOT/modcache"
    mkdir -p "$WORKSPACE/_middle" "$WORKSPACE/unrelated" "$SPEC_ROOT/proxy/example.test/parent/child/@v" || return
    local proxy="$SPEC_ROOT/proxy/example.test/parent/child/@v"
    printf 'module example.test/parent/child\n\ngo 1.26.0\n' > "$proxy/v1.0.0.mod"
    printf '{"Version":"v1.0.0","Time":"2026-01-01T00:00:00Z"}\n' > "$proxy/v1.0.0.info"
    "$SPEC_PYTHON3" - "$proxy" <<'EOF_PY' || return
import pathlib
import sys
import zipfile

proxy = pathlib.Path(sys.argv[1])
with zipfile.ZipFile(proxy / "v1.0.0.zip", "w") as module:
    prefix = "example.test/parent/child@v1.0.0/"
    module.write(proxy / "v1.0.0.mod", prefix + "go.mod")
    module.writestr(prefix + "child.go", "package child\nconst Value = 17\n")
EOF_PY
    printf 'module example.test/app\n\ngo 1.26.0\n\nrequire (\n example.test/middle v1.0.0\n example.test/parent/child v1.0.0\n)\nreplace example.test/middle => ./_middle\n' > "$WORKSPACE/go.mod"
    printf 'module example.test/middle\n\ngo 1.26.0\n\nrequire example.test/parent v1.0.0\n' > "$WORKSPACE/_middle/go.mod"
    printf 'package middle\nconst Value = 3\n' > "$WORKSPACE/_middle/middle.go"
    printf 'package app\nimport "example.test/middle"\nconst Value = middle.Value\n' > "$WORKSPACE/app.go"
    cat > "$WORKSPACE/app_test.go" <<'EOF_GO'
package app_test

import (
    "example.test/app"
    "example.test/parent/child"
    "testing"
)

func TestImportedValue(t *testing.T) {
    if app.Value + child.Value != 20 { t.Fatal("unexpected imported value") }
}
EOF_GO
    printf 'package unrelated\nconst Value = 5\n' > "$WORKSPACE/unrelated/value.go"
    printf 'package unrelated\nimport "testing"\nfunc TestValue(t *testing.T) { if Value != 5 { t.Fatal(Value) } }\n' > "$WORKSPACE/unrelated/value_test.go"
    (cd "$WORKSPACE" && GOFLAGS=-modcacherw go mod download example.test/parent/child && go test -mod=readonly ./...) >/dev/null || return
    cp "$WORKSPACE/go.sum" "$SPEC_ROOT/original.sum" || return
    struo --format json test > "$SPEC_ROOT/test.json" || return
    jq -e '[.runs[] | select(.results.summary.passed == 1) | .target] | sort == ["go_app_test", "go_unrelated_test"]' "$SPEC_ROOT/test.json" >/dev/null || return
    struo --format json query affected-tests --changed-path app_test.go |
      jq -e 'map(.id) == ["go_app_test"]' >/dev/null || return
    struo --format json query affected-tests --changed-path unrelated/value.go |
      jq -e 'map(.id) == ["go_unrelated_test"]' >/dev/null || return
    cmp "$WORKSPACE/go.sum" "$SPEC_ROOT/original.sum" || return

    # The package actually imported must still have an authenticated archive.
    grep '/go.mod ' "$SPEC_ROOT/original.sum" > "$WORKSPACE/go.sum" || return
    if struo --format json test go_app_test > "$SPEC_ROOT/unpinned.json" 2> "$SPEC_ROOT/unpinned.err"; then return 1; fi
    grep -q 'missing supported Go checksum for example.test/parent/child@v1.0.0' "$SPEC_ROOT/unpinned.err"
  }

  It 'runs Go tests without fetching an unneeded parent module'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable

    When call test_with_unneeded_parent_module
    The status should be success
  End

  exercise_test_only_import() {
    mkdir -p "$WORKSPACE/lib" "$WORKSPACE/testdata/helper" "$WORKSPACE/testdata/variant" "$WORKSPACE/testdata_helper"
    printf 'module example.com/app\n\ngo 1.26.0\n' > "$WORKSPACE/go.mod"
    printf 'package helper\nconst Value = 42\n' > "$WORKSPACE/testdata/helper/value.go"
    printf 'package helper\nimport "testing"\nfunc TestNotDiscovered(t *testing.T) { t.Fatal("not a test root") }\n' > "$WORKSPACE/testdata/helper/helper_test.go"
    printf 'package testdata_helper\n' > "$WORKSPACE/testdata_helper/lib.go"
    printf 'package lib\n' > "$WORKSPACE/lib/lib.go"
    printf 'package lib\nconst TestValueInput = 17\n' > "$WORKSPACE/lib/export_test.go"
    printf 'package variant\nimport (\n _ "embed"\n "example.com/app/lib"\n)\n//go:embed value.txt\nvar Text string\nconst Value = lib.TestValueInput\n' > "$WORKSPACE/testdata/variant/value.go"
    printf 'embedded\n' > "$WORKSPACE/testdata/variant/value.txt"
    cat > "$WORKSPACE/lib/lib_test.go" <<'EOF'
package lib_test
import (
    "testing"
    "example.com/app/testdata/helper"
    "example.com/app/testdata/variant"
)
func TestValue(t *testing.T) {
    if helper.Value != 42 { t.Fatal("unexpected helper value") }
    if variant.Value != 17 || variant.Text != "embedded\n" { t.Fatal("unexpected variant value") }
}
EOF

    (cd "$WORKSPACE" && go list ./...) > "$SPEC_ROOT/native-packages.txt" || return
    struo --format json test --sandbox copied-inputs > "$SPEC_ROOT/tests.json" || return
    struo --format json query targets > "$SPEC_ROOT/targets.json" || return
    jq -e '. as $graph | .[] | select(.id == "go") |
      [.deps[] as $ready | $graph[] | select(.id == $ready) | .deps[] as $package |
        $graph[] | select(.id == $package and (.kind == "go_library" or .kind == "go_binary")) | .id] |
      sort == ["go_lib", "go_testdata_helper"]' "$SPEC_ROOT/targets.json" >/dev/null || return
    for input in testdata/helper/value.go testdata/variant/value.txt; do
      struo --format json query affected-tests --changed-path "$input" > "$SPEC_ROOT/affected.json" || return
      jq -er 'map(.id) | if . == ["go_lib_test"] then .[] else error(tostring) end' "$SPEC_ROOT/affected.json" || return
    done
    printf 'package helper\nconst Value = 19\n' > "$WORKSPACE/testdata/helper/value.go"
    if struo --format json test > "$SPEC_ROOT/changed-tests.json"; then return 1; fi
    jq -er '.runs[] | if .target == "go_lib_test" and any(.results.cases[]?; .name == "TestValue" and .status == "failed") then .target else error(tostring) end' "$SPEC_ROOT/changed-tests.json"
  }

  It 'tracks packages imported only by tests without adding their tests to the suite'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable

    When call exercise_test_only_import
    The status should be success
    The line 1 of output should equal 'go_lib_test'
    The line 2 of output should equal 'go_lib_test'
    The line 3 of output should equal 'go_lib_test'
    The contents of file "$SPEC_ROOT/tests.json" should not include 'go_testdata_helper_test'
  End

  exercise_unix_socket() {
    WORKSPACE="$WORKSPACE/$(printf '%95s' x | tr ' ' a)"
    mkdir -p "$WORKSPACE"
    printf 'module example.com/socket\n\ngo 1.26.0\n' > "$WORKSPACE/go.mod"
    cat > "$WORKSPACE/socket_test.go" <<'EOF'
package socket
import (
    "net"
    "os"
    "path/filepath"
    "testing"
)
func TestUnixSocket(t *testing.T) {
    listener, err := net.Listen("unix", filepath.Join(os.TempDir(), "socket"))
    if err != nil { t.Fatal(err) }
    defer listener.Close()
}
EOF
    (cd "$WORKSPACE" && TMPDIR="$SPEC_ROOT" go test ./...) > "$SPEC_ROOT/native.txt" || return
    struo --format json test > "$SPEC_ROOT/socket.json" || return
    jq -er '.runs[].results.summary.passed' "$SPEC_ROOT/socket.json"
  }

  It 'uses a short temp directory for Unix sockets in deep workspaces'
    Skip if 'Go toolchain unavailable on this host' go_toolchain_unavailable
    Skip if 'Unix sockets require Linux or macOS' not_unix

    When call exercise_unix_socket
    The status should be success
    The output should equal '1'
  End
End
