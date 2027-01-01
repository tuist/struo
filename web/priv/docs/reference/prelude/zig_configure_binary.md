# `zig_configure_binary`

Struo-native configured Zig executable target.

## Description

Compiles a Zig executable with `zig build-exe`, with configuration declared
directly on the target. This is the Struo shape for configured Zig binaries:
use target attributes such as `mode`, `threaded`, `zig_version`, and `zigopt`
instead of wrapping another target through a transition.

The root can be set with `main`, or omitted when `deps` contains exactly one
Zig module dependency.

Canonical module names are generated from target labels with collision-safe
escaping. `import_names` keys must match exactly one Zig module dependency by
full label, short label name, import name, or canonical name; ambiguous or
unknown keys fail validation.

## Attributes

This target accepts the complete attribute set documented by
[`zig_binary`](/reference/prelude/zig_binary), including `strip`,
`translate_c_identity`, `csrcs`, linker settings, run `env`, and run `args`.

`emit_docs` (boolean, default `true`) generates documentation with the
executable. Set it to `false` to build only the executable.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Zig modules, Zig dependency sets, C libraries and headers, and LLVM IR inputs |

## Providers

The target emits `zig_binary`.

## Verbs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `binary`, `asm`, `llvm_ir`, `llvm_bc`, `zig_docs` |  |
| `run` | `default` | `binary` |

## Example

```starlark
zig_configure_binary(
    name = "hello_release",
    deps = ["./math"],
    srcs = ["src/**/*.zig"],
    main = "src/main.zig",
    mode = "release_safe",
    zigopt = ["-fllvm"],
)
```
