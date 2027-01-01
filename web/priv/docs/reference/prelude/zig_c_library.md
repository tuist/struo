# `zig_c_library`

A `zig_c_library` translates the headers of a C library into a Zig module. Declare one to call C
code from Zig. Targets that import the module also link the C library.

## Example

```starlark
c_library(
    name = "native_math",
    srcs = ["src/*.c"],
    hdrs = ["include/native_math.h"],
    includes = ["include"],
)

zig_c_library(
    name = "native_math_zig",
    deps = ["./native_math"],
    import_name = "native_math",
)
```

Zig code that depends on `native_math_zig` uses it with `@import("native_math")`.

Print the complete starter, with its source files:

```sh
struo query example zig_c_library zig-c-library-with-c-provider
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `zig` | string | no | `zig` on PATH | Zig compiler path |
| `zig_version` | string | no | empty | Expected `zig version` output when using `zig translate-c` |
| `import_name` | string | no | target name | Name downstream modules use with `@import` |
| `zigopts` | list&lt;string&gt; | no | `[]` | Extra flags attached to this module specification |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data globs included in provider metadata |
| `target` | string | no | host target | Zig target triple passed to `zig translate-c` |
| `cpu` | string | no | empty | Processor setting passed with `-mcpu` |
| `mode` | string | no | empty | `auto`, `debug`, `release_safe`, `release_small`, or `release_fast`; maps to `-O` |
| `host_mode` | string | no | empty | Alias for `mode` when porting configured host targets |
| `threaded` | string | no | empty | `multi` passes `-fno-single-threaded`; `single` passes `-fsingle-threaded` |
| `host_threaded` | string | no | empty | Alias for `threaded` when porting configured host targets |
| `strip` | bool | no | `false` | Alias for `strip_debug_symbols` |
| `strip_debug_symbols` | bool | no | `false` | Pass `-fstrip` |
| `zigopt` | list&lt;string&gt; | no | `[]` | Global Zig flags prepended before module-specific `zigopts` |
| `host_zigopt` | list&lt;string&gt; | no | `[]` | Alias for `zigopt` when porting configured host targets |
| `use_cc_common_link` | int | no | `-1` | Compatibility setting for C provider linking; Struo consumes C providers through its provider model |
| `host_use_cc_common_link` | int | no | `-1` | Host compatibility setting for C provider linking |
| `use_standalone_translate_c` | int | no | `-1` | Set to `1` to use a standalone `translate-c` executable |
| `translate_c` | string | no | empty | Standalone `translate-c` executable path |
| `translate_c_identity` | string | no | empty | Stable identity for the standalone `translate-c` executable, folded into translate action cache keys |
| `bootstrapped` | int | no | `-1` | Compatibility selector for bootstrapped Zig toolchains; choose the compiler with `zig` |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `c_provider` | C provider dependencies whose headers are translated and whose link inputs are propagated |

## Providers and verbs

The target emits `zig_module`.

| Verb | Output groups |
| --- | --- |
| `build` | `source` |

## Translation

Struo runs `zig translate-c`, or a standalone `translate-c` program when you set `translate_c`.
When that program can change while its path stays the same, set `translate_c_identity` to its
version, so that the cache tells the versions apart.
