# CMake Projects

Struo reads a CMake project from its `CMakeLists.txt`, so you can build it and run its CTest tests without describing it again. That lets you run only the tests a change can affect, and use the project's libraries from code in other languages.

CMake and Ninja still do the compiling, on each computer. Struo doesn't save their compiled files or test results in its cache. To share a small static library between computers, declare it as a [`c_library`](/guide/graph/c) instead.

## Prerequisites

[Install Struo](/guide/getting-started#installation).
Struo builds with Ninja, even if you normally use another generator:

```sh
cmake --version
ninja --version
cc --version
```

## Build a CMake project without a manifest

The examples use a project with a library named `greeting`, a program named
`hello`, and one CTest test. Run the commands next to the top-level
`CMakeLists.txt`:

```sh
struo query targets
struo build
```

The first command lists the [targets](/guide/concepts#target) Struo found:

```text
targets:
  cmake (cmake_native_workspace) [build]
  cmake_build (cmake_project) [build]
  cmake_default (cmake_project) [build]
  greeting (cmake_project) [build]
  greeting_test (cmake_project) [build]
  hello (cmake_project) [build]
  ctest_build (cmake_project) [build]
  ctest__greeting (cmake_test) [build, test, test-discovery]
```

Your output also names the tools each target calls. Libraries and programs keep their
CMake names, and each CTest test starts with `ctest__`. You can ignore the other `cmake` and `ctest_build` entries.

Run the tests:

```sh
struo test
```

```text
struo: ran 1 test batches across 1 local workers, 1 passed, 0 failed, 994 ms
  ctest__greeting: 1 passed, 0 failed, 0 skipped (1 total)
```

`struo run` doesn't work with CMake programs. Build the program, then start it
yourself:

```sh
struo build hello
.struo/out/hello/products/hello
```

If the same directory has a `MODULE.bazel` or `WORKSPACE` file, Struo reads it as a
[Bazel](/guide/graph/bazel) project too and lists both. To use only CMake, exclude those
files in `struo.star`:

```starlark
workspace(exclude = ["MODULE.bazel", "WORKSPACE", "WORKSPACE.bazel"])
```

## Work with one target

```sh
struo build greeting
struo test ctest__greeting
```

A built library or program is in `.struo/out/<target>/products/`. Tests run again
each time you ask for them.

To run only the tests a change can affect, pass the files you changed:

```sh
struo test --changed-path src/greeting.c
```

A test that starts a script instead of a program from your project is selected by
a change to any source file. If your tests use `RUN_SERIAL`, `RESOURCE_LOCK`, or
`RESOURCE_GROUPS`, you get one target named `ctest` for the whole suite.

## Manage dependencies

Other languages can use the libraries from your CMake project. This Rust program,
declared in a `struo.star` next to `CMakeLists.txt`, links `greeting`:

```starlark
rust_binary(
    name = "app",
    srcs = ["rust/main.rs"],
    deps = ["./greeting"],
    crate_root = "rust/main.rs",
    edition = "2021",
)
```

```sh
struo run app
```

Struo builds the CMake library first. The program also receives its public headers
and include directories, including headers CMake generates.

## Change the build type or options

Without any settings, Struo uses CMake's own default, which has no optimization
and no debug information. To choose a build type or pass options, declare the
project in `struo.star` next to `CMakeLists.txt`:

```starlark
cmake_native_workspace(
    name = "cmake",
    srcs = ["CMakeLists.txt", "**/CMakeLists.txt", "**/*.cmake"],
    build_type = "Release",
    configure_args = ["-DBUILD_TESTING=ON"],
)
```

Struo doesn't read `CMakePresets.json`, so repeat the options you need in
`configure_args`. An option that adds a library or a test also adds its target.

## Declare targets

Declare a target yourself when you want one part of the build to have a fixed list
of inputs and outputs. If its `srcs` include the top-level `CMakeLists.txt`, Struo
stops listing the project's other targets.

### Describe what one build reads and writes

A `cmake_project` target lists what the build reads and which files you want from
it:

```starlark
cmake_project(
    name = "CMakeProject",
    srcs = ["CMakeLists.txt", "include/**/*.h", "src/**/*.c"],
    build_type = "Release",
    build_targets = ["greeting"],
    products = ["{static_prefix}greeting{static_suffix}"],
    hdrs = ["include/greeting.h"],
    includes = ["include"],
)
```

```sh
struo build CMakeProject
```

The library is in `.struo/out/CMakeProject/products/`. `products` are paths in
CMake's build directory. Files you don't list aren't kept. These placeholders give
the right name on each platform:

| Placeholder | macOS and Linux | Windows |
| --- | --- | --- |
| `{static_prefix}` | `lib` | empty |
| `{static_suffix}` | `.a` | `.lib` |
| `{shared_prefix}` | `lib` | empty |
| `{shared_suffix}` | `.dylib` on macOS, `.so` on Linux | `.dll` |
| `{exe_suffix}` | empty | `.exe` |

`hdrs`, `includes`, `defines`, and `linkopts` describe the library to the code
that links it. For a header CMake generates, list the file in `products` and its
directory in `generated_includes`:

```starlark
products = ["{static_prefix}engine{static_suffix}", "include/engine/config.h"],
generated_includes = ["include"],
```

A `cmake_project` you declare is built from the start each time. The
[`cmake_project`](/reference/prelude/cmake_project) and
[`cmake_test`](/reference/prelude/cmake_test) references list every setting.

### Query a project without running CMake

If you want to query the structure of a CMake project without running CMake, keep a
saved description of it in the repository and declare a
[`cmake_workspace`](/reference/prelude/cmake_workspace). It adds a target for each
part of the project, such as `cmake-greeting`. These targets are for reading, so
you can't build them.

This example has a description and the Python script that writes it. Save the script
as `scripts/refresh-cmake-snapshot.py`:

```sh
struo query example cmake_workspace cmake-project-minimal
```

### Keep the description up to date

Struo refuses a description that no longer matches your CMake files. Run the script
after you change them, and check in CI that it leaves the file unchanged:

```sh
struo exec -- python3 scripts/refresh-cmake-snapshot.py
```

## Read next

- [C and C++](/guide/graph/c): cache a small library without CMake.
- [Run Tests](/guide/graph/testing): read failures and repeat a test.
- [Run Affected Tests](/guide/graph/test-selection): select tests in a pull
  request.
