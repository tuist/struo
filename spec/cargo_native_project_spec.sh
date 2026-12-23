#shellcheck shell=bash
# End-to-end specs for the graph Struo derives from a Cargo project without a
# manifest of its own. Each fixture is named after the open-source project
# whose layout it reproduces and stays small enough to compile quickly.

Describe 'cargo native project'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  cargo_toolchain_unavailable() {
    command -v cargo >/dev/null 2>&1 || return 0
    command -v rustc >/dev/null 2>&1 || return 0
    return 1
  }

  copy_fixture() {
    cp -R "$REPO_ROOT/fixtures/$1/." "$WORKSPACE/"
  }

  target_ids() {
    struo --format json query targets | jq -r '.[] | "\(.kind) \(.id)"' | sort
  }

  test_summary() {
    jq -rc '"\(.summary.passed)/\(.summary.total) passed, \(.summary.failed) failed"' \
      "$WORKSPACE/.struo/out/$1/test/test_results.json"
  }

  It 'derives a Cargo workspace graph with no struo.star present'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_ripgrep

    When call target_ids
    The status should be success
    The stdout should include 'cargo_workspace cargo'
    The stdout should include 'rust_library cargo_grep'
    The stdout should include 'rust_binary cargo_ripgrep_bin_rg'
    The stdout should include 'rust_test cargo_ripgrep_test_integration'
    The path "$WORKSPACE/struo.star" should not be exist
  End

  It 'says how to name a Cargo project that is only in a subdirectory'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    mkdir "$WORKSPACE/tool"
    cp -R "$REPO_ROOT/fixtures/cargo_fd/." "$WORKSPACE/tool/"
    name_the_project() {
      struo build && return 1
      printf 'workspace(projects = ["tool"])\n' > "$WORKSPACE/struo.star"
      target_ids
    }

    When call name_the_project
    The status should be success
    The stderr should include 'workspace(projects = ["ios", "services/*"])'
    The stdout should include 'cargo_workspace tool/cargo'
  End

  It 'builds and tests a Cargo project with no Struo manifest or lockfile'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_fd
    rm "$WORKSPACE/Cargo.lock"

    When call /bin/sh -c '"$1" -C "$2" build --quiet && "$1" -C "$2" test --quiet' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'struo: build cargo (cargo_workspace)'
    The stdout should include 'test batches'
    The path "$WORKSPACE/struo.star" should not be exist
    The path "$WORKSPACE/Cargo.lock" should not be exist
    The path "$WORKSPACE/.struo/out/cargo_fd_find_test_tests/test/test_results.json" should be file
  End

  It 'defaults to every first-party test in a Cargo workspace'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_ripgrep

    When call struo test --quiet
    The stdout should include 'struo: ran 7 test batches'
    The status should be success
    The path "$WORKSPACE/.struo/out/cargo_grep_doc_tests/test/test_results.json" should be file
    The path "$WORKSPACE/.struo/out/cargo_ignore_doc_tests/test/test_results.json" should be file
    The path "$WORKSPACE/.struo/out/cargo_ripgrep_test_integration/test/test_results.json" should be file
    The path "$WORKSPACE/.struo/out/cargo_ignore_test_gitignore/test/test_results.json" should be file
    The path "$WORKSPACE/.struo/out/cargo_ripgrep_bin_rg_unit_tests/test/test_results.json" should be file
    The path "$WORKSPACE/.struo/out/cargo_grep_unit_tests/test/test_results.json" should be file
    The path "$WORKSPACE/.struo/out/cargo_ignore_unit_tests/test/test_results.json" should be file
    The path "$WORKSPACE/struo.star" should not be exist
  End

  It 'names a binary target after its Cargo target rather than its package'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_fd

    When call target_ids
    The status should be success
    The stdout should include 'rust_binary cargo_fd_find_bin_fd'
    The stdout should include 'rust_test cargo_fd_find_test_tests'
  End

  It 'derives one test target per file under tests'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_hyperfine

    When call target_ids
    The status should be success
    The stdout should include 'rust_test cargo_hyperfine_test_common'
    The stdout should include 'rust_test cargo_hyperfine_test_execution_order_tests'
    The stdout should include 'rust_test cargo_hyperfine_test_integration_tests'
  End

  It 'lowers a locked third-party package into the graph'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_bat

    When call /bin/sh -c '"$1" -C "$2" build cargo_bat --quiet >/dev/null && "$1" -C "$2" --format json query targets | jq -r ".[] | .kind + \" \" + .id"' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'rust_crate itoa-1.0.18'
    The stdout should include 'rust_library cargo_bat'
  End

  It 'leaves out an optional dependency that the selected features disable'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_sqlx

    When call /bin/sh -c '"$1" -C "$2" build cargo_demo_bin_demo --quiet && "$1" -C "$2" --format json query targets | jq -r ".[].id"' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'sqlx-postgres-0.8.6'
    The stdout should not include 'sqlx-sqlite'
  End

  use_cargo_metadata_snapshot() {
    cat > "$WORKSPACE/struo.star" <<'EOF'
cargo_workspace(
    name = "cargo",
    srcs = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml", "cargo-metadata.json"],
    resolver_inputs = ["Cargo.toml", "Cargo.lock", ".cargo/config.toml", "cargo-metadata.json"],
    metadata_file = "cargo-metadata.json",
)
EOF
    host_triple=$(rustc -vV | sed -n 's/^host: //p') || return
    (cd "$WORKSPACE" && cargo metadata --format-version 1 --locked --offline) |
      jq --rawfile manifest "$WORKSPACE/Cargo.toml" --rawfile lock "$WORKSPACE/Cargo.lock" \
        --rawfile config "$WORKSPACE/.cargo/config.toml" --arg host "$host_triple" \
        '. + {struo_snapshot: {
          inputs: {"Cargo.toml": $manifest, "Cargo.lock": $lock, ".cargo/config.toml": $config},
          selection: {features: [], all_features: false, no_default_features: false, target: "", host: false, host_triple: $host}
        }}' > "$WORKSPACE/cargo-metadata.json"
  }

  It 'leaves out a feature-disabled optional dependency listed in a Cargo metadata snapshot'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_sqlx
    use_cargo_metadata_snapshot

    When call /bin/sh -c '"$1" -C "$2" build cargo_demo_bin_demo --quiet && "$1" -C "$2" --format json query targets | jq -r ".[].id"' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include 'sqlx-postgres-0.8.6'
    The stdout should not include 'sqlx-sqlite'
  End

  It 'builds and runs a binary whose sources sit outside src'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_ripgrep
    struo build cargo_ripgrep_bin_rg --quiet

    When call struo run cargo_ripgrep_bin_rg -- needle
    The status should be success
    The stdout should be present
    The contents of file "$WORKSPACE/.struo/out/cargo_ripgrep_bin_rg/run/stdout.log" should equal 'searching for needle'
  End

  It 'gives an integration test the package binary through CARGO_BIN_EXE'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_ripgrep
    struo test cargo_ripgrep_test_integration --quiet

    When call test_summary cargo_ripgrep_test_integration
    The status should be success
    The stdout should equal '1/1 passed, 0 failed'
  End

  It 'runs a test from its own package root'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_ripgrep
    struo test cargo_ignore_test_gitignore --quiet

    When call test_summary cargo_ignore_test_gitignore
    The status should be success
    The stdout should equal '1/1 passed, 0 failed'
  End

  It 'resolves an example against the development dependencies of its package'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_ripgrep

    When call struo build cargo_ignore_bin_walk --quiet
    The status should be success
    The stdout should be present
  End

  It 'gives a build script the environment Cargo documents'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_mise
    struo build cargo_mise_bin_mise --quiet

    When call struo run cargo_mise_bin_mise
    The status should be success
    The stdout should be present
    The contents of file "$WORKSPACE/.struo/out/cargo_mise_bin_mise/run/stdout.log" should equal 'aqua cache'
  End

  It 'compiles a workspace member used as a build dependency into one crate'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_mise

    When call target_ids
    The status should be success
    The stdout should include 'rust_library cargo_mise_registry'
    The stdout should not include '-host'
  End

  It 'applies the Cargo configuration environment to the compiler and the test'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_bat
    struo test cargo_bat_test_integration_tests --quiet

    When call test_summary cargo_bat_test_integration_tests
    The status should be success
    The stdout should equal '3/3 passed, 0 failed'
  End

  It 'restores an unchanged Cargo build from the action cache'
    cargo_toolchain_unavailable && Skip 'cargo and rustc are required'
    copy_fixture cargo_fd
    struo build cargo_fd_find_bin_fd --quiet
    rm "$WORKSPACE/.struo/out/cargo_fd_find_bin_fd/fd"

    When call /bin/sh -c '"$1" -C "$2" --format json build cargo_fd_find_bin_fd && "$2/.struo/out/cargo_fd_find_bin_fd/fd" needle' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The stdout should include '"cache":"hit"'
    The stdout should include 'found needle'
  End
End
