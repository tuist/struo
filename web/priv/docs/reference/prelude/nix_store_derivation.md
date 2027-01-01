# `nix_store_derivation`

A `nix_store_derivation` builds one step of a Nix package and passes the result to the steps
that need it. [`nix_closure`](/reference/prelude/nix_closure) creates one for each missing step.
You don't declare it yourself.

Print a starter that creates one:

```sh
struo query example nix_store_derivation nix-closure-frozen-graph
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `derivation` | string | yes |  | Exact derivation path in the frozen store |
| `system` | string | yes |  | Platform of the derivations and the remote worker |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `nix_store_export` | The steps that must be built first |

## Providers and verbs

The target emits `nix_store_export`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |
