# `cargo_registry_metadata`

Bounded registry metadata observation used by Cargo graph resolution.

See [`cargo_workspace`](/reference/prelude/cargo_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `url` | string | yes |  |  |
| `directory` | string | no |  | Workspace-relative Cargo directory source instead of a registry URL. Set `url` to an empty string in this mode. |
| `package_name` | string | no |  | Package name requested from a directory source. |
| `refresh` | string | no | `retained-v1` |  |
| `git_revision` | string | no |  | Cargo-admissible historical Git expression, resolved to an exact commit before source acquisition. |
| `git_object_prefix` | bool | no | `false` | Resolve a hexadecimal revision base as a unique object prefix without reference-name fallback. |

## Providers and verbs

Providers: `cargo_registry_metadata`.

- `build`: no named output groups.
