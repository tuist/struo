# `cargo_source_set`

A `cargo_source_set` groups the crate sources that `Cargo.lock` pins for one package, so that
Struo can download them while it is still resolving versions. Struo creates these targets for a
[`cargo_workspace`](/reference/prelude/cargo_workspace). You don't declare them yourself.

To see a project that leads to one, print its starter:

```sh
struo query example cargo_source_set cargo-registry-package
```

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `cargo_source`, `cargo_source_set` | The sources, and the sets of the packages this one uses |

## Providers and verbs

The target emits `cargo_source_set`. Its verb is `build`, without named output groups.
