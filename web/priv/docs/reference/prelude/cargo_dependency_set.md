# `cargo_dependency_set`

The external packages a [`cargo_dependencies`](/reference/prelude/cargo_dependencies)
target resolved to. Struo emits it once it has read every selected package, so
do not declare it. Rust targets depend on the `cargo_dependencies` target.

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro` | Every selected external package. |

Its underscore-prefixed attributes are the resolver-owned ones that
[`cargo_dependencies`](/reference/prelude/cargo_dependencies#attributes) lists.

## Providers and verbs

Providers: `rust_dependency_set`.

- `build`: no named output groups.
