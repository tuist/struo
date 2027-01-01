# `zig_library`

A `zig_library` is a Zig module that other Zig targets import. Declare one for each module. It
compiles nothing by itself: the program, test, or library that uses it compiles all its modules
together, as Zig does.

## Example

```starlark
zig_library(
    name = "math",
    srcs = ["src/**/*.zig"],
    main = "src/math.zig",
    import_name = "math",
)
```

A target with `deps = ["./math"]` uses the module with `@import("math")`.

Print the complete starter, with its source files:

```sh
struo query example zig_library zig-library-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `main` | string | yes |  | Package-relative root Zig module |
| `import_name` | string | no | target name | Name downstream modules use with `@import` |
| `import_names` | map&lt;string, string&gt; | no | `{}` | Rename dependency imports by dependency label, short name, or import name |
| `extra_srcs` | list&lt;string&gt; | no | `[]` | Extra source or data globs included in dependent compile input digests |
| `data` | list&lt;string&gt; | no | `[]` | Runtime data globs propagated to dependents |
| `zigopts` | list&lt;string&gt; | no | `[]` | Extra flags attached to this module specification |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Zig modules, Zig dependency sets, C libraries and headers, and LLVM IR inputs |

When the module depends on a C library, targets that use it get a module named `c` with the
translated headers, and link the library.

## Providers and verbs

The target emits `zig_module`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

## Module names

Struo makes a module's internal name from its target name, so two modules never collide. Each
key of `import_names` must match exactly one Zig module dependency, by its full target name,
short name, import name, or internal name. A key that matches none or several fails validation.
