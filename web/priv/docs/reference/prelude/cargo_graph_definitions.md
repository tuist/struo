# `cargo_graph_definitions`

A `cargo_graph_definitions` target is done when Struo knows every crate of a Cargo project,
before any of them is compiled. Struo creates it for a
[`cargo_workspace`](/reference/prelude/cargo_workspace). You don't declare it yourself.

To see a project that leads to one, print its starter:

```sh
struo query example cargo_graph_definitions cargo-registry-package
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `plan` | string | no | empty | Set by Struo: text to write to `plan.json` |

## Providers and verbs

The target emits `cargo_graph_definitions`. Its verb is `build`, without named output groups.
