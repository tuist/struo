# `cargo_dependency_set`

External packages a [`cargo_dependencies`](/reference/prelude/cargo_dependencies)
target resolved to. Struo emits these targets, so do not declare them. Rust targets
depend on the `cargo_dependencies` target.

For a `cargo_dependencies` target named `deps`, `deps-app` holds what the workspace
package `app` links and builds with, and `deps-app-dev` adds its development
dependencies. A Rust target that sets `cargo_package = "app"` uses the first, and a
`rust_test` uses the second, so it waits only for its own packages. A
`cargo_dependencies` target that sets `packages` has no such sets.

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro` | The selected external packages. |

Its underscore-prefixed attributes are the resolver-owned ones that
[`cargo_dependencies`](/reference/prelude/cargo_dependencies#attributes) lists,
and `_affected_deps`, which names the `cargo_dependencies` target so that its
changed inputs select the tests that use the set.

## Providers and verbs

Providers: `rust_dependency_set`.

- `build`: no named output groups.
