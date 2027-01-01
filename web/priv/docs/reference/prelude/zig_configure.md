# `zig_configure`

A `zig_configure` compiles a Zig library with settings such as `mode` and `threaded`, as a
static or shared library. It takes the same settings as
[`zig_static_library`](/reference/prelude/zig_static_library) and
[`zig_shared_library`](/reference/prelude/zig_shared_library). Declare one when one target
should be able to switch between the two.

## Example

```starlark
zig_configure(
    name = "math_release",
    deps = ["./math"],
    mode = "release_fast",
    threaded = "single",
    output = "static",
)
```

`math` is a [`zig_library`](/reference/prelude/zig_library). Set the root file with `main`. You
can leave it out when `deps` contains exactly one Zig module.

Print the complete starter, with its source files:

```sh
struo query example zig_configure zig-configure-library-minimal
```

## Attributes

All [attributes of `zig_static_library`](/reference/prelude/zig_static_library#attributes)
apply. These are new or differ:

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `output` | string | no | `static` | `static` or `shared` |
| `emit_docs` | bool | no | `true` | Generate documentation with the library. Set to `false` to build only the library |
| `emit_bin` | bool | no | `true` | Emit the static library when `output` is `static` |
| `shared_lib_name` | string | no | platform name | Exact shared library output file name when `output` is `shared` |
| `android_abi` | string | no | empty | Android [Application Binary Interface](https://developer.android.com/ndk/guides/abis) directory for shared library packaging |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Zig modules, Zig dependency sets, C libraries and headers, and LLVM IR inputs |

C dependencies add their headers, definitions, include directories, libraries, and linker flags.

## Providers and verbs

The target emits `zig_static_library`, `zig_shared_library`, `c_provider`, `native_linkable`,
`apple_linkable`, and `android_native_library`.

| Verb | Output groups |
| --- | --- |
| `build` | `static_library`, `shared_library`, `asm`, `llvm_ir`, `llvm_bc`, `zig_docs` |

The provider fields are those of `zig_static_library` or `zig_shared_library`, depending on
`output`.

## Module names

Struo makes a module's internal name from its target name, so two modules never collide. Each
key of `import_names` must match exactly one Zig module dependency, by its full target name,
short name, import name, or internal name. A key that matches none or several fails validation.
