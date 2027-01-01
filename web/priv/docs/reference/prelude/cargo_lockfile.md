# `cargo_lockfile`

A `cargo_lockfile` proposes a new `Cargo.lock` without compiling anything and without changing
your sources. Declare one when Cargo itself, or another tool, needs an up-to-date lockfile.
Struo's own pins come from [`struo lock`](/guide/graph/rust#pin-crate-versions).

## Example

```starlark
cargo_lockfile(
    name = "lock",
    srcs = ["Cargo.toml"],
)
```

Build it, then apply the proposal with [`struo edit sources`](/reference/cli/edit/sources).

Print the complete starter, with its source files:

```sh
struo query example cargo_lockfile cargo-native-lockfile
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `Cargo.toml` | Cargo manifest |
| `lockfile` | string | no | `Cargo.lock` | Lockfile to read and to propose |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` | Files the resolution reads, such as the manifests of workspace members |
| `update` | string | no | `retained` | `retained` keeps the versions in the lockfile that still fit. `all` selects every version again |
| `metadata_refresh` | string | no | `retained-v1` | Change this value to ask the registry again instead of reusing saved answers |

Workspace members given as a glob and symbolic links to manifests or path dependencies aren't
supported.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `cargo_lock_output` | Set by Struo to the proposal |

## Providers and verbs

The target emits `cargo_lockfile`. Its verb is `build`, without named output groups.
