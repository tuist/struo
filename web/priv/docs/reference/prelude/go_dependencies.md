# `go_dependencies`

A `go_dependencies` target makes the external modules in a `vendor` directory available to Go
targets that you declare yourself. To have Struo find your packages and download modules, use
[`go_workspace`](/reference/prelude/go_workspace).

## Example

```starlark
go_dependencies(
    name = "GoDependencies",
    srcs = ["go.mod", "go.sum", "vendor/modules.txt"],
    resolver_inputs = ["go.mod", "go.sum", "vendor/modules.txt"],
)
```

Print the complete starter, with its source files:

```sh
struo query example go_dependencies go-comprehensive
```

The [Go page](/guide/graph/go#import-external-modules) shows how to update the `vendor` directory.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `go.mod` | Package-relative module manifest |
| `workspace_file` | string | no | empty | Package-relative `go.work` file for a multi-module workspace |
| `sum_files` | list&lt;string&gt; | no | `["go.sum"]` | Checksum files for the modules |
| `vendor_dir` | string | no | `vendor` | Package-relative directory produced by `go mod vendor` or `go work vendor` |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | The manifests and checksum files to read |
| `_go_resolved` | bool | set by Struo | `false` | Whether the modules have become targets |
| `_go_module_targets` | list&lt;string&gt; | set by Struo | `[]` | Names of generated module targets |
| `_go_module_cache` | string | set by Struo | empty | Module cache that builds use instead of a vendor directory |
| `_go_cache_files` | list&lt;string&gt; | set by Struo | `[]` | Manifests and checksums in that module cache |
| `_go_workspace_files` | list&lt;string&gt; | set by Struo | `[]` | Manifests and checksum files of the members and of local replacements |
| `_affected_srcs` | list&lt;string&gt; | set by Struo | `srcs` | Files that select dependent tests when they change |
| `srcs_exclude` | list&lt;string&gt; | no | `[]` | Globs removed from `srcs` for test selection |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_module` | Set by Struo to the external modules |

## Providers and Verbs

The target emits `go_dependency_set` and exposes `build` with no output group.

## How modules are read

Struo reads `go.mod` or a `go.work`, the checksum files, and `vendor/modules.txt`. It creates one
[`go_module`](/reference/prelude/go_module) target for each external module. Builds read the vendor
directory and never the network.
