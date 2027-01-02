# `go_module_resolution`

A `go_module_resolution` chooses the versions of a Go module's requirements and can propose changes
to `go.mod` and `go.sum`. Declare one to update requirements or to preview `go mod tidy`. To build
the module, use [`go_workspace`](/reference/prelude/go_workspace).

## Example

```starlark
go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
    propose_updates = True,
    upgrade_versions = {"example.com/library": "v1.2.3"},
)
```

This proposes version 1.2.3 of a module that `go.mod` already requires. Building `resolve` writes
the new files to a `proposed` directory among its outputs. Review them, then
[apply the change](/reference/modules/helpers#go-requirement-previews) to your sources.

Print the complete starter, with its source files:

```sh
struo query example go_module_resolution go-module-resolution
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `go.mod` | Package-relative module manifest |
| `workspace_file` | string | no | unset | Package-relative `go.work`; the manifests and checksums of its members count too |
| `go` | string | no | discovered Go command | Go command that downloads and checks modules |
| `metadata_refresh` | string | no | `declared-pins-v1` | Change this value to look up module metadata again instead of reusing saved answers |
| `propose_updates` | bool | no | `false` | Write the changed `go.mod` and `go.sum`, and a change you can apply |
| `operation` | string | no | `reconcile` | `reconcile` keeps the declared requirements consistent. `tidy` derives them from the imports, for a single module with Go 1.18 or later |
| `upgrade_versions` | map&lt;string,string&gt; | no | `{}` | Exact versions to move declared requirements to. Needs `propose_updates = True`. Not for a `go.work` workspace |

List `go.mod` and `go.sum` in `srcs`. For a `go.work` workspace, use patterns such as `**/go.mod`
and `**/go.sum`. A checksum file that doesn't exist counts as absent.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_resolution` | Set by Struo to the [`go_resolved_graph`](/reference/prelude/go_resolved_graph) that holds the output files |

## Providers and verbs

The target emits `go_resolution`. Its verb is `build`, without named output groups.

## How versions are chosen

Struo follows Go's rules: the highest version that anything requires wins, with module graph
pruning, `exclude`, and `replace`. It looks up each version in a
[`go_module_metadata`](/reference/prelude/go_module_metadata) target. Go checks what it downloads
and doesn't choose versions.

## What an update can change

`upgrade_versions` takes exact versions of modules that `go.mod` already requires, and fails for a lower
version, a version that doesn't fit the module path, and a query such as `latest`. It also fails when
another requirement leads to a different version. A module older than Go 1.17, whose `go.mod` doesn't list
every requirement, keeps its current versions as a minimum.

By default, an update keeps your comments, directives, and old checksums. With `operation = "tidy"`, Struo
reads the imports of all packages and tests whatever their build tags, removes unused requirements and
checksums, and corrects the `// indirect` comments. List the sources too, such as `**/*.go`, in `srcs`. A
proposal no longer applies once a source file changes or is added.

`tidy` needs a single module with Go 1.18 or later, whose requirements already provide every import. It
fails for a `go.work` workspace, together with `upgrade_versions`, and with `tool` or `ignore` directives.
It also fails when two modules could provide a package. Struo can't do what `go get` and `go work sync` do,
such as finding new versions or downgrading. See
[Module downloads](/reference/prelude/go_workspace#module-downloads) for proxy settings and private
modules.
