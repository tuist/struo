# `zig_test`

A `zig_test` compiles the tests in a Zig file and runs them. Declare one for each group of tests
you want to run, cache, and select together.

## Example

```starlark
zig_test(
    name = "math_tests",
    srcs = ["src/**/*.zig"],
    main = "src/math_test.zig",
    labels = ["unit"],
)
```

```sh
struo test math_tests
```

Set the root file with `main`. You can leave it out when `deps` contains exactly one Zig module.

Print the complete starter, with its source files:

```sh
struo query example zig_test zig-test-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `coverage_per_test` | bool | no | `false` | Measure the complete atomic test invocation |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Instrumented product source globs |
| `kcov` | string | no | `kcov` | Native collector executable, version 43 |
| `zig` | string | no | `zig` on PATH | Zig compiler path |
| `zig_version` | string | no | empty | Expected `zig version` output |
| `bootstrapped` | int | no | `-1` | Compatibility selector for bootstrapped Zig toolchains; choose the compiler with `zig` |
| `main` | string | no |  | Package-relative root module, or omit with one Zig module dependency |
| `import_name` | string | no | target name | Name downstream modules use with `@import` |
| `import_names` | map&lt;string, string&gt; | no | `{}` | Rename dependency imports by dependency label, short name, or import name |
| `extra_srcs` | list&lt;string&gt; | no | `[]` | Extra source or data globs included in the compile input digest |
| `extra_docs` | list&lt;string&gt; | no | `[]` | Extra files included in the documentation action input digest |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data globs included in test run inputs |
| `target` | string | no | host target | Zig target triple passed with `-target` |
| `cpu` | string | no | empty | Processor setting passed with `-mcpu` |
| `optimize` | string | no | empty | Optimization mode passed with `-O` |
| `mode` | string | no | empty | `auto`, `debug`, `release_safe`, `release_small`, or `release_fast`; maps to `-O` |
| `host_mode` | string | no | empty | Alias for `mode` when porting configured host targets |
| `threaded` | string | no | empty | `multi` passes `-fno-single-threaded`; `single` passes `-fsingle-threaded` |
| `host_threaded` | string | no | empty | Alias for `threaded` when porting configured host targets |
| `strip` | bool | no | `false` | Alias for `strip_debug_symbols` |
| `strip_debug_symbols` | bool | no | `false` | Pass `-fstrip` |
| `compiler_runtime` | string | no | `default` | `default`, `include`, or `exclude` for compiler runtime flags |
| `zigopt` | list&lt;string&gt; | no | `[]` | Global Zig flags prepended before module-specific `zigopts` |
| `host_zigopt` | list&lt;string&gt; | no | `[]` | Alias for `zigopt` when porting configured host targets |
| `zigopts` | list&lt;string&gt; | no | `[]` | Extra flags attached to this module specification |
| `linkopts` | list&lt;string&gt; | no | `[]` | Extra linker flags appended after Struo-managed flags |
| `use_cc_common_link` | int | no | `-1` | Compatibility setting for C provider linking; Struo consumes C providers through its provider model |
| `host_use_cc_common_link` | int | no | `-1` | Host compatibility setting for C provider linking |
| `use_standalone_translate_c` | int | no | `-1` | Set to `1` to use a standalone `translate-c` executable |
| `translate_c` | string | no | empty | Standalone `translate-c` executable path |
| `translate_c_identity` | string | no | empty | Stable identity for the standalone `translate-c` executable, folded into translate action cache keys |
| `csrcs` | list&lt;string&gt; | no | `[]` | C source files passed to Zig through `-cflags ... --` |
| `copts` | list&lt;string&gt; | no | `[]` | C compiler flags passed after `-cflags` |
| `linker_script` | string | no | empty | Package-relative linker script passed as `-T` |
| `emit_asm` | bool | no | `false` | Emit assembly output |
| `emit_llvm_ir` | bool | no | `false` | Emit compiler intermediate representation output |
| `emit_llvm_bc` | bool | no | `false` | Emit compiler bitcode output |
| `output_name` | string | no | target name | Output file name without platform extension |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables passed to the Zig test binary |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names inherited before explicit `env` and `test_env` values |
| `args` | list&lt;string&gt; | no | `[]` | Arguments passed to the compiled Zig test binary |
| `test_env` | map&lt;string, string&gt; | no | `{}` | Struo-compatible alias for extra test execution environment variables |
| `test_runner` | string | no | empty | Package-relative Zig file passed as `--test-runner` |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through `struo_test_info` for test discovery |
| `timeout_ms` | int | no |  | Optional test timeout in milliseconds |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Zig modules, Zig dependency sets, C libraries and headers, and LLVM IR inputs |

C dependencies add their headers, definitions, include directories, libraries, and linker flags.

## Providers and verbs

The target emits `zig_test` and `struo_test_info`.

| Verb | Output groups | Needs |
| --- | --- | --- |
| `build` | `binary`, `asm`, `llvm_ir`, `llvm_bc` |  |
| `test` | `default`, `test_results`, `logs` | `binary` |
| `test-discovery` | `test_inventory` |  |

`test-discovery` lists the tests without running them.

Struo runs only tests built for this computer. With another `target`, `struo build` still
compiles them.

## Results

The whole target is one test case, and Zig's own output is in the log.

## Coverage-assisted selection

Set `coverage_per_test = True` and list product files in `coverage_sources` to measure which of
them the tests reach. Struo measures the whole run as one unit, like the result, and does not
split it by test. Finding the tests builds them without running them.

You need Linux, Python 3, and kcov 43. Set `kcov` when it is not on `PATH`. Struo compiles with
LLVM and keeps debug information for this. Keep test files, configuration, and run-time data out
of `coverage_sources`, so that a change to them starts a new history. A change to the compiler,
collector, platform, or configuration does that too.

It does not work with a custom `test_runner`, `args`, or another `target`. Coverage is
incomplete when a test fails or is skipped, when one starts a subprocess, or when a product file
has no measurements. Struo then keeps selecting the tests through the graph.

## Module names

Struo makes a module's internal name from its target name, so two modules never collide. Each
key of `import_names` must match exactly one Zig module dependency, by its full target name,
short name, import name, or internal name. A key that matches none or several fails validation.

## Caching and LLVM

Struo compiles with LLVM, so the Zig compiler needs LLVM support for the target. A compilation
that is not stripped bypasses the cache, because its debug information may differ between
builds. Set `strip = True` to cache it. Adding `-fno-llvm` or an `@response` file to the flags
also bypasses the cache.
