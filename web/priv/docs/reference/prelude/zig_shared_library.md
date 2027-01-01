# `zig_shared_library`

A `zig_shared_library` compiles Zig code into a shared library that C, C++, and other native
targets link. Declare one when code outside Zig uses your Zig code. With `android_abi`, Android
apps can package the library too. Zig targets import a
[`zig_library`](/reference/prelude/zig_library) instead.

## Example

```starlark
zig_shared_library(
    name = "math",
    srcs = ["src/**/*.zig"],
    main = "src/math.zig",
)
```

Set the root file with `main`. You can leave it out when `deps` contains exactly one Zig module.

Print the complete starter, with its source files:

```sh
struo query example zig_shared_library zig-shared-library-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `zig` | string | no | `zig` on PATH | Zig compiler path |
| `zig_version` | string | no | empty | Expected `zig version` output |
| `bootstrapped` | int | no | `-1` | Compatibility selector for bootstrapped Zig toolchains; choose the compiler with `zig` |
| `main` | string | no |  | Package-relative root module, or omit with one Zig module dependency |
| `import_name` | string | no | target name | Name downstream modules use with `@import` |
| `import_names` | map&lt;string, string&gt; | no | `{}` | Rename dependency imports by dependency label, short name, or import name |
| `extra_srcs` | list&lt;string&gt; | no | `[]` | Extra source or data globs included in the compile input digest |
| `extra_docs` | list&lt;string&gt; | no | `[]` | Extra files included in the documentation action input digest |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data globs propagated to dependents |
| `target` | string | no | host target | Zig target triple passed with `-target` |
| `cpu` | string | no | empty | Processor setting passed with `-mcpu` |
| `optimize` | string | no | empty | Optimization mode passed with `-O` |
| `mode` | string | no | empty | `auto`, `debug`, `release_safe`, `release_small`, or `release_fast`; maps to `-O` |
| `host_mode` | string | no | empty | Alias for `mode` when porting configured host targets |
| `threaded` | string | no | empty | `multi` passes `-fno-single-threaded`; `single` passes `-fsingle-threaded` |
| `host_threaded` | string | no | empty | Alias for `threaded` when porting configured host targets |
| `strip` | bool | no | `false` | Alias for `strip_debug_symbols` |
| `strip_debug_symbols` | bool | no | `false` | Pass `-fstrip` |
| `compiler_runtime` | string | no | `default` | `default`, `include`, or `exclude` for compiler runtime flags |
| `zigopt` | list&lt;string&gt; | no | `[]` | Global Zig flags prepended before module-specific `zigopts` |
| `host_zigopt` | list&lt;string&gt; | no | `[]` | Alias for `zigopt` when porting configured host targets |
| `zigopts` | list&lt;string&gt; | no | `[]` | Extra flags attached to this module specification |
| `linkopts` | list&lt;string&gt; | no | `[]` | Extra linker flags appended after Struo-managed flags |
| `use_cc_common_link` | int | no | `-1` | Compatibility setting for C provider linking; Struo consumes C providers through its provider model |
| `host_use_cc_common_link` | int | no | `-1` | Host compatibility setting for C provider linking |
| `use_standalone_translate_c` | int | no | `-1` | Set to `1` to use a standalone `translate-c` executable |
| `translate_c` | string | no | empty | Standalone `translate-c` executable path |
| `translate_c_identity` | string | no | empty | Stable identity for the standalone `translate-c` executable, folded into translate action cache keys |
| `csrcs` | list&lt;string&gt; | no | `[]` | C source files passed to Zig through `-cflags ... --` |
| `copts` | list&lt;string&gt; | no | `[]` | C compiler flags passed after `-cflags` |
| `linker_script` | string | no | empty | Package-relative linker script passed as `-T` |
| `emit_asm` | bool | no | `false` | Emit assembly output |
| `emit_llvm_ir` | bool | no | `false` | Emit compiler intermediate representation output |
| `emit_llvm_bc` | bool | no | `false` | Emit compiler bitcode output |
| `emit_docs` | bool | no | `true` | Generate documentation alongside compilation; disable for library-only builds |
| `shared_lib_name` | string | no | platform name | Exact shared library output file name |
| `android_abi` | string | no | empty | Android [Application Binary Interface](https://developer.android.com/ndk/guides/abis) directory for packaging |
| `output_name` | string | no | target name | Output file name without platform extension |
| `llvm_ir_mode` | string | no | empty | Optional LLVM IR orchestration mode: `thin_lto` partitions Zig raw bitcode into content-stable shards for parallel cached pre-link and distributed ThinLTO; `partitioned` compiles shards to native objects; `cc_codegen` delegates monolithic raw bitcode to Clang |
| `llvm_ir_partitions` | int | no | `16` | Deterministic LLVM IR shards when `llvm_ir_mode` is `thin_lto` or `partitioned` |
| `llvm_bin_dir` | string | no | empty | Optional directory containing matching `clang`, `clang++`, `ld.lld`, and `llvm-ar` executables for `llvm_ir_mode` |
| `clang` | string | no | `clang` on PATH | Override `clang` path for `llvm_ir_mode` |
| `clangxx` | string | no | `clang++` on PATH | Override `clang++` path for `llvm_ir_mode` |
| `lld` | string | no | `ld.lld` on PATH | Override `ld.lld` path for `llvm_ir_mode` |
| `archiver` | string | no | `llvm-ar` or `ar` on PATH | Archiver path for `llvm_ir_mode` |
| `python` | string | no | `python3` on PATH | Path to Python 3 used by the IR partitioner when `llvm_ir_partitions > 1` |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Zig modules, Zig dependency sets, C libraries and headers, and LLVM IR inputs |

C dependencies add their headers, definitions, include directories, libraries, and linker flags.

## Providers and verbs

The target emits `zig_shared_library`, `c_provider`, `native_linkable`, and
`android_native_library`.

| Verb | Output groups |
| --- | --- |
| `build` | `shared_library`, `asm`, `llvm_ir`, `llvm_bc`, `zig_docs` |

The build also generates documentation in the `zig_docs` group unless you set
`emit_docs = False`.

## Module names

Struo makes a module's internal name from its target name, so two modules never collide. Each
key of `import_names` must match exactly one Zig module dependency, by its full target name,
short name, import name, or internal name. A key that matches none or several fails validation.

## Caching and LLVM

Struo compiles with LLVM, so the Zig compiler needs LLVM support for the target. A compilation
that is not stripped bypasses the cache, because its debug information may differ between
builds. Set `strip = True` to cache it. Adding `-fno-llvm` or an `@response` file to the flags
also bypasses the cache.
