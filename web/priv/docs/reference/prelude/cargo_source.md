# `cargo_source`

A `cargo_source` downloads the source of one crate and checks it against its checksum or Git
commit. Struo creates one for each crate of a
[`cargo_workspace`](/reference/prelude/cargo_workspace). You don't declare them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example cargo_source cargo-registry-package
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | URL of the archive or the Git repository. Empty when `directory` is set |
| `checksum` | string | yes |  | SHA-256 checksum of the archive. Empty for a Git repository |
| `directory` | string | no |  | Package directory to copy instead, relative to the workspace root |
| `revision` | string | no |  | Full Git commit ID, for a Git repository |
| `submodules` | string | no | `recursive` | What to do with the Git submodules of the commit: `recursive`, `omit`, or `reject` |
| `cache_urls` | list&lt;string&gt; | no | `[]` | URLs to try before `url` |

## Providers and verbs

The target emits `cargo_source`. Its verb is `build`, without named output groups.

With `directory`, this target only copies the files. Struo checks the manifest and the
checksums of the files before it compiles the crate.
