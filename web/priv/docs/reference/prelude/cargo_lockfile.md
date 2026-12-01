# `cargo_lockfile`

Proposes a native Cargo.lock without compiling crates or modifying sources. Apply explicitly with struo edit sources. Workspace membership globs and symlinked manifests/path dependencies are not yet supported for publication.

See [`cargo_workspace`](/reference/prelude/cargo_workspace) for the workspace entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `Cargo.toml` |  |
| `lockfile` | string | no | `Cargo.lock` |  |
| `resolver_inputs` | list&lt;string&gt; | no | `[]` |  |
| `update` | string | no | `retained` | retained keeps compatible native pins; all reselects every package. Neither policy writes sources implicitly. |
| `metadata_refresh` | string | no | `retained-v1` | Explicit metadata observation identity. Change it to request fresh registry observations. |

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `cargo_lock_output` | Immutable lockfile proposal. |

## Providers and capabilities

Providers: `cargo_lockfile`.

- `build`: no named output groups.
