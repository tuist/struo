# `c_library`

A `c_library` compiles C and C++ sources into a static library and gives its headers and link
settings to the targets that depend on it. Declare one for each library. A target without
sources works too, for a library that is only headers.

## Example

```starlark
c_library(
    name = "native_math",
    srcs = ["src/*.c"],
    hdrs = ["include/native_math.h"],
    includes = ["include"],
)
```

Print a complete starter, with its source files:

```sh
struo query example c_library c-library-minimal
struo query example c_library c-library-generated-header
struo query example c_library c-library-include-prefix
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `compiler` | string | no | `cc` on PATH | C compiler path |
| `cxx_compiler` | string | no | `c++` on PATH | C++ compiler path |
| `archiver` | string | no | `ar` on PATH | Static library archiver path |
| `archiver_identity` | string | no | empty | Identity of the archiver, such as its version. A new value builds the archive again |
| `deterministic_archive` | bool | no | `false` | Reuse the archive when compiling again gives the same objects. See [reuse the archive](#reuse-the-archive) |
| `hdrs` | list&lt;string&gt; | no | `[]` | Public header files exposed to dependents |
| `header_globs` | list&lt;string&gt; | no | `[]` | Public header glob patterns exposed to dependents |
| `textual_hdrs` | list&lt;string&gt; | no | `[]` | Public headers that sources include textually, such as `.inc` fragments; treated like `hdrs` |
| `include_prefix` | string | no | empty | Prefix added to the path dependents include public headers under. See [Header paths](#header-paths) |
| `strip_include_prefix` | string | no | empty | Prefix removed from public header paths before `include_prefix` is added; package-relative, or workspace-relative when it starts with `/` |
| `includes` | list&lt;string&gt; | no | `[]` | Public include directories propagated to dependents |
| `quote_includes` | list&lt;string&gt; | no | `[]` | Public quote include directories propagated as regular include directories |
| `system_includes` | list&lt;string&gt; | no | `[]` | Public system include directories propagated to dependents |
| `framework_includes` | list&lt;string&gt; | no | `[]` | Public framework search directories propagated to dependents |
| `defines` | list&lt;string&gt; | no | `[]` | Definitions propagated to dependent compile actions |
| `copts` | list&lt;string&gt; | no | `[]` | Compiler flags used by this target |
| `linkopts` | list&lt;string&gt; | no | `[]` | Linker flags propagated to dependents |
| `dynamic_libraries` | list&lt;string&gt; | no | `[]` | Prebuilt dynamic libraries propagated to dependents |
| `android_abi` | string | no | empty | Android [Application Binary Interface](https://developer.android.com/ndk/guides/abis) directory for dynamic libraries |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data globs propagated to dependents |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables passed to compile and archive actions |
| `output_name` | string | no | target name | Static library output name without prefix or extension |
| `llvm_ir_mode` | string | no | empty | Optional LLVM IR orchestration mode: `thin_lto` emits ThinLTO bitcode for [`llvm_binary`](/reference/prelude/llvm_binary); `partitioned` shards raw IR for parallel optimization before archiving |
| `llvm_ir_partitions` | int | no | `0` | Deterministic LLVM IR shards per translation unit when `llvm_ir_mode` is set |
| `llvm_opt_level` | string | no | `3` | LLVM optimization level (`0`, `1`, `2`, `3`, `s`, `z`, `fast`, or `g`) when `llvm_ir_mode` is enabled |
| `llvm_bin_dir` | string | no | empty | Optional directory containing matching `clang`, `clang++`, and `llvm-ar` executables for `llvm_ir_mode` |
| `clang` | string | no | `clang` on PATH | Override `clang` path for `llvm_ir_mode` |
| `clangxx` | string | no | `clang++` on PATH | Override `clang++` path for `llvm_ir_mode` |
| `python` | string | no | `python3` on PATH | Path to Python 3 used by the IR partitioner when `llvm_ir_partitions > 1` |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `c_provider` | C provider dependencies whose headers and link inputs are propagated |
| `srcs` | `files` | Targets named in `srcs`, such as a `genrule`, whose files are compiled as sources or read as private headers |

Headers that `srcs` names, directly or through a target, are private: this
target's compile actions read them and search their directories, and
dependents do not see them.

## Providers

The target emits `c_provider`, `native_linkable`, `apple_linkable`, and
`android_native_library`. It also emits `llvm_ir_provider` when it or one of its `deps` has LLVM
bitcode for [`llvm_binary`](/reference/prelude/llvm_binary).
Other C, Rust, Zig, Go, Apple, and Android targets accept it in `deps`.

## Verbs

| Verb | Output groups |
| --- | --- |
| `build` | `library` |

## Header paths

This target and its dependents can include a public header by its workspace
path, as with Bazel: `#include "native/answer/answer.h"`. Struo copies the
public headers to their workspace paths in a generated include directory,
which compiles search after every other include directory, so only declared
public headers are reachable this way and a file of the same name elsewhere
in the workspace is never picked up. Without `include_prefix` and
`strip_include_prefix`, the directory of each public header is also an include
directory, searched first, so dependents can include `answer.h` by name.

Set `strip_include_prefix` and `include_prefix` to expose the public headers
under another path, with Bazel's semantics. Struo removes
`strip_include_prefix` from each header's workspace path, adds
`include_prefix`, and copies the header to that path in a generated include
directory that dependents search instead of the headers' own directories:

```starlark
c_library(
    name = "answer",
    srcs = ["src/answer.c"],
    hdrs = ["public/answer.h"],
    strip_include_prefix = "public",
    include_prefix = "answer",
)
```

Dependents then write `#include "answer/answer.h"`. A relative
`strip_include_prefix` is relative to the package, and one starting with `/` to
the workspace root. Without `strip_include_prefix`, the header keeps its full
workspace path under `include_prefix`. Every public header must lie under
`strip_include_prefix`, and neither attribute may contain `..`; analysis
fails otherwise with a diagnostic that names the attribute and a repair.

## Reuse the archive

Struo writes the archive again whenever a source is compiled again. With
`deterministic_archive = True`, it keeps the archive when the objects come out the same. Set it
only if the archiver's output depends on the objects, options, and environment you declared, and
not on timestamps, file owners, or other files. A custom `ar` on your `PATH` may not behave
that way. When the program at the archiver's path can change, set `archiver_identity` too.

Object files keep the path of their source under `objects/`, so `foo-bar.c` and `foo_bar.c`
don't collide. Struo looks only for the compilers of the languages in the target.

## Provider Record

| Field | Type | Meaning |
| --- | --- | --- |
| `archive` | string | Static library output when sources are present |
| `static_library` | string | Alias for `archive` |
| `static_libraries` | list&lt;string&gt; | Direct static libraries exposed by this target |
| `dynamic_libraries` | list&lt;string&gt; | Direct dynamic libraries exposed by this target |
| `objects` | list&lt;string&gt; | Object files compiled from this target's sources |
| `headers` | list&lt;string&gt; | Direct public headers, including their copies under `include_prefix` |
| `include_dirs` | list&lt;string&gt; | Direct public include directories, including the generated include directory when `include_prefix` or `strip_include_prefix` is set |
| `quote_include_dirs` | list&lt;string&gt; | Direct quote include directories passed as regular include dirs |
| `system_include_dirs` | list&lt;string&gt; | Direct system include directories |
| `framework_include_dirs` | list&lt;string&gt; | Direct framework search directories |
| `defines` | list&lt;string&gt; | Direct definitions |
| `copts` | list&lt;string&gt; | Direct compiler options |
| `linkopts` | list&lt;string&gt; | Direct linker options |
| `transitive_headers` | list&lt;string&gt; | Direct and dependency headers |
| `transitive_include_dirs` | list&lt;string&gt; | Direct and dependency include directories |
| `transitive_quote_include_dirs` | list&lt;string&gt; | Direct and dependency quote include directories |
| `transitive_system_include_dirs` | list&lt;string&gt; | Direct and dependency system include directories |
| `transitive_framework_include_dirs` | list&lt;string&gt; | Direct and dependency framework search directories |
| `transitive_defines` | list&lt;string&gt; | Direct and dependency definitions |
| `transitive_static_libraries` | list&lt;string&gt; | Static libraries for dependents |
| `transitive_dynamic_libraries` | list&lt;string&gt; | Dynamic libraries for dependents |
| `transitive_linkopts` | list&lt;string&gt; | Linker flags for dependents |
| `transitive_data` | list&lt;string&gt; | Runtime data propagated to dependents |
| `transitive_archives` | list&lt;string&gt; | Alias for transitive static library archive paths |
| `android_native_libraries` | list&lt;record&gt; | Direct Android native-library records when `android_abi` is set |
| `transitive_android_native_libraries` | list&lt;record&gt; | Direct and dependency Android native-library records |
| `affected_inputs` | list&lt;string&gt; | Source, header, and runtime inputs associated with this provider |
| `default_output` | string | Static library output when sources are present |
