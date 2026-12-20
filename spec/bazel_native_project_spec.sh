#shellcheck shell=bash

Describe 'bazel native project'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  setup_bazel_seed() {
    cp -R "$REPO_ROOT/fixtures/bazel_rules_rust/." "$WORKSPACE/"
    export STRUO_CACHE_PROVIDER=local STRUO_CHANGE_TRACKER=0
    for command in bazel bazelisk; do
      printf '#!/bin/sh\necho LEGACY_BAZEL_MUST_NOT_RUN >&2\nexit 97\n' > "$WORKSPACE/tools/$command"
      chmod +x "$WORKSPACE/tools/$command"
    done
    export PATH="$WORKSPACE/tools:$PATH"
  }

  setup_bazel_workspace() {
    setup_bazel_seed
    export STRUO_BAZEL_DRIVER="${STRUO_BAZEL_DRIVER:-$REPO_ROOT/packages/bazel/driver.py}"
    export STRUO_BAZEL_PYTHON="${STRUO_BAZEL_PYTHON:-$SPEC_PYTHON3}"
    : "${STRUO_BAZEL_INSTALL_BASE:?see packages/bazel/README.md for ShellSpec setup}"
    : "${STRUO_BAZEL_BRIDGE_CLASSPATH:?see packages/bazel/README.md for ShellSpec setup}"
    local test_tools="$STRUO_BAZEL_INSTALL_BASE/embedded_tools/tools/test"
    cp "$test_tools/"{test-setup.sh,generate-xml.sh,dummy.sh,collect_coverage.sh} "$WORKSPACE/tools/tools/test/" || return
  }

  configure_bazel() {
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "bazel"
kind = "bazel_workspace"
[target.attrs]
bazel = "/LEGACY_BAZEL_MUST_NOT_RUN"
resolver_inputs = ["MODULE.bazel", "tools/MODULE.bazel"]
native_flags = ["--host_platform=//:host", "--platforms=//:host"]
toolchain_inputs = ["/bin/sh", "/bin/cat"]
TOML
  }

  struo_bazel() {
    "$STRUO_BIN" -C "$WORKSPACE" "$@"
  }

  build_bazel() {
    struo_bazel build --quiet "$@" > "$SPEC_ROOT/build.log" 2>&1 || { cat "$SPEC_ROOT/build.log" >&2; return 1; }
  }

  bazel_output() {
    local root="$WORKSPACE/.struo/out/$1/execroot/bazel-out"
    local matches
    matches=$(find "$root" -type f -name "$2") || return
    [ -n "$matches" ] && [ "$(printf '%s\n' "$matches" | wc -l | tr -d ' ')" = 1 ] || return 1
    cat "$matches"
  }

  target_ids() {
    local targets
    targets=$(struo_bazel --format json build bazel --quiet --graph-inventory) || return
    jq -er '.graph_inventory | select(.complete) | .targets[] | "\(.kind) \(.id)"' <<< "$targets" | sort
  }

  It 'admits unconditional workspace rc configuration without a Struo manifest'
    setup_bazel_seed
    cat > "$WORKSPACE/.bazelrc" <<'RC'
# Workspace defaults; use a different language level for builds.
build --java_language_version=17 --cxxopt='-DLEVEL=17'
common --java_language_version 11 --java_runtime_version=local_jdk
common --tool_java_language_version=21 --tool_java_runtime_version=local_jdk
common --incompatible_disallow_empty_glob --javacopt=-Xlint:-options
build --host_cxxopt=-std=c++20
test --nointerface_shared_objects --incompatible_java_info_merge_runtime_module_flags
RC

    When call struo_bazel --format json query targets
    The status should be failure
    The stderr should include '"code":"deferred_graph_incomplete"'
    The path "$WORKSPACE/struo.toml" should not be exist
  End

  It 'rejects rc imports rather than ignoring or opening them'
    setup_bazel_seed
    printf 'try-import %%workspace%%/other.bazelrc\n' > "$WORKSPACE/.bazelrc"
    printf 'common --java_language_version=21\n' > "$WORKSPACE/other.bazelrc"

    When call struo_bazel --format json query targets
    The status should be failure
    The stderr should include '"code":"bazel_rc_graph_unsupported"'
    The stderr should include 'unsupported directive `try-import`'
  End

  It 'rejects named configurations rather than ignoring their options'
    setup_bazel_seed
    printf 'build:ci --cxxopt=-DDEBUG\nbuild --config=ci\n' > "$WORKSPACE/.bazelrc"

    When call struo_bazel --format json query targets
    The status should be failure
    The stderr should include '"code":"bazel_rc_graph_unsupported"'
    The stderr should include 'unsupported directive `build:ci`'
  End

  It 'rejects an escape that becomes dangling after Bazel strips trailing spaces'
    setup_bazel_seed
    printf '%s\n' 'build --cxxopt=-DVALUE\ ' > "$WORKSPACE/.bazelrc"

    When call struo_bazel --format json query targets
    The status should be failure
    The stderr should include '"code":"bazel_rc_graph_unsupported"'
    The stderr should include 'unterminated quote or escape'
  End

  build_rc_configured_rule() {
    build_bazel bz_rc_configured || return
    bazel_output bz_rc_configured rc_configured.txt
  }

  It 'uses build rc settings for configured outputs without inheriting test settings'
    setup_bazel_workspace
    cat >> "$WORKSPACE/BUILD.bazel" <<'BZL'
filegroup(name = "empty_on_purpose", srcs = glob(["missing-*"]))
config_setting(name = "rc_build", values = {"java_language_version": "17", "cxxopt": "-DRC=build value"})
compat_copy(name = "rc_configured", src = select({":rc_build": "build.txt", "//conditions:default": "other.txt"}))
BZL
    cat > "$WORKSPACE/.bazelrc" <<'RC'
build --noincompatible_disallow_empty_glob --java_language_version=17 \
  --cxxopt='-DRC=build value'
common --java_language_version=11 # Section order matters more than line order.
test --java_language_version=21
RC
    printf 'build configuration\n' > "$WORKSPACE/build.txt"
    printf 'wrong configuration\n' > "$WORKSPACE/other.txt"

    When call build_rc_configured_rule
    The status should be success
    The stdout should equal 'build configuration'
  End

  It 'lets an owning Bazel root suppress nested ecosystem examples'
    setup_bazel_workspace
    configure_bazel
    printf '%s\n' "query = \"kind('compat_.* rule', //:*)\"" >> "$WORKSPACE/struo.toml"

    When call target_ids
    The status should be success
    The stdout should include 'bazel_workspace bazel'
    The stdout should include 'bazel_target bz_support'
    The stdout should include 'bazel_test bz_support_test'
    The stdout should not include 'cargo_workspace'
    The stdout should not include 'swift_package_workspace'
  End

  default_test_rejection() {
    local report status=0
    report=$(struo_bazel --format json test) || status=$?
    [ "$status" = 1 ] || return 2
    jq -er '
      (.plan.batches[] | select(.target == "bz_support_test") | .id) as $batch
      | .runs[] | select(.batch_id == $batch and .exit_code == 2 and .record == null and .results == null)
      | .stderr | split("\n")[] | fromjson? | .error.code
    ' <<< "$report"
  }

  It 'reports the unsupported graph-owned test in the default schedule'
    setup_bazel_workspace

    When call default_test_rejection
    The status should be success
    The stdout should equal 'bazel_graph_verb_pending'
    The stderr should be blank
    The path "$WORKSPACE/struo.toml" should not be exist
  End

  build_detected_root() {
    build_bazel || return
    bazel_output bz_support support.txt
  }

  It 'builds the complete workspace through the detected root'
    setup_bazel_workspace

    When call build_detected_root
    The status should be success
    The stdout should equal "$(cat "$WORKSPACE/support.cc")"
    The path "$WORKSPACE/struo.toml" should not be exist
  End

  compile_cpp() {
    build_bazel bz_compiled || return
    local object
    object=$(find "$WORKSPACE/.struo/out/bz_compiled/execroot/bazel-out" -name support.o -type f) || return
    [ -s "$object" ] || return 1
    nm "$object"
  }

  It 'executes a real C++ compile action lowered from Bazel analysis'
    setup_bazel_workspace
    local compiler
    compiler=$(command -v c++)
    cat >> "$WORKSPACE/compatibility.bzl" <<'BZL'

def _compile(ctx):
    obj = ctx.actions.declare_file("support.o")
    ctx.actions.run(
        executable = ctx.attr.compiler,
        arguments = ["-c", ctx.file.src.path, "-o", obj.path],
        inputs = [ctx.file.src],
        outputs = [obj],
        env = {"PATH": "/usr/bin:/bin"},
        mnemonic = "CppCompile",
    )
    return [DefaultInfo(files = depset([obj]))]

compat_compile = rule(implementation = _compile, attrs = {
    "compiler": attr.string(),
    "src": attr.label(allow_single_file = True),
})
BZL
    cat > "$WORKSPACE/BUILD.bazel" <<BZL
load(":compatibility.bzl", "compat_compile")
platform(name = "host")
compat_compile(name = "compiled", compiler = "$compiler", src = "support.cc")
BZL

    When call compile_cpp
    The status should be success
    The stdout should include 'support_answer'
  End

  It 'loads WORKSPACE.bazel-only workspaces without invoking native Bazel'
    setup_bazel_seed
    rm -f "$WORKSPACE/MODULE.bazel"
    printf 'workspace(name = "rules_rust_shape")\n' > "$WORKSPACE/WORKSPACE.bazel"

    When call struo_bazel --format json query targets
    The status should be success
    The stdout should include '"id":"bz_support"'
    The stdout should include '"id":"bz_support_test"'
    The stderr should not include 'LEGACY_BAZEL_MUST_NOT_RUN'
    The path "$WORKSPACE/struo.toml" should not be exist
  End

  It 'does not delegate an unsupported graph-owned test to native Bazel'
    setup_bazel_workspace
    configure_bazel

    When call struo_bazel --format json test bz_support_test
    The status should equal 2
    The stderr should include '"code":"bazel_graph_verb_pending"'
    The stderr should not include 'LEGACY_BAZEL_MUST_NOT_RUN'
  End

  It 'rejects running a graph-owned Bazel binary'
    setup_bazel_workspace
    configure_bazel
    cat >> "$WORKSPACE/compatibility.bzl" <<'BZL'

def _binary(ctx):
    executable = ctx.actions.declare_file(ctx.label.name + ".sh")
    ctx.actions.write(executable, "#!/bin/sh\necho NATIVE_BINARY_MUST_NOT_RUN\n", is_executable = True)
    return [DefaultInfo(executable = executable)]

compat_binary = rule(implementation = _binary, executable = True)
BZL
    cat > "$WORKSPACE/BUILD.bazel" <<'BZL'
load(":compatibility.bzl", "compat_binary")
platform(name = "host")
compat_binary(name = "app")
BZL

    When call struo_bazel --format json run bz_app
    The status should equal 2
    The stderr should include '"code":"bazel_graph_verb_pending"'
    The stdout should not include 'NATIVE_BINARY_MUST_NOT_RUN'
  End

  owned_cache_roundtrip() {
    printf alpha > "$WORKSPACE/value.txt"
    cat >> "$WORKSPACE/BUILD.bazel" <<BZL
compat_copy(name = "cached", src = "value.txt", alias = True, counter = "$SPEC_ROOT/executions")
BZL
    local shadow="$WORKSPACE/.struo/out/bz_cached/execroot"
    mkdir -p "$shadow/bazel-out"
    printf unrelated > "$shadow/bazel-out/private"
    chmod 000 "$shadow/bazel-out/private"
    build_bazel bz_cached || return
    [ "$(bazel_output bz_cached alias.txt)" = alpha ] || return 1
    [ "$(cat "$SPEC_ROOT/executions")" = x ] || return 1
    [ -z "$(find "$shadow/bazel-out" -name unused)" ] || return 1
    rm -rf "$shadow"
    build_bazel bz_cached || return
    [ "$(bazel_output bz_cached alias.txt)" = alpha ] || return 1
    [ "$(cat "$SPEC_ROOT/executions")" = x ] || return 1
    printf beta > "$WORKSPACE/value.txt"
    build_bazel bz_cached || return
    [ "$(bazel_output bz_cached alias.txt)" = beta ] || return 1
    [ "$(cat "$SPEC_ROOT/executions")" = xx ] || return 1
    printf 'restored without execution; invalidated changed input\n'
  }

  It 'restores owned outputs from cache and invalidates changed sources'
    setup_bazel_workspace
    configure_bazel

    When call owned_cache_roundtrip
    The status should be success
    The stdout should equal 'restored without execution; invalidated changed input'
    The stderr should be blank
  End

  shared_producer_build() {
    printf shared > "$WORKSPACE/shared.src"
    cat > "$WORKSPACE/BUILD.bazel" <<BZL
load(":compatibility.bzl", "compat_copy")
platform(name = "host", tags = ["manual"])
compat_copy(name = "producer", src = "shared.src", counter = "$SPEC_ROOT/executions", tags = ["manual"])
compat_copy(name = "a", src = ":producer")
compat_copy(name = "b", src = ":producer")
filegroup(name = "both", srcs = [":a", ":b"])
BZL
    build_bazel bz_both || return
    [ "$(bazel_output bz_both a.txt)" = shared ] && [ "$(bazel_output bz_both b.txt)" = shared ] || return 1
    printf 'producer ran %s time(s)\n' "$(wc -c < "$SPEC_ROOT/executions" | tr -d ' ')"
  }

  It 'runs a producer once when two actions share it in one selected closure'
    setup_bazel_workspace
    configure_bazel

    When call shared_producer_build
    The status should be success
    The stdout should equal 'producer ran 1 time(s)'
  End

  manual_targets_build() {
    cat > "$WORKSPACE/BUILD.bazel" <<'BZL'
load(":compatibility.bzl", "compat_copy", "compat_test")
platform(name = "host", tags = ["manual"])
compat_copy(name = "kept", src = "support.cc")
compat_test(name = "kept_test")
compat_test(name = "manual_test", poison = True, tags = ["manual"])
compat_copy(name = "subject", src = "missing", tags = ["manual"])
BZL
    build_bazel || return
    [ -x "$(find "$WORKSPACE/.struo/out/bz_kept_test/execroot" -name kept_test.sh -type f)" ] || return 1
    [ ! -e "$WORKSPACE/.struo/out/bz_manual_test/execroot" ] || return 1
    [ ! -e "$WORKSPACE/.struo/out/bz_subject/execroot" ] || return 1
    bazel_output bz_kept kept.txt
  }

  It 'builds non-manual wildcard roots without analyzing poisoned manual targets'
    setup_bazel_workspace
    configure_bazel

    When call manual_targets_build
    The status should be success
    The stdout should equal "$(cat "$WORKSPACE/support.cc")"
  End

  executable_build() {
    cat > "$WORKSPACE/BUILD.bazel" <<BZL
load(":compatibility.bzl", "compat_executable")
platform(name = "host")
compat_executable(name = "out", use_symlink = $1)
BZL
    build_bazel bz_out || return
    bazel_output bz_out out.txt || return
    if [ "$1" = True ]; then
      rm -rf "$WORKSPACE/.struo/out/bz_out/execroot"
      build_bazel bz_out || return
      bazel_output bz_out out.txt
    fi
  }

  It 'makes an executable symlink of a generated file executable like Bazel'
    setup_bazel_workspace
    configure_bazel

    When call executable_build True
    The status should be success
    The line 1 of stdout should equal 'ran'
    The line 2 of stdout should equal 'ran'
  End

  It 'writes an executable file write with its executable mode'
    setup_bazel_workspace
    configure_bazel

    When call executable_build False
    The status should be success
    The stdout should equal 'written'
  End

  external_copy_digest() (
    local source="$WORKSPACE"
    WORKSPACE="$1"
    mkdir -p "$WORKSPACE/repo" "$WORKSPACE/tools"
    cp "$source/compatibility.bzl" "$WORKSPACE/"
    cp -R "$source/tools/." "$WORKSPACE/tools/"
    cat > "$WORKSPACE/MODULE.bazel" <<'BZL'
module(name = "app")
bazel_dep(name = "repo", version = "1")
local_path_override(module_name = "repo", path = "repo")
local_path_override(module_name = "bazel_tools", path = "tools")
BZL
    printf 'module(name = "repo")\n' > "$WORKSPACE/repo/MODULE.bazel"
    printf 'exports_files(["tool.sh"])\n' > "$WORKSPACE/repo/BUILD.bazel"
    printf '%s\n' "$2" > "$WORKSPACE/repo/tool.sh"
    cat > "$WORKSPACE/BUILD.bazel" <<'BZL'
load(":compatibility.bzl", "compat_copy")
platform(name = "host")
compat_copy(name = "out", src = "@repo//:tool.sh")
BZL
    configure_bazel
    printf '\n' >> "$WORKSPACE/struo.toml"
    sed 's/"tools\/MODULE.bazel"/"tools\/MODULE.bazel", "repo\/MODULE.bazel"/' "$WORKSPACE/struo.toml" > "$SPEC_ROOT/external.toml"
    mv "$SPEC_ROOT/external.toml" "$WORKSPACE/struo.toml"
    build_bazel bz_out || return
    [ "$(bazel_output bz_out out.txt)" = "$2" ] || return 1
    struo_bazel --format json query evidence --limit 100 |
      jq -r '.[] | select(.kind == "action_result" and ((.outputs // {}) | keys | any(endswith("/external/repo+/tool.sh")))) | .action_digest' | sort -u
  )

  external_copies_across_checkouts() {
    local first second changed
    first=$(external_copy_digest "$SPEC_ROOT/one" same) || return
    second=$(external_copy_digest "$SPEC_ROOT/two/nested/deeper" same) || return
    changed=$(external_copy_digest "$SPEC_ROOT/three" different) || return
    [ -n "$first" ] && [ -n "$changed" ] || { echo 'no external copy recorded' >&2; return 1; }
    [ "$first" = "$second" ] && [ "$first" != "$changed" ] || return 1
    echo 'same key for same content only'
  }

  It 'keys external repository files by content, not by the checkout-specific output base'
    setup_bazel_workspace

    When call external_copies_across_checkouts
    The status should be success
    The stdout should equal 'same key for same content only'
  End

  write_runfiles_build() {
    cat > "$WORKSPACE/BUILD.bazel" <<BZL
load(":compatibility.bzl", "compat_test")
platform(name = "host")
compat_test(name = "support_test", payload = "$1", empty = "empty.txt", generated = True)
BZL
  }

  check_runfiles_build() {
    local physical shadow tree
    physical=$(cd "$WORKSPACE" && pwd -P) || return
    shadow="$physical/.struo/out/bz_support_test/execroot"
    build_bazel bz_support_test || return
    tree=$(find "$shadow/bazel-out" -type d -name '*.runfiles') || return
    [ "$(cat "$tree/_main/data/renamed.txt")" = "$1" ] &&
    [ "$(cat "$tree/_main/data/gen.txt")" = generated ] &&
    [ -f "$tree/_main/empty" ] && [ ! -s "$tree/_main/empty" ] &&
    [ ! -e "$tree/stale" ] &&
    grep -Fqx "_main/data/renamed.txt $shadow/$2" "$tree/MANIFEST"
  }

  runfiles_rebuild() {
    printf payload > "$WORKSPACE/payload.txt"
    printf changed > "$WORKSPACE/alternate.txt"
    : > "$WORKSPACE/empty.txt"
    write_runfiles_build payload.txt
    check_runfiles_build payload payload.txt || return
    find "$WORKSPACE/.struo/out/bz_support_test/execroot/bazel-out" -type d -name '*.runfiles' -exec touch '{}/stale' \;
    write_runfiles_build alternate.txt
    check_runfiles_build changed alternate.txt || return
    rm -rf "$WORKSPACE/.struo/out/bz_support_test/execroot"
    check_runfiles_build changed alternate.txt || return
    printf 'reconstructed generated, renamed, and empty runfiles\n'
  }

  It 'reconstructs generated, renamed, and empty test runfiles after removal'
    setup_bazel_workspace
    configure_bazel

    When call runfiles_rebuild
    The status should be success
    The stdout should equal 'reconstructed generated, renamed, and empty runfiles'
    The stderr should be blank
  End
End
