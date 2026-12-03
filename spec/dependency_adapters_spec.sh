#shellcheck shell=bash
# End-to-end specs for locked dependency adapters and local consumers.

Include spec/support/mix.sh

Describe 'locked dependency adapters'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  copy_dependency_example() {
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/$1/." "$WORKSPACE/"
    rm -rf "$WORKSPACE/.struo"
  }

  rust_adapter_tools_unavailable() {
    ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1
  }

  forbid_native_cargo_selection() {
    mkdir -p "$WORKSPACE/tools"
    printf '#!/bin/sh\nprintf invoked >> "%s"\nexit 87\n' \
      "$WORKSPACE/cargo-invocations.log" > "$WORKSPACE/tools/cargo"
    chmod +x "$WORKSPACE/tools/cargo"
  }

  without_native_cargo() {
    PATH="$WORKSPACE/tools:$PATH" CARGO="$WORKSPACE/tools/cargo" struo "$@"
  }

  elixir_adapter_tools_unavailable() {
    ! command -v mix >/dev/null 2>&1 || ! command -v elixir >/dev/null 2>&1
  }

  zig_adapter_tools_unavailable() {
    ! command -v zig >/dev/null 2>&1
  }

  resolve_build_and_run_rust_consumer() {
    without_native_cargo --format json build cargo > "$WORKSPACE/build.json" || return
    without_native_cargo --format json query targets > "$WORKSPACE/targets.json" || return
    "$WORKSPACE/.struo/out/cargo_hello_bin_hello/hello"
  }

  reject_unsupported_cargo_selection() {
    cp "$WORKSPACE/Cargo.lock" "$WORKSPACE/Cargo.lock.before"
    without_native_cargo --format json query targets > "$WORKSPACE/rejection.json" 2>&1
    status=$?
    [ "$status" -ne 0 ] || return 1
    cmp "$WORKSPACE/Cargo.lock.before" "$WORKSPACE/Cargo.lock" || return
    cat "$WORKSPACE/rejection.json"
  }

  resolve_build_and_run_elixir_consumer() {
    struo --format json query targets > "$WORKSPACE/targets.json" || return
    struo --format json build greeting > "$WORKSPACE/build.json" || return
    elixir \
      -pa "$WORKSPACE/.struo/out/mix-locked-greeting/mix/prod/lib/locked_greeting/ebin" \
      -pa "$WORKSPACE/.struo/out/local_helper/ebin" \
      -pa "$WORKSPACE/.struo/out/greeting/ebin" \
      -e 'IO.write(Greeting.message("Struo"))'
  }

  resolve_build_and_run_zig_consumer() {
    struo --format json query targets > "$WORKSPACE/targets.json" || return
    struo --format json build hello > "$WORKSPACE/build.json" || return
    "$WORKSPACE/.struo/out/hello/hello"
  }

  It 'builds the portable external Cargo starter without native selection'
    Skip if 'Rust toolchain unavailable on this host' rust_adapter_tools_unavailable
    copy_dependency_example cargo-workspace-with-crate
    forbid_native_cargo_selection

    When call resolve_build_and_run_rust_consumer
    The status should be success
    The stdout should equal '42'
    The contents of file "$WORKSPACE/targets.json" should include '"kind":"rust_crate"'
    The contents of file "$WORKSPACE/targets.json" should include 'itoa'
    The path "$WORKSPACE/cargo-invocations.log" should not be exist
    The contents of file "$WORKSPACE/build.json" should include '"target":"cargo"'
  End

  It 'rejects unsupported Cargo dependency selection without invoking Cargo or rewriting its lock'
    Skip if 'Rust toolchain unavailable on this host' rust_adapter_tools_unavailable
    copy_dependency_example rust-binary-with-crate
    forbid_native_cargo_selection

    When call reject_unsupported_cargo_selection
    The status should be success
    The stdout should include 'native Cargo dependency selection is disabled'
    The stdout should include 'metadata_file'
    The path "$WORKSPACE/cargo-invocations.log" should not be exist
  End

  It 'runs the external Cargo starter without a native resolver'
    Skip if 'Rust toolchain unavailable on this host' rust_adapter_tools_unavailable
    copy_dependency_example cargo-workspace-with-crate
    forbid_native_cargo_selection

    When call without_native_cargo --format json run cargo_hello_bin_hello
    The status should be success
    The contents of file "$WORKSPACE/.struo/out/cargo_hello_bin_hello/run/stdout.log" should equal '42'
    The stdout should include '"target":"cargo_hello_bin_hello"'
    The path "$WORKSPACE/cargo-invocations.log" should not be exist
  End

  It 'validates the supported Cargo path dependency starter without native selection'
    Skip if 'Rust toolchain unavailable on this host' rust_adapter_tools_unavailable
    copy_dependency_example cargo-path-dependencies
    forbid_native_cargo_selection

    When call without_native_cargo --format json query validate-workspace
    The status should be success
    The stdout should include '"valid":true'
    The path "$WORKSPACE/cargo-invocations.log" should not be exist
  End

  It 'loads Mix packages and links them into a local Elixir library'
    Skip if 'Elixir toolchain unavailable on this host' elixir_adapter_tools_unavailable
    copy_dependency_example elixir-library-with-mix-dependency

    When call resolve_build_and_run_elixir_consumer
    The status should be success
    The stdout should equal 'Hello, Struo!'
    The contents of file "$WORKSPACE/targets.json" should include '"kind":"mix_package"'
    The contents of file "$WORKSPACE/targets.json" should include '"id":"mix-locked-greeting"'
    The contents of file "$WORKSPACE/build.json" should include '"target":"greeting"'
  End

  query_settled_mix_packages() {
    seed_locked_mix_package "$WORKSPACE/deps/locked_greeting" "$WORKSPACE/mix.lock" || return
    struo --format json build mix-resolved > "$SPEC_ROOT/settled.json" || return
    struo --format json query targets
  }

  It 'loads Mix packages through the settled live locked project path'
    Skip if 'Elixir toolchain unavailable on this host' elixir_adapter_tools_unavailable
    copy_dependency_example elixir-library-with-mix-dependency
    mv "$WORKSPACE/mix-dependencies.json" "$WORKSPACE/mix-dependencies.snapshot.json"
    sed -i.bak -e '/graph_file =/d' -e 's/, "mix-dependencies.json"//' -e '/^  "mix-dependencies.json",$/d' "$WORKSPACE/struo.toml"

    When call query_settled_mix_packages
    The status should be success
    The stdout should include '"kind":"mix_package"'
    The stdout should include '"id":"mix-locked-greeting"'
  End

  It 'rejects a cold live Mix query without executing metadata producers'
    Skip if 'Elixir toolchain unavailable on this host' elixir_adapter_tools_unavailable
    copy_dependency_example elixir-library-with-mix-dependency
    mv "$WORKSPACE/mix-dependencies.json" "$WORKSPACE/mix-dependencies.snapshot.json"
    sed -i.bak -e '/graph_file =/d' -e 's/, "mix-dependencies.json"//' -e '/^  "mix-dependencies.json",$/d' "$WORKSPACE/struo.toml"

    When call struo --format json query targets
    The status should be failure
    The stdout should equal ''
    The stderr should include 'deferred_graph_incomplete'
    The path "$WORKSPACE/.struo/out" should not be exist
  End

  It 'loads Zig packages and links them into a local Zig binary'
    Skip if 'Zig toolchain unavailable on this host' zig_adapter_tools_unavailable
    copy_dependency_example zig-binary-with-package

    When call resolve_build_and_run_zig_consumer
    The status should be success
    The stderr should equal '42'
    The contents of file "$WORKSPACE/targets.json" should include '"kind":"zig_package"'
    The contents of file "$WORKSPACE/targets.json" should include 'math_x45_1_x46_0_x46_0'
    The contents of file "$WORKSPACE/build.json" should include '"target":"hello"'
  End

  It 'inspects an explicitly bound legacy Swift snapshot without Swift tools'
    copy_dependency_example swift-package-dependencies-minimal

    When call struo --format json query targets
    The status should be success
    The stdout should include '"kind":"swift_package_pin"'
    The stdout should include '"id":"swiftpm-greeting-local"'
  End

  It 'rejects legacy Swift live discovery instead of invoking a native solver'
    copy_dependency_example swift-package-dependencies-minimal
    mv "$WORKSPACE/swiftpm-dependencies.json" "$WORKSPACE/swiftpm-dependencies.snapshot.json"
    sed -i.bak '/graph_file =/d' "$WORKSPACE/struo.toml"

    When call struo --format json query targets
    The status should be failure
    The stderr should include 'swift_package_native_solver_removed'
    The stderr should include 'swift_package_workspace'
  End

  It 'rejects legacy Swift builds even with vendored sources'
    copy_dependency_example swift-package-dependencies-minimal
    sed -i.bak '/graph_file =/a\
vendor_path = "Vendor/Greeting"' "$WORKSPACE/struo.toml"

    When call struo --format json build Packages
    The status should be failure
    The stderr should include 'swift_package_native_solver_removed'
    The stderr should include 'swift_package_workspace'
  End
End
