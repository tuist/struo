# `cargo_registry_metadata`

A `cargo_registry_metadata` target looks up what a registry, a Git repository, or a directory
says about one crate. Struo creates these targets while it resolves a
[`cargo_workspace`](/reference/prelude/cargo_workspace). You don't declare them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example cargo_registry_metadata cargo-registry-package
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  | URL to look up. Empty when `directory` is set |
| `directory` | string | no |  | Cargo directory source to read instead, relative to the workspace root |
| `package_name` | string | no |  | Crate to read from `directory` |
| `refresh` | string | no | `retained-v1` | Identity of this lookup. A new value asks again instead of reusing the saved answer |
| `git_revision` | string | no |  | Git reference, as Cargo accepts it, to resolve to a commit |
| `git_object_prefix` | bool | no | `false` | Read `git_revision` as the start of a commit ID, never as a branch or tag |
| `cache_root` | string | no |  | Cargo cache to read first, when `STRUO_CARGO_CACHE=1` is set |
| `cache_pins` | map&lt;string, string&gt; | no |  | Checksums that the Cargo cache has to have, by version |

## Providers and verbs

The target emits `cargo_registry_metadata`. Its verb is `build`, without named output groups.
