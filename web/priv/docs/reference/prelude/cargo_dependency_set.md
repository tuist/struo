# `cargo_dependency_set`

A `cargo_dependency_set` holds the external crates that one package of a
[`cargo_dependencies`](/reference/prelude/cargo_dependencies) target uses. Struo creates these
targets. You don't declare them: your Rust targets depend on the `cargo_dependencies` target.

For a `cargo_dependencies` target named `deps`, `deps-app` holds what the workspace
package `app` links and builds with, and `deps-app-dev` adds its development
dependencies. A Rust target that sets `cargo_package = "app"` uses the first, and a
`rust_test` uses the second, so it waits only for its own packages. A
`cargo_dependencies` target that sets `packages` has no such sets.

To see a project that leads to one, print its starter:

```sh
struo query example cargo_dependency_set cargo-dependencies-with-crate
```

## Attributes

Struo sets every attribute. They start with an underscore and are the ones that
[`cargo_dependencies`](/reference/prelude/cargo_dependencies#attributes) lists, and
`_affected_deps`, which names the `cargo_dependencies` target. That way a change to its inputs
also selects the tests that use the set.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro` | The external crates in the set |

## Providers and verbs

The target emits `rust_dependency_set`. Its verb is `build`, without named output groups.
