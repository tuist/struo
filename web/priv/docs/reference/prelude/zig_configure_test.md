# `zig_configure_test`

Struo-native configured Zig test target.

## Description

Compiles a Zig test binary with `zig test --test-no-exec`, then runs that
binary through Struo's generic test verb. Configuration is declared
directly on the target with attributes such as `mode`, `threaded`,
`zig_version`, and `zigopt`.

The root can be set with `main`, or omitted when `deps` contains exactly one
Zig module dependency. Test execution is host-only.

Canonical module names are generated from target labels with collision-safe
escaping. `import_names` keys must match exactly one Zig module dependency by
full label, short label name, import name, or canonical name; ambiguous or
unknown keys fail validation.

## Attributes

This target accepts the complete attribute set documented by
[`zig_test`](/reference/prelude/zig_test), including `strip`,
`translate_c_identity`, `csrcs`, linker settings, `env_inherit`, `test_env`,
`test_runner`, `labels`, and `timeout_ms`.
It also accepts `coverage_per_test`, `coverage_sources` and `kcov` for the
same atomic-invocation coverage mode and prerequisites as `zig_test`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Zig modules, Zig dependency sets, C libraries and headers, and LLVM IR inputs |

## Providers

The target emits `zig_test` and `struo_test_info`.

## Verbs

| Verb | Output groups | Requires |
| --- | --- | --- |
| `build` | `binary`, `asm`, `llvm_ir`, `llvm_bc`, `zig_docs` |  |
| `test` | `default`, `test_results`, `logs` | `binary` |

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
