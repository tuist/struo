# `cmake_test`

A `cmake_test` builds a CMake project and runs its tests with CTest, or with test targets that
you name. Declare one when the project's tests are all you need from it. To link its libraries
into other targets, use [`cmake_project`](/reference/prelude/cmake_project).

## Example

```starlark
cmake_test(
    name = "Tests",
    srcs = ["CMakeLists.txt", "include/**/*.h", "src/**/*.c", "tests/**"],
    configure_args = ["-DBUILD_TESTING=ON"],
    labels = ["unit"],
)
```

Print the complete starter, with its source files:

```sh
struo query example cmake_test cmake-test-minimal
```

`struo test Tests` configures and builds the project and runs CTest. A failing test fails the command, and
so does a project without tests. `struo query test-results Tests` prints the result.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `cmake` | string | no | `cmake` | CMake executable name or path |
| `ctest` | string | no | `ctest` | CTest executable name or path, version 3.21 or newer |
| `source_dir` | string | no | `.` | Package-relative CMake source directory |
| `generator` | string | no | `Ninja` | CMake generator |
| `build_program` | string | no | `ninja` for Ninja | Name or path of the program the generator uses |
| `build_type` | string | no | `Debug` | CMake build type |
| `configure_args` | list&lt;string&gt; | no | `[]` | Arguments for configuring, such as the option that turns on the tests |
| `build_targets` | list&lt;string&gt; | no | `[]` | CMake targets to build. Empty builds all, including the tests |
| `tests` | list&lt;string&gt; | no | `[]` | CTest tests to run, by exact name. Empty runs all |
| `test_targets` | list&lt;string&gt; | no | `[]` | CMake targets to run instead of CTest. See [test targets without CTest](#test-targets-without-ctest) |
| `jobs` | int | no | `1` | How many build jobs and tests run at once |
| `data` | list&lt;string&gt; | no | `[]` | More files that the build or the tests read |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables for the build and the tests |
| `coverage_per_test` | bool | no | `false` | Measure which code each CTest test runs. See [coverage](#coverage-assisted-selection) |
| `coverage_sources` | list&lt;string&gt; | no | `[]` | Source files to measure, without tests and configuration |
| `llvm_cov` | string | no | `llvm-cov` | `llvm-cov` of the same version as the compiler |
| `llvm_profdata` | string | no | `llvm-profdata` | `llvm-profdata` of the same version as the compiler |
| `labels` | list&lt;string&gt; | no | `[]` | Labels for choosing tests |
| `timeout_ms` | int | no | none | Timeout for the tests in milliseconds, without configuring and building |

List every file the project reads in `srcs` or `data`. Struo doesn't look for them. When you set
`build_targets`, include the programs the tests run.

Each job reserves a CPU slot and 1 GiB of memory. `jobs` also sets `CMAKE_BUILD_PARALLEL_LEVEL`, for
tests that run CMake themselves, unless you set it in `env`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `cmake_project` | A `cmake_project` with `export_build_tree = True`. CTest runs in its build tree instead of a tree configured and built for this target. Cannot be combined with `test_targets` or `coverage_per_test` |

## Providers and verbs

The target emits `struo_test_info`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
| `test` | `default` |
| `test-discovery` | `test_inventory` |

## Test targets without CTest

When a project doesn't register its tests with CTest and has a target that runs them, name that target:
`test_targets = ["check"]`. After building, Struo runs
`cmake --build <build-dir> --config <build-type> --parallel <jobs> --target check`. Use `env` for options
of the project's test runner.

The target decides what it runs and whether that passed. Struo reports a failure when it exits with an
error or takes too long, and can't count the tests. It never switches to this by itself when CTest finds
no tests.

## Results

Struo reports the whole suite as one test. The names, outcomes, and output of the single tests are in the
log and in CTest's JUnit report. When every test is skipped or disabled, the suite is reported as
skipped and the command succeeds.

With `test_targets`, the log is `cmake-test.log` instead of `ctest.log`, and there is no JUnit report.
When `timeout_ms` runs out, the suite fails and the log says why, but the JUnit report can be missing.

You can't list, run, or split single tests unless you set `coverage_per_test`. Declare a target for each
group you want to run on its own.

## What is cached, and where it runs

Struo configures and builds from the start each time and doesn't use the cache. CMake can pick compilers,
SDKs, and settings that Struo can't see, so an older result could be wrong. The tests run every time for
the same reason.

Everything has to run in the original directory on your computer, because the build directory contains
absolute paths. Remote workers, and sandboxes in another directory, fail before configuring.

## Coverage-assisted selection

With `coverage_per_test = True`, Struo runs each CTest test in its own process and records the code it
reaches, so that [test selection](/guide/graph/test-selection#coverage-assisted-selection) can leave out
tests that a change doesn't affect. A program that CTest runs once counts as one test, whatever it
contains. This needs Linux, Python 3, and `strace`, and doesn't work with `test_targets`.

Compile with Clang's `-fprofile-instr-generate -fcoverage-mapping`, and link with
`-fprofile-instr-generate`. Set `llvm_cov` and `llvm_profdata` to the tools that belong to that compiler.
List the code to measure in `coverage_sources`, and tests and configuration only in `srcs` or `data`, so
that changing them measures again.

Coverage is incomplete for a test that fails, is skipped, starts other processes, or uses fixtures, and
when code is in a shared library or wasn't compiled with these flags. Struo keeps selecting such a test
by its dependencies.
