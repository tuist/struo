# `cargo_source_set`

Sources a Cargo lockfile pins for one workspace package's compile units, acquired while dependency selection is still being solved.

See [`cargo_workspace`](/reference/prelude/cargo_workspace) for the workspace entry point.

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `cargo_source`, `cargo_source_set` | The locked source producers and child source sets. |

## Providers and capabilities

Providers: `cargo_source_set`.

- `build`: no named output groups.
