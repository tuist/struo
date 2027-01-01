# `cmake_native_workspace`

A `cmake_native_workspace` turns an existing CMake project into targets, one for each library,
program, and CTest test. Struo finds a `CMakeLists.txt` at the root of your workspace on its own,
so declare this target only to change the build type or another setting below. The
[CMake page](/guide/graph/cmake) shows how to use it.

## Example

```starlark
cmake_native_workspace(
    name = "cmake",
    srcs = ["CMakeLists.txt", "**/CMakeLists.txt", "**/*.cmake"],
    build_type = "Release",
    configure_args = ["-DBUILD_TESTING=ON"],
)
```

Print the complete starter, with its source files:

```sh
struo query example cmake_native_workspace cmake-native-project
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `cmake` | string | no | `cmake` | CMake executable name or path |
| `ctest` | string | no | `ctest` | CTest executable name or path |
| `build_type` | string | no | empty | Build configuration for discovery and emitted targets. Empty keeps CMake's default flags |
| `configure_args` | list&lt;string&gt; | no | `[]` | Configure arguments for discovery and emitted targets |
| `jobs` | int | no | `4` | Concurrency of the emitted CTest suite when tests run as one suite |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Files that Struo reads to find the targets |

Struo does not read CMake presets. Copy a preset's cache variables into
`configure_args` and its build type into `build_type`. A seed has one build type,
because Struo always uses the single-configuration Ninja generator.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `cmake_project` | Set by Struo to the products it found |

## Providers and Verbs

The target emits `cmake_native_workspace` and exposes the `build` verb, without named output groups. It runs
CMake's default build and stages the discovered products it reaches.
`struo test` without a target selects every emitted test.

## Targets it creates

Struo configures the project with the Ninja generator and asks CMake what it contains, through
CMake's [File API](https://cmake.org/cmake/help/latest/manual/cmake-file-api.7.html). It
creates:

- one [`cmake_project`](/reference/prelude/cmake_project) for each configured
  static library, shared library, module library, and executable, named after
  the CMake target;
- one queryable [`cmake_target`](/reference/prelude/cmake_target) for each
  project-defined interface library reported by the File API;
- one [`cmake_test`](/reference/prelude/cmake_test) per registered CTest test,
  named `ctest__` followed by the test name, which runs in the shared build
  tree of a `cmake_project` named `ctest_build`. A project whose tests use
  `RUN_SERIAL`, `RESOURCE_LOCK`, or `RESOURCE_GROUPS` gets one `cmake_test`
  named `ctest` for the whole suite instead.

Put `cmake`, `ctest`, and `ninja` on your `PATH`. When one is missing, or the project doesn't
configure, Struo reports it on this target, and the rest of the graph still works.

Struo also looks in each directory that
[`workspace(projects = [...])`](/reference/manifest#native-projects) names, unless it is inside
another CMake project. It doesn't create targets for a project when you declare a
`cmake_project` or `cmake_test` whose `srcs` include its top `CMakeLists.txt`.

A target whose artifact CMake writes outside the build directory does not appear
in the graph. Remove the custom output directory from its CMake configuration to
build it with Struo.

## When CMake configures again

The configured tree is kept between loads and configured again only when a
file CMake read while configuring, a selected compiler, the configure command,
or the list of files in the project changes. The first load of a large project
can therefore take as long as its CMake configure step.

## Builds and headers

Targets share one build directory, named `cmake_build`. Struo builds each target you name with
CMake's `--target` option, without the rest of the project. A target that isn't part of CMake's
default build can be built by name or as a dependency.

Each library offers its headers, including the ones CMake generates, and its include directories
to the targets that depend on it. A shared library with a version comes with its SONAME link,
such as `libname.so.1`.

## What selects a test

A library or program depends on the configuration files CMake read, its own sources, the sources
of everything it uses, and the files under its include directories.

A test depends on the same files for every target that its command runs or names, and on the
paths in its command, working directory, `REQUIRED_FILES`, and fixtures.
`struo query affected-tests` therefore selects only the tests that a change reaches. A test that
runs a program from outside the project depends on every source of the project. The graph doesn't
contain the path of your checkout.
