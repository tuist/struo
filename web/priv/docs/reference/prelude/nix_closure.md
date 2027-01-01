# `nix_closure`

A `nix_closure` builds a relocatable package from a saved Nix dependency graph on a remote
worker. Each missing step is its own action, so Struo can cache and run it separately. Declare
one only to build a Nix package from source. To use a published package, declare a
[`system_dependency`](/reference/prelude/system_dependency).

## Example

```starlark
nix_closure(
    name = "hello",
    srcs = ["graph.json"],
    derivation = "/nix/store/22222222222222222222222222222222-hello-2.12.1.drv",
    seed_export = "seed.export",
    store_output = "/nix/store/33333333333333333333333333333333-hello-2.12.1",
    system = "x86_64-linux",
)
```

`graph.json` is the saved dependency graph and `seed.export` the store export that belongs to
it. Building needs a remote worker for the same `system`.

Print the complete starter, with its source files:

```sh
struo query example nix_closure nix-closure-frozen-graph
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `derivation` | string | yes |  | Exact derivation path in the frozen store |
| `system` | string | yes |  | Platform of the derivations and the remote worker |
| `store_output` | string | yes |  | Exact path of the relocatable output to publish |
| `seed_export` | string | yes |  | Package-relative frozen store export paired with the graph selected in `srcs` |

None of these attributes accept `select()`.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `nix_store_export` | The steps this package needs first, as [`nix_store_derivation`](/reference/prelude/nix_store_derivation) targets. Struo fills this in |

## Providers and verbs

The target emits `artifact`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `artifact` |
