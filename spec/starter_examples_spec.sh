#shellcheck shell=bash

# Run a command with a wall-clock limit and no controlling stdin. A starter
# whose build blocks (for example on a stalled network fetch or an interactive
# prompt) must fail fast and name itself instead of hanging the whole job until
# the six-hour runner limit. `timeout`/`gtimeout` are not present on every
# runner, so fall back to a portable Perl watchdog.
starter_run() {
  _label="$1"
  shift
  if command -v timeout >/dev/null 2>&1; then
    timeout 300 "$@" </dev/null
  elif command -v gtimeout >/dev/null 2>&1; then
    gtimeout 300 "$@" </dev/null
  else
    perl -e '
      my $pid = fork();
      if ($pid == 0) { open(STDIN, "<", "/dev/null"); exec @ARGV or exit 127; }
      local $SIG{ALRM} = sub { kill "TERM", $pid; sleep 2; kill "KILL", $pid; waitpid($pid, 0); exit 124; };
      alarm 300;
      waitpid($pid, 0);
      exit($? >> 8);
    ' "$@"
  fi
  _status=$?
  if [ "$_status" -eq 124 ] || [ "$_status" -eq 137 ]; then
    echo "starter step timed out after 300s: $_label" >&2
  fi
  return "$_status"
}

# Writes a starter's files as an agent does, from what `query example` returns.
write_starter() {
  starter_run "$2 $3 write" "$STRUO_BIN" -C "$1" --format json query example "$2" "$3" |
    "$SPEC_PYTHON3" "$REPO_ROOT/spec/support/write_starter.py" "$1"
}

verify_starter_example() {
  kind="$1"
  slug="$2"
  verb="$3"
  root="$WORKSPACE/starters/$kind-$slug"
  mkdir -p "$root"

  write_starter "$root" "$kind" "$slug" || return
  case "$kind/$slug" in
    rust_binary/rust-binary-with-crate|cargo_workspace/rust-binary-with-crate)
      starter_run "$kind $slug resolve" "$STRUO_BIN" -C "$root" build cargo --quiet || return
      ;;
    go_binary/*|go_test/*)
      starter_run "$kind $slug resolve" "$STRUO_BIN" -C "$root" build --quiet >/dev/null || return
      ;;
  esac
  target_ids="$(
    starter_run "$kind $slug query" "$STRUO_BIN" -C "$root" --format json query targets |
      jq -r --arg kind "$kind" '.[] | select(.kind == $kind) | .id'
  )" || return
  if [ -z "$target_ids" ]; then
    echo "starter $kind $slug created no matching target" >&2
    return 1
  fi

  while IFS= read -r target_id; do
    [ -n "$target_id" ] || continue
    starter_run "$kind $slug $verb $target_id" "$STRUO_BIN" -C "$root" "$verb" "$target_id" --quiet || return
  done <<EOF
$target_ids
EOF

  printf 'verified %s %s with %s\n' "$kind" "$slug" "$verb"
}

verify_portable_starter_examples() {
  while IFS='|' read -r kind slug verb; do
    [ -n "$kind" ] || continue
    verify_starter_example "$kind" "$slug" "$verb" || return
  done <<'EOF'
archive_extract|archive-extract-minimal|build
blood_binary|blood-workspace-native-project|build
blood_test|blood-package-with-dependency|test
blood_test|blood-workspace-native-project|test
c_library|c-library-minimal|build
cmake_project|cmake-project-minimal|build
elixir_library|elixir-library-minimal|build
elixir_test|elixir-test-minimal|test
mix_project|mix-project-minimal|build
mix_release|mix-project-minimal|build
go_binary|go-binary-minimal|build
go_binary|go-comprehensive|build
go_test|go-comprehensive|test
javascript_build|javascript-locked-package|build
jest_test|jest-test-minimal|test
kotlin_jvm_binary|kotlin-jvm-binary-minimal|build
kotlin_jvm_library|kotlin-jvm-library-minimal|build
kotlin_jvm_test|kotlin-jvm-test-minimal|test
java_import|java-import-minimal|build
minitest_test|minitest-test-minimal|test
node_test|node-test-minimal|test
pytest_test|pytest-test-minimal|test
rspec_test|rspec-test-minimal|test
rust_binary|rust-binary-minimal|build
rust_binary|rust-binary-with-crate|build
rust_library|rust-library-minimal|build
rust_proc_macro|rust-proc-macro-minimal|build
rust_test|rust-test-minimal|build
shellspec_test|shellspec-test-minimal|test
turbo_task|turbo-task|build
turbo_test|turbo-test|test
turbo_workspace|turbo-workspace-native-project|build
vitest_test|vitest-test-minimal|test
zig_binary|zig-binary-with-library|build
zig_c_library|zig-c-library-with-c-provider|build
zig_configure|zig-configure-library-minimal|build
zig_configure_binary|zig-configure-binary-minimal|build
zig_configure_test|zig-configure-test-minimal|build
zig_dependencies|zig-binary-with-package|build
zig_library|zig-library-minimal|build
zig_manifest_proposal|zig-manifest-proposal|build
zig_options|zig-options-minimal|build
zig_package_probe|zig-package-probe|build
zig_package_source|zig-package-source-minimal|build
zig_shared_library|zig-shared-library-minimal|build
zig_static_library|zig-static-library-minimal|build
zig_test|zig-test-minimal|build
EOF
}

verify_zig_update_starter() {
  root="$WORKSPACE/starters/zig-update"
  mkdir -p "$root"
  write_starter "$root" zig_dependency_update zig-dependency-update || return
  starter_run 'Zig update starter build' "$STRUO_BIN" -C "$root" build update --quiet >/dev/null || return
  starter_run 'Zig update starter query' "$STRUO_BIN" -C "$root" --format json query targets |
    jq -e '.[] | select(.kind == "zig_dependency_update" and .id == "update")' >/dev/null || return
  test -f "$root/.struo/out/update/proposed.zon" && test -f "$root/.struo/out/update/transaction.json"
}

mixed_kotlin_cached_results() {
  local target=GreetingTests out="$WORKSPACE/.struo/out/GreetingTests" stale
  write_starter "$WORKSPACE" kotlin_jvm_test kotlin-jvm-mixed-java || return
  mkdir -p "$out/test/obsolete_classes" || return
  touch "$out/test/obsolete_classes/stale.class" || return
  starter_run 'mixed Kotlin starter cold test' "$STRUO_BIN" -C "$WORKSPACE" --quiet --format json test "$target" |
    jq -er --arg target "$target" 'select(.target == $target) | .cache' || return
  rm -rf "$out" || return
  mkdir -p "$out/test/classes" || return
  touch "$out/test/classes/stale.class" || return
  starter_run 'mixed Kotlin starter warm test' "$STRUO_BIN" -C "$WORKSPACE" --quiet --format json test "$target" |
    jq -er --arg target "$target" 'select(.target == $target) | .cache' || return
  for stale in "$out/test/obsolete_classes/stale.class" "$out/test/classes/stale.class"; do
    test ! -e "$stale" || return
  done
  test -f "$out/test/kotlin-jvm-test.log" && test -f "$out/test/native_results.txt" || return
  jq -r '[.summary.total, .summary.passed] | @tsv' "$out/test/test_results.json"
}

Describe 'portable starter examples'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  It 'validates the lint starter without writing Python bytecode beside imported files'
    mkdir -p "$WORKSPACE/modules" "$WORKSPACE/tools" "$WORKSPACE/src"
    struo --format json query module-contract > "$SPEC_ROOT/contract"
    jq -r .lint_starter "$SPEC_ROOT/contract" > "$WORKSPACE/modules/lint.star"
    echo 'import helper' > "$WORKSPACE/tools/lint_adapter.py"
    jq -r .lint_adapter_starter "$SPEC_ROOT/contract" >> "$WORKSPACE/tools/lint_adapter.py"
    touch "$WORKSPACE/tools/helper.py" "$WORKSPACE/src/example.txt"
    printf '#!/bin/sh\nexec "%s" "$@"\n' "$SPEC_PYTHON3" > "$WORKSPACE/python.sh"
    cat > "$WORKSPACE/struo.star" <<'EOF'
load("modules/lint.star", "scripted_lint")
genrule(name = "python", srcs = ["python.sh"], outs = ["python"], cmd = "cp $< $@", executable = True)
scripted_lint(name = "lint", srcs = ["src/*.txt"], dependencies = {"python": ["python"]}, analyzer = "TODO checker", program = "tools/lint_adapter.py", data = ["tools/helper.py"])
EOF
    When call struo --format json query validate-actions lint --verb lint
    The status should be success
    The stdout should include '"valid":true'
    The stdout should include '"actions_run":1'
  End

  It 'writes and executes every portable starter'
    When call verify_portable_starter_examples
    The status should be success
    The stdout should include 'verified c_library c-library-minimal with build'
    The stdout should include 'verified cmake_project cmake-project-minimal with build'
    The stdout should include 'verified pytest_test pytest-test-minimal with test'
    The stdout should include 'verified rust_binary rust-binary-minimal with build'
    The stdout should include 'verified zig_test zig-test-minimal with build'
  End

  It 'builds the Zig update starter before read-only discovery'
    When call verify_zig_update_starter
    The status should be success
    The stdout should be blank
    The stderr should be blank
  End

  It 'builds the Nx task starter and publishes its JavaScript'
    write_starter "$WORKSPACE" nx_task nx-task
    mkdir -p "$WORKSPACE/dist/apps/hello-world"
    touch "$WORKSPACE/dist/apps/hello-world/stale.js"
    When call struo --format json build hello_world__build
    The status should be success
    The stdout should include 'dist/apps/hello-world'
    The path "$WORKSPACE/dist/apps/hello-world/index.js" should be file
    The path "$WORKSPACE/dist/apps/hello-world/stale.js" should not be exist
  End

  apple_modulemap_docs() {
    mkdir -p "$WORKSPACE/sub"
    write_starter "$WORKSPACE/sub" apple_system_module apple-system-module-minimal || return
    {
      echo 'def targets():'
      sed 's/^/    /' "$WORKSPACE/sub/struo.star"
      echo 'directory("sub", targets)'
    } > "$WORKSPACE/struo.star"
    struo --format json build sub/ExampleSystem >/dev/null || return
    struo --format json query schema apple_system_module | jq -er '.attrs[] | select(.name == "modulemap") | .docs'
  }

  It 'describes the Apple system module map relative to the target directory'
    When call apple_modulemap_docs
    The status should be success
    The stdout should include 'relative to the target directory'
  End

  It 'builds the mixed Kotlin starter and restores only its declared outputs'
    When call mixed_kotlin_cached_results
    The status should be success
    The stdout should equal "$(printf 'miss\nhit\n2\t2')"
  End
End
