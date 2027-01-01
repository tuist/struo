# `go_package_dependencies`

A `go_package_dependencies` target collects the external modules that one Go package needs to
compile. Struo creates these targets for [`go_workspace`](/reference/prelude/go_workspace). You
don't declare them yourself.

A package depends only on the modules it uses, so it can compile while others still download.

To see a project that leads to one, print its starter:

```sh
struo query example go_package_dependencies go-module-resolution
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `state` | string | yes |  | Set by Struo: the sources, manifests, and checksum files, as JSON |
| `local_sources` | list&lt;string&gt; | no | `[]` | Files of local modules that the package uses |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_module` | The modules the package uses |

## Providers and verbs

The target emits `go_dependency_set`, with the paths of the manifests, the checksum files, and the
module cache or vendor directory. Its verb is `build`, with the `default` output group.

## What it contains

For downloaded modules, it is a module cache in the layout Go expects, built from
[`go_module`](/reference/prelude/go_module) targets and the `go.mod` files that were checked on
their own. Local replacements and workspace members add their source files. A project with a
`vendor` directory uses that instead. The target doesn't choose versions or change your files.
