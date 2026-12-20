#shellcheck shell=bash
# End-to-end specs for C and Zig graph target kinds.

SPEC_ZIG="${SPEC_ZIG:-$(mise which zig 2>/dev/null || true)}"
export SPEC_ZIG

Describe 'C and Zig graph target kinds'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_zig_workspace'

  stop_zig_package_server() {
    if [ -n "${ZIG_GATE_PID:-}" ]; then
      kill "$ZIG_GATE_PID" 2>/dev/null || true
      wait "$ZIG_GATE_PID" 2>/dev/null || true
      unset ZIG_GATE_PID
    fi
    if [ -n "${ZIG_SERVER_PID:-}" ]; then
      kill "$ZIG_SERVER_PID" 2>/dev/null || true
      wait "$ZIG_SERVER_PID" 2>/dev/null || true
      unset ZIG_SERVER_PID
    fi
  }

  cleanup_zig_workspace() {
    stop_zig_package_server
    cleanup_workspace
  }

  write_native_toolchain_mocks() {
    mkdir -p "$WORKSPACE/bin"

    cat > "$WORKSPACE/bin/cc" <<'SH'
#!/bin/sh
set -eu
if [ "${1:-}" = "--version" ]; then
  printf '%s\n' 'cc mock'
  exit 0
fi
log_root="$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)"
printf 'cc %s\n' "$*" >> "$log_root/cc-argv.log"
out=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="${1:-}"
  fi
  shift || break
done
[ -n "$out" ] || exit 2
mkdir -p "$(dirname "$out")"
printf '%s\n' 'object' > "$out"
SH
    chmod +x "$WORKSPACE/bin/cc"

    cat > "$WORKSPACE/bin/cxx" <<'SH'
#!/bin/sh
set -eu
if [ "${1:-}" = "--version" ]; then
  printf '%s\n' 'cxx mock'
  exit 0
fi
log_root="$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)"
printf 'cxx %s\n' "$*" >> "$log_root/cc-argv.log"
out=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="${1:-}"
  fi
  shift || break
done
[ -n "$out" ] || exit 2
mkdir -p "$(dirname "$out")"
printf '%s\n' 'object' > "$out"
SH
    chmod +x "$WORKSPACE/bin/cxx"

    cat > "$WORKSPACE/bin/ar" <<'SH'
#!/bin/sh
set -eu
archive="${2:-}"
[ -n "$archive" ] || exit 2
mkdir -p "$(dirname "$archive")"
printf '%s\n' 'archive' > "$archive"
SH
    chmod +x "$WORKSPACE/bin/ar"

    cat > "$WORKSPACE/bin/zig" <<'SH'
#!/bin/sh
set -eu
cmd="${1:-}"
shift || true
log_root="$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)"
printf '%s %s\n' "$cmd" "$*" >> "$log_root/zig-argv.log"
case "$cmd" in
  version)
    printf '%s\n' '0.15.1'
    exit 0
    ;;
  translate-c)
    printf '%s\n' 'pub const translated_c_header = true;'
    exit 0
    ;;
esac

emit_bin=''
emit_docs=''
emit_asm=''
emit_ir=''
emit_bc=''
for arg in "$@"; do
  case "$arg" in
    -femit-bin=*) emit_bin="${arg#-femit-bin=}" ;;
    -femit-docs=*) emit_docs="${arg#-femit-docs=}" ;;
    -femit-asm=*) emit_asm="${arg#-femit-asm=}" ;;
    -femit-llvm-ir=*) emit_ir="${arg#-femit-llvm-ir=}" ;;
    -femit-llvm-bc=*) emit_bc="${arg#-femit-llvm-bc=}" ;;
  esac
done

for output in "$emit_asm" "$emit_ir" "$emit_bc"; do
  if [ -n "$output" ]; then
    mkdir -p "$(dirname "$output")"
    printf '%s\n' "auxiliary output for $cmd" > "$output"
  fi
done

if [ -n "$emit_docs" ]; then
  mkdir -p "$emit_docs"
  printf '%s\n' "docs for $cmd" > "$emit_docs/index.html"
fi

if [ -n "$emit_bin" ]; then
  mkdir -p "$(dirname "$emit_bin")"
  case "$cmd" in
    build-exe)
      cat > "$emit_bin" <<'BIN'
#!/bin/sh
printf 'zig executable mock:%s\n' "$*"
BIN
      chmod +x "$emit_bin"
      ;;
    test)
      cat > "$emit_bin" <<'BIN'
#!/bin/sh
printf 'zig test mock:%s env:%s test_env:%s\n' "$*" "${STRUO_ZIG_E2E_ENV:-}" "${STRUO_ZIG_TEST_ENV:-}"
if [ "${1:-}" = "fail-test" ]; then
  exit 1
fi
BIN
      chmod +x "$emit_bin"
      ;;
    build-lib)
      printf '%s\n' 'zig library mock' > "$emit_bin"
      ;;
    *)
      printf '%s\n' "unexpected zig command: $cmd" >&2
      exit 1
      ;;
  esac
fi
SH
    chmod +x "$WORKSPACE/bin/zig"

    cat > "$WORKSPACE/bin/translate-c" <<'SH'
#!/bin/sh
set -eu
log_root="$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)"
printf '%s\n' "$*" >> "$log_root/translate-c-argv.log"
out=''
while [ "$#" -gt 0 ]; do
  if [ "$1" = "-o" ]; then
    shift
    out="${1:-}"
  fi
  shift || break
done
[ -n "$out" ] || exit 2
mkdir -p "$(dirname "$out")"
printf '%s\n' 'pub const standalone_translated_c_header = true;' > "$out"
SH
    chmod +x "$WORKSPACE/bin/translate-c"
  }

  write_zig_workspace() {
    write_native_toolchain_mocks
    mkdir -p "$WORKSPACE/data" "$WORKSPACE/include" "$WORKSPACE/src"
    printf '%s\n' 'runtime data' > "$WORKSPACE/data/message.txt"
    cat > "$WORKSPACE/include/native.h" <<'H'
int native_answer(void);
H
    cat > "$WORKSPACE/src/native.c" <<'C'
int native_answer(void) { return 42; }
C
    cat > "$WORKSPACE/src/native.cc" <<'CXX'
int native_cxx_answer() { return 43; }
CXX
    cat > "$WORKSPACE/src/math.zig" <<'ZIG'
pub const answer = 42;
ZIG
    cat > "$WORKSPACE/src/dash.zig" <<'ZIG'
pub const value = 1;
ZIG
    cat > "$WORKSPACE/src/underscore.zig" <<'ZIG'
pub const value = 2;
ZIG
    cat > "$WORKSPACE/src/main.zig" <<'ZIG'
const math = @import("math");
const c = @import("c");

pub fn main() void {
    _ = math.answer;
    _ = c.translated_c_header;
}
ZIG
    cat > "$WORKSPACE/src/main_csrc.zig" <<'ZIG'
pub fn main() void {}
ZIG
    cat > "$WORKSPACE/src/main_collision.zig" <<'ZIG'
const dash = @import("dash");
const underscore = @import("underscore");

pub fn main() void {
    _ = dash.value;
    _ = underscore.value;
}
ZIG
    cat > "$WORKSPACE/src/test.zig" <<'ZIG'
test "answer" {
    try @import("std").testing.expectEqual(@as(i32, 42), 42);
}
ZIG
    cat > "$WORKSPACE/src/runner.zig" <<'ZIG'
pub fn main() void {}
ZIG
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "native"
kind = "c_library"
srcs = ["src/native.c"]

[target.attrs]
hdrs = ["include/native.h"]
includes = ["include"]
compiler = "$WORKSPACE/bin/cc"
cxx_compiler = "$WORKSPACE/bin/cxx"
archiver = "$WORKSPACE/bin/ar"
archiver_identity = "ar mock v1"

[[target]]
name = "native_cxx"
kind = "c_library"
srcs = ["src/native.cc"]

[target.attrs]
compiler = "$WORKSPACE/bin/cc"
cxx_compiler = "$WORKSPACE/bin/cxx"
archiver = "$WORKSPACE/bin/ar"
archiver_identity = "ar mock v1"

[[target]]
name = "math"
kind = "zig_library"
srcs = ["src/math.zig"]

[target.attrs]
main = "src/math.zig"
import_name = "math"

[[target]]
name = "foo-bar"
kind = "zig_library"
srcs = ["src/dash.zig"]

[target.attrs]
main = "src/dash.zig"
import_name = "dash"

[[target]]
name = "foo_bar"
kind = "zig_library"
srcs = ["src/underscore.zig"]

[target.attrs]
main = "src/underscore.zig"
import_name = "underscore"

[[target]]
name = "app"
kind = "zig_binary"
srcs = ["src/**/*.zig"]
deps = ["./math", "./native"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/main.zig"
args = ["run-arg"]
data = ["data/message.txt"]

[[target]]
name = "app_from_module"
kind = "zig_binary"
deps = ["./math"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
args = ["module-root-arg"]

[[target]]
name = "app_with_csrcs"
kind = "zig_binary"
srcs = ["src/main_csrc.zig"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/main_csrc.zig"
csrcs = ["src/native.c"]
copts = ["-DLOCAL_C_SOURCE"]

[[target]]
name = "app_collision"
kind = "zig_binary"
srcs = ["src/main_collision.zig"]
deps = ["./foo-bar", "./foo_bar"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/main_collision.zig"

[[target]]
name = "app_release"
kind = "zig_configure_binary"
srcs = ["src/**/*.zig"]
deps = ["./math", "./native"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
zig_version = "0.15.1"
main = "src/main.zig"
mode = "release_fast"
threaded = "single"
zigopt = ["-flto"]
use_cc_common_link = 1
bootstrapped = 0
args = ["release-arg"]

[[target]]
name = "archive"
kind = "zig_static_library"
srcs = ["src/**/*.zig"]
deps = ["./math", "./native"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/math.zig"

[[target]]
name = "archive_release"
kind = "zig_configure"
deps = ["./math"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
mode = "release_safe"
output = "static"

[[target]]
name = "shared_release"
kind = "zig_configure"
deps = ["./math"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
mode = "release_safe"
output = "shared"
shared_lib_name = "libcustom_configured.so"

[[target]]
name = "shared"
kind = "zig_shared_library"
srcs = ["src/**/*.zig"]
deps = ["./math", "./native"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/math.zig"
android_abi = "arm64-v8a"

[[target]]
name = "shared_named"
kind = "zig_shared_library"
srcs = ["src/**/*.zig"]
deps = ["./math"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/math.zig"
shared_lib_name = "libcustom_shared.so"

[[target]]
name = "archive_aux"
kind = "zig_static_library"
deps = ["./math"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
emit_bin = false
emit_asm = true
emit_llvm_ir = true
emit_llvm_bc = true

[[target]]
name = "tests"
kind = "zig_test"
srcs = ["src/**/*.zig"]
deps = ["./math", "./native"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/test.zig"
args = ["test-arg"]
labels = ["unit"]

[[target]]
name = "tests_custom"
kind = "zig_test"
srcs = ["src/**/*.zig"]
deps = ["./math"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/test.zig"
test_runner = "src/runner.zig"
env_inherit = ["STRUO_ZIG_E2E_ENV"]
test_env = { STRUO_ZIG_TEST_ENV = "configured" }
args = ["custom-test-arg"]
labels = ["custom"]

[[target]]
name = "tests_fail"
kind = "zig_test"
srcs = ["src/**/*.zig"]
deps = ["./math"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/test.zig"
args = ["fail-test"]
labels = ["failure"]

[[target]]
name = "tests_release"
kind = "zig_configure_test"
srcs = ["src/**/*.zig"]
deps = ["./math", "./native"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
main = "src/test.zig"
mode = "debug"
threaded = "multi"
args = ["release-test-arg"]
labels = ["unit"]

[[target]]
name = "tests_from_module"
kind = "zig_test"
deps = ["./math"]

[target.attrs]
zig = "$WORKSPACE/bin/zig"
labels = ["module"]

[[target]]
name = "native_zig"
kind = "zig_c_library"
deps = ["./native"]

[target.attrs]
translate_c = "$WORKSPACE/bin/translate-c"
translate_c_identity = "translate-c mock v1"
use_standalone_translate_c = 1
mode = "debug"
TOML
  }

  write_provider_only_c_workspace() {
    mkdir -p "$WORKSPACE/include" "$WORKSPACE/vendor"
    cat > "$WORKSPACE/include/native.h" <<'H'
int native_answer(void);
H
    printf '%s\n' 'dynamic library placeholder' > "$WORKSPACE/vendor/mylib.so"
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "native_headers"
kind = "c_library"

[target.attrs]
hdrs = ["include/native.h"]
dynamic_libraries = ["vendor/mylib.so"]
compiler = "$WORKSPACE/bin/missing-cc"
cxx_compiler = "$WORKSPACE/bin/missing-cxx"
archiver = "$WORKSPACE/bin/missing-ar"
TOML
  }

  It 'discovers C and Zig target kinds through the public query surface'
    struo --format json query target-kinds > "$WORKSPACE/target_kinds.json"

    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"c_library"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"c-library-minimal"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_library"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-library-minimal"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_binary"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-binary-with-library"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_c_library"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-c-library-with-c-provider"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_static_library"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-static-library-minimal"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_shared_library"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-shared-library-minimal"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_test"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-test-minimal"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_configure"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-configure-library-minimal"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_configure_binary"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-configure-binary-minimal"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"kind":"zig_configure_test"'
    The contents of file "$WORKSPACE/target_kinds.json" should include '"slug":"zig-configure-test-minimal"'
  End

  It 'describes C and Zig provider contracts through query schema'
    struo --format json query schema c_library > "$WORKSPACE/c_library.json"
    struo --format json query schema zig_library > "$WORKSPACE/zig_library.json"
    struo --format json query schema zig_c_library > "$WORKSPACE/zig_c_library.json"
    struo --format json query schema zig_binary > "$WORKSPACE/zig_binary.json"
    struo --format json query schema zig_static_library > "$WORKSPACE/zig_static_library.json"
    struo --format json query schema zig_shared_library > "$WORKSPACE/zig_shared_library.json"
    struo --format json query schema zig_configure > "$WORKSPACE/zig_configure.json"
    struo --format json query schema zig_test > "$WORKSPACE/zig_test.json"
    struo --format json query schema zig_configure_binary > "$WORKSPACE/zig_configure_binary.json"
    struo --format json query schema zig_configure_test > "$WORKSPACE/zig_configure_test.json"

    The contents of file "$WORKSPACE/c_library.json" should include '"providers":["c_provider","native_linkable","apple_linkable","android_native_library"]'
    The contents of file "$WORKSPACE/c_library.json" should include '"name":"archiver_identity"'
    The contents of file "$WORKSPACE/zig_library.json" should include '"providers":["zig_module"]'
    The contents of file "$WORKSPACE/zig_c_library.json" should include '"name":"translate_c_identity"'
    The contents of file "$WORKSPACE/zig_binary.json" should include '"name":"run"'
    The contents of file "$WORKSPACE/zig_binary.json" should include '"requires_outputs":["binary"]'
    The contents of file "$WORKSPACE/zig_binary.json" should include '"name":"mode"'
    The contents of file "$WORKSPACE/zig_binary.json" should include '"name":"threaded"'
    The contents of file "$WORKSPACE/zig_binary.json" should include '"name":"zigopt"'
    The contents of file "$WORKSPACE/zig_binary.json" should include '"name":"zig_version"'
    The contents of file "$WORKSPACE/zig_binary.json" should include '"name":"use_cc_common_link"'
    The contents of file "$WORKSPACE/zig_binary.json" should include '"name":"use_standalone_translate_c"'
    The contents of file "$WORKSPACE/zig_static_library.json" should include '"c_provider"'
    The contents of file "$WORKSPACE/zig_static_library.json" should include '"apple_linkable"'
    The contents of file "$WORKSPACE/zig_shared_library.json" should include '"android_native_library"'
    The contents of file "$WORKSPACE/zig_configure.json" should include '"name":"output"'
    The contents of file "$WORKSPACE/zig_test.json" should include '"struo_test_info"'
    The contents of file "$WORKSPACE/zig_test.json" should include '"requires_outputs":["binary"]'
    The contents of file "$WORKSPACE/zig_configure_binary.json" should include '"name":"run"'
    The contents of file "$WORKSPACE/zig_configure_test.json" should include '"struo_test_info"'
  End

  It 'materializes C and Zig starter examples'
    struo --format json query example c_library c-library-minimal > "$WORKSPACE/c_example.json"
    struo --format json query example zig_library zig-library-minimal > "$WORKSPACE/zig_library_example.json"
    struo --format json query example zig_binary zig-binary-with-library > "$WORKSPACE/zig_example.json"
    struo --format json query example zig_c_library zig-c-library-with-c-provider > "$WORKSPACE/zig_c_example.json"
    struo --format json query example zig_static_library zig-static-library-minimal > "$WORKSPACE/zig_static_example.json"
    struo --format json query example zig_shared_library zig-shared-library-minimal > "$WORKSPACE/zig_shared_example.json"
    struo --format json query example zig_test zig-test-minimal > "$WORKSPACE/zig_test_example.json"
    struo --format json query example zig_configure zig-configure-library-minimal > "$WORKSPACE/zig_configure_library_example.json"
    struo --format json query example zig_configure_binary zig-configure-binary-minimal > "$WORKSPACE/zig_configure_example.json"
    struo --format json query example zig_configure_test zig-configure-test-minimal > "$WORKSPACE/zig_configure_test_example.json"

    The contents of file "$WORKSPACE/c_example.json" should include '"slug":"c-library-minimal"'
    The contents of file "$WORKSPACE/c_example.json" should include 'kind = \"c_library\"'
    The contents of file "$WORKSPACE/zig_library_example.json" should include 'kind = \"zig_library\"'
    The contents of file "$WORKSPACE/zig_example.json" should include '"slug":"zig-binary-with-library"'
    The contents of file "$WORKSPACE/zig_example.json" should include 'kind = \"zig_binary\"'
    The contents of file "$WORKSPACE/zig_c_example.json" should include '"slug":"zig-c-library-with-c-provider"'
    The contents of file "$WORKSPACE/zig_c_example.json" should include 'kind = \"zig_c_library\"'
    The contents of file "$WORKSPACE/zig_static_example.json" should include 'kind = \"zig_static_library\"'
    The contents of file "$WORKSPACE/zig_shared_example.json" should include 'kind = \"zig_shared_library\"'
    The contents of file "$WORKSPACE/zig_test_example.json" should include 'kind = \"zig_test\"'
    The contents of file "$WORKSPACE/zig_configure_library_example.json" should include 'kind = \"zig_configure\"'
    The contents of file "$WORKSPACE/zig_configure_example.json" should include '"slug":"zig-configure-binary-minimal"'
    The contents of file "$WORKSPACE/zig_configure_example.json" should include 'kind = \"zig_configure_binary\"'
    The contents of file "$WORKSPACE/zig_configure_test_example.json" should include 'kind = \"zig_configure_test\"'
  End

  It 'builds a C provider target'
    write_zig_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json build native > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The path "$WORKSPACE/.struo/out/native/libnative.a" should be file
    The contents of file "$WORKSPACE/.struo/out/native/libnative.a" should include 'archive'
    The path "$WORKSPACE/.struo/out/native/objects/src/native.c.o" should be file
    The contents of file "$WORKSPACE/.struo/out/native/objects/src/native.c.o" should include 'object'
  End

  c_archive_tools_unavailable() {
    ! command -v cc >/dev/null 2>&1 || ! command -v ar >/dev/null 2>&1
  }

  rebuild_c_archive_without_removed_source() {
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "native"
kind = "c_library"
srcs = ["*.c"]
TOML
    printf '%s\n' 'int kept(void) { return 7; }' > "$WORKSPACE/kept.c"
    printf '%s\n' 'int removed(void) { return 11; }' > "$WORKSPACE/removed.c"
    struo --format json build native > /dev/null || return
    rm "$WORKSPACE/removed.c"
    struo --format json build native > /dev/null || return
    ar t "$WORKSPACE/.struo/out/native/libnative.a"
  }

  It 'removes obsolete archive members when C sources are removed'
    Skip if 'C compiler or archiver unavailable' c_archive_tools_unavailable

    When call rebuild_c_archive_without_removed_source
    The status should be success
    The stdout should include 'kept.c.o'
    The stdout should not include 'removed.c.o'
  End

  It 'builds a provider-only C target without probing C tools'
    write_provider_only_c_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json build native_headers > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    [ ! -e "$WORKSPACE/.struo/out/native_headers/libnative_headers.a" ]
  End

  build_self_hosted_zig_twice() {
    write_zig_workspace
    for flag_attribute in zigopt zigopts linkopts; do
      cat >> "$WORKSPACE/struo.toml" <<TOML

[[target]]
name = "self_hosted_$flag_attribute"
kind = "zig_test"
srcs = ["src/test.zig"]
[target.attrs]
main = "src/test.zig"
$flag_attribute = ["-fno-llvm"]
strip = true
zig = "$WORKSPACE/bin/zig"
TOML
      struo --format json build "self_hosted_$flag_attribute" || return
      struo --format json build "self_hosted_$flag_attribute" || return
    done
  }

  It 'does not reuse self-hosted Zig compiler outputs'
    When call build_self_hosted_zig_twice
    The status should be success
    The stdout should include '"cache":"bypass"'
    The stdout should not include '"cache":"hit"'
    The contents of file "$WORKSPACE/zig-argv.log" should include '-fno-llvm'
  End

  build_zig_debug_policy_twice() {
    write_zig_workspace
    cat >> "$WORKSPACE/struo.toml" <<TOML

[[target]]
name = "policy"
kind = "zig_test"
srcs = ["src/test.zig"]
[target.attrs]
main = "src/test.zig"
strip = $1
zig = "$WORKSPACE/bin/zig"
TOML
    struo --format json build policy || return
    rm "$WORKSPACE/.struo/out/policy/policy"
    struo --format json build policy
  }

  It 'bypasses unstripped Zig compilation without removing debug information'
    When call build_zig_debug_policy_twice false
    The status should be success
    The stdout should include '"cache":"bypass"'
    The stdout should not include '"cache":"hit"'
    The contents of file "$WORKSPACE/zig-argv.log" should not include '-fstrip'
  End

  It 'restores explicitly stripped LLVM outputs from the cache'
    When call build_zig_debug_policy_twice true
    The status should be success
    The stdout should include '"cache":"miss"'
    The stdout should include '"cache":"hit"'
    The path "$WORKSPACE/.struo/out/policy/policy" should be file
  End

  build_zig_strip_override_twice() {
    write_zig_workspace
    cat >> "$WORKSPACE/struo.toml" <<TOML

[[target]]
name = "policy"
kind = "zig_test"
srcs = ["src/test.zig"]
[target.attrs]
main = "src/test.zig"
strip = true
zigopts = ["-fno-strip"]
zig = "$WORKSPACE/bin/zig"
TOML
    struo --format json build policy || return
    struo --format json build policy
  }

  It 'bypasses caching when explicit no-strip overrides strip=true'
    When call build_zig_strip_override_twice
    The status should be success
    The stdout should include '"cache":"bypass"'
    The stdout should not include '"cache":"hit"'
    The contents of file "$WORKSPACE/zig-argv.log" should include '-fno-strip'
  End

  build_zig_dependency_strip_twice() {
    write_zig_workspace
    cat >> "$WORKSPACE/struo.toml" <<TOML

[[target]]
name = "stripped_dependency"
kind = "zig_library"
srcs = ["src/math.zig"]
[target.attrs]
main = "src/math.zig"
zigopts = ["-fstrip"]
zig = "$WORKSPACE/bin/zig"

[[target]]
name = "policy"
kind = "zig_test"
srcs = ["src/test.zig"]
deps = ["stripped_dependency"]
[target.attrs]
main = "src/test.zig"
zig = "$WORKSPACE/bin/zig"
TOML
    struo --format json build policy || return
    struo --format json build policy
  }

  It 'does not treat a dependency module strip flag as stripping the root module'
    When call build_zig_dependency_strip_twice
    The status should be success
    The stdout should include '"cache":"bypass"'
    The stdout should not include '"cache":"hit"'
    The contents of file "$WORKSPACE/zig-argv.log" should include '-fstrip'
  End

  It 'reports LLVM backend failures without silently falling back'
    write_zig_workspace
    cat > "$WORKSPACE/bin/zig" <<'SH'
#!/bin/sh
if [ "$1" = version ]; then
  printf '%s\n' '0.16.0'
  exit 0
fi
printf '%s\n' 'LLVM backend unavailable in selected compiler' >&2
exit 1
SH

    When call struo --format json build tests
    The status should be failure
    The stderr should include 'LLVM backend unavailable in selected compiler'
    The stderr should include '"schema":"struo.error.v1"'
  End

  It 'builds a C++ provider target with the C++ compiler only when needed'
    write_zig_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json build native_cxx > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The path "$WORKSPACE/.struo/out/native_cxx/libnative_cxx.a" should be file
    The path "$WORKSPACE/.struo/out/native_cxx/objects/src/native.cc.o" should be file
    The contents of file "$WORKSPACE/cc-argv.log" should include 'cxx -c src/native.cc'
  End

  It 'builds Zig binary, configured binary, static library, configured library, and shared library targets with C provider deps'
    write_zig_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json build app > /dev/null && "$1" -C "$2" --format json build app_release > /dev/null && "$1" -C "$2" --format json build archive > /dev/null && "$1" -C "$2" --format json build archive_release > /dev/null && "$1" -C "$2" --format json build shared > /dev/null && "$1" -C "$2" --format json build shared_release > /dev/null && "$1" -C "$2" --format json build shared_named > /dev/null && "$1" -C "$2" --format json build native_zig > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The path "$WORKSPACE/.struo/out/app/app" should be file
    The contents of file "$WORKSPACE/zig-argv.log" should include 'build-exe -fllvm'
    The contents of file "$WORKSPACE/.struo/out/app/app" should include 'zig executable mock'
    The path "$WORKSPACE/.struo/out/app_release/app_release" should be file
    The contents of file "$WORKSPACE/.struo/out/app_release/app_release" should include 'zig executable mock'
    The path "$WORKSPACE/.struo/out/app/c_c.zig" should be file
    The contents of file "$WORKSPACE/.struo/out/app/c_c.zig" should include 'translated_c_header'
    The path "$WORKSPACE/.struo/out/app/app.docs/index.html" should be file
    The contents of file "$WORKSPACE/.struo/out/app/app.docs/index.html" should include 'docs for build-exe'
    The path "$WORKSPACE/.struo/out/archive/libarchive.a" should be file
    The contents of file "$WORKSPACE/.struo/out/archive/libarchive.a" should include 'zig library mock'
    The path "$WORKSPACE/.struo/out/archive_release/libarchive_release.a" should be file
    The contents of file "$WORKSPACE/.struo/out/archive_release/libarchive_release.a" should include 'zig library mock'
    shared_library="$WORKSPACE/.struo/out/shared/libshared.so"
    [ -f "$shared_library" ] || shared_library="$WORKSPACE/.struo/out/shared/libshared.dylib"
    The path "$shared_library" should be file
    The contents of file "$shared_library" should include 'zig library mock'
    The path "$WORKSPACE/.struo/out/shared_release/libcustom_configured.so" should be file
    The contents of file "$WORKSPACE/.struo/out/shared_release/libcustom_configured.so" should include 'zig library mock'
    The path "$WORKSPACE/.struo/out/shared_named/libcustom_shared.so" should be file
    The contents of file "$WORKSPACE/.struo/out/shared_named/libcustom_shared.so" should include 'zig library mock'
    The path "$WORKSPACE/.struo/out/native_zig/native_zig_c.zig" should be file
    The contents of file "$WORKSPACE/.struo/out/native_zig/native_zig_c.zig" should include 'standalone_translated_c_header'
    The contents of file "$WORKSPACE/zig-argv.log" should include '-O ReleaseFast'
    The contents of file "$WORKSPACE/zig-argv.log" should include '-fsingle-threaded'
    The contents of file "$WORKSPACE/zig-argv.log" should include '-flto'
    The contents of file "$WORKSPACE/translate-c-argv.log" should include '--emulate=clang'
  End

  It 'builds Zig targets that use dependency roots, direct C sources, collision-safe modules, and auxiliary outputs'
    write_zig_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json build app_from_module > /dev/null && "$1" -C "$2" --format json build app_with_csrcs > /dev/null && "$1" -C "$2" --format json build app_collision > /dev/null && "$1" -C "$2" --format json build archive_aux > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The path "$WORKSPACE/.struo/out/app_from_module/app_from_module" should be file
    The contents of file "$WORKSPACE/.struo/out/app_from_module/app_from_module" should include 'zig executable mock'
    The path "$WORKSPACE/.struo/out/app_with_csrcs/app_with_csrcs" should be file
    The contents of file "$WORKSPACE/.struo/out/app_with_csrcs/app_with_csrcs" should include 'zig executable mock'
    The path "$WORKSPACE/.struo/out/app_collision/app_collision" should be file
    The contents of file "$WORKSPACE/.struo/out/app_collision/app_collision" should include 'zig executable mock'
    The path "$WORKSPACE/.struo/out/archive_aux/archive_aux.s" should be file
    The contents of file "$WORKSPACE/.struo/out/archive_aux/archive_aux.s" should include 'auxiliary output for build-lib'
    The path "$WORKSPACE/.struo/out/archive_aux/archive_aux.ll" should be file
    The contents of file "$WORKSPACE/.struo/out/archive_aux/archive_aux.ll" should include 'auxiliary output for build-lib'
    The path "$WORKSPACE/.struo/out/archive_aux/archive_aux.bc" should be file
    The contents of file "$WORKSPACE/.struo/out/archive_aux/archive_aux.bc" should include 'auxiliary output for build-lib'
    The contents of file "$WORKSPACE/zig-argv.log" should include '-cflags -DLOCAL_C_SOURCE -- src/native.c'
    The contents of file "$WORKSPACE/zig-argv.log" should include 'dash=struo_foo_x45_bar'
    The contents of file "$WORKSPACE/zig-argv.log" should include 'underscore=struo_foo_ubar'
  End

  It 'runs a Zig binary target through struo run'
    write_zig_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json run app > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The path "$WORKSPACE/.struo/out/app/run/run.json" should be file
    The path "$WORKSPACE/.struo/out/app/run/stdout.log" should be file
    The contents of file "$WORKSPACE/.struo/out/app/run/run.json" should include '"target":"app"'
    The contents of file "$WORKSPACE/.struo/out/app/run/run.json" should include '"exit_code":0'
    The contents of file "$WORKSPACE/.struo/out/app/run/stdout.log" should include 'zig executable mock:run-arg'
  End

  It 'runs a Zig test target through struo test'
    write_zig_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json test tests > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The path "$WORKSPACE/.struo/out/tests/test/test_results.json" should be file
    The path "$WORKSPACE/.struo/out/tests/test/zig-test.log" should be file
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"target":"tests"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/zig-test.log" should include 'zig test mock:test-arg'
  End

  It 'runs a configured Zig test target through struo test'
    write_zig_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json test tests_release > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The path "$WORKSPACE/.struo/out/tests_release/test/test_results.json" should be file
    The contents of file "$WORKSPACE/.struo/out/tests_release/test/test_results.json" should include '"target":"tests_release"'
    The contents of file "$WORKSPACE/.struo/out/tests_release/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/tests_release/test/zig-test.log" should include 'zig test mock:release-test-arg'
    The contents of file "$WORKSPACE/zig-argv.log" should include '-fno-single-threaded'
  End

  It 'runs a Zig test with custom runner and inherited environment'
    write_zig_workspace

    When call /bin/sh -c 'STRUO_ZIG_E2E_ENV=from-host "$1" -C "$2" --format json test tests_custom > /dev/null' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be success
    The contents of file "$WORKSPACE/.struo/out/tests_custom/test/test_results.json" should include '"target":"tests_custom"'
    The contents of file "$WORKSPACE/.struo/out/tests_custom/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/tests_custom/test/zig-test.log" should include 'zig test mock:custom-test-arg env:from-host test_env:configured'
    The contents of file "$WORKSPACE/zig-argv.log" should include '--test-runner src/runner.zig'
  End

  It 'writes failed Zig test result artifacts'
    write_zig_workspace

    When call /bin/sh -c '"$1" -C "$2" --format json test tests_fail > /dev/null 2> "$2/tests_fail.stderr"' sh "$STRUO_BIN" "$WORKSPACE"
    The status should be failure
    The path "$WORKSPACE/.struo/out/tests_fail/test/test_results.json" should be file
    The path "$WORKSPACE/.struo/out/tests_fail/test/zig-test.log" should be file
    The path "$WORKSPACE/.struo/out/tests_fail/test/native_results.txt" should be file
    The contents of file "$WORKSPACE/.struo/out/tests_fail/test/test_results.json" should include '"target":"tests_fail"'
    The contents of file "$WORKSPACE/.struo/out/tests_fail/test/test_results.json" should include '"status":"failed"'
    The contents of file "$WORKSPACE/.struo/out/tests_fail/test/zig-test.log" should include 'zig test mock:fail-test'
    The contents of file "$WORKSPACE/.struo/out/tests_fail/test/native_results.txt" should include 'exit: 1'
  End

  It 'discovers dependency-rooted Zig tests through struo query tests'
    write_zig_workspace

    struo --format json query tests > "$WORKSPACE/tests_query.json"

    The contents of file "$WORKSPACE/tests_query.json" should include '"id":"tests_from_module"'
    The contents of file "$WORKSPACE/tests_query.json" should include '"kind":"zig_test"'
    The contents of file "$WORKSPACE/tests_query.json" should include '"runner":"zig_test"'
    The contents of file "$WORKSPACE/tests_query.json" should include '"labels":["module"]'
  End

  real_zig_unavailable() {
    [ ! -x "$SPEC_ZIG" ]
  }

  build_after_changing_zig_response_file() {
    printf '%s\n' 'pub fn main() void {}' > "$WORKSPACE/main.zig"
    printf '%s\n' '-fllvm' > "$WORKSPACE/flags.rsp"
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "app"
kind = "zig_binary"
srcs = ["main.zig"]
[target.attrs]
zig = "$SPEC_ZIG"
main = "main.zig"
strip = true
emit_docs = false
zigopt = ["@flags.rsp"]
TOML
    struo --format json build app > "$WORKSPACE/initial.json" || return
    printf '%s\n' '--invalid-struo-response-option' > "$WORKSPACE/flags.rsp"
    struo --format json build app
  }

  It 'runs Zig again when a response file can hide undeclared inputs'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable
    When call build_after_changing_zig_response_file
    The status should be failure
    The stderr should include '--invalid-struo-response-option'
    The contents of file "$WORKSPACE/initial.json" should include '"cache":"bypass"'
  End

  translate_after_changing_zig_response_file() {
    printf '%s\n' '#define ANSWER 42' > "$WORKSPACE/api.h"
    printf '%s\n' '-DTEST_RESPONSE=1' > "$WORKSPACE/flags.rsp"
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "headers"
kind = "c_library"
[target.attrs]
hdrs = ["api.h"]
[[target]]
name = "bindings"
kind = "zig_c_library"
deps = ["./headers"]
[target.attrs]
zig = "$SPEC_ZIG"
zigopt = ["@flags.rsp"]
TOML
    struo --format json build bindings > "$WORKSPACE/initial.json" || return
    rm "$WORKSPACE/.struo/out/bindings/bindings_c.zig" || return
    printf '%s\n' '--invalid-struo-response-option' > "$WORKSPACE/flags.rsp"
    struo --format json build bindings
  }

  It 'does not restore cached Zig bindings after a response file changes'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable
    When call translate_after_changing_zig_response_file
    The status should be failure
    The stderr should include '--invalid-struo-response-option'
    The contents of file "$WORKSPACE/initial.json" should include '"cache":"bypass"'
  End

  exercise_generated_zig_module() {
    example="$REPO_ROOT/crates/struo-frontend/prelude/examples/zig-generated-library"
    cp "$example/"* "$WORKSPACE/"
    awk -v zig="$SPEC_ZIG" '{print; if ($0 == "strip = true") print "zig = \"" zig "\""}' "$example/struo.toml" > "$WORKSPACE/struo.toml"
    struo --format json test check > /dev/null || return
    struo --format json build generated > "$WORKSPACE/warm.json" || return
    printf '%s\n' 'pub const answer: u32 = @import("base").answer + 9;' > "$WORKSPACE/module.txt"
    if struo --format json test check > "$WORKSPACE/changed.json" 2> "$WORKSPACE/changed.stderr"; then
      return 1
    fi
    cp "$WORKSPACE/.struo/out/check/test/test_results.json" "$WORKSPACE/changed-results.json"
    printf '%s\n' 'pub const answer: u32 = 28;' > "$WORKSPACE/base.zig"
    struo --format json test check > /dev/null || return
    rm "$WORKSPACE/.struo/out/generated/generated.zig"
    struo --format json build generated > /dev/null
  }

  It 'compiles generated modules, invalidates changed inputs, and restores cached sources'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call exercise_generated_zig_module
    The status should be success
    The contents of file "$WORKSPACE/warm.json" should include '"cache":"hit"'
    The contents of file "$WORKSPACE/changed-results.json" should include '"status":"failed"'
    The contents of file "$WORKSPACE/.struo/out/check/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/.struo/out/generated/generated.zig" should include '+ 9'
    The path "$WORKSPACE/.struo/out/generator/generator.docs" should not be exist
  End

  write_real_zig_test_workspace() {
    mkdir -p "$WORKSPACE/src"
    printf '%s\n' 'test "answer" { try @import("std").testing.expect(true); }' > "$WORKSPACE/src/test.zig"
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "tests"
kind = "zig_test"
srcs = ["src/test.zig"]

[target.attrs]
main = "src/test.zig"
strip = true
zig = "$SPEC_ZIG"
TOML
  }

  test_real_zig_twice() {
    write_real_zig_test_workspace
    struo --format json test tests > /dev/null || return
    struo --format json test tests
  }

  It 'replays a repeated Zig test run entirely from the cache'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_real_zig_twice
    The status should be success
    The stdout should include '"cache":"hit"'
    The stdout should not include '"cache":"bypass"'
  End

  write_zig_options_workspace() {
    mkdir -p "$WORKSPACE/src"
    cat > "$WORKSPACE/src/test.zig" <<'ZIG'
const std = @import("std");
const options = @import("build_options");

test "options" {
    try std.testing.expectEqualStrings("say \"hi\"\\\n", options.greeting);
    try std.testing.expectEqual(3, options.count);
    try std.testing.expectEqual(@as(u16, 7), options.port);
    try std.testing.expect(options.enabled);
    try std.testing.expect(options.dbfile == null);
    try std.testing.expectEqual(@as(usize, 2), options.paths.len);
    try std.testing.expectEqualStrings("b", options.paths[1]);
}
ZIG
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "options"
kind = "zig_options"

[target.attrs]
import_name = "build_options"

[target.attrs.options]
greeting = "say \"hi\"\\\\\n"
count = 3
port = 7
enabled = true
paths = ["a", "b"]

[target.attrs.option_types]
port = "u16"
dbfile = "?[]const u8"

[[target]]
name = "tests"
kind = "zig_test"
srcs = ["src/test.zig"]
deps = ["options"]

[target.attrs]
main = "src/test.zig"
strip = true
zig = "$SPEC_ZIG"
TOML
  }

  It 'generates Zig build options modules'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable
    write_zig_options_workspace

    When call struo --format json test tests
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"status":"passed"'
  End

  rehash_zig_native_fixture() {
    old_root="$1"
    probe="$SPEC_ROOT/native-hash"
    mkdir -p "$probe"
    printf '%s\n' 'pub fn build(_: *@import("std").Build) void {}' > "$probe/build.zig"
    pin="$(cd "$probe" && "$SPEC_ZIG" fetch "$WORKSPACE/$old_root")" || return
    new_root="zig-pkg/$pin"
    if [ "$old_root" != "$new_root" ]; then
      mv "$WORKSPACE/$old_root" "$WORKSPACE/$new_root"
      python3 - "$WORKSPACE/build.zig.zon" "${old_root##*/}" "$pin" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace(sys.argv[2], sys.argv[3]))
PY
    fi
    printf '%s\n' "$new_root"
  }

  write_zig_fetched_packages_workspace() {
    metrics="zig-pkg/metrics-0.0.0-W7G4eIegAQD4XxA9Co7Atbw59u_2zvxYf406AZuoAHPM"
    ws="zig-pkg/ws-0.1.0-ZPISdUoQBQC7zw1uSwbOEYdxZiTxNN4nf9RlWBsN0_Nd"
    clib="zig-pkg/N-V-__8AACEAAAB_rDn3xc2-6jq59LJVVFqbUESizAb4TgYz"
    mkdir -p "$WORKSPACE/src" "$WORKSPACE/$metrics/src" "$WORKSPACE/$ws/src" "$WORKSPACE/$clib"
    cat > "$WORKSPACE/build.zig.zon" <<'ZON'
.{
    .name = .app,
    .version = "0.0.0",
    .fingerprint = 0x472add02ac73d53c,
    .paths = .{""},
    .dependencies = .{
        .metrics = .{
            .url = "https://example.invalid/metrics.tar.gz",
            .hash = "metrics-0.0.0-W7G4eIegAQD4XxA9Co7Atbw59u_2zvxYf406AZuoAHPM",
        },
        .ws = .{
            .url = "https://example.invalid/ws.tar.gz",
            .hash = "ws-0.1.0-ZPISdUoQBQC7zw1uSwbOEYdxZiTxNN4nf9RlWBsN0_Nd",
        },
        .clib = .{
            .url = "https://example.invalid/clib.tar.gz",
            .hash = "N-V-__8AACEAAAB_rDn3xc2-6jq59LJVVFqbUESizAb4TgYz",
        },
    },
}
ZON
    cat > "$WORKSPACE/$metrics/build.zig.zon" <<'ZON'
.{ .name = .metrics, .version = "0.0.0", .fingerprint = 0x228aaae7f2f4472f, .paths = .{""} }
ZON
    cat > "$WORKSPACE/$metrics/build.zig" <<'ZIG'
const std = @import("std");

pub fn build(b: *std.Build) void {
    const example = b.createModule(.{ .root_source_file = b.path("example/main.zig") });
    _ = example;
    const metrics_module = b.addModule("metrics", .{
        .target = b.standardTargetOptions(.{}),
        .root_source_file = b.path("src/metrics.zig"),
    });
    _ = metrics_module;
}
ZIG
    printf '%s\n' 'pub const answer: u32 = 40;' > "$WORKSPACE/$metrics/src/metrics.zig"
    cat > "$WORKSPACE/$ws/build.zig.zon" <<'ZON'
.{ .name = .ws, .version = "0.1.0", .fingerprint = 0xe8abdd48dceed2e4, .paths = .{""} }
ZON
    cat > "$WORKSPACE/$ws/build.zig" <<'ZIG'
const std = @import("std");

pub fn build(b: *std.Build) void {
    const module = b.addModule("ws", .{ .root_source_file = b.path("src/ws.zig") });
    const options = b.addOptions();
    options.addOption(bool, "ws_blocking", false);
    module.addOptions("build", options);
}
ZIG
    printf '%s\n' 'pub const blocking = @import("build").ws_blocking;' > "$WORKSPACE/$ws/src/ws.zig"
    printf '%s\n' 'int clib_two(void) { return 2; }' > "$WORKSPACE/$clib/clib.c"
    metrics="$(rehash_zig_native_fixture "$metrics")" || return
    ws="$(rehash_zig_native_fixture "$ws")" || return
    cat > "$WORKSPACE/src/test.zig" <<'ZIG'
const std = @import("std");

test "packages" {
    try std.testing.expectEqual(@as(u32, 40), @import("metrics").answer);
    try std.testing.expect(@import("ws").blocking);
}
ZIG
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "zig_dependencies"
kind = "zig_dependencies"
srcs = ["build.zig.zon", "zig-pkg/*/build.zig.zon", "zig-pkg/*/build.zig"]

[target.attrs]
vendor_dir = "zig-pkg"

[target.attrs.package_deps]
ws = ["ws_options"]

[[target]]
name = "ws_options"
kind = "zig_options"

[target.attrs]
import_name = "build"

[target.attrs.options]
ws_blocking = true

[[target]]
name = "tests"
kind = "zig_test"
srcs = ["src/test.zig"]
deps = ["zig_dependencies"]

[target.attrs]
main = "src/test.zig"
strip = true
zig = "$SPEC_ZIG"
TOML
  }

  It 'tests against packages fetched by zig into zig-pkg'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable
    write_zig_fetched_packages_workspace

    When call struo --format json test tests --sandbox inputs
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"status":"passed"'
  End

  It 'builds the native package source starter with input sandboxing'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable
    cp -R "$REPO_ROOT/crates/struo-frontend/prelude/examples/zig-package-source-minimal/." "$WORKSPACE/"

    When call struo --format json build package --sandbox inputs
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/package/fetch/zig-pkg/leaf-1.0.0-LRlwXqAAAABG6OEiCLsOAqEXkehm32d8JdOM98D7m3w_/root.zig" should include 'pub const value: u32 = 7;'
  End

  ambiguous_zig_package_module() {
    write_zig_fetched_packages_workspace
    cat >> "$WORKSPACE/$metrics/build.zig" <<'ZIG'

pub fn more(b: *std.Build) void {
    _ = b.addModule("metrics_extra", .{ .root_source_file = b.path("src/extra.zig") });
    _ = b.addModule("other", .{ .root_source_file = b.path("src/other.zig") });
}
ZIG
    sed 's/addModule("metrics"/addModule("primary"/' "$WORKSPACE/$metrics/build.zig" > "$WORKSPACE/build.zig.tmp"
    mv "$WORKSPACE/build.zig.tmp" "$WORKSPACE/$metrics/build.zig"
    metrics="$(rehash_zig_native_fixture "$metrics")" || return
    struo build zig_dependencies
  }

  It 'names the module_paths repair when a package exports several modules'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call ambiguous_zig_package_module
    The status should be failure
    The stderr should include 'exports several modules (primary, metrics_extra, other)'
    The stderr should include 'module_paths'
    The stdout should be blank
  End

  write_zig_path_package_workspace() {
    mkdir -p "$WORKSPACE/src" "$WORKSPACE/ws/src"
    cat > "$WORKSPACE/build.zig.zon" <<'ZON'
.{
    .name = .app,
    .version = "0.0.0",
    .fingerprint = 0x472add02ac73d53c,
    .paths = .{""},
    .dependencies = .{ .ws = .{ .path = "ws" } },
}
ZON
    cat > "$WORKSPACE/ws/build.zig.zon" <<'ZON'
.{ .name = .ws, .version = "0.1.0", .fingerprint = 0x42ce80b97512f265, .paths = .{""} }
ZON
    cat > "$WORKSPACE/ws/build.zig" <<'ZIG'
const std = @import("std");

pub fn build(b: *std.Build) void {
    _ = b.addModule("ws", .{ .root_source_file = b.path("src/ws.zig") });
}
ZIG
    printf '%s\n' 'const build = @import("build");' 'pub const blocking = build.@"type" and !build.@"error";' > "$WORKSPACE/ws/src/ws.zig"
    printf '%s\n' 'test "path package" { try @import("std").testing.expect(@import("ws").blocking); }' > "$WORKSPACE/src/test.zig"
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "zig_dependencies"
kind = "zig_dependencies"
srcs = ["build.zig.zon", "ws/build.zig.zon", "ws/build.zig"]

[target.attrs.package_deps]
ws = ["ws_options"]

[[target]]
name = "ws_options"
kind = "zig_options"

[target.attrs]
import_name = "build"

[target.attrs.options]
type = true
error = false

[[target]]
name = "tests"
kind = "zig_test"
srcs = ["src/test.zig"]
deps = ["zig_dependencies"]

[target.attrs]
main = "src/test.zig"
strip = true
zig = "$SPEC_ZIG"
TOML
  }

  It 'gives a local path package its package_deps once, with keyword option names'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable
    write_zig_path_package_workspace

    When call struo --format json test tests
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"status":"passed"'
  End

  foreign_builder_package_module() {
    write_zig_path_package_workspace
    cat > "$WORKSPACE/ws/build.zig" <<'ZIG'
const std = @import("std");

pub fn build(b: *std.Build) void {
    const other = b.dependency("other", .{});
    _ = b.addModule("ws", .{ .root_source_file = other.path("src/ws.zig") });
}
ZIG
    struo query targets
  }

  It 'does not read a module root from another package builder'
    When call foreign_builder_package_module
    The status should be failure
    The stderr should include 'module `ws` in ws/build.zig has a computed root source file'
  End

  test_bare_dependency_in_subpackage() {
    mkdir -p "$WORKSPACE/app/src"
    printf '%s\n' 'pub const answer: u32 = 42;' > "$WORKSPACE/app/src/ws.zig"
    printf '%s\n' 'test "t" { try @import("std").testing.expect(@import("ws").answer == 42); }' > "$WORKSPACE/app/src/test.zig"
    cat > "$WORKSPACE/app/struo.toml" <<TOML
[[target]]
name = "ws"
kind = "zig_library"
srcs = ["src/ws.zig"]

[target.attrs]
main = "src/ws.zig"

[[target]]
name = "tests"
kind = "zig_test"
srcs = ["src/test.zig"]
deps = ["ws"]

[target.attrs]
main = "src/test.zig"
strip = true
zig = "$SPEC_ZIG"
TOML
    struo test app/tests
  }

  It 'fails a build whose dependency names no target and suggests the package-relative label'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_bare_dependency_in_subpackage
    The status should be failure
    The stderr should include 'target `app/tests` depends on missing target `ws`'
    The stderr should include 'write `./ws`'
    The path "$WORKSPACE/.struo/out/app/tests/tests" should not be exist
  End
  zig_package_hash() {
    scratch="$SPEC_ROOT/hash-$1"
    mkdir -p "$scratch"
    printf '%s\n' 'pub fn build(_: *@import("std").Build) void {}' > "$scratch/build.zig"
    printf '%s\n' '.{ .name = .app, .version = "0.0.0", .fingerprint = 0xc96e70cfce20ab8f, .paths = .{""} }' > "$scratch/build.zig.zon"
    (cd "$scratch" && "$SPEC_ZIG" fetch "$SPEC_ROOT/served/$1.tar.gz")
  }

  # Serves leaf and mid, where mid pins leaf, and leaves the lazy lz
  # package unserved so any attempt to fetch it fails.
  write_zig_remote_packages_workspace() {
    mid_pin="${1:-hash}"
    served="$SPEC_ROOT/served"
    mkdir -p "$served/src/leaf/src" "$served/src/mid/src" "$WORKSPACE/src"
    start_python_server "$REPO_ROOT/fixtures/tool_graph/http_server.py" \
      "$served" "$SPEC_ROOT/zig-port" >"$SPEC_ROOT/zig-server.log" 2>&1 &
    ZIG_SERVER_PID=$!
    wait_for_server_file "$SPEC_ROOT/zig-port" "$ZIG_SERVER_PID" || return
    base="http://127.0.0.1:$(cat "$SPEC_ROOT/zig-port")"

    printf '%s\n' '.{ .name = .leaf, .version = "1.0.0", .fingerprint = 0xc69f00e75e70192d, .paths = .{ "build.zig.zon", "src" } }' > "$served/src/leaf/build.zig.zon"
    printf '%s\n' 'pub const v: u32 = 7;' > "$served/src/leaf/src/root.zig"
    (cd "$served/src" && tar czf ../leaf.tar.gz leaf)
    leaf_hash="$(zig_package_hash leaf)" || return

    cat > "$served/src/mid/build.zig.zon" <<ZON
.{
    .name = .mid,
    .version = "2.0.0",
    .fingerprint = 0x41aef4ce90194c94,
    .paths = .{ "build.zig.zon", "build.zig", "src" },
    .dependencies = .{
        .leaf = .{ .url = "$base/leaf.tar.gz", .hash = "$leaf_hash" },
    },
}
ZON
    cat > "$served/src/mid/build.zig" <<'ZIG'
const std = @import("std");

pub fn build(b: *std.Build) void {
    const leaf = b.dependency("leaf", .{});
    _ = b.addModule("mid", .{
        .root_source_file = b.path("src/root.zig"),
        .imports = &.{.{ .name = "leaf", .module = leaf.module("leaf") }},
    });
}
ZIG
    printf '%s\n' 'pub const v = @import("leaf").v + 1;' > "$served/src/mid/src/root.zig"
    (cd "$served/src" && tar czf ../mid.tar.gz mid)
    mid_hash="$(zig_package_hash mid)" || return

    case "$mid_pin" in
      hash) mid_hash_field=".hash = \"$mid_hash\"," ;;
      wrong) mid_hash_field='.hash = "mid-2.0.0-lEwZkBUCAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",' ;;
      none) mid_hash_field='' ;;
    esac
    printf '%s\n' 'pub fn build(_: *@import("std").Build) void {}' > "$WORKSPACE/build.zig"
    cat > "$WORKSPACE/build.zig.zon" <<ZON
.{
    .name = .app,
    .version = "0.0.0",
    .fingerprint = 0xc96e70cfce20ab8f,
    .paths = .{""},
    .dependencies = .{
        .mid = .{
            .url = "$base/mid.tar.gz",
            $mid_hash_field
        },
        .lz = .{
            .url = "$base/lz.tar.gz",
            .hash = "lz-0.1.0-8FyCNWkAAAAe4q8yWBbbvoOSO6B7JFMfQai1UhPbbg_Q",
            .lazy = true,
        },
    },
}
ZON
    cat > "$WORKSPACE/src/test.zig" <<'ZIG'
const std = @import("std");

test "fetched packages" {
    try std.testing.expectEqual(@as(u32, 8), @import("mid").v);
}
ZIG
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "zig_dependencies"
kind = "zig_dependencies"
srcs = ["build.zig.zon", "build.zig"]

[target.attrs]
vendor_dir = "zig-pkg"
zig = "$SPEC_ZIG"

[[target]]
name = "tests"
kind = "zig_test"
srcs = ["src/test.zig"]
deps = ["zig_dependencies"]

[target.attrs]
main = "src/test.zig"
strip = true
zig = "$SPEC_ZIG"
TOML
  }

  test_against_remote_zig_packages() {
    write_zig_remote_packages_workspace || return
    struo --format json test tests > "$WORKSPACE/cold.json" 2>"$WORKSPACE/cold.err"
    status=$?
    stop_zig_package_server
    [ "$status" -eq 0 ] || { cat "$WORKSPACE/cold.err" >&2; return "$status"; }
    find "$WORKSPACE/.struo/out" -type d \( -name "$mid_hash" -o -name "$leaf_hash" \) -print
    rm -rf "$WORKSPACE/.struo/out" "$HOME/.cache/zig"
    struo --format json test tests > "$WORKSPACE/warm.json" || return
    echo "offline graph restore ok"
  }

  It 'resolves nested pinned Zig packages through graph actions and restores them offline'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_against_remote_zig_packages
    The status should be success
    The stdout should include "mid-2.0.0-"
    The stdout should include "leaf-1.0.0-"
    The stdout should not include "lz-0.1.0-"
    The stdout should include "offline graph restore ok"
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"status":"passed"'
    The contents of file "$WORKSPACE/warm.json" should include '"cache":"hit"'
    The path "$WORKSPACE/zig-pkg" should not be exist
  End

  test_default_zig_resolution() {
    write_zig_remote_packages_workspace || return
    sed '/^vendor_dir = /d' "$WORKSPACE/struo.toml" > "$WORKSPACE/struo.tmp"
    mv "$WORKSPACE/struo.tmp" "$WORKSPACE/struo.toml"
    struo --format json test tests
  }

  It 'resolves missing pinned Zig packages in the default configuration'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_default_zig_resolution
    The status should be success
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/zig-pkg" should not be exist
  End

  query_with_mid_pin() {
    write_zig_remote_packages_workspace "$1" || return
    cp "$WORKSPACE/build.zig.zon" "$SPEC_ROOT/build.zig.zon.before"
    struo build zig_dependencies
    status=$?
    stop_zig_package_server
    cmp -s "$SPEC_ROOT/build.zig.zon.before" "$WORKSPACE/build.zig.zon" || echo "build.zig.zon changed"
    return "$status"
  }

  It 'rejects fetched bytes with a different native Zig package hash'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call query_with_mid_pin wrong
    The status should be failure
    The stderr should include 'mid-2.0.0-lEwZkBUCAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA'
    The stdout should not include 'build.zig.zon changed'
  End

  It 'names the zig fetch repair for a dependency without a hash'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call query_with_mid_pin none
    The status should be failure
    The stderr should include 'Zig dependency `mid` in build.zig.zon has a url but no hash'
    The stderr should include 'run `zig fetch http://127.0.0.1:'
    The stderr should include 'add the printed value as its `.hash` field'
    The stdout should not include 'build.zig.zon changed'
  End

  test_path_inside_remote_zig_package() {
    write_zig_remote_packages_workspace || return
    mkdir -p "$served/src/mid/local/src"
    cp "$served/src/leaf/build.zig.zon" "$served/src/mid/local/build.zig.zon"
    cp "$served/src/leaf/src/root.zig" "$served/src/mid/local/src/root.zig"
    python3 - "$served/src/mid/build.zig.zon" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
s = p.read_text()
s = s.replace('"src" }', '"src", "local" }')
start = s.index('        .leaf = ')
end = s.index('\n', start)
s = s[:start] + '        .leaf = .{ .path = "local" },' + s[end:]
p.write_text(s)
PY
    (cd "$served/src" && tar czf ../mid.tar.gz mid)
    new_hash="$(zig_package_hash mid)" || return
    python3 - "$WORKSPACE/build.zig.zon" "$mid_hash" "$new_hash" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace(sys.argv[2], sys.argv[3]))
PY
    struo --format json test tests
    status=$?
    stop_zig_package_server
    return "$status"
  }

  It 'resolves path dependencies inside a freshly fetched Zig package'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_path_inside_remote_zig_package
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"status":"passed"'
  End

  test_promoted_lazy_zig_package() {
    write_zig_remote_packages_workspace || return
    python3 - "$WORKSPACE/build.zig.zon" "$base" "$leaf_hash" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
s = p.read_text().replace('        .mid = .{',
    '        .leaf = .{ .url = "' + sys.argv[2] + '/leaf.tar.gz", .hash = "'
    + sys.argv[3] + '", .lazy = true },\n        .mid = .{')
p.write_text(s)
PY
    printf '\ntest "promoted lazy package" { try std.testing.expectEqual(@as(u32, 7), @import("leaf").v); }\n' >> "$WORKSPACE/src/test.zig"
    if [ "${1:-}" = explicit ]; then
    python3 - "$WORKSPACE/struo.toml" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace('vendor_dir = "zig-pkg"', 'vendor_dir = "zig-pkg"\npackages = ["mid", "leaf"]'))
PY
    fi
    if [ "${1:-}" = renamed ]; then
      sed 's/\.leaf = /\.renamed = /' "$WORKSPACE/build.zig.zon" > "$WORKSPACE/renamed.zon"
      mv "$WORKSPACE/renamed.zon" "$WORKSPACE/build.zig.zon"
      sed 's/@import("leaf")/@import("renamed")/' "$WORKSPACE/src/test.zig" > "$WORKSPACE/src/renamed.zig"
      mv "$WORKSPACE/src/renamed.zig" "$WORKSPACE/src/test.zig"
    fi
    struo --format json test tests
    status=$?
    stop_zig_package_server
    return "$status"
  }

  It 'promotes a lazy root alias when an eager dependency requires the same package'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_promoted_lazy_zig_package
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/tests/test/test_results.json" should include '"status":"passed"'
  End

  It 'explicitly selects a lazy root package without fetching unused lazy packages'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_promoted_lazy_zig_package explicit
    The status should be success
    The stdout should include '"status":"completed"'
  End

  It 'promotes an eagerly required package under a different lazy root alias'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_promoted_lazy_zig_package renamed
    The status should be success
    The stdout should include '"status":"completed"'
  End

  test_zig_aliases() {
    write_zig_remote_packages_workspace || return
    python3 - "$WORKSPACE/build.zig.zon" "$base" "$mid_hash" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace('        .mid = .{', '        .another = .{ .url = "' + sys.argv[2] + '/mid.tar.gz", .hash = "' + sys.argv[3] + '" },\n        .mid = .{'))
PY
    printf '\ntest "aliases" { try std.testing.expectEqual(@as(u32, 8), @import("another").v); }\n' >> "$WORKSPACE/src/test.zig"
    struo --format json test tests
  }

  It 'shares a package acquisition between two direct import aliases'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_aliases
    The status should be success
    The stdout should include '"status":"completed"'
  End

  test_zig_subpackage_inputs() {
    write_zig_remote_packages_workspace || return
    printf '%s\n' 'pub const delta: u32 = 2;' > "$served/src/mid/src/helper.zig"
    printf 'abc' > "$served/src/mid/src/data.txt"
    printf '%s\n' 'pub const v = @import("leaf").v + @import("helper.zig").delta + @embedFile("data.txt").len;' > "$served/src/mid/src/root.zig"
    (cd "$served/src" && tar czf ../mid.tar.gz mid)
    new_hash="$(zig_package_hash mid)" || return
    python3 - "$WORKSPACE/build.zig.zon" "$WORKSPACE/src/test.zig" "$mid_hash" "$new_hash" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace(sys.argv[3], sys.argv[4]))
p = Path(sys.argv[2])
p.write_text(p.read_text().replace('u32, 8', 'u32, 12'))
PY
    mkdir "$WORKSPACE/app"
    mv "$WORKSPACE/build.zig" "$WORKSPACE/build.zig.zon" "$WORKSPACE/struo.toml" "$WORKSPACE/src" "$WORKSPACE/app/"
    sed 's/deps = \["zig_dependencies"\]/deps = [".\/zig_dependencies"]/' "$WORKSPACE/app/struo.toml" > "$WORKSPACE/app/struo.tmp"
    mv "$WORKSPACE/app/struo.tmp" "$WORKSPACE/app/struo.toml"
    struo --format json test app/tests --sandbox inputs
  }

  It 'declares imported Zig helpers and embedded data from a fetched subpackage'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_subpackage_inputs
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/app/tests/test/test_results.json" should include '"status":"passed"'
  End

  test_zig_nested_archive() {
    write_zig_remote_packages_workspace || return
    mkdir "$served/src/mid/archives"
    cp "$served/leaf.tar.gz" "$served/src/mid/archives/leaf.tar.gz"
    python3 - "$served/src/mid/build.zig.zon" "$base" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace('"src" }', '"src", "archives" }').replace(sys.argv[2] + '/leaf.tar.gz', 'file:archives/leaf.tar.gz'))
PY
    (cd "$served/src" && tar czf ../mid.tar.gz mid)
    new_hash="$(zig_package_hash mid)" || return
    python3 - "$WORKSPACE/build.zig.zon" "$mid_hash" "$new_hash" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace(sys.argv[2], sys.argv[3]))
PY
    mkdir "$WORKSPACE/app"
    mv "$WORKSPACE/build.zig" "$WORKSPACE/build.zig.zon" "$WORKSPACE/struo.toml" "$WORKSPACE/src" "$WORKSPACE/app/"
    sed 's/deps = \["zig_dependencies"\]/deps = [".\/zig_dependencies"]/' "$WORKSPACE/app/struo.toml" > "$WORKSPACE/app/struo.tmp"
    mv "$WORKSPACE/app/struo.tmp" "$WORKSPACE/app/struo.toml"
    struo --format json test app/tests --sandbox inputs
  }

  It 'resolves a file URL inside a verified package output from a subpackage'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_nested_archive
    The status should be success
    The stdout should include '"status":"completed"'
  End

  test_zig_mirrored_diamond() {
    write_zig_remote_packages_workspace || return
    printf '%s\n' 'pub const v: u32 = 7; pub const Token = struct { value: u32 };' > "$served/src/leaf/src/root.zig"
    if [ "${1:-}" = path ]; then
      mkdir -p "$served/src/leaf/local/src"
      printf '%s\n' '.{ .name = .local, .version = "1.0.0", .fingerprint = 0x472add02ac73d53c, .paths = .{""} }' > "$served/src/leaf/local/build.zig.zon"
      printf '%s\n' 'pub const Token = struct { value: u32 };' > "$served/src/leaf/local/src/root.zig"
      printf '%s\n' '.{ .name = .leaf, .version = "1.0.0", .fingerprint = 0xc69f00e75e70192d, .paths = .{""}, .dependencies = .{ .local = .{ .path = "local" } } }' > "$served/src/leaf/build.zig.zon"
      printf '%s\n' 'pub const v: u32 = 7; pub const Token = @import("local").Token;' > "$served/src/leaf/src/root.zig"
    fi
    (cd "$served/src" && tar czf ../leaf.tar.gz leaf)
    new_leaf_hash="$(zig_package_hash leaf)" || return
    python3 - "$served/src/mid/build.zig.zon" "$leaf_hash" "$new_leaf_hash" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace(sys.argv[2], sys.argv[3]))
PY
    printf '%s\n' 'pub const v = @import("leaf").v + 1; pub const Token = @import("leaf").Token;' > "$served/src/mid/src/root.zig"
    (cd "$served/src" && tar czf ../mid.tar.gz mid)
    new_mid_hash="$(zig_package_hash mid)" || return
    cp -R "$served/src/mid" "$served/src/other"
    sed 's|/leaf.tar.gz|/leaf-mirror.tar.gz|' "$served/src/other/build.zig.zon" > "$served/src/other/other.zon"
    mv "$served/src/other/other.zon" "$served/src/other/build.zig.zon"
    cp "$served/leaf.tar.gz" "$served/leaf-mirror.tar.gz"
    (cd "$served/src" && tar czf ../other.tar.gz other)
    other_hash="$(zig_package_hash other)" || return
    python3 - "$WORKSPACE/build.zig.zon" "$mid_hash" "$new_mid_hash" "$base" "$other_hash" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace(sys.argv[2], sys.argv[3]).replace('        .mid = .{', '        .other = .{ .url = "' + sys.argv[4] + '/other.tar.gz", .hash = "' + sys.argv[5] + '" },\n        .mid = .{'))
PY
    printf '\ntest "mirrored package types" { try std.testing.expect(@import("mid").Token == @import("other").Token); }\n' >> "$WORKSPACE/src/test.zig"
    struo --format json test tests --sandbox inputs
  }

  It 'preserves package type identity when diamond edges use two mirror URLs'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_mirrored_diamond
    The status should be success
    The stdout should include '"status":"completed"'
  End

  It 'preserves contained path package types across verified mirror sources'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_mirrored_diamond path
    The status should be success
    The stdout should include '"status":"completed"'
  End

  test_zig_modified_native_tree() {
    write_zig_remote_packages_workspace || return
    mkdir -p "$WORKSPACE/zig-pkg"
    cp -R "$served/src/mid" "$WORKSPACE/zig-pkg/$mid_hash"
    cp -R "$served/src/leaf" "$WORKSPACE/zig-pkg/$leaf_hash"
    printf '%s\n' 'pub const v: u32 = 99;' > "$WORKSPACE/zig-pkg/$leaf_hash/src/root.zig"
    sed 's|"build.zig.zon", "build.zig"|"build.zig.zon", "build.zig", "zig-pkg/**/build.zig.zon", "zig-pkg/**/build.zig"|' "$WORKSPACE/struo.toml" > "$WORKSPACE/struo.tmp"
    mv "$WORKSPACE/struo.tmp" "$WORKSPACE/struo.toml"
    struo --format json build zig_dependencies
  }

  It 'verifies pinned native trees even when their manifests are resolver inputs'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_modified_native_tree
    The status should be failure
    The stderr should include 'declared output'
    The stdout should be blank
  End

  test_zig_unverified_module_identity() {
    write_zig_remote_packages_workspace || return
    cp -R "$served/src/leaf" "$WORKSPACE/first"
    cp -R "$served/src/leaf" "$WORKSPACE/second"
    printf '%s\n' 'pub const v: u32 = 19;' > "$WORKSPACE/second/src/root.zig"
    cat > "$WORKSPACE/build.zig.zon" <<ZON
.{ .dependencies = .{
    .first = .{ .url = "$base/leaf.tar.gz", .hash = "$leaf_hash" },
    .second = .{ .url = "$base/leaf.tar.gz", .hash = "$leaf_hash" },
} }
ZON
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "dependencies"
kind = "zig_dependencies"
srcs = ["build.zig.zon", "first/build.zig.zon", "second/build.zig.zon"]
[target.attrs]
vendor_dir = "manual"
[target.attrs.package_paths]
first = "first"
second = "second"

[[target]]
name = "tests"
kind = "zig_test"
srcs = ["src/test.zig"]
deps = ["dependencies"]
[target.attrs]
main = "src/test.zig"
strip = true
zig = "$SPEC_ZIG"
TOML
    printf '%s\n' 'test "manual trees" { const std = @import("std"); try std.testing.expectEqual(@as(u32, 7), @import("first").v); try std.testing.expectEqual(@as(u32, 19), @import("second").v); }' > "$WORKSPACE/src/test.zig"
    struo --format json test tests
  }

  It 'does not merge unverified manual modules that claim the same native hash'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_unverified_module_identity
    The status should be success
    The stdout should include '"status":"completed"'
  End

  build_zig_source_only_package() {
    write_zig_remote_packages_workspace || return
    mkdir -p "$served/src/data"
    printf '%s\n' '#define VALUE 7' > "$served/src/data/value.h"
    (cd "$served/src" && tar czf ../data.tar.gz data)
    data_hash="$(zig_package_hash data)" || return
    cat > "$WORKSPACE/build.zig.zon" <<ZON
.{ .dependencies = .{ .headers = .{ .url = "$base/data.tar.gz", .hash = "$data_hash" } } }
ZON
    struo --format json build zig_dependencies || return
    find "$WORKSPACE/.struo/out" -name value.h -exec cat {} \;
  }

  It 'acquires N-V source-only packages without inventing Zig module promises'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call build_zig_source_only_package
    The status should be success
    The stdout should include '"status":"completed"'
    The stdout should include '#define VALUE 7'
  End

  test_zig_independent_readiness() {
    write_zig_remote_packages_workspace || return
    cp "$served/leaf.tar.gz" "$served/slow.tar.gz"
    cat > "$SPEC_ROOT/gate.py" <<'PY'
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import sys
import time

root, port_file, workspace, evidence = map(Path, sys.argv[1:])
class Handler(SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(root), **kwargs)
    def do_GET(self):
        evidence.with_suffix('.started').touch()
        if not (workspace / '.struo/out/tests/tests').is_file():
            evidence.with_suffix('.blocked').touch()
        for _ in range(1500):
            if (workspace / '.struo/out/tests/tests').is_file():
                evidence.with_suffix('.released').touch()
                return super().do_GET()
            time.sleep(0.02)
        self.send_error(503, 'fast consumer never compiled')

server = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
port_file.write_text(str(server.server_address[1]))
server.serve_forever()
PY
    start_python_server "$SPEC_ROOT/gate.py" "$served" "$SPEC_ROOT/gate-port" "$WORKSPACE" "$WORKSPACE/gate" >"$SPEC_ROOT/gate.log" 2>&1 &
    ZIG_GATE_PID=$!
    wait_for_server_file "$SPEC_ROOT/gate-port" "$ZIG_GATE_PID" || return
    python3 - "$WORKSPACE/build.zig.zon" "$WORKSPACE/struo.toml" "$(cat "$SPEC_ROOT/gate-port")" "$leaf_hash" "$SPEC_ZIG" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace('        .mid = .{', '        .slow = .{ .url = "http://127.0.0.1:' + sys.argv[3] + '/slow.tar.gz", .hash = "' + sys.argv[4] + '" },\n        .mid = .{'))
p = Path(sys.argv[2])
s = p.read_text().replace('vendor_dir = "zig-pkg"', 'vendor_dir = "zig-pkg"\npackages = ["mid"]')
s += '\n[[target]]\nname = "slow_dependencies"\nkind = "zig_dependencies"\nsrcs = ["build.zig.zon"]\n[target.attrs]\nvendor_dir = "zig-pkg"\npackages = ["slow"]\nzig = "' + sys.argv[5] + '"\n'
s += '\n[[target]]\nname = "all"\nkind = "zig_readiness_group"\ndeps = ["tests", "slow_dependencies"]\n'
p.write_text('[modules]\npaths = ["readiness.star"]\n\n' + s)
PY
    cat > "$WORKSPACE/readiness.star" <<'STAR'
def _zig_readiness_group_impl(ctx):
    write_path(declare_output("ready.txt"), "compiled all requested Zig closures\n")
    return {}

zig_readiness_group = target_kind(deps = [dep("deps", ["struo_test_info", "zig_dependency_set"])], verbs = [verb("build", [])], impl = _zig_readiness_group_impl)
STAR
    struo --format json build all
    status=$?
    [ -f "$WORKSPACE/gate.blocked" ] && [ -f "$WORKSPACE/gate.released" ] || return 1
    return "$status"
  }

  It 'compiles a settled Zig closure while another package download waits for that compilation'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_independent_readiness
    The status should be success
    The stdout should include '"status":"completed"'
    The path "$WORKSPACE/.struo/out/tests/tests" should be file
  End

  test_zig_file_url() {
    write_zig_remote_packages_workspace || return
    location="file://$served/mid.tar.gz"
    if [ "$1" = sibling ]; then
      mkdir -p "$WORKSPACE/vendor" "$WORKSPACE/app"
      cp "$served/mid.tar.gz" "$WORKSPACE/vendor/mid.tar.gz"
      mv "$WORKSPACE/build.zig" "$WORKSPACE/build.zig.zon" "$WORKSPACE/src" "$WORKSPACE/struo.toml" "$WORKSPACE/app/"
      sed 's/deps = \["zig_dependencies"\]/deps = [".\/zig_dependencies"]/' "$WORKSPACE/app/struo.toml" > "$WORKSPACE/app/struo.tmp"
      mv "$WORKSPACE/app/struo.tmp" "$WORKSPACE/app/struo.toml"
      location='file:../vendor/mid.tar.gz'
      manifest="$WORKSPACE/app/build.zig.zon"
      selected=app/tests
    else
      manifest="$WORKSPACE/build.zig.zon"
      selected=tests
    fi
    python3 - "$manifest" "$base/mid.tar.gz" "$location" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace(sys.argv[2], sys.argv[3]))
PY
    struo --format json test "$selected"
    status=$?
    stop_zig_package_server
    return "$status"
  }

  It 'fetches an absolute Zig file URL without prepending the workspace path'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_file_url absolute
    The status should be success
    The stdout should include '"status":"completed"'
  End

  It 'resolves a Zig file URL relative to a subpackage without losing its parent directory'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_file_url sibling
    The status should be success
    The stdout should include '"status":"completed"'
  End

  test_zig_ancestor_build_root() {
    write_zig_remote_packages_workspace || return
    mkdir -p "$WORKSPACE/deps"
    mv "$WORKSPACE/build.zig.zon" "$WORKSPACE/deps/build.zig.zon"
    python3 - "$WORKSPACE/struo.toml" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
s = p.read_text().replace('srcs = ["build.zig.zon",', 'srcs = ["deps/build.zig.zon",')
s = s.replace('vendor_dir = "zig-pkg"', 'manifest = "deps/build.zig.zon"\nvendor_dir = "zig-pkg"')
p.write_text(s)
PY
    struo --format json test tests
    status=$?
    stop_zig_package_server
    return "$status"
  }

  It 'uses the ancestor build.zig to locate the native Zig package store'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call test_zig_ancestor_build_root
    The status should be success
    The stdout should include '"status":"completed"'
  End

  build_unpinned_materialized_zig_package() {
    write_zig_remote_packages_workspace || return
    struo build zig_dependencies > /dev/null || { stop_zig_package_server; return 1; }
    stop_zig_package_server
    python3 - "$WORKSPACE/build.zig.zon" "$mid_hash" <<'PY'
from pathlib import Path
import sys

p = Path(sys.argv[1])
p.write_text(p.read_text().replace('.hash = "' + sys.argv[2] + '",', ''))
PY
    struo build zig_dependencies
  }

  It 'rejects a URL without a hash even when its Zig package is already materialized'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call build_unpinned_materialized_zig_package
    The status should be failure
    The stderr should include 'Zig dependency `mid` in build.zig.zon has a url but no hash'
  End

  query_zig_store_outside_owner() {
    write_zig_remote_packages_workspace || return
    mkdir -p "$WORKSPACE/app"
    mv "$WORKSPACE/build.zig.zon" "$WORKSPACE/struo.toml" "$WORKSPACE/src" "$WORKSPACE/app/"
    sed -e 's/deps = \["zig_dependencies"\]/deps = [".\/zig_dependencies"]/' -e 's/"build.zig.zon", "build.zig"/"build.zig.zon"/' "$WORKSPACE/app/struo.toml" > "$WORKSPACE/app/struo.tmp"
    mv "$WORKSPACE/app/struo.tmp" "$WORKSPACE/app/struo.toml"
    cat >> "$WORKSPACE/app/struo.toml" <<'TOML'

[[target]]
name = "unrelated_tests"
kind = "zig_test"
srcs = ["unrelated.zig"]
[target.attrs]
main = "unrelated.zig"
TOML
    printf 'test "unrelated" {}\n' > "$WORKSPACE/app/unrelated.zig"
    struo --format json test app/tests
    status=$?
    stop_zig_package_server
    [ "$status" -eq 0 ] || return "$status"
    source_path=$(python3 - "$WORKSPACE" <<'PY'
from pathlib import Path
import sys

root = Path(sys.argv[1])
print(next(root.glob('.struo/out/app/**/fetch/zig-pkg/*/src/root.zig')).relative_to(root))
PY
    ) || return
    struo --format json query affected-tests --changed-path "$source_path" > "$SPEC_ROOT/generated-affected.json" || return
    python3 - "$SPEC_ROOT/generated-affected.json" <<'PY'
import json
import sys

selected = json.load(open(sys.argv[1]))
assert [test['id'] for test in selected] == ['app/tests'], selected
PY
  }

  It 'keeps fetched outputs inside a subpackage even with an ancestor build.zig'
    Skip if 'Zig toolchain unavailable' real_zig_unavailable

    When call query_zig_store_outside_owner
    The status should be success
    The stdout should include '"status":"completed"'
    The contents of file "$WORKSPACE/.struo/out/app/tests/test/test_results.json" should include '"status":"passed"'
    The path "$WORKSPACE/zig-pkg" should not be exist
  End

  query_zig_generated_ownership() {
    mkdir -p "$WORKSPACE/.struo/out/package/src"
    printf 'pub const value = 7;\n' > "$WORKSPACE/.struo/out/package/src/helper.zig"
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "package"
kind = "zig_package"
[target.attrs]
main = ".struo/out/package/src/root.zig"
package_name = "leaf"
source_root = ".struo/out/package"
_source_files = [".struo/out/package/src/root.zig", ".struo/out/package/src/helper.zig"]
_affected_srcs = [".struo/out/package/src/root.zig", ".struo/out/package/src/helper.zig"]

[[target]]
name = "tests"
kind = "zig_test"
deps = ["package"]
[target.attrs]
main = "test.zig"

[[target]]
name = "unrelated_tests"
kind = "zig_test"
srcs = ["unrelated.zig"]
[target.attrs]
main = "unrelated.zig"
TOML
    struo --format json query affected-tests --changed-path .struo/out/package/src/helper.zig
  }

  It 'assigns generated package helper files to only the tests that consume them'
    When call query_zig_generated_ownership
    The status should be success
    The stdout should include '"id":"tests"'
    The stdout should not include '"id":"unrelated_tests"'
    The stdout should include 'changed dependency `package` input `.struo/out/package/src/helper.zig`'
  End

  query_zig_quoted_alias() {
    mkdir "$WORKSPACE/dep" "$WORKSPACE/true"
    printf '%s\n' '.{ .dependencies = .{ .@"}" = .{ .path = "dep" }, .boolean = .{ .path = "true" } } }' > "$WORKSPACE/build.zig.zon"
    printf '%s\n' '.{ .name = .leaf, .version = "1.0.0" }' > "$WORKSPACE/dep/build.zig.zon"
    cp "$WORKSPACE/dep/build.zig.zon" "$WORKSPACE/true/build.zig.zon"
    cat > "$WORKSPACE/struo.toml" <<'TOML'
[[target]]
name = "dependencies"
kind = "zig_dependencies"
srcs = ["build.zig.zon", "*/build.zig.zon"]
TOML
    struo --format json query targets
  }

  It 'reads a quoted Zig dependency alias without treating its contents as punctuation'
    When call query_zig_quoted_alias
    The status should be success
    The stdout should include '"name":"zig-package-_x125__x45_dep-'
    The stdout should include '"name":"zig-package-boolean_x45_true-'
  End

  query_zig_shared_dependencies() {
    python3 - "$WORKSPACE" <<'PY'
from pathlib import Path
import sys

root = Path(sys.argv[1])
root.joinpath('struo.toml').write_text('''[[target]]
name = "deps"
kind = "zig_dependencies"
srcs = ["**/build.zig.zon"]
''')
for index in range(100):
    package = root / f'q{index}'
    package.mkdir()
    (package / 'build.zig.zon').write_text(f'.{{ .name = .q{index}, .version = "0.0.0" }}')
children = ','.join(f'.q{i} = .{{ .path = "../q{i}" }}' for i in range(100))
for index in range(101):
    package = root / f'p{index}'
    package.mkdir()
    (package / 'build.zig.zon').write_text(f'.{{ .name = .p{index}, .dependencies = .{{ {children} }} }}')
parents = ','.join(f'.p{i} = .{{ .path = "p{i}" }}' for i in range(101))
root.joinpath('build.zig.zon').write_text(f'.{{ .dependencies = .{{ {parents} }} }}')
PY
    struo --format json query targets > "$WORKSPACE/graph.json" || return
    python3 - "$WORKSPACE/graph.json" <<'PY'
import json, sys

graph = json.load(open(sys.argv[1]))
packages = [t for t in graph if t['kind'] == 'zig_package']
assert len(packages) == 201, len(packages)
print('201 shared packages resolved')
PY
  }

  It 'counts unique Zig packages rather than incoming edges toward the package limit'
    When call query_zig_shared_dependencies
    The status should be success
    The stdout should include '201 shared packages resolved'
  End
End
