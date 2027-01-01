# `apple_system_module`

An `apple_system_module` lets Swift and C code import a library that is part of the operating system,
through a module map you write. Declare one for a library without its own module, such as the
`system` targets of a Swift package. It compiles nothing.

## Example

```starlark
apple_system_module(
    name = "ExampleSystem",
    srcs = ["System/module.modulemap", "System/Example.h"],
    headers = ["System/Example.h"],
    modulemap = "System/module.modulemap",
)
```

Print the complete starter, with its source files:

```sh
struo query example apple_system_module apple-system-module-minimal
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `modulemap` | string | yes |  | Path of the module map you wrote, relative to the package |
| `headers` | list&lt;string&gt; | no | `[]` | Headers the module map names |
| `header_dirs` | list&lt;string&gt; | no | `[]` | More directories where dependent targets search for headers |
| `sdk_dylibs` | list&lt;string&gt; | no | `[]` | System libraries that dependent programs link |
| `linkopts` | list&lt;string&gt; | no | `[]` | Linker flags for dependent programs |

## Providers and verbs

The target emits `apple_linkable` and `apple_module`. Apple libraries, frameworks, applications, and test
bundles list it in `deps`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `modulemap` |

Targets that depend on this one read the module map when they compile. Applications, tests, and other
final programs link the libraries in `sdk_dylibs`.
