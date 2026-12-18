# `nix_closure`

Builds a relocatable package from a frozen package graph, scheduling each
missing derivation as its own cacheable, remotely executable action.

See [`system_dependency`](/reference/prelude/system_dependency) for the usual entry point.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `derivation` | string | yes |  | Exact derivation path in the frozen store |
| `system` | string | yes |  | Platform of the derivations and the remote worker |
| `store_output` | string | yes |  | Exact path of the relocatable output to publish |
| `seed_export` | string | yes |  | Package-relative frozen store export paired with the graph selected in `srcs` |

None of these attributes are configurable by platform select.

## Dependencies

| Role | Accepted providers | Description |
| --- | --- | --- |
| `deps` | `nix_store_export` | Prerequisite derivations, emitted by this kind's resolver. |

## Providers and capabilities

Providers: `artifact`.

- `build`: `default`, `artifact`.
