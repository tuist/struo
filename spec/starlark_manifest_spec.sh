#shellcheck shell=bash
# End-to-end specs for workspaces declared only in struo.star files.

Describe 'struo.star workspaces'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  rust_toolchain_unavailable() {
    command -v rustc >/dev/null 2>&1 || return 0
    command -v cc >/dev/null 2>&1 || return 0
    return 1
  }

  copy_parity_fixture() {
    fixture="$REPO_ROOT/fixtures/bazel_parity"
    (cd "$fixture" && find . -name struo.star -o -name '*.star' -o -name '*.rs' -o -name '*.c' -o -name '*.h') |
      while read -r path; do
        mkdir -p "$WORKSPACE/$(dirname "$path")"
        cp "$fixture/$path" "$WORKSPACE/$path"
      done
  }

  It 'builds, runs and tests a workspace without struo.toml'
    Skip if 'rust toolchain is unavailable' rust_toolchain_unavailable
    copy_parity_fixture

    build_run_test() {
      export STRUO_CACHE_PROVIDER=local
      find "$WORKSPACE" -name struo.toml | grep -q . && return 1
      "$STRUO_BIN" -C "$WORKSPACE" query targets > "$SPEC_ROOT/targets.txt" || return 1
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet apps/hello/version >/dev/null || return 1
      cat "$(find "$WORKSPACE/.struo/out/apps/hello/version" -name version.txt -type f)"
      "$STRUO_BIN" -C "$WORKSPACE" run apps/hello/hello >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/apps/hello/hello/run/stdout.log"
      "$STRUO_BIN" -C "$WORKSPACE" run apps/hello/hello --config token=release >/dev/null || return 1
      cat "$WORKSPACE"/.struo/out/apps/hello/hello/cfg-*/run/stdout.log
      "$STRUO_BIN" -C "$WORKSPACE" test --quiet crates/greeting/greeting_test >/dev/null || return 1
      cat "$SPEC_ROOT/targets.txt"
    }
    When call build_run_test
    The status should be success
    The line 1 of stdout should equal 'hello 0.1.0'
    The line 2 of stdout should equal 'Hello, world! The answer is 42 (debug).'
    The line 3 of stdout should equal 'Hello, world! The answer is 42 (release).'
    The stdout should include 'apps/hello/version (stamp) [build]'
    The stdout should include 'crates/greeting/greeting_test (rust_test) [build, test, test-discovery]'
    The stdout should include 'native/answer/answer (c_library) [build]'
  End

  It 'sees an edit to a loaded macro file'
    copy_parity_fixture

    rename_through_macro() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" query targets >/dev/null || return 1
      sed -i.bak 's/name + "_test"/name + "_tests"/' "$WORKSPACE/rules/macros.star" || return 1
      "$STRUO_BIN" -C "$WORKSPACE" query targets
    }
    When call rename_through_macro
    The status should be success
    The stdout should include 'crates/greeting/greeting_tests (rust_test)'
    The stdout should not include 'crates/greeting/greeting_test (rust_test)'
  End

  It 'edits a struo.star package in place'
    mkdir -p "$WORKSPACE/pkg/src"
    : > "$WORKSPACE/pkg/src/a.c"
    : > "$WORKSPACE/pkg/src/a_test.c"
    printf 'c_library(\n    name = "lib",\n    srcs = glob(["src/*.c"], exclude = ["src/*_test.c"]),\n)\n' > "$WORKSPACE/pkg/struo.star"
    edit_starlark_package() {
      printf '{"package":"pkg","operations":[{"op":"update","target_name":"lib","set":{"visibility":["private"]}}]}' |
        "$STRUO_BIN" -C "$WORKSPACE" edit apply >/dev/null || return 1
      [ ! -e "$WORKSPACE/pkg/struo.toml" ] || return 1
      cat "$WORKSPACE/pkg/struo.star"
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace
    }
    When call edit_starlark_package
    The status should be success
    The stdout should include 'srcs = glob(["src/*.c"], exclude = ["src/*_test.c"]),'
    The stdout should include 'visibility = ["private"],'
    The stdout should include 'workspace valid'
  End

  It 'materializes a starter as struo.star through MCP'
    materialize_through_mcp() {
      request='{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"struo_materialize_example","arguments":{"kind":"rust_library","slug":"rust-library-minimal","starlark":true}}}'
      printf '%s\n' "$request" | "$STRUO_BIN" -C "$WORKSPACE" mcp --allow-run >/dev/null || return 1
      [ ! -e "$WORKSPACE/crates/hello/struo.toml" ] || return 1
      cat "$WORKSPACE/crates/hello/struo.star"
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace
    }
    When call materialize_through_mcp
    The status should be success
    The stdout should include 'rust_library('
    The stdout should include 'workspace valid'
  End

  It 'points a root struo.toml at [modules] for a kind a struo.star loads'
    mkdir -p "$WORKSPACE/rules" "$WORKSPACE/pkg"
    : > "$WORKSPACE/struo.toml"
    cat > "$WORKSPACE/rules/defs.star" <<'EOF'
def _impl(ctx):
    out = declare_output("copy.txt")
    write_path(out, "copied")
    return {"out": out}

copy_file = target_kind(capabilities = [capability("build", ["default"])], impl = _impl)
EOF
    printf 'load("../rules/defs.star", "copy_file")\n\ncopy_file(name = "a")\n' > "$WORKSPACE/pkg/struo.star"
    register_through_modules() {
      "$STRUO_BIN" -C "$WORKSPACE" --format json query validate-workspace
      printf '[modules]\npaths = ["rules/defs.star"]\n' > "$WORKSPACE/struo.toml"
      "$STRUO_BIN" -C "$WORKSPACE" query targets
    }
    When call register_through_modules
    The status should be success
    The stdout should include 'lists the file in `[modules] paths`'
    The stdout should include 'pkg/a (copy_file)'
  End

  It 'resolves a list plus two selects for each configuration'
    mkdir -p "$WORKSPACE/rules" "$WORKSPACE/pkg"
    cat > "$WORKSPACE/rules/defs.star" <<'EOF'
def _impl(ctx):
    out = declare_output("words.txt")
    write_path(out, " ".join(_configured_attr(ctx, "words", [])))
    return {"out": out}

words = target_kind(
    attrs = [attr("words", "list<string>")],
    capabilities = [capability("build", ["default"])],
    impl = _impl,
)
EOF
    cat > "$WORKSPACE/struo.star" <<'EOF'
workspace(exclude = [])
EOF
    cat > "$WORKSPACE/pkg/struo.star" <<'EOF'
load("../rules/defs.star", "words")

MODE = select({"release": ["fast"], "default": ["slow"]})

words(
    name = "w",
    words = ["base"] + MODE + select({"extra": ["more"], "default": []}),
)
EOF
    build_both() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet pkg/w >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/pkg/w/words.txt"
      echo
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet pkg/w --config token=release --config token=extra >/dev/null || return 1
      cat "$WORKSPACE"/.struo/out/pkg/w/cfg-*/words.txt
    }
    When call build_both
    The status should be success
    The line 1 of stdout should equal 'base slow'
    The line 2 of stdout should equal 'base fast more'
  End

  It 'selects C sources, headers and flags by configuration'
    Skip if 'C compiler is unavailable' rust_toolchain_unavailable
    mkdir -p "$WORKSPACE/lib/include"
    : > "$WORKSPACE/struo.star"
    printf 'const char *mode(void) { return MODE_NAME; }\n' > "$WORKSPACE/lib/a.c"
    printf 'int extra(void) { return 7; }\n' > "$WORKSPACE/lib/extra.c"
    printf '#define MODE_NAME "debug-mode"\n' > "$WORKSPACE/lib/include/debug.h"
    printf '#define MODE_NAME "release-mode"\n' > "$WORKSPACE/lib/include/release.h"
    cat > "$WORKSPACE/lib/struo.star" <<'EOF'
c_library(
    name = "lib",
    srcs = ["a.c"] + select({"release": ["extra.c"], "default": []}),
    hdrs = select({"release": ["include/release.h"], "default": ["include/debug.h"]}),
    copts = ["-include"] + select({"release": ["lib/include/release.h"], "default": ["lib/include/debug.h"]}),
)
EOF
    build_both() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet lib/lib >/dev/null || return 1
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet lib/lib --config token=release >/dev/null || return 1
      for archive in "$WORKSPACE/.struo/out/lib/lib/liblib.a" "$WORKSPACE"/.struo/out/lib/lib/cfg-*/liblib.a; do
        printf '%s %s\n' "$(ar t "$archive" | sort | tr '\n' ' ')" "$(strings -a "$archive" | grep -- -mode)"
      done
    }
    When call build_both
    The status should be success
    The line 1 of stdout should equal 'a.c.o  debug-mode'
    The line 2 of stdout should equal 'a.c.o extra.c.o  release-mode'
  End

  It 'expands glob() to the files that match'
    mkdir -p "$WORKSPACE/pkg/include"
    : > "$WORKSPACE/struo.star"
    : > "$WORKSPACE/pkg/include/a.h"
    : > "$WORKSPACE/pkg/include/b.h"
    printf 'c_library(name = "a", srcs = ["a.c"], hdrs = glob(["include/*.h"]))\n' > "$WORKSPACE/pkg/struo.star"
    When run "$STRUO_BIN" -C "$WORKSPACE" --format json query target pkg/a
    The status should be success
    The stdout should include '"include/a.h","include/b.h"'
    The stdout should not include 'include/*.h'
  End

  It 'refuses to materialize a struo.star beside a struo.toml'
    : > "$WORKSPACE/struo.toml"
    When run "$STRUO_BIN" -C "$WORKSPACE" --format json edit materialize-example c_library c-library-minimal --destination . --starlark
    The status should be success
    The stdout should include '"materialized":false'
    The stdout should include 'already declares its targets in `struo.toml`'
    The path "$WORKSPACE/struo.star" should not be exist
  End

  It 'exports a graph reproduction with the files struo.star loads'
    copy_parity_fixture
    export_and_load() {
      "$STRUO_BIN" -C "$WORKSPACE" query graph-repro --output "$SPEC_ROOT/repro" >/dev/null || return 1
      "$STRUO_BIN" -C "$SPEC_ROOT/repro/workspace" query targets
    }
    When call export_and_load
    The status should be success
    The stdout should include 'crates/greeting/greeting_test (rust_test)'
  End

  It 'rejects a package with both manifests'
    mkdir -p "$WORKSPACE/pkg"
    : > "$WORKSPACE/pkg/struo.toml"
    printf 'c_library(name = "lib", srcs = ["lib.c"])\n' > "$WORKSPACE/pkg/struo.star"
    When run "$STRUO_BIN" -C "$WORKSPACE" query targets
    The status should be failure
    The stderr should include 'keep one of them'
  End
End
