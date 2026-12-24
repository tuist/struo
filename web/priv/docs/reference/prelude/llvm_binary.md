# `llvm_binary`

Polyglot native executable linked through content-addressed LLVM IR partitioning and distributed ThinLTO across C, C++, Zig, and Rust dependencies.

## Description

Compiles any own C or C++ sources into ThinLTO bitcode (optionally partitioned into deterministic, content-stable LLVM IR shards before optimization), collects ThinLTO bitcode units from `c_library`, `zig_static_library`, and `rust_library` dependencies that enable `llvm_ir_mode = "thin_lto"`, runs one ThinLTO summary index step with `ld.lld`, expands exact minimal-input ThinLTO backend optimization and codegen actions from each unit's `.imports` file, and links the resulting native objects with dead-section garbage collection and safe identical code folding.

Because each pre-link shard and each post-link ThinLTO backend action depends only on its own bitcode, its `.thinlto.bc` summary index, and the exact cross-unit bitcode files it imports, small edits re-optimize only affected shards and their direct importers while untouched shards hit the local or remote action cache.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `opt_level` | string | no | `3` | LLVM optimization level: `0`, `1`, `2`, `3`, `s`, `z`, `fast`, or `g` |
| `lto` | string | no | `thin` | LLVM IR orchestration mode: `thin` for distributed ThinLTO, `partitioned` for sharded per-unit codegen without cross-shard LTO, or `off` for native compilation and linking |
| `ir_partitions` | int | no | `1` | Number of deterministic, content-stable LLVM IR shards per own translation unit before optimization |
| `gc_sections` | bool | no | `true` | Emit per-function and per-data sections and enable linker garbage collection |
| `icf` | string | no | `safe` | Identical code folding mode passed to `ld.lld`: `safe`, `all`, or `none` |
| `hdrs` | list&lt;string&gt; | no | `[]` | Header files available to own C and C++ sources |
| `includes` | list&lt;string&gt; | no | `[]` | Include directories for own C and C++ sources |
| `defines` | list&lt;string&gt; | no | `[]` | Preprocessor definitions for own C and C++ sources |
| `copts` | list&lt;string&gt; | no | `[]` | Additional compiler flags for own C and C++ sources |
| `linkopts` | list&lt;string&gt; | no | `[]` | Additional linker flags passed to the final link |
| `llvm_bin_dir` | string | no | empty | Optional directory containing matching `clang`, `clang++`, and `ld.lld` executables |
| `clang` | string | no | `clang` on PATH | Override path to `clang` |
| `clangxx` | string | no | `clang++` on PATH | Override path to `clang++` |
| `lld` | string | no | `ld.lld` on PATH | Override path to `ld.lld` (or `ld64.lld` on macOS) |
| `python` | string | no | `python3` on PATH | Path to Python 3 used by the deterministic LLVM IR partitioner when `ir_partitions > 1` |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables passed to compile, index, backend, and link actions |
| `output_name` | string | no | target name | Output executable file name |
| `args` | list&lt;string&gt; | no | `[]` | Default arguments passed by `struo run` |
| `run_env` | map&lt;string, string&gt; | no | `{}` | Environment variables set during `struo run` |
| `env_inherit` | list&lt;string&gt; | no | `[]` | Host environment variable names inherited during `struo run` |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `c_provider`, `llvm_ir_provider`, `native_linkable` | C, C++, Zig, or Rust libraries providing native archives or ThinLTO LLVM bitcode units |
| `srcs` | `files` | Targets named in `srcs`, such as a `genrule`, whose files are compiled as sources or read as headers |

## Providers

The target emits `llvm_binary` and `struo_executable`.

## Verbs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `binary` | |
| `run` | `default` | `binary` |

## Example

```starlark
c_library(
    name = "math",
    srcs = ["src/math.c"],
    hdrs = ["include/math.h"],
    includes = ["include"],
    llvm_ir_mode = "thin_lto",
    llvm_ir_partitions = 2,
)

llvm_binary(
    name = "app",
    srcs = ["src/main.c"],
    deps = ["math"],
    opt_level = "3",
    lto = "thin",
)
```
