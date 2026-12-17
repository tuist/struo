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

  It 'rejects a package with both manifests'
    mkdir -p "$WORKSPACE/pkg"
    : > "$WORKSPACE/pkg/struo.toml"
    printf 'c_library(name = "lib", srcs = ["lib.c"])\n' > "$WORKSPACE/pkg/struo.star"
    When run "$STRUO_BIN" -C "$WORKSPACE" query targets
    The status should be failure
    The stderr should include 'keep one of them'
  End
End
