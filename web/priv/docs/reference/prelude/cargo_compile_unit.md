# `cargo_compile_unit`

Manifest-ready selected Cargo compile unit, demanded independently of its consumer definition.

See [`cargo_workspace`](/reference/prelude/cargo_workspace) for the workspace entry point.

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro` | The exact selected compile unit. |

## Providers and capabilities

Providers: `cargo_compile_unit`.

- `build`: no named output groups.
