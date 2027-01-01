# `llvm_binary`

An `llvm_binary` links C, C++, Zig, and Rust code into one executable and optimizes across all
of it with LLVM's ThinLTO. Declare one when a program mixes these languages, or when
whole-program optimization makes each edit slow to rebuild. It needs `clang` and `ld.lld` from
the same LLVM release.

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

Print the complete starter, with its source files:

```sh
struo query example llvm_binary llvm-binary-minimal
```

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

## Providers and verbs

The target emits `llvm_binary` and `struo_executable`.

| Verb | Output groups | Needs |
| --- | --- | --- |
| `build` | `binary` |  |
| `run` | `default` | `binary` |

## How the optimization is split up

Struo turns ThinLTO into separate actions, so each can be cached and run on its own:

1. Each C and C++ file in `srcs` compiles to LLVM bitcode. With `ir_partitions` above 1, Struo
   first splits a file's intermediate representation into that many pieces.
2. `c_library`, `zig_static_library`, and `rust_library` dependencies with
   `llvm_ir_mode = "thin_lto"` contribute their bitcode.
3. One index step with `ld.lld` decides what each piece imports from the others.
4. Each piece is optimized and compiled to a native object. The action's inputs are the piece,
   its index, and the bitcode files it imports.
5. The linker joins the objects, removes unused sections, and folds identical code as `icf`
   allows.

After a small edit, Struo optimizes only the pieces that changed and the pieces that import
them. The rest come from the local or remote cache.
