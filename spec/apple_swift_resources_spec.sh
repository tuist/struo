#shellcheck shell=bash

Describe 'Swift compiler CPU reservations'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  apple_toolchain_unavailable() {
    [ "$(uname -s)" != Darwin ] || ! xcrun --find swiftc >/dev/null 2>&1
  }

  compile_libraries() {
    local left_flags=$1 right_flags=$2 jobs=$3 explicit=${4:-false} library
    for library in Left Right; do
      mkdir -p "$WORKSPACE/$library"
      printf '%s\n' 'public func a() -> Int { 7 }' > "$WORKSPACE/$library/A.swift"
      printf '%s\n' 'public func b() -> Int { a() }' > "$WORKSPACE/$library/B.swift"
    done
    printf '%s\n' 'public let marker = 0' > "$WORKSPACE/Top.swift"
    cat > "$WORKSPACE/struo.toml" <<TOML
[[target]]
name = "Left"
kind = "apple_library"
srcs = ["Left/*.swift"]
[target.attrs]
platform = "macos"
minimum_os = "13.0"
swift_flags = $left_flags

[[target]]
name = "Right"
kind = "apple_library"
srcs = ["Right/*.swift"]
[target.attrs]
platform = "macos"
minimum_os = "13.0"
swift_flags = $right_flags
explicit_modules = $explicit

[[target]]
name = "Top"
kind = "apple_library"
srcs = ["Top.swift"]
deps = ["Left", "Right"]
[target.attrs]
platform = "macos"
minimum_os = "13.0"
TOML

    STRUO_CHANGE_TRACKER=0 STRUO_LOG=struo_core::resources::pool=debug \
      struo --cpu-limit 2 --memory-limit 10GiB -vvv build Top > "$SPEC_ROOT/build.out" 2> "$SPEC_ROOT/build.err" || {
        cat "$SPEC_ROOT/build.out" "$SPEC_ROOT/build.err" >&2
        return 1
      }
    python3 - "$jobs" "$(struo_log_dir)"/*.log <<'PY'
import json, pathlib, sys

expected = [1, int(sys.argv[1]), int(sys.argv[1])]
# The library compile actions reserve 4 GiB, unlike writes, archives, or scans.
reservations = []
for log in sys.argv[2:]:
    for line in pathlib.Path(log).read_text().splitlines():
        fields = json.loads(line)["fields"]
        if fields.get("message") == "resource request acquired" and fields["request_memory_bytes"] == 4 * 1024**3:
            reservations.append(fields["request_cpu_slots"])
assert sorted(reservations) == expected, f"expected Swift compile CPU reservations {expected}, got {sorted(reservations)}"
PY
  }

  It 'reserves both CPU slots for each two-job Swift compiler'
    Skip if 'requires an Apple Swift compiler' apple_toolchain_unavailable
    When call compile_libraries '["-j2"]' '["-j", "2"]' 2
    The status should be success
    The stderr should equal ''
  End

  It 'keeps single-job Swift compilers at one slot apiece'
    Skip if 'requires an Apple Swift compiler' apple_toolchain_unavailable
    When call compile_libraries '["-j1"]' '["-j1"]' 1
    The status should be success
    The stderr should equal ''
  End

  It 'preserves the CPU reservation on a deferred Swift compile'
    Skip if 'requires an Apple Swift compiler' apple_toolchain_unavailable
    When call compile_libraries '["-j2"]' '["-j1", "-j", "2"]' 2 true
    The status should be success
    The stderr should equal ''
  End
End
