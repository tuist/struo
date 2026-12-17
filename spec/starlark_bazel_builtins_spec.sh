#shellcheck shell=bash
# End-to-end specs for the Bazel built-ins struo.star files and the .star
# files they load can use: native, package(), depset(), and glob() options.

Describe 'struo.star Bazel built-ins'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  c_toolchain_unavailable() {
    command -v cc >/dev/null 2>&1 || return 0
    return 1
  }

  It 'declares targets through native in a macro and skips existing ones'
    Skip if 'C toolchain is unavailable' c_toolchain_unavailable
    mkdir -p "$WORKSPACE/native/answer" "$WORKSPACE/tools"
    : > "$WORKSPACE/struo.star"
    printf 'int answer(void) { return 42; }\n' > "$WORKSPACE/native/answer/answer.c"
    printf 'int answer(void);\n' > "$WORKSPACE/native/answer/answer.h"
    cat > "$WORKSPACE/tools/defs.star" <<'EOF'
def c_lib_once(name, srcs):
    if native.existing_rule(name) != None:
        return
    native.c_library(name = name, srcs = srcs, hdrs = [name + ".h"])

def names():
    return sorted(native.existing_rules().keys())
EOF
    cat > "$WORKSPACE/native/answer/struo.star" <<'EOF'
load("tools/defs.star", "c_lib_once", "names")
c_lib_once("answer", ["answer.c"])
c_lib_once("answer", ["missing.c"])
filegroup(name = "summary", srcs = ["answer.h"], seen = names(), repo = native.repository_name(), pkg = native.package_name())
EOF
    build_through_native() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" query targets || return 1
      "$STRUO_BIN" -C "$WORKSPACE" query 'MATCH (t:Target {id: "native/answer/answer"}) RETURN t.srcs' || return 1
      "$STRUO_BIN" -C "$WORKSPACE" query 'MATCH (t:Target {id: "native/answer/summary"}) RETURN t.attrs.seen, t.attrs.repo, t.attrs.pkg' || return 1
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet native/answer/answer >/dev/null || return 1
      find "$WORKSPACE/.struo/out/native/answer/answer" -name libanswer.a -type f | grep -q . && echo built
    }
    When call build_through_native
    The status should be success
    The stdout should include 'native/answer/answer (c_library)'
    The stdout should include '["answer.c"]'
    The stdout should not include 'missing.c'
    The stdout should include '["answer"] | @ | native/answer'
    The stdout should include 'built'
  End

  It 'applies package(default_visibility) unless a target sets its own'
    mkdir -p "$WORKSPACE/lib" "$WORKSPACE/app"
    : > "$WORKSPACE/struo.star"
    : > "$WORKSPACE/lib/lib.c"
    cat > "$WORKSPACE/lib/struo.star" <<'EOF'
package(default_visibility = ["//visibility:private"])
c_library(name = "hidden", srcs = ["lib.c"])
c_library(name = "shared", srcs = ["lib.c"], visibility = ["public"])
EOF
    validate_visibility() {
      printf 'c_library(name = "app", srcs = [], deps = ["lib/hidden", "lib/shared"])\n' > "$WORKSPACE/app/struo.star"
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace
      printf 'c_library(name = "app", srcs = [], deps = ["lib/shared"])\n' > "$WORKSPACE/app/struo.star"
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace
    }
    When call validate_visibility
    The status should be success
    The stdout should include 'target `app/app` cannot depend on `lib/hidden`'
    The stdout should not include 'cannot depend on `lib/shared`'
    The stdout should include 'workspace valid'
  End

  It 'refuses package() after a target'
    mkdir -p "$WORKSPACE/lib"
    : > "$WORKSPACE/struo.star"
    printf 'c_library(name = "a")\npackage(default_visibility = ["private"])\n' > "$WORKSPACE/lib/struo.star"
    When run "$STRUO_BIN" -C "$WORKSPACE" query targets
    The status should be failure
    The stderr should include 'must come before the first target'
  End

  It 'creates a target in a package with package() through struo edit apply'
    mkdir -p "$WORKSPACE/lib"
    : > "$WORKSPACE/struo.star"
    : > "$WORKSPACE/lib/a.c"
    printf 'package(default_visibility = ["private"])\n\nc_library(name = "a", srcs = ["a.c"], visibility = ["public"])\n' > "$WORKSPACE/lib/struo.star"
    edit_package() {
      printf '{"package":"lib","operations":[{"op":"create","target":{"name":"b","kind":"c_library","srcs":["a.c"]}}]}' |
        "$STRUO_BIN" -C "$WORKSPACE" edit apply >/dev/null || return 1
      cat "$WORKSPACE/lib/struo.star"
      "$STRUO_BIN" -C "$WORKSPACE" query 'MATCH (t:Target) WHERE t.id IN ["lib/a", "lib/b"] RETURN t.id, t.visibility'
    }
    When call edit_package
    The status should be success
    The stdout should include 'package(default_visibility = ["private"])'
    The stdout should include 'name = "b",'
    The stdout should not include 'visibility = ["private"],'
    The stdout should include 'lib/a | ["public"]'
    The stdout should include 'lib/b | ["private"]'
  End

  It 'flattens depsets in order without duplicates'
    mkdir -p "$WORKSPACE/pkg"
    : > "$WORKSPACE/struo.star"
    cat > "$WORKSPACE/pkg/struo.star" <<'EOF'
base = depset(["a", "b"])
items = depset(["c", "a"], transitive = [base, base]).to_list()
filegroup(name = "t", srcs = [], items = items)
EOF
    When run "$STRUO_BIN" -C "$WORKSPACE" query 'MATCH (t:Target {id: "pkg/t"}) RETURN t.attrs.items'
    The status should be success
    The stdout should include '["a","b","c"]'
  End

  It 'adds matching directories when exclude_directories is 0'
    mkdir -p "$WORKSPACE/pkg/data/sub"
    : > "$WORKSPACE/struo.star"
    : > "$WORKSPACE/pkg/data/a.txt"
    : > "$WORKSPACE/pkg/data/sub/b.txt"
    cat > "$WORKSPACE/pkg/struo.star" <<'EOF'
filegroup(name = "files", srcs = [], found = glob(["data/*"]))
filegroup(name = "all", srcs = [], found = glob(["data/*"], exclude_directories = 0))
EOF
    When run "$STRUO_BIN" -C "$WORKSPACE" query 'MATCH (t:Target) WHERE t.id IN ["pkg/files", "pkg/all"] RETURN t.id, t.attrs.found'
    The status should be success
    The stdout should include 'pkg/files | ["data/a.txt"]'
    The stdout should include 'pkg/all | ["data/a.txt","data/sub"]'
  End

  It 'fails a glob with allow_empty = False that matches nothing'
    mkdir -p "$WORKSPACE/pkg"
    : > "$WORKSPACE/struo.star"
    : > "$WORKSPACE/pkg/a.c"
    printf 'c_library(name = "t", srcs = glob(["*.c", "*.h"], allow_empty = False))\n' > "$WORKSPACE/pkg/struo.star"
    When run "$STRUO_BIN" -C "$WORKSPACE" query targets
    The status should be failure
    The stderr should include 'glob pattern "*.h" matches nothing'
  End
End
