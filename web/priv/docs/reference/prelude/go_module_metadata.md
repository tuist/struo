# `go_module_metadata`

A `go_module_metadata` target holds the `go.mod` of one version of a module. Struo creates these
targets for [`go_module_resolution`](/reference/prelude/go_module_resolution) and
[`go_workspace`](/reference/prelude/go_workspace). You don't declare them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example go_module_metadata go-module-resolution
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `module_path` | string | yes |  | Path of the module to download, without `@`. After a `replace`, it can differ from the path in your imports |
| `version` | string | no | `""` | Exact version, such as `v1.2.3`, a pseudo-version, or one with `+incompatible`. Empty for a local replacement. Branches, ranges, and `latest` fail |
| `local` | string | no | `""` | Workspace-relative local replacement directory |
| `checksums` | list&lt;string&gt; | no | `[]` | Lines of `go.sum` for the version and its `go.mod` |
| `source_checksum` | bool | no | `false` | Download the source as well, to know its checksum for an update |
| `metadata_refresh` | string | no | `declared-pins-v1` | Identity of the saved metadata answer. A new value looks the metadata up again |
| `proxy_attempt` | int | no | `0` | Set by Struo: how many proxies of `GOPROXY` it tried before this one |
| `go` | string | no | discovered Go command | Go command that downloads the module |
| `_go_toolchain` | map&lt;string,string&gt; | no | `{}` | Set by Struo: the Go toolchain |
| `_go_download_policy` | map&lt;string,string&gt; | no | `{}` | Set by Struo: the proxy and checksum settings, without secrets |

## Providers, verbs, and outputs

The target emits `go_metadata` with the path of the `go.mod`. Its verb is `build`, with the
`default` output group. It writes `module.mod`, and for a downloaded version also Go's answer as
`module.json`.

Go downloads the version through your module proxy and checks it against `go.sum` and the checksum
database. A local replacement is copied without the network. These lookups run at the same time,
and packages compile once all versions are known.

This target changes no files of yours. It can't list the versions of a module, and it can't use
credentials. See [module downloads](/reference/prelude/go_workspace#module-downloads).
