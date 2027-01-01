# `zig_configure_binary`

A `zig_configure_binary` compiles a Zig program with settings such as `mode` and `threaded`. It
takes the same attributes and does the same as [`zig_binary`](/reference/prelude/zig_binary).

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

Set the root file with `main`. You can leave it out when `deps` contains exactly one Zig module.

Print the complete starter, with its source files:

```sh
struo query example zig_configure_binary zig-configure-binary-minimal
```

## Attributes

All [attributes of `zig_binary`](/reference/prelude/zig_binary#attributes) apply, with the same
defaults.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Zig modules, Zig dependency sets, C libraries and headers, and LLVM IR inputs |

C dependencies add their headers, definitions, include directories, libraries, and linker flags.

## Providers and verbs

The target emits `zig_binary`.

| Verb | Output groups | Needs |
| --- | --- | --- |
| `build` | `binary`, `asm`, `llvm_ir`, `llvm_bc`, `zig_docs` |  |
| `run` | `default` | `binary` |

## Module names

Struo makes a module's internal name from its target name, so two modules never collide. Each
key of `import_names` must match exactly one Zig module dependency, by its full target name,
short name, import name, or internal name. A key that matches none or several fails validation.
