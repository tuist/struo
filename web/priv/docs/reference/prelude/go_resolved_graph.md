# `go_resolved_graph`

A `go_resolved_graph` holds the versions that Struo chose for a Go module, once the choice is final.
Struo creates it for [`go_module_resolution`](/reference/prelude/go_module_resolution) and
[`go_workspace`](/reference/prelude/go_workspace). You don't declare it yourself.

To see a project that leads to one, print its starter:

```sh
struo query example go_resolved_graph go-module-resolution
```

## Attributes

Struo sets every attribute, and their format can change.

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `resolution` | string | yes |  | The chosen versions, as JSON |
| `proposed_files` | map&lt;string,string&gt; | no | `{}` | Text proposed for each file |
| `source_guards` | string | no | `"{}"` | What the original files have to contain for the change to apply, as JSON |
| `source_directories` | string | no | `"[]"` | Which files a directory has to hold for the change to apply, as JSON |
| `_default_test_roots` | list&lt;string&gt; | no | `[]` | The tests that `struo test` runs without a name |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `go_package`, `go_resolution` | The packages of the module and their versions |

## Providers, verbs, and outputs

The target emits `go_resolution`. Its verb is `build`, with the `default` output group. It writes
the chosen versions to `resolution.json`. With `propose_updates`, it also writes the changed files
to `proposed` and the change itself to `transaction.json`. Struo never applies that change on its
own. See [Go requirement previews](/reference/modules/helpers#go-requirement-previews) for the command that
does.
