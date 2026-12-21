# `rust_test`

Rust test target.

## Description

Compiles a Rust test crate with `rustc --test`, then runs the produced test
binary through Struo's generic test verb. The target can model unit tests
from a library root, or integration tests by setting `crate_root` to a test
crate entry file and depending on the library under test.

The runner uses the Rust test harness list output to populate
`struo.test_results.v1`, stores the native test output, and returns the test
binary exit status to Struo.

Set `use_libtest_harness = false` for a custom harness such as `libtest-mimic`.
Struo compiles the crate's own `main` with `cfg(test)` instead of generating a
libtest harness. The custom harness must support libtest-compatible `--list`,
case filters, `--exact`, `--skip`, and result output for discovery and reporting.

Set `doctest = true` to run the documentation examples of the library at
`crate_root` instead, the way `cargo test --doc` does. `rustdoc --test`
compiles and runs the examples in one step against the library and the other
`deps`, and each example reports as a case without a duration. As with Cargo,
the cfgs, environment variables, and link arguments the library's build script
prints, and the native search paths its dependencies' build scripts print,
apply to the examples. Doctests run on the host target as one unit: a doctest
target does not select individual examples and does not support
`coverage_per_test`.

## Testing a library's crate

Set `crate` to a `rust_library` to run the unit tests inside it, the
`#[cfg(test)]` modules next to its code, without repeating its sources and
dependencies, as Bazel's rules_rust `crate` attribute does:

```toml
[[target]]
name = "greeting_test"
kind = "rust_test"

[target.attrs]
crate = "./greeting"
```

The test compiles the library's crate root, crate name, edition and sources
with `--test`. The library's `features`, `crate_features` and `rustc_flags`
come first and the test's own follow them; the library's `env`, `rustc_env`,
crate aliases and `cargo_config_env` apply under the test's own entries. When
the graph loads, the test also depends on the library's own dependencies in
every role `rust_test` declares, such as `deps`, `proc_macro_deps` and
`link_deps`, placed before the test's own. The library's `compile_data`,
`data` and `rustc_env_files` join the test's inputs. The
test's own `srcs` add files to the crate, which the library's crate root
declares as modules, for example `#[cfg(test)] mod extra_tests;`. Setting
`crate_name` or `edition` on the test overrides the library's value.

`crate` and the dependencies it brings in are ordinary dependencies: graph
queries list them, and a change to the library or to one of its dependencies
selects the test in `struo query affected-tests`. Visibility is checked from
the test's package, so a library dependency visible only to the library's
package must also be visible to a test in another package.
Validation rejects a `crate` that names a target other than a Rust library,
and rejects `crate_root` set together with `crate`. When the library has a
`build_script`, the test compiles with the output directory and directives of
the library's build script run, as `cargo test` does, without running it
again. When the library's `srcs` name generated files, the test compiles the
library's sources and its own from one copy of the source tree, so the
library's crate root still finds the test's modules. A Cargo package whose
sources Struo materializes cannot be used as `crate` yet; declare that test's
sources and dependencies on it instead. `doctest = true` does not accept
`crate`.

## Test results

Each case reports its status. A failed case carries the output the test
harness captured for it, truncated to 4000 characters, as its failure message.

The stable Rust test harness does not print per-test durations. When
`report_time` is `true`, the runner asks the harness for its timing report
with `-Z unstable-options --report-time` and sets `RUSTC_BOOTSTRAP=1` for the
test process, unless the test environment already sets that variable. The
runner first lists the tests with those flags, and only uses them for the run
when the binary accepts them and lists the same tests; otherwise the run uses
the plain invocation and cases report no duration. Ignored cases never report
a duration.

The test process, and any compiler or Cargo invocation it spawns, inherits
`RUSTC_BOOTSTRAP=1`, which lets those tools accept unstable features. Set
`report_time = false` for tests whose behavior depends on that variable, such
as tests that build crates whose build scripts probe for nightly features.

## Coverage-assisted Selection

Set `coverage_per_test = true` and declare product source globs in
`coverage_sources`. Struo discovers current cases with libtest, then measures
one exact case per process with LLVM source coverage. The collector preserves
zero-hit sources and rejects missing profiles, subprocess execution and
failed or skipped observations. Coverage runs bypass execution caching.

The collector requires Python 3 and the compiler's `llvm-tools` component,
plus strace on Linux or a C compiler on macOS, where Struo injects a small
library into the test process to see the processes it starts. Windows has no
collector yet, so there Struo warns, ignores `coverage_per_test` (including on
a `cargo_workspace`), and builds and runs the tests as usual. You can override
the matching `llvm-cov` and `llvm-profdata` executables. Instrument dependency crates with `coverage = true`.
Struo includes the entire test crate in compatibility inputs because Rust can
declare tests beside product code. Use a separate integration test crate to
allow coverage exclusion for changes to a product dependency. Changes inside
the test crate retain the target. The collector accepts only ignored-test,
capture and thread-count arguments; other libtest modes require disabling
isolated coverage.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `crate_name` | string | no | target name | Rust crate name passed to `rustc`; `-` and `.` are rewritten as `_` when omitted |
| `crate_root` | string | no | `src/lib.rs` | Package-relative test crate root |
| `edition` | string | no | `2021` | Rust edition passed to `rustc` |
| `features` | list&lt;string&gt; | no | `[]` | Cargo feature names lowered to `--cfg=feature=...` flags |
| `crate_features` | list&lt;string&gt; | no | `[]` | Bazel-compatible alias for `features` |
| `target` | string | no | host target | Rust target triple passed to `rustc --target` |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for `rustc` |
| `rustc_env` | map&lt;string, string&gt; | no | `{}` | Rust compiler environment variables |
| `rustc_env_files` | list&lt;string&gt; | no | `[]` | Files with `NAME=value` entries merged into the rustc environment before `env` and `rustc_env` |
| `rustc_flags` | list&lt;string&gt; | no | `[]` | Additional `rustc` flags appended after Struo-managed flags |
| `codegen_backend` | string | no | `llvm` | `llvm`, installed `forge`, or an absolute or package-relative plugin path; see [backend selection](/guide/graph/rust/#choose-a-codegen-backend) |
| `coverage` | bool | no | `false` | Compile with LLVM source coverage and retain unused instrumented functions |
| `coverage_per_test` | bool | no | `false` | Measure each exact libtest case for approximate coverage selection |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Product source globs required in the instrumented binary |
| `llvm_cov` | string | no | compiler component | Matching `llvm-cov` executable |
| `llvm_profdata` | string | no | compiler component | Matching `llvm-profdata` executable |
| `cap_lints` | string | no | empty | Optional rustc lint cap passed as `--cap-lints` |
| `linker` | string | no | inferred | Optional linker path passed as `-C linker=...` |
| `linker_flags` | list&lt;string&gt; | no | `[]` | Additional linker flags lowered to `-C link-arg=...` |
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

Accepted but unsupported attributes: `default_deps`, `doc_deps`, `doc_env`, `doc_link_style`,
`doc_linker_flags`, `doc_named_deps`, `link_deps`, `link_style`,
`mapped_srcs`, `proc_macro_deps`, `rpath`, `runtime_dependency_handling`,
and `rustdoc_flags`. Non-empty values under `[target.attrs]` fail validation.
Use the dependency roles with the same names under `[target.dependencies]`.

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

## Providers

The target emits `rust_test` and `struo_test_info`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `binary` |
| `test` | `default`, `test_results`, `logs` |

## Outputs

| Output | Location |
| --- | --- |
| Test binary | `.struo/out/<target>/<crate_name>` or `.exe` on Windows |
| Test results | `.struo/out/<target>/test/test_results.json` |
| Test log | `.struo/out/<target>/test/rust-libtest.log` |
| Native runner output | `.struo/out/<target>/test/native_results.txt` |

## Environment

The test process starts with a cleared environment. Struo gives it a private
`HOME` under the target's output directory, the standard system tool
directories on `PATH`, the package's `CARGO_*` description, a
`CARGO_BIN_EXE_<name>` entry for every `bin_deps` executable, and any
`cargo_config_env` entries. `env_inherit` names host variables to add, and
`test_env` overrides everything else.

## Limitations

A test that reads `CARGO_BIN_EXE_<name>` through the `env!` macro captures the
path at compile time, so the value belongs to the compiling action's execution
root. That is the same root the test runs in for an ordinary local build, but
not under a sandbox policy or remote execution, where each action gets its own
root. A test that reads the variable at run time instead works in every mode.

Test and run processes start with a fixed search path holding the standard
system tool directories. A test that invokes a program found there depends on
that program, and the action key records the search path rather than the
contents of what it finds, so a system tool upgraded in place does not
invalidate a cached test result. Pin such a tool through a target that
declares it instead of relying on the search path.

The `test` verb runs only host-target test binaries. A cross-target
`rust_test` can still be built, but running it needs a platform runner that is
not part of this target kind yet.

## Example

```toml
[[target]]
name = "hello"
kind = "rust_library"
srcs = ["src/**/*.rs"]

[target.attrs]
crate_name = "hello"
edition = "2021"

[[target]]
name = "hello_tests"
kind = "rust_test"
srcs = ["tests/**/*.rs"]
deps = ["./hello"]

[target.attrs]
crate_name = "hello_tests"
crate_root = "tests/greeting_test.rs"
edition = "2021"
labels = ["unit"]
```
