#shellcheck shell=bash
# End-to-end specs for typed flags, config settings, platforms and
# target_compatible_with, declared in struo.star files.

Describe 'build configuration in struo.star'
  BeforeEach 'setup_workspace'
  AfterEach 'cleanup_workspace'

  not_linux() {
    [ "$(uname -s)" != Linux ]
  }

  c_toolchain_unavailable() {
    not_linux && return 0
    [ "$(uname -m)" = x86_64 ] || return 0
    command -v cc >/dev/null 2>&1 || return 0
    command -v ar >/dev/null 2>&1 || return 0
    command -v objdump >/dev/null 2>&1 || return 0
    return 1
  }

  seed_workspace() {
    mkdir -p "$WORKSPACE/modules" "$WORKSPACE/app/src"
    cat > "$WORKSPACE/modules/probe.star" <<'EOF'
def _probe_impl(ctx):
    out = declare_output(ctx["capability"] + ".txt")
    run_action(
        argv = [host_which("sh"), "-c", "printf ok > \"$1\"", "sh", out],
        outputs = [out],
        identifier = ctx["label"]["id"] + ":" + ctx["capability"],
    )
    return {"out": out}

probe_test = target_kind(
    docs = "A test that passes.",
    attrs = [],
    deps = [dep("deps", [], "Targets the test needs.")],
    providers = [],
    capabilities = [capability("build", ["default"]), capability("test", ["default"])],
    impl = _probe_impl,
)
EOF
    cat > "$WORKSPACE/struo.star" <<'EOF'
load("modules/probe.star", "probe_test")

string_flag(name = "mode", build_setting_default = "fastbuild", values = ["fastbuild", "dbg", "opt"])
config_setting(name = "linux_opt", match_all = ["linux", "mode=opt"])
platform(name = "fast_linux", os = "linux", arch = "x86_64", tokens = ["fast"], flags = {"mode": "opt"})

probe_test(name = "always")
probe_test(name = "mac_only", target_compatible_with = ["macos"])
probe_test(name = "needs_mac", deps = ["./mac_only"])
probe_test(name = "linux_only", target_compatible_with = select({"linux": [], "default": ["incompatible"]}))
test_suite(name = "suite", tests = ["./always", "./mac_only"])
EOF
    cat > "$WORKSPACE/app/struo.star" <<'EOF'
c_library(
    name = "lib",
    srcs = ["src/lib.c"],
    copts = select({
        "linux_opt": ["-DMODE=3"],
        "mode=opt": ["-DMODE=2"],
        "mode=dbg": ["-DMODE=1"],
        "default": ["-DMODE=0"],
    }),
)
EOF
    printf 'int mode(void) { return MODE; }\n' > "$WORKSPACE/app/src/lib.c"
  }

  # The immediate the compiled `mode()` returns, from the object of the
  # build whose outputs `struo build --format json` listed on stdin.
  built_mode() {
    object="$(sed -n 's/.*"\([^"]*lib\.c\.o\)".*/\1/p')"
    [ -n "$object" ] || return 1
    printf '%s %s\n' "$object" "$(objdump -d "$WORKSPACE/$object" | sed -n 's/.*mov *\$0x\([0-9a-f]*\),%eax.*/\1/p' | head -n 1)"
  }

  build_mode() {
    "$STRUO_BIN" -C "$WORKSPACE" --format json build app/lib "$@" 2>/dev/null | built_mode
  }

  It 'selects copts by flag, and a config setting only when every token holds'
    Skip if 'Linux x86_64 C toolchain is unavailable' c_toolchain_unavailable
    seed_workspace
    modes() {
      export STRUO_CACHE_PROVIDER=local
      build_mode || return 1
      build_mode --config mode=fastbuild || return 1
      build_mode --config mode=dbg || return 1
      build_mode --config mode=opt || return 1
      build_mode --config mode=opt --config os=macos || return 1
    }
    When call modes
    The status should be success
    The line 1 of stdout should equal '.struo/out/app/lib/objects/app/src/lib.c.o 0'
    The line 2 of stdout should equal '.struo/out/app/lib/objects/app/src/lib.c.o 0'
    The line 3 of stdout should match pattern '.struo/out/app/lib/cfg-*/objects/app/src/lib.c.o 1'
    The line 4 of stdout should match pattern '.struo/out/app/lib/cfg-*/objects/app/src/lib.c.o 3'
    The line 5 of stdout should match pattern '.struo/out/app/lib/cfg-*/objects/app/src/lib.c.o 2'
  End

  It 'scopes outputs by flag value and does not rebuild a repeated run'
    Skip if 'Linux x86_64 C toolchain is unavailable' c_toolchain_unavailable
    seed_workspace
    repeat() {
      export STRUO_CACHE_PROVIDER=local
      dbg="$(build_mode --config mode=dbg | cut -d' ' -f1)" || return 1
      opt="$(build_mode --config mode=opt | cut -d' ' -f1)" || return 1
      [ "$(dirname "$dbg")" != "$(dirname "$opt")" ] || return 1
      echo 'distinct output directories'
      "$STRUO_BIN" -C "$WORKSPACE" --format json build app/lib --config mode=dbg 2>/dev/null
    }
    When call repeat
    The status should be success
    The line 1 of stdout should equal 'distinct output directories'
    The stdout should include '"cache":"hit"'
  End

  It 'applies a platform before the overrides that refine it'
    Skip if 'Linux x86_64 C toolchain is unavailable' c_toolchain_unavailable
    seed_workspace
    platforms() {
      export STRUO_CACHE_PROVIDER=local
      build_mode --config platform=fast_linux | cut -d' ' -f2 || return 1
      build_mode --config mode=dbg --config platform=fast_linux | cut -d' ' -f2 || return 1
    }
    When call platforms
    The status should be success
    The line 1 of stdout should equal '3'
    The line 2 of stdout should equal '1'
  End

  It 'rejects a flag value outside the allowed values'
    seed_workspace
    When run "$STRUO_BIN" -C "$WORKSPACE" build app/lib --config mode=fast
    The status should be failure
    The stderr should include 'flag `mode` does not accept `fast`; allowed values are `fastbuild`, `dbg`, `opt`'
    The stderr should include 'repair: use one of `mode=fastbuild`, `mode=dbg`, `mode=opt`'
  End

  It 'lists the valid keys for an unknown --config key'
    seed_workspace
    When run "$STRUO_BIN" -C "$WORKSPACE" build app/lib --config speed=1
    The status should be failure
    The stderr should include 'valid keys are `os`, `arch`, `token`, `platform`, `mode`'
  End

  It 'skips incompatible tests and their dependents in a workspace test run'
    Skip if 'not on Linux' not_linux
    seed_workspace
    workspace_test() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" test 2>&1 || return 1
      "$STRUO_BIN" -C "$WORKSPACE" --format json query targets
    }
    When call workspace_test
    The status should be success
    The stdout should include 'skipping `mac_only`, which is incompatible with this configuration: target_compatible_with needs inactive `macos`'
    The stdout should include 'skipping `needs_mac`, which is incompatible with this configuration: depends on incompatible `mac_only`'
    The stdout should include '2 passed, 0 failed'
    The stdout should include '"id":"needs_mac"'
    The stdout should include '"incompatible":{"unmet":["macos"],"through":["mac_only"]}'
  End

  It 'skips an incompatible member of a test_suite'
    Skip if 'not on Linux' not_linux
    seed_workspace
    When run "$STRUO_BIN" -C "$WORKSPACE" test suite
    The status should be success
    The stderr should include 'skipping `mac_only`'
    The stdout should include '1 passed, 0 failed'
  End

  It 'fails a directly named incompatible test with its unmet tokens'
    Skip if 'not on Linux' not_linux
    seed_workspace
    When run "$STRUO_BIN" -C "$WORKSPACE" --format json test needs_mac
    The status should be failure
    The stderr should include '"code":"incompatible_target"'
    The stderr should include 'whose target_compatible_with needs inactive `macos`'
    The stderr should include 'rerun with `--config os=macos`'
  End

  It 'follows a select in target_compatible_with'
    Skip if 'not on Linux' not_linux
    seed_workspace
    selected() {
      export STRUO_CACHE_PROVIDER=local
      "$STRUO_BIN" -C "$WORKSPACE" test linux_only 2>/dev/null || return 1
      echo 'linux_only passed on linux'
      "$STRUO_BIN" -C "$WORKSPACE" test linux_only --config os=macos 2>&1 && return 1
      return 0
    }
    When call selected
    The status should be success
    The stdout should include 'linux_only passed on linux'
    The stdout should include 'target_compatible_with selects `incompatible`, which is never active'
  End
End
