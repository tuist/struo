#shellcheck shell=bash
# End-to-end specs for Bazel-parity Rust and C behavior in struo.star workspaces:
# `rust_test(crate = ...)`, including libraries with a build script, and
# c_library header paths.

Describe 'struo.star Rust and C parity'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  rust_toolchain_unavailable() {
    command -v rustc >/dev/null 2>&1 || return 0
    command -v cc >/dev/null 2>&1 || return 0
    return 1
  }

  c_toolchain_unavailable() {
    command -v cc >/dev/null 2>&1 || return 0
    command -v ar >/dev/null 2>&1 || return 0
    return 1
  }

  write_file() {
    mkdir -p "$WORKSPACE/$(dirname "$1")"
    printf '%s\n' "$2" > "$WORKSPACE/$1"
  }

  write_rust_crate_workspace() {
    : > "$WORKSPACE/struo.star"
    printf '%s\n' 'rust_library(
    name = "words",
    srcs = ["src/lib.rs"],
    crate_name = "words",
    visibility = ["public"],
)' | declare_directory words
    write_file words/src/lib.rs 'pub fn salutation() -> &'"'"'static str {
    "hello"
}'
    printf '%s\n' 'rust_library(
    name = "greeting",
    srcs = ["src/lib.rs"],
    deps = ["../words/words"],
    crate_name = "greeting",
    edition = "2021",
    features = ["loud"],
)

rust_test(
    name = "greeting_test",
    crate = "./greeting",
    srcs = ["tests/extra_tests.rs"],
)' | declare_directory greeting
    write_file greeting/src/lib.rs 'pub fn greeting(name: &str) -> String {
    format!("{}, {}{}", words::salutation(), capitalize(name), suffix())
}

fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(feature = "loud")]
fn suffix() -> &'"'"'static str {
    "!"
}

#[cfg(test)]
#[path = "../tests/extra_tests.rs"]
mod extra_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capitalizes_with_private_helper() {
        assert_eq!(capitalize("ada"), "Ada");
    }

    #[test]
    fn greets_through_library_only_dependency() {
        assert_eq!(words::salutation(), "hello");
        assert_eq!(greeting("ada"), "hello, Ada!");
    }
}'
    write_file greeting/tests/extra_tests.rs 'use super::capitalize;

#[test]
fn extra_source_reaches_private_items() {
    assert_eq!(capitalize("grace"), "Grace");
}'
  }

  It 'runs the unit tests of a rust_library through rust_test crate'
    Skip if 'rust toolchain is unavailable' rust_toolchain_unavailable
    write_rust_crate_workspace

    run_crate_test() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace >/dev/null || return 1
      "$STRUO_BIN" -C "$WORKSPACE" test --quiet greeting/greeting_test >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/greeting/greeting_test/test/test_results.json"
    }
    When call run_crate_test
    The status should be success
    The stdout should include 'tests::capitalizes_with_private_helper'
    The stdout should include 'tests::greets_through_library_only_dependency'
    The stdout should include 'extra_tests::extra_source_reaches_private_items'
    The stdout should include '"summary":{"total":3,"passed":3,"failed":0'
  End

  It 'runs the unit tests of a library with a build script from another package'
    Skip if 'rust toolchain is unavailable' rust_toolchain_unavailable
    : > "$WORKSPACE/struo.star"
    printf '%s\n' 'rust_library(
    name = "lib",
    srcs = ["src/lib.rs"],
    crate_name = "lib",
    edition = "2021",
    build_script = "build.rs",
    visibility = ["public"],
)' | declare_directory lib
    write_file lib/build.rs 'fn main() {
    println!("cargo:rustc-env=GREETING=hi");
    println!("cargo:rustc-cfg=from_build_script");
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("answer.rs"), "42").unwrap();
}'
    write_file lib/src/lib.rs 'pub fn answer() -> i32 { include!(concat!(env!("OUT_DIR"), "/answer.rs")) }

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_build_script_outputs() {
        assert_eq!(env!("GREETING"), "hi");
        assert!(cfg!(from_build_script));
        assert_eq!(super::answer(), 42);
    }
}'
    printf '%s\n' 'rust_test(name = "lib_test", crate = "../lib/lib")' | declare_directory tests
    run_crate_test() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" test --quiet tests/lib_test >/dev/null || return 1
      cat "$WORKSPACE/.struo/out/tests/lib_test/test/test_results.json"
      ls "$WORKSPACE/.struo/out/tests/lib_test"
    }
    When call run_crate_test
    The status should be success
    The stdout should include 'tests::reads_the_build_script_outputs'
    The stdout should include '"summary":{"total":1,"passed":1,"failed":0'
    The stdout should not include 'build-script'
  End

  It 'selects a rust_test through its crate edge when the library changes'
    write_rust_crate_workspace

    affected_by_library() {
      "$STRUO_BIN" -C "$WORKSPACE" --format json query affected-tests --changed-path greeting/src/lib.rs
      "$STRUO_BIN" -C "$WORKSPACE" --format json query affected-tests --changed-path words/src/lib.rs
      "$STRUO_BIN" -C "$WORKSPACE" --format json query targets
    }
    When call affected_by_library
    The status should be success
    The line 1 of stdout should include 'greeting/greeting_test'
    The line 2 of stdout should include '"id":"greeting/greeting_test","kind":"rust_test","reasons":["changed dependency `words/words` input `words/src/lib.rs`"]'
    The line 3 of stdout should include '"id":"greeting/greeting_test","package":"greeting","name":"greeting_test","kind":"rust_test","deps":["words/words"],"dependency_edges":{"crate":["greeting/greeting"]}'
  End

  It 'checks the visibility of inherited dependencies from the test package'
    : > "$WORKSPACE/struo.star"
    printf '%s\n' 'rust_library(name = "internal", srcs = ["internal.rs"], crate_root = "internal.rs", visibility = ["package:lib"])

rust_library(name = "lib", srcs = ["lib.rs"], crate_root = "lib.rs", deps = ["./internal"], visibility = ["public"])' | declare_directory lib
    write_file lib/internal.rs 'pub fn value() -> u32 { 1 }'
    write_file lib/lib.rs 'pub fn value() -> u32 { internal::value() }'
    printf '%s\n' 'rust_test(name = "lib_test", crate = "../lib/lib")' | declare_directory tests

    When run "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace
    The status should be success
    The stdout should include 'dependency_not_visible: target `tests/lib_test` cannot depend on `lib/internal`'
  End

  It 'rejects a rust_test crate that is not a Rust library'
    : > "$WORKSPACE/struo.star"
    printf '%s\n' 'c_library(name = "native", srcs = ["native.c"])

rust_test(name = "native_test", crate = "./native")' | declare_directory pkg
    write_file pkg/native.c 'int native(void) { return 1; }'

    validate_and_list() {
      "$STRUO_BIN" -C "$WORKSPACE" query validate-workspace
      "$STRUO_BIN" -C "$WORKSPACE" --format json query targets
    }
    When call validate_and_list
    The status should be success
    The stdout should include 'incompatible_dependency_provider: dependency `pkg/native` provides'
    The stdout should include 'but target `pkg/native_test` accepts [rust_crate]'
    The stdout should include '"dependency_edges":{"crate":["pkg/native"]}'
  End

  write_c_workspace() {
    : > "$WORKSPACE/struo.star"
    printf '%s\n' 'c_library(
    name = "answer",
    srcs = ["src/answer.c", "src/answer_internal.h"],
    hdrs = ["answer.h"],
    visibility = ["public"],
)

c_library(
    name = "prefixed",
    srcs = ["src/prefixed.c"],
    hdrs = ["public/inner/prefixed.h"],
    strip_include_prefix = "public",
    include_prefix = "pfx",
    visibility = ["public"],
)' | declare_directory native/answer
    write_file native/answer/answer.h 'int answer(void);'
    write_file native/answer/src/answer_internal.h '#define ANSWER_VALUE 42'
    write_file native/answer/src/answer.c '#include "answer_internal.h"
#include "native/answer/answer.h"
int answer(void) { return ANSWER_VALUE; }'
    write_file native/answer/public/inner/prefixed.h 'int prefixed(void);'
    write_file native/answer/src/prefixed.c '#include "pfx/inner/prefixed.h"
int prefixed(void) { return 7; }'
  }

  It 'lets a dependent include a public header by workspace path and under include_prefix'
    Skip if 'C toolchain is unavailable' c_toolchain_unavailable
    write_c_workspace
    printf '%s\n' 'c_library(
    name = "app",
    srcs = ["app.c"],
    deps = ["../native/answer/answer", "../native/answer/prefixed"],
)' | declare_directory app
    write_file app/app.c '#include "native/answer/answer.h"
#include "answer.h"
#include "pfx/inner/prefixed.h"
int total(void) { return answer() + prefixed(); }'

    build_app() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" build --quiet app/app >/dev/null || return 1
      find "$WORKSPACE/.struo/out/app/app" -name 'libapp.a' -type f | sed "s|$WORKSPACE/||"
      find "$WORKSPACE/.struo/out/native/answer/prefixed" -path '*_virtual_includes/pfx/inner/prefixed.h' -type f | sed "s|$WORKSPACE/||"
    }
    When call build_app
    The status should be success
    The line 1 of stdout should equal '.struo/out/app/app/libapp.a'
    The line 2 of stdout should equal '.struo/out/native/answer/prefixed/_virtual_includes/pfx/inner/prefixed.h'
  End

  It 'hides the stripped header path from dependents'
    Skip if 'C toolchain is unavailable' c_toolchain_unavailable
    write_c_workspace
    printf '%s\n' 'c_library(name = "app", srcs = ["app.c"], deps = ["../native/answer/prefixed"])' | declare_directory app
    write_file app/app.c '#include "inner/prefixed.h"
int total(void) { return prefixed(); }'

    When run "$STRUO_BIN" -C "$WORKSPACE" build --quiet app/app
    The status should be failure
    The stderr should include 'inner/prefixed.h'
  End

  It 'keeps a header listed in srcs private to its library'
    Skip if 'C toolchain is unavailable' c_toolchain_unavailable
    write_c_workspace
    printf '%s\n' 'c_library(name = "app", srcs = ["app.c"], deps = ["../native/answer/answer"])' | declare_directory app
    write_file app/app.c '#include "answer_internal.h"
int total(void) { return ANSWER_VALUE; }'

    When run "$STRUO_BIN" -C "$WORKSPACE" build --quiet app/app
    The status should be failure
    The stderr should include 'answer_internal.h'
  End

  It 'keeps a private header unreachable by its workspace path'
    Skip if 'C toolchain is unavailable' c_toolchain_unavailable
    write_c_workspace
    printf '%s\n' 'c_library(name = "app", srcs = ["app.c"], deps = ["../native/answer/answer"])' | declare_directory app
    write_file app/app.c '#include "native/answer/src/answer_internal.h"
int total(void) { return ANSWER_VALUE; }'

    When run "$STRUO_BIN" -C "$WORKSPACE" build --quiet app/app
    The status should be failure
    The stderr should include 'answer_internal.h'
  End

  It 'prefers a library include directory over a same-named file at the workspace root'
    Skip if 'C toolchain is unavailable' c_toolchain_unavailable
    write_file config.h '#error picked the workspace root config.h'
    write_file struo.star 'directory("pkg", lambda: c_library(name = "lib", srcs = ["a.c"], includes = ["inc"]))'
    write_file pkg/inc/config.h '#define V 1'
    write_file pkg/a.c '#include "config.h"
int v(void) { return V; }'

    When run "$STRUO_BIN" -C "$WORKSPACE" build --quiet pkg/lib
    The status should be success
    The stdout should include 'liblib.a'
  End
End
