# `go_module`

A `go_module` is one external module of a Go project. Struo creates these targets for
[`go_workspace`](/reference/prelude/go_workspace) and
[`go_dependencies`](/reference/prelude/go_dependencies). You don't declare them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example go_module go-comprehensive
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `go` | string | no |  | Go command that downloads the module |
| `module_path` | string | yes |  | Path of the module |
| `version` | string | no |  | Version that was chosen |
| `checksum` | string | no |  | Checksum from `go.sum` |
| `replacement_path` | string | no |  | Replacement module or local path |
| `replacement_version` | string | no |  | Replacement module version |
| `source_root` | string | yes |  | Package-relative vendored module directory |
| `packages` | list&lt;string&gt; | no | `[]` | Vendored import paths owned by this module |
| `_go_locked` | bool | set by Struo | `false` | Whether Struo created the target |
| `_go_cache_module` | string | set by Struo |  | Directory of the version in the module cache, which Go checks before Struo copies it to `source_root` |
| `_go_sum_files` | list&lt;string&gt; | set by Struo |  | Checksum files for the download, with those of members and `go.work.sum` |
| `_go_checksums` | list&lt;string&gt; | set by Struo | `[]` | Checksums that an update found, before `go.sum` has them |
| `_go_source_files` | list&lt;string&gt; | set by Struo | `[]` | Files of a module that is a member, vendored, or replaced by a local directory |

## Providers and verbs

The target emits `go_module` and has one verb, `build`, without named output groups.

## Where the source comes from

The source comes from the `vendor` directory, from a local directory that a `replace` directive
names, or from a download that Go checks against `go.sum` and, with a workspace, `go.work.sum`.
When a `replace` directive names another module, Struo downloads that one. Members of a `go.work`
workspace are local sources.

Targets that use the module get its complete source tree. For a downloaded module they also get
the `go.mod` that the module proxy served, in the provider's `manifest` field. Struo never uses the
`go.mod` inside the source archive instead.
