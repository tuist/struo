# `zig_options`

A `zig_options` generates a Zig module of build-time constants. Declare one for values that a
`build.zig` would pass with `b.addOptions()`.

## Example

```starlark
zig_options(
    name = "build_options",
    options = {"greeting": "hello", "enabled": True},
    option_types = {"port": "?u16"},
)

zig_test(
    name = "options_test",
    srcs = ["src/options_test.zig"],
    deps = ["build_options"],
    main = "src/options_test.zig",
    strip = True,
)
```

The test imports the module with `@import("build_options")`.

Print the complete starter, with its source files:

```sh
struo query example zig_options zig-options-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `import_name` | string | no | target name | Name downstream modules import, such as `build_options` |
| `options` | map | no | `{}` | Constants to declare |
| `option_types` | map&lt;string, string&gt; | no | `{}` | Zig types that override an option's inferred type |
| `output_name` | string | no | `options.zig` | Generated file name inside the target output directory |

Without an `option_types` entry, an option's Zig type is inferred from its value:

| Value | Zig type |
| --- | --- |
| boolean | `bool` |
| integer | `comptime_int` |
| string | `[]const u8` |
| list of strings | `[]const []const u8` |

Set `option_types` to give an option a narrower type, such as `u16`. An optional type with a
leading `?` and no value in `options` declares the option as `null`. Any option name works,
including Zig keywords such as `type`, because names are written as quoted identifiers,
`@"type"`.

## Providers and verbs

The target emits `zig_module`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
