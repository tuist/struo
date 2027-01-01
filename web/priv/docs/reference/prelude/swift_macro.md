# `swift_macro`

A `swift_macro` compiles a Swift macro into the program that the Swift compiler calls while it
builds your code. Declare one for each macro and list it in the `deps` of the
[`apple_library`](/reference/prelude/apple_library) targets that use it. It needs macOS.

## Example

```starlark
swift_macro(
    name = "StringifyMacro",
    srcs = ["Sources/**/*.swift"],
    deps = [
        "//third_party/swift-syntax:SwiftSyntax",
        "//third_party/swift-syntax:SwiftCompilerPlugin",
    ],
)
```

Print the complete starter, with its source files:

```sh
struo query example swift_macro swift-macro-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `minimum_os` | string | no | `"13.0"` | Minimum macOS version for the host plugin |
| `module_name` | string | no | target name | Compiled module name (not configurable) |
| `swift_flags` | list&lt;string&gt; | no | `[]` | Extra Swift compiler flags |
| `xcode_developer_dir` | string | no |  | Pin a specific Xcode by overriding `DEVELOPER_DIR`. Folded into the action cache key |
| `explicit_modules` | bool | no | `false` | Find and cache the modules each file imports as separate actions |
| `dependency_check` | string | no | `off` | `off`, or `error` to reject imports that `deps` does not declare. Needs `explicit_modules` |

See [explicit modules](/guide/graph/apple#explicit-modules-and-dependency-checks) for the last
two. Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `apple_linkable`, `apple_generated_files` | Libraries and generated sources used to compile the plugin |

## Providers and verbs

The target emits `apple_swift_plugin`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `plugin_executable`, `swiftmodule` |

## Provider Record

| Field | Type | Meaning |
| --- | --- | --- |
| `label_id` | string | Canonical target id |
| `plugin_executable` | string | Path to the produced macOS host executable |
| `plugin_module_name` | string | Declaring module name paired with the executable by downstream compilers |
| `transitive_plugin_executables` | list&lt;string&gt; | `<path>#<module>` descriptors propagated through libraries and frameworks |

## Outputs

| Output | Location |
| --- | --- |
| Plugin executable | `.struo/out/<target>/<module_name>-tool` |
| Swift module | `.struo/out/<target>/<module_name>.swiftmodule` |

## Test a macro

The code that uses a macro does not link the macro's own code. A test of the macro is the
exception: an [`apple_test_bundle`](/reference/prelude/apple_test_bundle) that depends on a
macro also compiles and links against it, so that it can import the implementation. A macro
builds only for the host, so such a test and everything it depends on build for the host too.
