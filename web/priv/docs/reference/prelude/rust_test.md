# `rust_test`

A `rust_test` compiles Rust tests and runs them, and reports each test case. Declare one for the
tests inside a library, for a file in `tests/`, or for the examples in a library's
documentation. In a plain Cargo project you don't need one:
[`cargo_workspace`](/reference/prelude/cargo_workspace) creates these targets from `Cargo.toml`.

## Example

```starlark
rust_library(
    name = "hello",
    srcs = ["src/**/*.rs"],
    crate_name = "hello",
    edition = "2021",
)

rust_test(
    name = "hello_tests",
    srcs = ["tests/**/*.rs"],
    deps = ["./hello"],
    crate_name = "hello_tests",
    crate_root = "tests/greeting_test.rs",
    edition = "2021",
    labels = ["unit"],
)
```

```sh
struo test hello_tests
```

Print the complete starter, with its source files:

```sh
struo query example rust_test rust-test-minimal
```

`rust-test-crate-minimal` is a second starter, which
[tests a library's crate](#testing-a-librarys-crate).

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `crate_name` | string | no | target name | Rust crate name passed to `rustc`; `-` and `.` are rewritten as `_` when omitted |
| `crate_root` | string | no | `src/lib.rs` | Package-relative test crate root |
| `edition` | string | no | `2021` | Rust edition passed to `rustc` |
| `features` | list&lt;string&gt; | no | `[]` | Cargo feature names passed as `--cfg=feature=...` flags |
| `crate_features` | list&lt;string&gt; | no | `[]` | Bazel-compatible alias for `features` |
| `target` | string | no | host target | Rust target triple passed to `rustc --target` |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for `rustc` |
| `rustc_env` | map&lt;string, string&gt; | no | `{}` | Rust compiler environment variables |
| `rustc_env_files` | list&lt;string&gt; | no | `[]` | Files with `NAME=value` entries merged into the rustc environment before `env` and `rustc_env` |
| `rustc_flags` | list&lt;string&gt; | no | `[]` | Additional `rustc` flags appended after Struo-managed flags |
| `codegen_backend` | string | no | `llvm` | `llvm`, installed `forge`, or an absolute or package-relative plugin path; see [backend selection](/guide/graph/rust/incremental#choose-a-codegen-backend) |
| `frontend_threads` | int | no | `1` | Threads rustc uses to parse, check and analyze one crate. Values above 1 shorten cold builds of large crates and use more CPU time in total |
| `coverage` | bool | no | `false` | Compile with LLVM source coverage and retain unused instrumented functions |
| `coverage_per_test` | bool | no | `false` | Measure each exact libtest case for approximate coverage selection |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product source globs required in the instrumented binary |
| `llvm_cov` | string | no | compiler component | Matching `llvm-cov` executable |
| `llvm_profdata` | string | no | compiler component | Matching `llvm-profdata` executable |
| `cap_lints` | string | no | empty | Optional rustc lint cap passed as `--cap-lints` |
| `linker` | string | no | inferred | Optional linker path passed as `-C linker=...` |
| `linker_flags` | list&lt;string&gt; | no | `[]` | Additional linker flags passed as `-C link-arg=...` |
| `native_linkopts` | list&lt;string&gt; | no | `[]` | Linker flags propagated to downstream native consumers when this target is used as native input |
| `exported_linker_flags` | list&lt;string&gt; | no | `[]` | Buck-compatible alias for native linker flags propagated to downstream native consumers |
| `exported_post_linker_flags` | list&lt;string&gt; | no | `[]` | Buck-compatible propagated linker flags appended after normal exported linker flags |
| `linker_script` | string | no | empty | Package-relative linker script passed to the linker and included in the compile action inputs |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data file globs available to the test runner and propagated from Rust dependencies |
| `compile_data` | list&lt;string&gt; | no | `[]` | Bazel-compatible compile-time data file globs included in the rustc action inputs |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Package-relative globs removed from `srcs`, `compile_data`, and build-script inputs; changed paths that match one do not select this target's tests, and select no tests when no other target claims them |
| `build_script_data` | list&lt;string&gt; | no | `[]` | Package-relative globs of files outside `srcs` that the build script reads; a change reruns it and selects this target's tests |
| `build_script_jobs` | int | no | `4` | `NUM_JOBS` passed to a build script that depends on `cc`, `cmake`, or `autotools`, reserved as CPU slots for its run; other build scripts get one |
| `crate_aliases` | map&lt;string, string&gt; | no | `{}` | Map dependency label, package name, or crate name to the local extern crate name |
| `aliases` | map&lt;string, string&gt; | no | `{}` | Bazel-compatible alias map from dependency label or crate name to local extern crate name |
| `named_deps` | map&lt;string, string&gt; | no | `{}` | Buck-compatible alias map from local extern crate name to dependency label or crate name |
| `cargo_package` | string | no | empty | Cargo package name used to select direct external deps, including dev-dependencies, from a `cargo_dependencies` dependency set, and to inherit that package's Cargo compile environment, such as `CARGO_PKG_NAME`, `CARGO_PKG_VERSION`, and `CARGO_MANIFEST_DIR`, below the target's own `rustc_env` |
| `build_script` | string | no | empty | Package-relative Cargo build script path run before `rustc` |
| `build_script_tools` | list&lt;string&gt; | no | `[]` | Host tool names the build script invokes; each is resolved on the search path during graph loading |
| `cargo_config_env` | map&lt;string, string&gt; | no | `{}` | Environment declared by Cargo configuration, applied below `env`, `rustc_env`, and `test_env` |
| `args` | list&lt;string&gt; | no | `[]` | Arguments passed to the compiled test binary |
| `test_env` | map&lt;string, string&gt; | no | `{}` | Environment variables passed to the test runner |
| `test_cwd` | string | no | workspace root | Package-relative working directory for the test process |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names inherited by the test runner before `test_env` overrides |
| `crate` | target | no | empty | A `rust_library` whose crate this test compiles with `--test`. See [Testing a library's crate](#testing-a-librarys-crate) |
| `use_libtest_harness` | bool | no | `true` | Use the Rust libtest harness, or compile a libtest-compatible custom `main` with `cfg(test)` when `false` |
| `doctest` | bool | no | `false` | Run the documentation examples of the library at `crate_root` with `rustdoc --test` instead of compiling a test binary |
| `report_time` | bool | no | `true` | Whether to record per-test durations through the test harness timing report. See [Test results](#test-results) |
| `labels` | list&lt;string&gt; | no | `[]` | Labels exposed through `struo_test_info` for test discovery |
| `size` | string | no | `medium` | `small`, `medium`, `large` or `enormous`. Counts as a tag for `test_suite` filters. Set `timeout_ms` separately |
| `timeout_ms` | int | no |  | Optional test timeout in milliseconds |
| `cacheable` | bool | no | `true` | Whether successful test results may be restored from the action cache. Disable it for tests whose outcome depends on host tools or configuration that are not declared inputs, such as tests that inherit `PATH` or `HOME` through `env_inherit`. Compilation stays cacheable |
| `android_abi` | string | no |  | Android ABI directory for dynamic library outputs, such as `arm64-v8a` |
| `android_api` | int | no | `23` | Android API level used to select the NDK clang wrapper for Android targets |
| `android_ndk` | string | no |  | Android NDK root used to find clang wrapper linkers. Defaults to `ANDROID_NDK_HOME` |

Struo also declares `default_deps`, `doc_deps`, `doc_env`, `doc_link_style`, `doc_linker_flags`,
`doc_named_deps`, `link_style`, `mapped_srcs`, `rpath`, `runtime_dependency_handling`, and
`rustdoc_flags`, which other tools have, but does not support them: a non-empty value stops the
build. `link_deps` and `proc_macro_deps` are dependency roles. Write them as keys of
`dependencies`, not as attributes.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set`, `c_provider` | Rust crate dependencies consumed through `--extern`; C provider libraries and linker options are linked into the test executable |
| `proc_macro_deps` | `rust_proc_macro` | Procedural macros compiled for the execution host and passed to `rustc` through `--extern` |
| `link_deps` | `c_provider` | Native libraries and linker options consumed by the test executable |
| `bin_deps` | `rust_binary` | Executables the test spawns, exposed to the compiler and the test process as `CARGO_BIN_EXE_<binary name>` |
| `crate` | `rust_crate` | At most one `rust_library`, written as the `crate` attribute, whose crate this test compiles as a test harness; the test also depends on the library's dependencies |
| `build_script_deps` | `rust_build_script` | At most one target that compiles and runs this target's `build_script` without waiting for its normal dependencies; this target compiles with the script's output |
| `srcs` | `files` | Targets named in `srcs`, such as a `genrule`, whose files are compiled with the crate at their source tree paths. `crate_root` may name one of them |
| `build_deps` | `rust_crate`, `rust_proc_macro`, `rust_dependency_set`, `c_provider` | Dependencies compiled for this target's `build_script` |

In a Cargo workspace, Struo also uses the roles `source_deps`, `resolution_deps`,
`readiness_deps`, and `acquisition_deps` to order downloads and compilation. Don't write them.

## Providers and verbs

The target emits `rust_test` and `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `build` | `binary` |
| `test` | `default`, `test_results`, `logs` |
| `test-discovery` | `test_inventory` |

`test-discovery` lists the tests without running them.

`struo test` runs only binaries built for your computer. With another `target`, use
`struo build` and run the test binary on the matching platform yourself.

## Outputs

| Output | Location |
| --- | --- |
| Test binary | `.struo/out/<target>/<crate_name>` or `.exe` on Windows |
| Test results | `.struo/out/<target>/test/test_results.json` |
| Test log | `.struo/out/<target>/test/rust-libtest.log` |
| Native runner output | `.struo/out/<target>/test/native_results.txt` |

## Testing a library's crate

Set `crate` to a `rust_library` to run the tests inside it, the `#[cfg(test)]` modules next to
its code, without repeating its sources and dependencies. Bazel's rules_rust has the same
attribute.

```starlark
rust_test(name = "greeting_test", crate = "./greeting")
```

The test takes these from the library:

- The crate root, crate name, edition, and sources. `crate_name` and `edition` on the test
  replace the library's.
- `features`, `crate_features`, and `rustc_flags`, before the test's own.
- `env`, `rustc_env`, crate aliases, and `cargo_config_env`, which the test's own entries
  override.
- Its dependencies in every role, before the test's own.
- `compile_data`, `data`, and `rustc_env_files`.
- The output directory and directives of its `build_script`, without running the script again.

Files in the test's own `srcs` join the crate. Declare them as modules in the library's crate
root, for example `#[cfg(test)] mod extra_tests;`. This also works when the library's `srcs`
name generated files.

The library and its dependencies are ordinary dependencies of the test. Queries list them, and a
change to one selects the test in `struo query affected-tests`. Visibility is checked from the
test's package, so a dependency that only the library's package may see must also be visible to
a test in another package.

Validation rejects a `crate` that is not a Rust library, and `crate_root` or `doctest = True`
together with `crate`. `crate` cannot name a Cargo package whose sources Struo downloads;
declare that test's sources and dependencies instead.

## Documentation examples

Set `doctest = True` to run the examples in the documentation of the library at `crate_root`, as
`cargo test --doc` does. `rustdoc --test` compiles and runs them in one step with the library
and the other `deps`. The cfgs, environment variables, and link arguments that the library's
build script prints apply, and so do the native search paths from its dependencies' build
scripts.

Each example is a case without a duration. The target runs on this computer's platform as one
unit, so you cannot select single examples or use `coverage_per_test`.

## Custom test harnesses

Struo uses Rust's own test harness, libtest, to list and run the tests. Set
`use_libtest_harness = false` for another one, such as `libtest-mimic`. Struo then compiles the
crate's own `main` with `cfg(test)`. The harness must understand `--list`, case filters,
`--exact`, and `--skip`, and print results as libtest does.

## Test results

Each case reports its status. A failed case carries the output the test harness captured for it,
truncated to 4000 characters, as its failure message.

The stable Rust test harness does not print per-test durations. When `report_time` is `true`,
the runner asks the harness for its timing report with `-Z unstable-options --report-time` and
sets `RUSTC_BOOTSTRAP=1` for the test process, unless the test environment already sets that
variable. The runner first lists the tests with those flags, and only uses them for the run when
the binary accepts them and lists the same tests; otherwise the run uses the plain invocation
and cases report no duration. Ignored cases never report a duration.

The test process, and any compiler or Cargo invocation it spawns, inherits `RUSTC_BOOTSTRAP=1`,
which lets those tools accept unstable features. Set `report_time = false` for tests whose
behavior depends on that variable, such as tests that build crates whose build scripts probe for
nightly features.

## Environment

The test process starts with a cleared environment. Struo gives it a private `HOME` under the
target's output directory, the standard system tool directories on `PATH`, the package's
`CARGO_*` description, a `CARGO_BIN_EXE_<name>` entry for every `bin_deps` executable, and any
`cargo_config_env` entries. `env_inherit` names host variables to add, and `test_env` overrides
everything else.

Read `CARGO_BIN_EXE_<name>` with `std::env::var` when the test runs. The `env!` macro captures
the path when the test compiles, and that path is wrong under a sandbox policy or remote
execution.

A test can run programs from the system tool directories, but Struo does not notice when one of
them is upgraded, so it can reuse an earlier result. Declare the tool through a target the test
depends on, or set `cacheable = false`.

## Coverage-assisted Selection

Set `coverage_per_test = True` and list product files in `coverage_sources` to measure which of
them each test reaches. Struo lists the cases, then runs each one in its own process with LLVM
source coverage. Files that no test reaches stay in the record. Coverage runs bypass the action
cache. Coverage is rejected when a profile is missing, or when a test starts another process,
fails, or is skipped.

You need Python 3, the compiler's `llvm-tools` component, and strace on Linux or a C compiler on
macOS, where Struo loads a small library into the test to see the processes it starts. On
Windows, Struo warns, ignores `coverage_per_test` (also on a `cargo_workspace`), and runs the
tests as usual. `llvm_cov` and `llvm_profdata` choose other copies of those tools.

Set `coverage = True` on the crates you want to measure. Rust can declare tests beside product
code, so every change inside the test's own crate selects the target. To let Struo skip tests
after a product change, put them in a separate integration test crate.

With coverage on, `args` may only contain libtest's options for ignored tests, output capture,
and thread count.
