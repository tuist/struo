# CMake Projects

Build and test an existing CMake project with Struo, run only the tests a change
affects, and link its libraries into code in other languages. Struo reads your
`CMakeLists.txt`, so you can start without adding any files.

CMake and Ninja still compile your code. They rebuild only the files that changed,
on each computer. Struo doesn't put the compiled files or the test results in a
shared cache. If you need that for a small library, declare it as a
[`c_library`](/guide/graph/c).

## Prerequisites

Install Struo with the [Getting Started guide](/guide/getting-started#installation).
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

Libraries and programs keep their CMake names. Each CTest test starts with
`ctest__`. You can ignore the other `cmake` and `ctest_build` entries.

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

If a directory above your CMake project has a `MODULE.bazel` or `WORKSPACE` file,
Struo reads the whole repository as [Bazel](/guide/graph/bazel) and doesn't list
the CMake targets. To use CMake instead, exclude those files in the root
`struo.toml`:

```toml
[workspace]
exclude = ["MODULE.bazel", "WORKSPACE", "WORKSPACE.bazel"]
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
declared in a `struo.toml` next to `CMakeLists.txt`, links `greeting`:

```toml
[[target]]
name = "app"
kind = "rust_binary"
srcs = ["rust/main.rs"]
deps = ["./greeting"]

[target.attrs]
crate_root = "rust/main.rs"
edition = "2021"
```

```sh
struo run app
```

Struo builds the CMake library first. The program also receives its public headers
and include directories, including headers CMake generates.

## Change the build type or options

Without any settings, Struo uses CMake's own default, which has no optimization
and no debug information. To choose a build type or pass options, declare the
project in `struo.toml` next to `CMakeLists.txt`:

```toml
[[target]]
name = "cmake"
kind = "cmake_native_workspace"
srcs = ["CMakeLists.txt", "**/CMakeLists.txt", "**/*.cmake"]

[target.attrs]
build_type = "Release"
configure_args = ["-DBUILD_TESTING=ON"]
```

Struo doesn't read `CMakePresets.json`, so repeat the options you need in
`configure_args`. An option that adds a library or a test also adds its target.

### Leave a directory out

A `CMakeLists.txt` in an example or a vendored directory can show up as a project
of its own. Exclude the directory in the root `struo.toml`:

```toml
[workspace]
exclude = ["third_party/zlib"]
```

## Declare targets

Declare a target yourself when you want one part of the build to have a fixed list
of inputs and outputs. If its `srcs` include the top-level `CMakeLists.txt`, Struo
stops listing the project's other targets.

### Try the starter

In an empty directory, copy a working example and build it. It also needs
Python 3:

```sh
struo edit materialize-example cmake_project cmake-project-minimal
struo build CMakeProject
```

The library is in `.struo/out/CMakeProject/products/`.

### Declare the build boundary

A `cmake_project` target lists what the build reads and which files you want from
it:

```toml
[[target]]
name = "CMakeProject"
kind = "cmake_project"
srcs = ["CMakeLists.txt", "include/**/*.h", "src/**/*.c"]

[target.attrs]
build_type = "Release"
build_targets = ["greeting"]
products = ["{static_prefix}greeting{static_suffix}"]
hdrs = ["include/greeting.h"]
includes = ["include"]
```

`products` are paths in CMake's build directory. Files you don't list aren't
kept. These placeholders give the right name on each platform:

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

```toml
[target.attrs]
products = ["{static_prefix}engine{static_suffix}", "include/engine/config.h"]
generated_includes = ["include"]
```

A `cmake_project` you declare is built from the start each time. The
[`cmake_project`](/reference/prelude/cmake_project) and
[`cmake_test`](/reference/prelude/cmake_test) references list every setting.

### Import the logical graph

If you want to query the structure of a CMake project without running CMake, keep a
saved description of it in the repository. The starter includes one, with a script
that refreshes it:

```sh
struo query target cmake-greeting
```

These targets are for reading, so you can't build them. See
[`cmake_workspace`](/reference/prelude/cmake_workspace).

### Refresh the snapshot

Struo refuses a description that no longer matches your CMake files. Run the script
after you change them, and check in CI that it leaves the file unchanged:

```sh
struo exec -- python3 scripts/refresh-cmake-snapshot.py
```

## Next steps

- [C and C++](/guide/graph/c): cache a small library without CMake.
- [Run Tests](/guide/graph/testing): read failures and repeat a test.
- [Choose Which Tests Run](/guide/graph/test-selection): select tests in a pull
  request.
- [Build Graph](/guide/graph/#start-from-a-native-project): connect CMake targets
  with the rest of a repository.
