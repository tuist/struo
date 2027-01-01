# `cmake_project`

A `cmake_project` runs CMake to configure and build a project, and hands the files you list to
other targets. Declare one when another target links a library that CMake builds. To have Struo
find the targets of a CMake project itself, use
[`cmake_native_workspace`](/reference/prelude/cmake_native_workspace).

## Example

```starlark
cmake_project(
    name = "CMakeProject",
    srcs = ["CMakeLists.txt", "include/**/*.h", "src/**/*.c"],
    generator = "Ninja",
    build_type = "Release",
    build_targets = ["greeting"],
    products = ["{static_prefix}greeting{static_suffix}"],
    hdrs = ["include/greeting.h"],
    includes = ["include"],
)
```

Print the complete starter, with its source files:

```sh
struo query example cmake_project cmake-project-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `cmake` | string | no | `cmake` | CMake executable name or path |
| `source_dir` | string | no | `.` | Package-relative CMake source directory |
| `generator` | string | no | `Ninja` | CMake generator |
| `build_program` | string | no | `ninja` for Ninja | Name or path of the program the generator uses |
| `build_type` | string | no | `Debug` | CMake build configuration |
| `configure_args` | list&lt;string&gt; | no | `[]` | Additional CMake configure arguments, each passed as one argument |
| `build_targets` | list&lt;string&gt; | no | `[]` | CMake targets to build |
| `build_args` | list&lt;string&gt; | no | `[]` | Additional arguments passed to `cmake --build`, each as one argument |
| `products` | list&lt;string&gt; | unless `export_build_tree` | `[]` | Exact files expected under the generated build directory |
| `export_build_tree` | bool | no | `false` | Expose the generated build directory to `cmake_test` and `cmake_project` dependents |
| `native_paths` | bool | no | `false` | Keep native compiler paths instead of mapping the workspace path to `.` |
| `hdrs` | list&lt;string&gt; | no | `[]` | Public package-relative headers |
| `header_globs` | list&lt;string&gt; | no | `[]` | Public header patterns |
| `includes` | list&lt;string&gt; | no | `[]` | Public include directories |
| `generated_includes` | list&lt;string&gt; | no | `[]` | Public include directories relative to the generated build directory; declared header products under them, or a product naming the directory itself, become public headers |
| `defines` | list&lt;string&gt; | no | `[]` | Public preprocessor definitions |
| `linkopts` | list&lt;string&gt; | no | `[]` | Linker options propagated to dependents |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data patterns propagated to dependents |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables passed to configure and build |

Product paths support `{static_prefix}`, `{static_suffix}`,
`{shared_prefix}`, `{shared_suffix}`, and `{exe_suffix}`. Absolute paths and
paths that escape the generated build directory are rejected.

Headers that CMake generates, such as a configured `config.h`, are not in the
source tree. List each one in `products` and name its directory in
`generated_includes`, so dependents receive the staged header and its include
directory. A product that names the include directory itself publishes the
whole directory. Other products under it, such as executables or stamp files,
are not passed to dependents. A generated include directory with no declared
header product is rejected.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `c_provider` | Libraries whose headers, archives, and data CMake needs |

## Providers

The target emits `cmake_project`, `c_provider`, `native_linkable`, and
`apple_linkable`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `products`, `library` |

## Every build starts clean

Struo runs configure and build each time, in an empty build directory, and never reuses their
result. CMake can pick compilers, toolchain files, and SDKs that Struo can't see, so a saved
result could be wrong. Copying the finished files is cached, so a cache hit on that step
doesn't mean that CMake was skipped. To build in a directory that Struo keeps, set
`export_build_tree`.

With `export_build_tree = True`, the target declares the whole generated build
directory and exposes it to dependents: a `cmake_test` runs CTest in it, and a
`cmake_project` that lists it in `deps` copies its `products` out of it instead
of configuring and building. The tree is built incrementally under a lock. The
build is skipped when no declared input changed, the size and modification time
of every source-tree file match the last build, and a Ninja dry run finds
nothing to do, or only commands that rerun every time, such as a custom target
copying a data directory. So test runs in other processes are not disturbed. The tree starts again from
scratch when the CMake toolchain, configure arguments, environment, or bytes of
a selected compiler change. It selects no tests itself.

## Paths in the output

For C, C++, and Objective-C compiled with GCC 8 or later, Clang 10 or later,
or AppleClang 12 or later, the target maps the workspace path to `.` with
`-ffile-prefix-map`, so debug information and `__FILE__` do not record the
checkout location. Assembly sources get `-fdebug-prefix-map`, and sub-builds
that configure separately, such as `ExternalProject`, get the mapping through
`CFLAGS` and `CXXFLAGS` when the workspace path has no spaces. Unless the
project sets `CMAKE_BUILD_RPATH_USE_ORIGIN`, the target also turns that option
on, so executables find the project's shared libraries relative to themselves
instead of through the checkout path. Other compilers and clang-cl keep their
native behavior. A `CMAKE_PROJECT_INCLUDE` passed in `configure_args` replaces
the mapping.

Set `native_paths = True` to keep the compiler's own paths instead of the
workspace mapping, for a tree whose tests find their data through `__FILE__`.

To see the CMake targets of the project in queries too, add a
[`cmake_workspace`](/reference/prelude/cmake_workspace).
