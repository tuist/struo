# `zig_configure_test`

A `zig_configure_test` compiles and runs Zig tests with settings such as `mode` and `threaded`.
It takes the same attributes and does the same as [`zig_test`](/reference/prelude/zig_test).

## Example

```starlark
zig_configure_test(
    name = "math_tests",
    srcs = ["src/**/*.zig"],
    main = "src/math_test.zig",
    mode = "debug",
    threaded = "multi",
    labels = ["unit"],
)
```

Set the root file with `main`. You can leave it out when `deps` contains exactly one Zig module.

Print the complete starter, with its source files:

```sh
struo query example zig_configure_test zig-configure-test-minimal
```

## Attributes

All [attributes of `zig_test`](/reference/prelude/zig_test#attributes) apply, with the same
defaults, including those for
[coverage](/reference/prelude/zig_test#coverage-assisted-selection).

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Zig modules, Zig dependency sets, C libraries and headers, and LLVM IR inputs |

C dependencies add their headers, definitions, include directories, libraries, and linker flags.

## Providers and verbs

The target emits `zig_test` and `struo_test_info`.

| Verb | Output groups | Needs |
| --- | --- | --- |
| `build` | `binary`, `asm`, `llvm_ir`, `llvm_bc` |  |
| `test` | `default`, `test_results`, `logs` | `binary` |
| `test-discovery` | `test_inventory` |  |

`test-discovery` lists the tests without running them.

Tests run only when they are built for this computer.

## Module names

Struo makes a module's internal name from its target name, so two modules never collide. Each
key of `import_names` must match exactly one Zig module dependency, by its full target name,
short name, import name, or internal name. A key that matches none or several fails validation.
