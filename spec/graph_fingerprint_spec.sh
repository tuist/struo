#shellcheck shell=bash
# End-to-end specs for the whole-graph content fingerprint.

Describe 'struo query graph-fingerprint'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  setup_graph_workspace() {
    cat > "$WORKSPACE/struo.toml" <<'EOF'
[workspace]
include = ["struo.toml", "pkg/struo.toml"]
EOF
    mkdir -p "$WORKSPACE/pkg"
    cat > "$WORKSPACE/pkg/struo.toml" <<'EOF'
[[target]]
name = "lib"
kind = "rust_library"
srcs = ["lib.rs"]
EOF
    printf '%s\n' 'fn lib() {}' > "$WORKSPACE/pkg/lib.rs"
    cat > "$WORKSPACE/mise.toml" <<'EOF'
[tools]
rust = "1.96.0"
EOF
  }

  It 'returns the schema and categorized components'
    setup_graph_workspace
    When call struo query graph-fingerprint --format json
    The status should be success
    The stdout should include '"struo.graph_fingerprint.v1"'
    The stdout should include '"category":"target"'
    The stdout should include '"category":"source"'
    The stdout should include '"category":"toolchain"'
    The stdout should include '"category":"manifest"'
  End

  It 'produces a stable digest across runs'
    setup_graph_workspace
    struo query graph-fingerprint --format json | jq -r '.digest' > "$WORKSPACE/one"
    struo query graph-fingerprint --format json | jq -r '.digest' > "$WORKSPACE/two"
    one="$(cat "$WORKSPACE/one")"
    two="$(cat "$WORKSPACE/two")"
    The value "$one" should equal "$two"
  End

  It 'changes the digest when a tracked source changes'
    setup_graph_workspace
    struo query graph-fingerprint --format json | jq -r '.digest' > "$WORKSPACE/before"
    printf '%s\n' 'fn changed() {}' > "$WORKSPACE/pkg/lib.rs"
    struo query graph-fingerprint --format json | jq -r '.digest' > "$WORKSPACE/after"
    before="$(cat "$WORKSPACE/before")"
    after="$(cat "$WORKSPACE/after")"
    The value "$before" should not equal "$after"
  End

  fingerprint_with_scratch_input() {
    cat > "$WORKSPACE/struo.toml" <<'EOF'
[[target]]
name = "lib"
kind = "rust_library"
srcs = ["**/*"]
EOF
    struo query graph-fingerprint --format json > "$SPEC_ROOT/before" || return
    mkdir -p "$WORKSPACE/pkg/.struo-scratch-abandoned/test/lib"
    printf 'scratch output\n' > "$WORKSPACE/pkg/.struo-scratch-abandoned/test/lib/transient.beam"
    struo query graph-fingerprint --format json > "$SPEC_ROOT/after" || return
    cmp "$SPEC_ROOT/before" "$SPEC_ROOT/after"
  }

  It 'excludes disposable runtime directories from broad source globs'
    When call fingerprint_with_scratch_input
    The status should be success
  End

  fingerprint_with_installed_gradle_projects() {
    struo query graph-fingerprint --format json > "$SPEC_ROOT/before" || return
    mkdir -p "$WORKSPACE/node_modules/dep/android" "$WORKSPACE/example/node_modules/another/android" || return
    printf 'plugins {}\n' > "$WORKSPACE/node_modules/dep/android/build.gradle" || return
    printf 'plugins {}\n' > "$WORKSPACE/example/node_modules/another/android/build.gradle.kts" || return
    struo query graph-fingerprint --format json > "$SPEC_ROOT/after" || return
    cmp "$SPEC_ROOT/before" "$SPEC_ROOT/after"
  }

  It 'keeps Gradle projects from installed packages out of the workspace graph'
    When call fingerprint_with_installed_gradle_projects
    The status should be success
  End

  validate_first_party_gradle_inputs() {
    mkdir -p "$WORKSPACE/app/src/main/java/pkg/node_modules" "$WORKSPACE/other/src/main/java" || return
    printf "plugins { id 'java' }\n" > "$WORKSPACE/app/build.gradle" || return
    printf 'plugins { java }\n' > "$WORKSPACE/other/build.gradle.kts" || return
    printf '\377' > "$WORKSPACE/app/src/main/java/pkg/node_modules/Owned.java" || return
    printf '\377' > "$WORKSPACE/other/src/main/java/Owned.java" || return
    struo query validate-workspace --format json > "$SPEC_ROOT/validation" || return
    jq -e '.diagnostics == []' "$SPEC_ROOT/validation" > /dev/null || return
    struo query target app/compileJava --format json > "$SPEC_ROOT/app" || return
    jq -e '.srcs == ["src/main/java/pkg/node_modules/Owned.java"]' "$SPEC_ROOT/app" > /dev/null || return
    struo query target other/compileJava --format json > "$SPEC_ROOT/other" || return
    jq -e '.srcs == ["src/main/java/Owned.java"]' "$SPEC_ROOT/other" > /dev/null || return
    struo query targets --format json > "$SPEC_ROOT/targets" || return
    jq -r '.[] | select(.kind == "gradle_java_compile") | .id' "$SPEC_ROOT/targets" | sort
  }

  It 'discovers both Gradle DSLs without interpreting first-party source bytes'
    When call validate_first_party_gradle_inputs
    The status should be success
    The line 1 of stdout should equal 'app/compileJava'
    The line 2 of stdout should equal 'other/compileJava'
  End

  It 'changes the digest when the Mise toolchain declaration changes'
    cat > "$WORKSPACE/struo.toml" <<'EOF'
[workspace]
include = ["struo.toml"]
EOF
    cat > "$WORKSPACE/mise.toml" <<'EOF'
[tools]
rust = "1.96.0"
EOF
    struo query graph-fingerprint --format json | jq -r '.digest' > "$WORKSPACE/before"
    cat > "$WORKSPACE/mise.toml" <<'EOF'
[tools]
rust = "1.97.0"
EOF
    struo query graph-fingerprint --format json | jq -r '.digest' > "$WORKSPACE/after"
    before="$(cat "$WORKSPACE/before")"
    after="$(cat "$WORKSPACE/after")"
    The value "$before" should not equal "$after"
  End

  It 'excludes source contents from a structure-only digest'
    setup_graph_workspace
    struo query graph-fingerprint --no-sources --format json | jq -r '.digest' > "$WORKSPACE/before"
    printf '%s\n' 'fn changed() {}' > "$WORKSPACE/pkg/lib.rs"
    struo query graph-fingerprint --no-sources --format json | jq -r '.digest' > "$WORKSPACE/after"
    before="$(cat "$WORKSPACE/before")"
    after="$(cat "$WORKSPACE/after")"
    The value "$before" should equal "$after"
  End
End
