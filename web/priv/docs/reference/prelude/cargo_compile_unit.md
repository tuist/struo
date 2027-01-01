# `cargo_compile_unit`

A `cargo_compile_unit` marks the point where one crate of a Cargo project is ready to compile,
so that crates that need it can start before the rest of the project is resolved. Struo creates
these targets for a [`cargo_workspace`](/reference/prelude/cargo_workspace). You don't declare
them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example cargo_compile_unit cargo-registry-package
```

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `rust_crate`, `rust_proc_macro` | The crate |
| `readiness_deps` | `cargo_compile_unit` | Other crates that have to be resolved first |

## Providers and verbs

The target emits `cargo_compile_unit`. Its verb is `build`, without named output groups.
